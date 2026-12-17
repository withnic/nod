//! `RepoGitPort` / `DiffGitPort` implementation: plain Git invocations only.
//!
//! * No shell: `std::process::Command` with an argument array.
//! * Always `GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0` and
//!   `-c core.quotepath=false -c diff.noprefix=false -c core.fsmonitor=false`.
//! * `status --porcelain=v1 -z --untracked-files=all`; diff family with
//!   `--no-ext-diff --no-textconv --no-color -M`; `log` with `--no-color` and a
//!   NUL separated `--format`.
//! * `\r\n` -> `\n` only for metadata output; `show` / `diff` bodies stay raw.
//! * Every call is bounded by a timeout watched through a channel; on expiry
//!   the child is killed and reaped and [`AppError::Timeout`] is returned.
//!
//! Fallback decisions (default branch order, 50 commit fallback, empty tree
//! comparison) belong to Core `RepoService` / `DiffService`.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use nod_core::features::cleanup::model::{DeleteBranchOutcome, LocalBranch};
use nod_core::features::cleanup::port::CleanupGitPort;
use nod_core::features::diff::model::{DiffOutput, DiffSpec};
use nod_core::features::diff::port::DiffGitPort;
use nod_core::features::repo::model::{parse_upstream_track, BranchTrackInfo, LogSpec, LOG_FORMAT};
use nod_core::features::repo::port::RepoGitPort;
use nod_core::AppError;

use super::path_guard::{normalize_path, path_to_normalized_string};

/// Default timeout of a single Git call.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Default timeout of long running calls (`log`).
pub const DEFAULT_LONG_TIMEOUT: Duration = Duration::from_secs(10);

const CLEANUP_FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const CLEANUP_REMOVE_TIMEOUT: Duration = Duration::from_secs(120);
const CLEANUP_MERGE_TIMEOUT: Duration = Duration::from_secs(60);
const WORKTREE_PUSH_TIMEOUT: Duration = Duration::from_secs(60);

const COMMON_ARGS: [&str; 6] = [
    "-c",
    "core.quotepath=false",
    "-c",
    "diff.noprefix=false",
    "-c",
    "core.fsmonitor=false",
];
const DIFF_SAFETY_ARGS: [&str; 4] = ["--no-ext-diff", "--no-textconv", "--no-color", "-M"];
/// Environment that would redirect Git away from the directory we run it in.
pub(super) const INHERITED_ENV_TO_CLEAR: [&str; 4] =
    ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"];

/// Location of a repository found by [`GitRunner::detect_repo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoLocation {
    /// Parent of `.bare`, or the main working tree root of a normal repository.
    pub root_dir: String,
    /// The `.bare` directory or the (common) `.git` directory.
    pub git_dir: String,
}

pub(super) struct RawOutput {
    pub(super) status: ExitStatus,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct GitRunner {
    program: OsString,
    git_dir: PathBuf,
    timeout: Duration,
    long_timeout: Duration,
    extra_env: Vec<(OsString, OsString)>,
}

impl GitRunner {
    /// Runner bound to the launch repository's `.bare` / `.git` directory
    /// (repository wide commands run there; worktree commands run in the
    /// worktree path passed to each call).
    pub fn new(git_dir: impl Into<PathBuf>) -> Self {
        Self {
            program: OsString::from("git"),
            git_dir: git_dir.into(),
            timeout: DEFAULT_TIMEOUT,
            long_timeout: DEFAULT_LONG_TIMEOUT,
            extra_env: Vec::new(),
        }
    }

    /// Overrides the single-call and long-call (`log`) timeouts.
    pub fn with_timeouts(mut self, timeout: Duration, long_timeout: Duration) -> Self {
        self.timeout = timeout;
        self.long_timeout = long_timeout;
        self
    }

    /// Overrides the executable (tests inject a missing program).
    pub fn with_program(mut self, program: impl Into<OsString>) -> Self {
        self.program = program.into();
        self
    }

    /// Extra environment for every call (tests isolate the git config).
    #[cfg(test)]
    pub(crate) fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.extra_env.push((key.into(), value.into()));
        self
    }

