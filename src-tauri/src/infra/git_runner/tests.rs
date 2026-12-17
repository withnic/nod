//! `GitRunner` unit tests against real temporary repositories.
//!
//! Every Git call (fixture and runner) is isolated from the developer's
//! configuration: empty `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM=1`, fixed
//! author / committer identity and `git init -b main`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use nod_core::features::diff::model::{
    parse_name_status_z, parse_numstat_z, parse_status_z, DiffOutput, DiffSpec, FileStatus,
    EMPTY_TREE_SHA,
};
use nod_core::features::diff::port::DiffGitPort;
use nod_core::features::repo::model::LogSpec;
use nod_core::features::repo::port::RepoGitPort;
use nod_core::features::repo::service::{parse_log, parse_worktree_list};
use nod_core::shared::hash::{is_lower_hex, sha256_hex};
use nod_core::AppError;
use tempfile::TempDir;

use super::*;

const COMMITTED: &[u8] = b"line1\r\nline2\r\n";
const MODIFIED: &[u8] = b"line1\r\nchanged\r\n";

pub(in crate::infra) struct Fixture {
    tmp: TempDir,
    pub(in crate::infra) global_config: PathBuf,
}

impl Fixture {
    pub(in crate::infra) fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let global_config = tmp.path().join("empty-gitconfig");
        std::fs::write(&global_config, b"").unwrap();
        Self { tmp, global_config }
    }

    pub(in crate::infra) fn path(&self, rel: &str) -> PathBuf {
        self.tmp.path().join(rel)
    }

    /// Runs a fixture Git command and returns trimmed stdout.
    pub(in crate::infra) fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(cwd)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", &self.global_config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test User")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test User")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .stdin(Stdio::null())
            .output()
            .expect("git must be installed to run these tests");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn runner(&self, git_dir: &Path) -> GitRunner {
        GitRunner::new(git_dir)
            .with_env("GIT_CONFIG_GLOBAL", &self.global_config)
            .with_env("GIT_CONFIG_NOSYSTEM", "1")
    }

    /// Normal repository at `repo` with two commits of `a.txt` (CRLF body).
    pub(in crate::infra) fn normal_repo(&self) -> (PathBuf, String, String) {
        let repo = self.path("repo");
        std::fs::create_dir_all(&repo).unwrap();
        self.git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), b"line1\r\n").unwrap();
        self.git(&repo, &["add", "a.txt"]);
        self.git(&repo, &["commit", "-q", "-m", "first"]);
        let first = self.git(&repo, &["rev-parse", "HEAD"]);
        std::fs::write(repo.join("a.txt"), COMMITTED).unwrap();
        self.git(&repo, &["commit", "-q", "-am", "second"]);
        let second = self.git(&repo, &["rev-parse", "HEAD"]);
        (repo, first, second)
    }
}

fn wt(path: &Path) -> String {
    normalize_path(path).unwrap()
}