    /// Finds the repository containing `start`: a directory holding `.bare`
    /// is a bare layout; otherwise `git rev-parse --git-common-dir` locates
    /// the (common) `.git` directory, whose parent is the root.
    /// Not a repository -> [`AppError::NotFound`].
    /// Existing non-directory paths return [`AppError::InvalidInput`].
    pub fn detect_repo(&self, start: &Path) -> Result<RepoLocation, AppError> {
        let start = PathBuf::from(normalize_path(start)?);
        if !start.is_dir() {
            return Err(AppError::InvalidInput(
                "repository path must be a directory".to_string(),
            ));
        }
        let bare = start.join(".bare");
        let git_dir = if bare.is_dir()
            && self
                .run(
                    &bare,
                    &["--git-dir=.", "rev-parse", "--is-bare-repository"],
                    self.timeout,
                )
                .map(|out| out.status.success() && metadata_text(&out.stdout).trim() == "true")?
        {
            bare
        } else {
            let out = self.run(
                &start,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
                self.timeout,
            )?;
            if !out.status.success() {
                return Err(AppError::NotFound("git repository".to_string()));
            }
            PathBuf::from(metadata_text(&out.stdout).trim_end_matches('\n'))
        };
        let git_dir = normalize_path(&git_dir)?;
        let root_dir = Path::new(&git_dir)
            .parent()
            .ok_or_else(|| AppError::NotFound("git repository root".to_string()))
            .and_then(path_to_normalized_string)?;
        Ok(RepoLocation { root_dir, git_dir })
    }

    fn command(&self, cwd: &Path, args: &[&OsStr]) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.current_dir(cwd)
            .args(COMMON_ARGS)
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C");
        for key in INHERITED_ENV_TO_CLEAR {
            cmd.env_remove(key);
        }
        for (key, value) in &self.extra_env {
            cmd.env(key, value);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    }

    fn run<S: AsRef<OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
        timeout: Duration,
    ) -> Result<RawOutput, AppError> {
        self.run_with_input(cwd, args, timeout, None)
    }

    fn run_with_input<S: AsRef<OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
        timeout: Duration,
        input: Option<Vec<u8>>,
    ) -> Result<RawOutput, AppError> {
        let args: Vec<&OsStr> = args.iter().map(AsRef::as_ref).collect();
        let mut cmd = self.command(cwd, &args);
        cmd.stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| {
            AppError::GitCommandFailed(format!("git could not be started: {}", e.kind()))
        })?;
        // Drain output while feeding stdin. Git can emit matches before EOF.
        let writer = input
            .zip(child.stdin.take())
            .map(|(bytes, mut stdin)| std::thread::spawn(move || stdin.write_all(&bytes)));
        let out = wait_with_timeout(&mut child, timeout, &format!("git {}", subcommand(&args)))?;
        if matches!(out.status.code(), Some(0 | 1)) {
            if let Some(writer) = writer {
                writer.join().ok().and_then(Result::ok).ok_or_else(|| {
                    AppError::GitCommandFailed("failed to write git stdin".into())
                })?;
            }
        }
        Ok(out)
    }

    /// Runs and requires exit status 0.
    fn run_ok<S: AsRef<OsStr>>(
        &self,
        cwd: &Path,
        args: &[S],
        timeout: Duration,
    ) -> Result<Vec<u8>, AppError> {
        let out = self.run(cwd, args, timeout)?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            let args: Vec<&OsStr> = args.iter().map(AsRef::as_ref).collect();
            Err(exit_error(&subcommand(&args), out.status))
        }
    }

    fn run_without_hooks(
        &self,
        cwd: &Path,
        config: &[&str],
        args: &[&str],
        timeout: Duration,
    ) -> Result<RawOutput, AppError> {
        let hooks = tempfile::Builder::new()
            .prefix("nod-git-hooks-")
            .tempdir()
            .map_err(|err| {
                AppError::Io(format!(
                    "could not create empty hooks directory: {}",
                    err.kind()
                ))
            })?;
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(hooks.path());
        let mut command = vec![OsStr::new("-c"), hooks_config.as_os_str()];
        command.extend(config.iter().chain(args).map(OsStr::new));
        self.run(cwd, &command, timeout)
    }

    fn cleanup_write(
        &self,
        cwd: &Path,
        config: &[&str],
        args: &[&str],
        timeout: Duration,
    ) -> Result<(), AppError> {
        let out = self.run_without_hooks(cwd, config, args, timeout)?;
        if out.status.success() {
            Ok(())
        } else {
            Err(exit_error(args[0], out.status))
        }
    }

    /// `git worktree list --porcelain` with every `worktree <path>` line
    /// canonicalised by `path_guard` (raw string normalisation when the
    /// directory no longer exists, e.g. prunable entries).
    fn worktree_list_raw(&self) -> Result<String, AppError> {
        let out = self.run_ok(
            &self.git_dir,
            &["worktree", "list", "--porcelain"],
            self.timeout,
        )?;
        let text = metadata_text(&out);
        let mut result = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            match line.strip_prefix("worktree ") {
                Some(rest) => {
                    let raw = rest.trim_end_matches('\n');
                    let path = normalize_path(Path::new(raw)).unwrap_or_else(|_| {
                        nod_core::features::repo::model::normalize_abs_path(raw)
                    });
                    result.push_str("worktree ");
                    result.push_str(&path);
                    if line.ends_with('\n') {
                        result.push('\n');
                    }
                }
                None => result.push_str(line),
            }
        }
        Ok(result)
    }

    fn status_raw(&self, worktree_path: &str) -> Result<String, AppError> {
        let out = self.run_ok(
            Path::new(worktree_path),
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            self.timeout,
        )?;
        Ok(metadata_text(&out))
    }
}

impl RepoGitPort for GitRunner {
    fn worktree_list(&self) -> Result<String, AppError> {
        self.worktree_list_raw()
    }

    fn status(&self, worktree_path: &str) -> Result<String, AppError> {
        self.status_raw(worktree_path)
    }

    fn origin_head(&self) -> Result<Option<String>, AppError> {
        let out = self.run(
            &self.git_dir,
            &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"],
            self.timeout,
        )?;
        if !out.status.success() {
            return Ok(None);
        }
        let name = metadata_text(&out.stdout).trim().to_string();
        Ok((!name.is_empty()).then_some(name))
    }

    fn local_branch_exists(&self, name: &str) -> Result<bool, AppError> {
        reject_option_like("branch name", name)?;
        let out = self.run(
            &self.git_dir,
            &[
                "show-ref".to_string(),
                "--verify".to_string(),
                "--quiet".to_string(),
                format!("refs/heads/{name}"),
            ],
            self.timeout,
        )?;
        Ok(out.status.success())
    }

    fn local_branches(&self) -> Result<Vec<String>, AppError> {
        let out = self.run_ok(
            &self.git_dir,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
            self.timeout,
        )?;
        Ok(metadata_text(&out)
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect())
    }

    fn merge_base(&self, worktree_path: &str, base_ref: &str) -> Result<Option<String>, AppError> {
        reject_option_like("base ref", base_ref)?;
        let out = self.run(
            Path::new(worktree_path),
            &["merge-base", base_ref, "HEAD"],
            self.timeout,
        )?;
        if !out.status.success() {
            return Ok(None);
        }
        let sha = metadata_text(&out.stdout).trim().to_string();
        Ok((!sha.is_empty()).then_some(sha))
    }

    fn log(&self, worktree_path: &str, spec: &LogSpec) -> Result<String, AppError> {
        let mut args: Vec<String> = vec![
            "log".into(),
            "--no-color".into(),
            "--no-show-signature".into(),
            "-z".into(),
            format!("--format={LOG_FORMAT}"),
        ];
        match spec {
            LogSpec::Range { base_sha } => {
                reject_option_like("base sha", base_sha)?;
                args.push("--reverse".into());
                args.push(format!("{base_sha}..HEAD"));
            }
            LogSpec::Recent { limit } => {
                args.push("-n".into());
                args.push(limit.to_string());
                args.push("--reverse".into());
                args.push("HEAD".into());
            }
        }
        args.push("--".into());
        let out = self.run_ok(Path::new(worktree_path), &args, self.long_timeout)?;
        Ok(metadata_text(&out))
    }