#[test]
fn hostile_repository_config_does_not_break_parsing_or_raw_bytes() {
    let fx = Fixture::new();
    let (repo, first, head) = fx.normal_repo();
    for (key, value) in [
        ("color.ui", "always"),
        ("color.diff", "always"),
        ("color.status", "always"),
        ("diff.external", "nod-bogus-external-diff"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.noprefix", "true"),
        ("core.quotepath", "true"),
    ] {
        fx.git(&repo, &["config", key, value]);
    }
    std::fs::write(repo.join("a.txt"), MODIFIED).unwrap();
    std::fs::create_dir_all(repo.join("new dir/nested")).unwrap();
    std::fs::write(repo.join("new dir/nested/ü.txt"), b"u\n").unwrap();
    let runner = fx.runner(&repo.join(".git"));
    let wt = wt(&repo);

    // status: porcelain -z, untracked directories expanded, unquoted UTF-8.
    let status = parse_status_z(&DiffGitPort::status(&runner, &wt).unwrap());
    assert!(status
        .iter()
        .any(|e| e.path == "a.txt" && e.status == FileStatus::M));
    assert!(status
        .iter()
        .any(|e| e.path == "new dir/nested/ü.txt" && e.status == FileStatus::Untracked));
    assert_eq!(
        RepoGitPort::status(&runner, &wt).unwrap(),
        DiffGitPort::status(&runner, &wt).unwrap()
    );

    // diff: no colour, no external tool, a/ b/ prefixes, raw CRLF bytes.
    let spec = |output| DiffSpec {
        from: head.clone(),
        to: None,
        output,
        paths: vec![],
    };
    let names = runner.diff(&wt, &spec(DiffOutput::NameStatus)).unwrap();
    let names = parse_name_status_z(&String::from_utf8(names).unwrap());
    assert_eq!(names.len(), 1);
    assert_eq!(
        (names[0].path.as_str(), names[0].status),
        ("a.txt", FileStatus::M)
    );
    let numstat = runner.diff(&wt, &spec(DiffOutput::Numstat)).unwrap();
    let numstat = parse_numstat_z(&String::from_utf8(numstat).unwrap());
    assert_eq!((numstat[0].additions, numstat[0].deletions), (1, 1));
    let patch = runner.diff(&wt, &spec(DiffOutput::Patch)).unwrap();
    assert!(!patch.contains(&0x1b), "ANSI colour leaked into the patch");
    let text = String::from_utf8(patch.clone()).unwrap();
    assert!(text.contains("diff --git a/a.txt b/a.txt"), "{text}");
    assert!(
        text.contains("-line2\r\n+changed\r\n"),
        "CRLF lost: {text:?}"
    );
    let commit_patch = runner
        .diff(
            &wt,
            &DiffSpec {
                from: first.clone(),
                to: Some(head.clone()),
                output: DiffOutput::Patch,
                paths: vec!["a.txt".to_string()],
            },
        )
        .unwrap();
    assert!(String::from_utf8(commit_patch)
        .unwrap()
        .contains("+line2\r\n"));

    // show: raw blob bytes, content_hash stable.
    let blob = runner.show(&wt, &head, "a.txt").unwrap().unwrap();
    assert_eq!(blob, COMMITTED);
    assert_eq!(sha256_hex(&blob), sha256_hex(COMMITTED));
    assert_eq!(runner.show(&wt, &head, "missing.txt").unwrap(), None);

    // log: NUL separated format, oldest first.
    let commits = parse_log(&runner.log(&wt, &LogSpec::Recent { limit: 50 }).unwrap()).unwrap();
    let subjects: Vec<&str> = commits.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(subjects, ["first", "second"]);
    assert_eq!(commits[1].sha, head);
    let range = runner
        .log(
            &wt,
            &LogSpec::Range {
                base_sha: first.clone(),
            },
        )
        .unwrap();
    let range = parse_log(&range).unwrap();
    assert_eq!(range.len(), 1);
    assert_eq!(range[0].sha, head);
}

#[test]
fn metadata_queries_on_a_normal_repository() {
    let fx = Fixture::new();
    let (repo, _first, head) = fx.normal_repo();
    let runner = fx.runner(&repo.join(".git"));
    let wt = wt(&repo);

    let resolved = runner.rev_parse_commit(&wt, "HEAD").unwrap().unwrap();
    assert_eq!(resolved, head);
    assert!(is_lower_hex(&resolved, 40));
    assert_eq!(runner.rev_parse_commit(&wt, "no-such-ref").unwrap(), None);
    assert_eq!(runner.merge_base(&wt, "main").unwrap(), Some(head.clone()));
    assert_eq!(runner.merge_base(&wt, "no-such-ref").unwrap(), None);
    assert!(runner.local_branch_exists("main").unwrap());
    assert!(!runner.local_branch_exists("master").unwrap());
    assert_eq!(runner.local_branches().unwrap(), ["main"]);
    assert_eq!(runner.origin_head().unwrap(), None);

    let entries = parse_worktree_list(&runner.worktree_list().unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, wt);
    assert_eq!(entries[0].head.as_deref(), Some(head.as_str()));

    std::fs::create_dir_all(repo.join("src/deep")).unwrap();
    let found = runner.detect_repo(&repo.join("src/deep")).unwrap();
    assert_eq!(found.root_dir, wt);
    assert_eq!(found.git_dir, format!("{wt}/.git"));
}

#[test]
fn origin_head_is_reported_when_set() {
    let fx = Fixture::new();
    let (repo, _first, head) = fx.normal_repo();
    fx.git(&repo, &["update-ref", "refs/remotes/origin/main", &head]);
    fx.git(
        &repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    let runner = fx.runner(&repo.join(".git"));
    assert_eq!(
        runner.origin_head().unwrap().as_deref(),
        Some("refs/remotes/origin/main")
    );
    assert_eq!(
        runner.merge_base(&wt(&repo), "origin/main").unwrap(),
        Some(head)
    );
}

#[test]
fn bare_layout_detection_and_worktree_list() {
    let fx = Fixture::new();
    let (src, _first, head) = fx.normal_repo();
    let root = fx.path("project");
    std::fs::create_dir_all(&root).unwrap();
    fx.git(
        &root,
        &["clone", "-q", "--bare", src.to_str().unwrap(), ".bare"],
    );
    let bare = root.join(".bare");
    fx.git(&bare, &["worktree", "add", "-q", "../main", "main"]);
    fx.git(&bare, &["worktree", "add", "-q", "-b", "feat", "../feat"]);

    let runner = fx.runner(&bare);
    let root_n = wt(&root);
    for start in [root.clone(), root.join("feat")] {
        let found = runner.detect_repo(&start).unwrap();
        assert_eq!(found.root_dir, root_n, "start {start:?}");
        assert_eq!(found.git_dir, format!("{root_n}/.bare"));
    }

    let entries = parse_worktree_list(&runner.worktree_list().unwrap());
    assert!(entries.iter().any(|e| e.is_bare));
    let mut paths: Vec<&str> = entries
        .iter()
        .filter(|e| !e.is_bare)
        .map(|e| e.path.as_str())
        .collect();
    paths.sort_unstable();
    assert_eq!(paths, [format!("{root_n}/feat"), format!("{root_n}/main")]);
    assert!(runner.local_branch_exists("feat").unwrap());
    let feat = format!("{root_n}/feat");
    assert_eq!(runner.merge_base(&feat, "main").unwrap(), Some(head));
}

#[test]
fn empty_repository_can_be_diffed_against_the_empty_tree() {
    let fx = Fixture::new();
    let repo = fx.path("empty");
    std::fs::create_dir_all(&repo).unwrap();
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("staged.txt"), b"x\r\n").unwrap();
    fx.git(&repo, &["add", "staged.txt"]);
    let runner = fx.runner(&repo.join(".git"));
    let wt = wt(&repo);

    assert_eq!(runner.rev_parse_commit(&wt, "HEAD").unwrap(), None);
    assert_eq!(runner.merge_base(&wt, "main").unwrap(), None);
    assert!(runner.local_branches().unwrap().is_empty());
    let names = runner
        .diff(
            &wt,
            &DiffSpec {
                from: EMPTY_TREE_SHA.to_string(),
                to: None,
                output: DiffOutput::NameStatus,
                paths: vec![],
            },
        )
        .unwrap();
    let names = parse_name_status_z(&String::from_utf8(names).unwrap());
    assert_eq!(names.len(), 1);
    assert_eq!(
        (names[0].path.as_str(), names[0].status),
        ("staged.txt", FileStatus::A)
    );
}

#[test]
fn not_a_repository_is_not_found() {
    let fx = Fixture::new();
    let plain = fx.path("plain");
    std::fs::create_dir_all(&plain).unwrap();
    // GIT_CEILING_DIRECTORIES keeps Git from finding an enclosing repository.
    let runner = fx
        .runner(&plain)
        .with_env("GIT_CEILING_DIRECTORIES", fx.tmp.path());
    assert!(matches!(
        runner.detect_repo(&plain),
        Err(AppError::NotFound(_))
    ));
}

#[test]
fn option_like_refs_are_rejected_before_running_git() {
    let fx = Fixture::new();
    // A missing program proves Git is never started for rejected input.
    let runner = GitRunner::new(fx.tmp.path()).with_program("nod-test-no-such-git");
    let wt = wt(fx.tmp.path());
    let invalid = |r: Result<_, AppError>| matches!(r, Err(AppError::InvalidInput(_)));
    assert!(invalid(
        runner.rev_parse_commit(&wt, "--exec=evil").map(|_| ())
    ));
    assert!(invalid(runner.merge_base(&wt, "-x").map(|_| ())));
    assert!(invalid(runner.show(&wt, "--output=x", "a").map(|_| ())));
    assert!(invalid(runner.local_branch_exists("-d").map(|_| ())));
    assert!(invalid(runner.push_branch(&wt, "-o", "main", None, false)));
    assert!(invalid(
        runner.push_branch(&wt, "origin", "--all", None, false)
    ));
    assert!(invalid(runner.push_branch(
        &wt,
        "origin",
        "main",
        Some("--delete"),
        false
    )));
    assert!(invalid(
        runner
            .diff(
                &wt,
                &DiffSpec {
                    from: "--output=x".to_string(),
                    to: None,
                    output: DiffOutput::Patch,
                    paths: vec![],
                },
            )
            .map(|_| ())
    ));
}

#[test]
fn missing_git_executable_is_a_git_command_error() {
    let fx = Fixture::new();
    let runner = GitRunner::new(fx.tmp.path()).with_program("nod-test-no-such-git");
    assert!(matches!(
        runner.local_branches(),
        Err(AppError::GitCommandFailed(_))
    ));
    assert!(matches!(
        DiffGitPort::status(&runner, &wt(fx.tmp.path())),
        Err(AppError::GitCommandFailed(_))
    ));
}

#[test]
fn blocked_git_process_times_out_and_is_reaped() {
    let fx = Fixture::new();
    let (repo, _, _) = fx.normal_repo();
    let runner = fx.runner(&repo.join(".git"));
    // `cat-file --batch` waits on stdin forever while we keep it open.
    let args = [OsStr::new("cat-file"), OsStr::new("--batch")];
    let mut cmd = runner.command(&repo, &args);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let held_stdin = child.stdin.take().expect("stdin is piped");

    let started = Instant::now();
    let result = wait_with_timeout(&mut child, Duration::from_millis(100), "cat-file");
    let elapsed = started.elapsed();

    assert!(matches!(result, Err(AppError::Timeout(_))));
    assert!(elapsed >= Duration::from_millis(100));
    assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
    // Already killed and waited: the exit status is available immediately.
    assert!(child.try_wait().unwrap().is_some());
    drop(held_stdin);
}

#[test]
fn metadata_text_normalises_crlf_only() {
    assert_eq!(metadata_text(b"a\r\nb\rc\n"), "a\nb\rc\n");
}

#[test]
fn remotes_and_branch_tracking_report_configured_upstream() {
    let fx = Fixture::new();
    let (repo, first, _) = fx.normal_repo();
    fx.git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/repo.git",
        ],
    );
    fx.git(&repo, &["update-ref", "refs/remotes/origin/main", &first]);
    fx.git(&repo, &["branch", "--set-upstream-to=origin/main", "main"]);
    let runner = fx.runner(&repo.join(".git"));

    assert_eq!(runner.remotes().unwrap(), vec!["origin".to_string()]);
    let tracks = runner.branch_tracking().unwrap();
    let main = tracks.iter().find(|t| t.name == "main").unwrap();
    assert_eq!(main.upstream_remote.as_deref(), Some("origin"));
    assert_eq!(main.upstream_ref.as_deref(), Some("refs/heads/main"));
    assert_eq!((main.ahead, main.behind, main.upstream_gone), (1, 0, false));
}