    fn branch_tracking(&self) -> Result<Vec<BranchTrackInfo>, AppError> {
        let out = self.run_ok(
            &self.git_dir,
            &[
                "for-each-ref",
                "--format=%(refname:short)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:track)",
                "refs/heads/",
            ],
            self.timeout,
        )?;
        Ok(metadata_text(&out)
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\0');
                let name = fields.next()?.trim();
                if name.is_empty() {
                    return None;
                }
                let remote = fields.next().unwrap_or_default().trim();
                let remote_ref = fields.next().unwrap_or_default().trim();
                let track = fields.next().unwrap_or_default();
                let (ahead, behind, upstream_gone) = parse_upstream_track(track);
                Some(BranchTrackInfo {
                    name: name.to_string(),
                    upstream_remote: (!remote.is_empty()).then(|| remote.to_string()),
                    upstream_ref: (!remote_ref.is_empty()).then(|| remote_ref.to_string()),
                    ahead,
                    behind,
                    upstream_gone,
                })
            })
            .collect())
    }

    fn remotes(&self) -> Result<Vec<String>, AppError> {
        let out = self.run_ok(&self.git_dir, &["remote"], self.timeout)?;
        Ok(metadata_text(&out)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    fn push_branch(
        &self,
        worktree_path: &str,
        remote: &str,
        local_branch: &str,
        remote_ref: Option<&str>,
        set_upstream: bool,
    ) -> Result<(), AppError> {
        reject_option_like("remote", remote)?;
        reject_option_like("branch", local_branch)?;
        let refspec = match remote_ref {
            Some(target) => {
                reject_option_like("remote ref", target)?;
                format!("refs/heads/{local_branch}:{target}")
            }
            None => format!("refs/heads/{local_branch}"),
        };
        let mut args = vec!["push"];
        if set_upstream {
            args.push("--set-upstream");
        }
        args.extend(["--", remote, refspec.as_str()]);
        let out =
            self.run_without_hooks(Path::new(worktree_path), &[], &args, WORKTREE_PUSH_TIMEOUT)?;
        if out.status.success() {
            Ok(())
        } else {
            Err(push_exit_error(out.status, &out.stderr))
        }
    }
}

fn push_exit_error(status: ExitStatus, stderr: &[u8]) -> AppError {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if text.contains("non-fast-forward")
        || text.contains("fetch first")
        || text.contains("[rejected]")
    {
        return AppError::GitCommandFailed("git push failed: non_fast_forward".into());
    }
    if text.contains("authentication failed")
        || text.contains("permission denied")
        || text.contains("could not read username")
        || text.contains("terminal prompts disabled")
        || text.contains("publickey")
    {
        return AppError::GitCommandFailed("git push failed: auth_failed".into());
    }
    if text.contains("does not appear to be a git repository")
        || text.contains("could not read from remote repository")
        || text.contains("could not resolve host")
        || text.contains("no configured push destination")
    {
        return AppError::GitCommandFailed("git push failed: remote_error".into());
    }
    exit_error("push", status)
}

impl CleanupGitPort for GitRunner {
    fn local_branch_refs(&self) -> Result<Vec<LocalBranch>, AppError> {
        let out = self.run_ok(
            &self.git_dir,
            &[
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:track)",
                "refs/heads/",
            ],
            self.timeout,
        )?;
        metadata_text(&out)
            .lines()
            .map(|line| {
                let mut fields = line.split('\0');
                let name = fields
                    .next()
                    .and_then(|name| name.strip_prefix("refs/heads/"));
                match (name, fields.next(), fields.next(), fields.next()) {
                    (Some(name), Some(tip), Some(upstream), Some(track)) => Ok(LocalBranch {
                        name: name.into(),
                        tip: tip.into(),
                        upstream: (!upstream.is_empty()).then(|| upstream.into()),
                        upstream_gone: track == "[gone]",
                    }),
                    _ => Err(AppError::GitCommandFailed(
                        "git for-each-ref returned invalid branch metadata".into(),
                    )),
                }
            })
            .collect()
    }

    fn is_ancestor(&self, tip: &str, of_ref: &str) -> Result<bool, AppError> {
        reject_option_like("ref", tip)?;
        reject_option_like("ref", of_ref)?;
        let out = self.run(
            &self.git_dir,
            &["merge-base", "--is-ancestor", tip, of_ref],
            self.timeout,
        )?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(exit_error("merge-base", out.status)),
        }
    }

    fn rev_parse(&self, rev: &str) -> Result<Option<String>, AppError> {
        reject_option_like("ref", rev)?;
        let out = self.run(
            &self.git_dir,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{rev}^{{commit}}"),
            ],
            self.timeout,
        )?;
        match out.status.code() {
            Some(0) => Ok(Some(metadata_text(&out.stdout).trim().into())),
            Some(1) => Ok(None),
            _ => Err(exit_error("rev-parse", out.status)),
        }
    }

    fn first_parent_boundary(&self, tip: &str, of_ref: &str) -> Result<Option<String>, AppError> {
        reject_option_like("ref", tip)?;
        let out = self.run_ok(
            &self.git_dir,
            &[
                "rev-list",
                "--first-parent",
                "--parents",
                &format!("{tip}..{of_ref}"),
                "--",
            ],
            self.long_timeout,
        )?;
        Ok(metadata_text(&out)
            .lines()
            .last()
            .and_then(|line| line.split_ascii_whitespace().nth(1))
            .map(str::to_owned))
    }

    fn count_unreachable(
        &self,
        tip: &str,
        merge_base_ref: Option<&str>,
    ) -> Result<usize, AppError> {
        reject_option_like("ref", tip)?;
        let mut args = vec!["rev-list", "--count", tip, "--not"];
        if let Some(reference) = merge_base_ref.filter(|reference| !reference.is_empty()) {
            reject_option_like("ref", reference)?;
            args.push(reference);
        }
        args.extend(["--remotes", "--"]);
        let out = self.run_ok(&self.git_dir, &args, self.long_timeout)?;
        metadata_text(&out)
            .trim()
            .parse()
            .map_err(|_| invalid_commit_count())
    }

    fn fetch_prune(&self) -> Result<(), AppError> {
        self.cleanup_write(
            &self.git_dir,
            &["-c", "gc.auto=0", "-c", "maintenance.auto=false"],
            &["fetch", "--all", "--prune"],
            CLEANUP_FETCH_TIMEOUT,
        )
    }

    fn remove_worktree(&self, path: &str) -> Result<(), AppError> {
        self.cleanup_write(
            &self.git_dir,
            &[],
            &["worktree", "remove", "--", path],
            CLEANUP_REMOVE_TIMEOUT,
        )
    }

    fn delete_branch(&self, branch: &str, force: bool) -> Result<DeleteBranchOutcome, AppError> {
        let flag = if force { "-D" } else { "-d" };
        let out = self.run_without_hooks(
            &self.git_dir,
            &[],
            &["branch", flag, "--", branch],
            self.timeout,
        )?;
        if out.status.success() {
            return Ok(DeleteBranchOutcome::Deleted);
        }
        let not_merged = format!("the branch '{branch}' is not fully merged");
        if !force
            && out.status.code() == Some(1)
            && metadata_text(&out.stderr)
                .lines()
                .filter_map(|line| line.strip_prefix("error: "))
                .any(|line| line.trim_end_matches('.').eq_ignore_ascii_case(&not_merged))
        {
            return Ok(DeleteBranchOutcome::NotFullyMerged);
        }
        Err(exit_error("branch", out.status))
    }

    fn prune_worktrees(&self) -> Result<(), AppError> {
        self.cleanup_write(
            &self.git_dir,
            &[],
            &["worktree", "prune", "--expire=now"],
            self.timeout,
        )
    }

    fn ahead_behind(&self, branch: &str, upstream: &str) -> Result<(usize, usize), AppError> {
        reject_option_like("ref", branch)?;
        let out = self.run_ok(
            &self.git_dir,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("{branch}...{upstream}"),
                "--",
            ],
            self.timeout,
        )?;
        let counts = metadata_text(&out);
        let mut counts = counts.split_ascii_whitespace();
        match (counts.next(), counts.next(), counts.next()) {
            (Some(ahead), Some(behind), None) => Ok((
                ahead.parse().map_err(|_| invalid_commit_count())?,
                behind.parse().map_err(|_| invalid_commit_count())?,
            )),
            _ => Err(invalid_commit_count()),
        }
    }

    fn update_branch_ref(
        &self,
        branch: &str,
        new_sha: &str,
        old_sha: &str,
    ) -> Result<(), AppError> {
        self.cleanup_write(
            &self.git_dir,
            &[],
            &[
                "update-ref",
                "--",
                &format!("refs/heads/{branch}"),
                new_sha,
                old_sha,
            ],
            self.timeout,
        )
    }

    fn fast_forward_worktree(&self, worktree_path: &str, new_sha: &str) -> Result<(), AppError> {
        self.cleanup_write(
            Path::new(worktree_path),
            &[],
            &["merge", "--ff-only", "--no-edit", "--", new_sha],
            CLEANUP_MERGE_TIMEOUT,
        )
    }
}