#[test]
fn push_branch_invokes_safe_args_disables_hooks_and_classifies_errors() {
    use crate::infra::process_test::compile_program;

    const FAKE_GIT_PUSH: &str = r##"
use std::{env, fs, process};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let hooks = args
        .iter()
        .find_map(|a| a.strip_prefix("core.hooksPath="))
        .unwrap();
    assert!(fs::read_dir(hooks).unwrap().next().is_none());
    let push_idx = args.iter().position(|a| a == "push").unwrap();
    let tail: Vec<&str> = args[push_idx..].iter().map(String::as_str).collect();
    assert!(!tail.contains(&"--force") && !tail.contains(&"-f"));
    match env::var("NOD_TEST_PUSH_MODE").unwrap().as_str() {
        "upstream" => {
            assert_eq!(tail, ["push", "--set-upstream", "--", "origin", "refs/heads/feat/x"]);
        }
        "tracked" => {
            assert_eq!(tail, ["push", "--", "upstream", "refs/heads/feat/x:refs/heads/feat/y"]);
        }
        "rejected" => {
            eprintln!(" ! [rejected] feat/x -> feat/x (non-fast-forward)");
            process::exit(1);
        }
        "auth" => {
            eprintln!("fatal: Authentication failed for 'https://example.invalid/repo.git'");
            process::exit(128);
        }
        "remote" => {
            eprintln!("fatal: Could not read from remote repository.");
            process::exit(128);
        }
        other => panic!("unexpected mode {other}"),
    }
}
"##;

    let fx = Fixture::new();
    let program = compile_program(fx.tmp.path(), "fake_git_push", FAKE_GIT_PUSH);
    let wt_path = wt(fx.tmp.path());

    let run_mode = |mode: &str| {
        GitRunner::new(fx.tmp.path())
            .with_program(&program)
            .with_env("NOD_TEST_PUSH_MODE", mode)
    };
    run_mode("upstream")
        .push_branch(&wt_path, "origin", "feat/x", None, true)
        .unwrap();
    run_mode("tracked")
        .push_branch(
            &wt_path,
            "upstream",
            "feat/x",
            Some("refs/heads/feat/y"),
            false,
        )
        .unwrap();
    assert_eq!(
        run_mode("rejected").push_branch(&wt_path, "origin", "feat/x", None, false),
        Err(AppError::GitCommandFailed(
            "git push failed: non_fast_forward".into()
        ))
    );
    assert_eq!(
        run_mode("auth").push_branch(&wt_path, "origin", "feat/x", None, false),
        Err(AppError::GitCommandFailed(
            "git push failed: auth_failed".into()
        ))
    );
    assert_eq!(
        run_mode("remote").push_branch(&wt_path, "origin", "feat/x", None, false),
        Err(AppError::GitCommandFailed(
            "git push failed: remote_error".into()
        ))
    );
}