fn invalid_commit_count() -> AppError {
    AppError::GitCommandFailed("git rev-list returned an invalid commit count".into())
}

impl DiffGitPort for GitRunner {
    fn blame(
        &self,
        worktree_path: &str,
        rel_path: &str,
        target_rev: Option<&str>,
    ) -> Result<Option<String>, AppError> {
        let mut args = vec!["blame", "--porcelain", "--no-textconv"];
        if let Some(rev) = target_rev {
            reject_option_like("ref", rev)?;
            args.push(rev);
        }
        args.extend(["--", rel_path]);
        let out = self.run(Path::new(worktree_path), &args, self.timeout)?;
        if out.status.success() {
            return Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()));
        }
        let error = String::from_utf8_lossy(&out.stderr);
        if error.starts_with("fatal: no such path ")
            || error.starts_with("fatal: Cannot lstat ")
            || error.starts_with("fatal: bad revision ")
            || error.starts_with("fatal: invalid object name ")
            || error.starts_with("fatal: no such ref: ")
        {
            return Ok(None);
        }
        Err(exit_error("blame", out.status))
    }

    fn check_ignore(&self, worktree_path: &str, paths: &[String]) -> Result<Vec<String>, AppError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut input = Vec::new();
        for path in paths {
            if path.contains('\0') {
                return Err(AppError::InvalidInput("path contains NUL".into()));
            }
            // A leading colon is pathspec syntax even on stdin.
            if path.starts_with(':') {
                input.extend(b"./");
            }
            input.extend(path.as_bytes());
            input.push(0);
        }
        let out = self.run_with_input(
            Path::new(worktree_path),
            &["check-ignore", "-z", "--stdin"],
            self.timeout,
            Some(input),
        )?;
        match out.status.code() {
            Some(0) => Ok(String::from_utf8_lossy(&out.stdout)
                .split_terminator('\0')
                .map(|path| path.strip_prefix("./:").map_or(path, |_| &path[2..]))
                .map(str::to_owned)
                .collect()),
            Some(1) => Ok(Vec::new()),
            _ => Err(exit_error("check-ignore", out.status)),
        }
    }

    fn status(&self, worktree_path: &str) -> Result<String, AppError> {
        self.status_raw(worktree_path)
    }

    fn rev_parse_commit(&self, worktree_path: &str, rev: &str) -> Result<Option<String>, AppError> {
        reject_option_like("ref", rev)?;
        let out = self.run(
            Path::new(worktree_path),
            &[
                "rev-parse".to_string(),
                "--verify".to_string(),
                "--quiet".to_string(),
                format!("{rev}^{{commit}}"),
            ],
            self.timeout,
        )?;
        if !out.status.success() {
            return Ok(None);
        }
        let sha = metadata_text(&out.stdout).trim().to_string();
        Ok((!sha.is_empty()).then_some(sha))
    }

    fn diff(&self, worktree_path: &str, spec: &DiffSpec) -> Result<Vec<u8>, AppError> {
        reject_option_like("diff base", &spec.from)?;
        if let Some(to) = &spec.to {
            reject_option_like("diff target", to)?;
        }
        // Pathspecs are literal file names, never globs.
        let mut args: Vec<&str> = vec!["--literal-pathspecs", "diff"];
        args.extend(DIFF_SAFETY_ARGS);
        // Fixed `a/` `b/` prefixes regardless of `diff.mnemonicPrefix`.
        args.extend(["--src-prefix=a/", "--dst-prefix=b/"]);
        match spec.output {
            DiffOutput::NameStatus => args.extend(["--name-status", "-z"]),
            DiffOutput::Numstat => args.extend(["--numstat", "-z"]),
            DiffOutput::Patch => {}
        }
        args.push(&spec.from);
        if let Some(to) = &spec.to {
            args.push(to);
        }
        args.push("--");
        args.extend(spec.paths.iter().map(String::as_str));
        self.run_ok(Path::new(worktree_path), &args, self.timeout)
    }

    fn show(
        &self,
        worktree_path: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>, AppError> {
        reject_option_like("ref", rev)?;
        let cwd = Path::new(worktree_path);
        let object = format!("{rev}:{path}");
        let out = self.run(
            cwd,
            &[
                "show",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                object.as_str(),
            ],
            self.timeout,
        )?;
        if out.status.success() {
            return Ok(Some(out.stdout));
        }
        // Distinguish "path not in rev" from other failures.
        let exists = self.run(cwd, &["cat-file", "-e", object.as_str()], self.timeout)?;
        if exists.status.success() {
            Err(exit_error("show", out.status))
        } else {
            Ok(None)
        }
    }
}

/// Waits for `child` (stdout / stderr piped) at most `timeout`. Output is
/// drained by reader threads that report through a channel; on expiry the
/// child is killed **and reaped** before [`AppError::Timeout`] is returned.
pub(super) fn wait_with_timeout(
    child: &mut Child,
    timeout: Duration,
    what: &str,
) -> Result<RawOutput, AppError> {
    let deadline = Instant::now() + timeout;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let err_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut s) = stderr {
                let _ = s.read_to_end(&mut buf);
            }
            buf
        });
        let mut buf = Vec::new();
        let result = match stdout {
            Some(mut s) => s.read_to_end(&mut buf).map(|_| buf),
            None => Ok(buf),
        };
        let stderr = err_reader.join().unwrap_or_default();
        let _ = tx.send(result.map(|stdout| (stdout, stderr)));
    });

    let (stdout, stderr) = match rx.recv_timeout(timeout) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(e)) => {
            kill_and_reap(child);
            return Err(AppError::GitCommandFailed(format!(
                "failed to read {what} output: {}",
                e.kind()
            )));
        }
        Err(_) => {
            kill_and_reap(child);
            return Err(timeout_error(what, timeout));
        }
    };
    // Pipes are closed; the process is exiting. Still bound the wait.
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(RawOutput {
                    status,
                    stdout,
                    stderr,
                })
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(None) => {
                kill_and_reap(child);
                return Err(timeout_error(what, timeout));
            }
            Err(e) => {
                kill_and_reap(child);
                return Err(AppError::GitCommandFailed(format!(
                    "failed to wait for {what}: {}",
                    e.kind()
                )));
            }
        }
    }
}

fn kill_and_reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn timeout_error(what: &str, timeout: Duration) -> AppError {
    AppError::Timeout(format!("{what} exceeded {} ms", timeout.as_millis()))
}

fn exit_error(what: &str, status: ExitStatus) -> AppError {
    let code = status
        .code()
        .map_or_else(|| "a signal".to_string(), |c| c.to_string());
    AppError::GitCommandFailed(format!("git {what} exited with {code}"))
}

/// Git subcommand for error messages that must not leak command arguments.
fn subcommand(args: &[&OsStr]) -> String {
    let mut args = args.iter().map(|arg| arg.to_string_lossy());
    while let Some(arg) = args.next() {
        if arg == "-c" {
            args.next();
        } else if !arg.starts_with('-') {
            return arg.into_owned();
        }
    }
    String::new()
}

/// Defence in depth: a revision must never be parsed as an option.
fn reject_option_like(name: &str, value: &str) -> Result<(), AppError> {
    if value.starts_with('-') {
        Err(AppError::InvalidInput(format!(
            "{name} must not start with '-'"
        )))
    } else {
        Ok(())
    }
}

/// Metadata output: lossy UTF-8 with `\r\n` normalised to `\n`.
fn metadata_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

#[cfg(test)]
pub(super) mod tests;
