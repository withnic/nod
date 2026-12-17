use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use nod_core::features::github::model::{
    imported_branch, validate_pr_number, validate_run_id, GhOutcome,
};
use nod_core::features::github::port::GhPort;
use nod_core::AppError;

use super::git_runner::{wait_with_timeout, RawOutput, DEFAULT_TIMEOUT, INHERITED_ENV_TO_CLEAR};

const GH_PROGRAM: &str = if cfg!(windows) { "gh.exe" } else { "gh" };
const PR_FIELDS: &str = "number,title,author,url,headRefName,headRefOid,baseRefName,isDraft,isCrossRepository,reviewDecision,statusCheckRollup,updatedAt";

// Keep snapshots, mutations and cleanup from overlapping across app windows.
static PR_MUTATION: Mutex<()> = Mutex::new(());

pub struct GhRunner {
    program: Option<OsString>,
    read_timeout: Duration,
    checkout_timeout: Duration,
    #[cfg(test)]
    test_env: Vec<(OsString, OsString)>,
}

impl Default for GhRunner {
    fn default() -> Self {
        Self::with_program(None)
    }
}

impl GhRunner {
    pub fn new(program: impl Into<OsString>) -> Self {
        Self::with_program(Some(program.into()))
    }

    fn with_program(program: Option<OsString>) -> Self {
        Self {
            program,
            read_timeout: Duration::from_secs(20),
            checkout_timeout: Duration::from_secs(120),
            #[cfg(test)]
            test_env: Vec::new(),
        }
    }

    pub fn with_timeouts(mut self, read: Duration, checkout: Duration) -> Self {
        self.read_timeout = read;
        self.checkout_timeout = checkout;
        self
    }

    fn command(&self, program: &OsStr, cwd: &str, args: &[&str], hooks: &Path) -> Command {
        let mut command = Command::new(program);
        let (vars, clear) = gh_environment(hooks);
        command
            .current_dir(cwd)
            .args(args)
            .envs(vars)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in clear {
            command.env_remove(key);
        }
        #[cfg(test)]
        command.envs(self.test_env.iter().cloned());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        command
    }

    fn run_gh(
        &self,
        cwd: &str,
        args: &[&str],
        timeout: Duration,
        hooks: &Path,
    ) -> Result<GhOutcome<RawOutput>, AppError> {
        let label = gh_label(args);
        let program = self.program.clone().or_else(|| {
            let path = std::env::var_os("PATH")?;
            find_gh_on_path(&path).map(PathBuf::into_os_string)
        });
        let Some(program) = program else {
            return Ok(GhOutcome::GhNotFound);
        };
        #[cfg(windows)]
        if Path::new(&program)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
        {
            return Ok(GhOutcome::GhNotFound);
        }
        let mut child = match self.command(&program, cwd, args, hooks).spawn() {
            Ok(child) => child,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(GhOutcome::GhNotFound),
            Err(err) => {
                return Err(AppError::GitCommandFailed(format!(
                    "{label} could not be started: {}",
                    err.kind()
                )))
            }
        };
        let output = wait_with_timeout(&mut child, timeout, label)?;
        Ok(match output.status.code() {
            Some(4) => GhOutcome::NotAuthenticated,
            _ if !output.status.success() && not_github_repo(&output.stderr) => {
                GhOutcome::NotGithubRepo
            }
            _ => GhOutcome::Ok(output),
        })
    }

    fn read_prs(&self, cwd: &str, args: &[&str]) -> Result<GhOutcome<String>, AppError> {
        let hooks = empty_hooks()?;
        match self.run_gh(cwd, args, self.read_timeout, hooks.path())? {
            GhOutcome::Ok(output) if output.status.success() => Ok(GhOutcome::Ok(
                String::from_utf8_lossy(&output.stdout).into_owned(),
            )),
            GhOutcome::Ok(output) => Err(exit_error(gh_label(args), &output, None)),
            GhOutcome::GhNotFound => Ok(GhOutcome::GhNotFound),
            GhOutcome::NotAuthenticated => Ok(GhOutcome::NotAuthenticated),
            GhOutcome::NotGithubRepo => Ok(GhOutcome::NotGithubRepo),
        }
    }

    fn checkout(
        &self,
        cwd: &str,
        args: &[&str],
        hooks: &Path,
        branch_existed: bool,
    ) -> Result<(), AppError> {
        let label = gh_label(args);
        match self.run_gh(cwd, args, self.checkout_timeout, hooks)? {
            GhOutcome::Ok(output) if output.status.success() => Ok(()),
            GhOutcome::Ok(output) => Err(exit_error(
                label,
                &output,
                Some(checkout_reason(&output.stderr, branch_existed)),
            )),
            GhOutcome::GhNotFound => Err(AppError::NotFound("gh".into())),
            GhOutcome::NotAuthenticated => Err(AppError::GitCommandFailed(format!(
                "{label} exited with 4: not_authenticated"
            ))),
            GhOutcome::NotGithubRepo => Err(AppError::GitCommandFailed(format!(
                "{label}: not_github_repo"
            ))),
        }
    }

    fn git(&self, cwd: &str, args: &[&str], hooks: &Path) -> Result<RawOutput, AppError> {
        let mut child = self
            .command(OsStr::new("git"), cwd, args, hooks)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .spawn()
            .map_err(|err| {
                AppError::GitCommandFailed(format!("git could not be started: {}", err.kind()))
            })?;
        wait_with_timeout(&mut child, DEFAULT_TIMEOUT, "git PR worktree")
    }

    fn branch_exists(&self, cwd: &str, branch: &str, hooks: &Path) -> Result<bool, AppError> {
        let full_ref = format!("refs/heads/{branch}");
        let output = self.git(cwd, &["rev-parse", "--verify", "--quiet", &full_ref], hooks)?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(exit_error("git rev-parse", &output, None)),
        }
    }
}

impl GhPort for GhRunner {
    fn list_open_prs(&self, cwd: &str) -> Result<GhOutcome<String>, AppError> {
        self.read_prs(
            cwd,
            &[
                "pr", "list", "--state", "open", "--limit", "100", "--json", PR_FIELDS,
            ],
        )
    }

    fn list_all_prs(&self, cwd: &str) -> Result<GhOutcome<String>, AppError> {
        self.read_prs(
            cwd,
            &[
                "pr",
                "list",
                "--state",
                "all",
                "--limit",
                "200",
                "--json",
                "number,state,headRefName,headRefOid,isCrossRepository",
            ],
        )
    }

    fn view_pr(&self, cwd: &str, number: u64) -> Result<GhOutcome<String>, AppError> {
        validate_pr_number(number)?;
        let fields = format!("{PR_FIELDS},state");
        self.read_prs(cwd, &["pr", "view", &number.to_string(), "--json", &fields])
    }

    fn path_exists(&self, path: &str) -> Result<bool, AppError> {
        match std::fs::symlink_metadata(path) {
            Ok(_) => Ok(true),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
            Err(err) => Err(AppError::Io(format!(
                "could not check checkout path: {}",
                err.kind()
            ))),
        }
    }

    fn checkout_into_worktree(
        &self,
        cwd: &str,
        number: u64,
        branch: &str,
        path: &str,
    ) -> Result<(), AppError> {
        validate_branch(number, branch)?;
        let _guard = PR_MUTATION
            .lock()
            .map_err(|_| AppError::Io("PR mutation lock poisoned".into()))?;
        // Recheck under the mutation lock. gh itself can reuse an existing path.
        if self.path_exists(path)? {
            return Err(AppError::InvalidInput(
                "checkout path already exists".into(),
            ));
        }
        let hooks = empty_hooks()?;
        let branch_existed = self.branch_exists(cwd, branch, hooks.path())?;
        let args = [
            "pr",
            "checkout",
            &number.to_string(),
            "--branch",
            branch,
            "--worktree",
            path,
        ];
        let result = self.checkout(cwd, &args, hooks.path(), branch_existed);
        if result.is_err() {
            if matches!(self.path_exists(path), Ok(true)) {
                let _ = self.git(
                    cwd,
                    &["worktree", "remove", "--force", "--", path],
                    hooks.path(),
                );
            }
            if !branch_existed && matches!(self.branch_exists(cwd, branch, hooks.path()), Ok(true))
            {
                let _ = self.git(cwd, &["branch", "-D", "--", branch], hooks.path());
            }
        }
        result
    }

    fn update_worktree(
        &self,
        worktree_path: &str,
        number: u64,
        branch: &str,
    ) -> Result<(), AppError> {
        validate_branch(number, branch)?;
        let _guard = PR_MUTATION
            .lock()
            .map_err(|_| AppError::Io("PR mutation lock poisoned".into()))?;
        let hooks = empty_hooks()?;
        self.checkout(
            worktree_path,
            &["pr", "checkout", &number.to_string(), "--branch", branch],
            hooks.path(),
            false,
        )
    }

    fn view_run_failed_log(&self, cwd: &str, run_id: u64) -> Result<GhOutcome<String>, AppError> {
        validate_run_id(run_id)?;
        let hooks = empty_hooks()?;
        let id = run_id.to_string();
        let args = ["run", "view", &id, "--log-failed"];
        match self.run_gh(cwd, &args, self.checkout_timeout, hooks.path())? {
            GhOutcome::Ok(output) if output.status.success() => Ok(GhOutcome::Ok(
                String::from_utf8_lossy(&output.stdout).into_owned(),
            )),
            GhOutcome::Ok(output) => Err(exit_error(gh_label(&args), &output, None)),
            GhOutcome::GhNotFound => Ok(GhOutcome::GhNotFound),
            GhOutcome::NotAuthenticated => Ok(GhOutcome::NotAuthenticated),
            GhOutcome::NotGithubRepo => Ok(GhOutcome::NotGithubRepo),
        }
    }

    fn rerun_failed_jobs(&self, cwd: &str, run_id: u64) -> Result<GhOutcome<()>, AppError> {
        validate_run_id(run_id)?;
        let hooks = empty_hooks()?;
        let id = run_id.to_string();
        let args = ["run", "rerun", &id, "--failed"];
        match self.run_gh(cwd, &args, self.read_timeout, hooks.path())? {
            GhOutcome::Ok(output) if output.status.success() => Ok(GhOutcome::Ok(())),
            GhOutcome::Ok(output) => Err(exit_error(gh_label(&args), &output, None)),
            GhOutcome::GhNotFound => Ok(GhOutcome::GhNotFound),
            GhOutcome::NotAuthenticated => Ok(GhOutcome::NotAuthenticated),
            GhOutcome::NotGithubRepo => Ok(GhOutcome::NotGithubRepo),
        }
    }
}

fn find_gh_on_path(path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(GH_PROGRAM))
        .find(|program| {
            let Ok(metadata) = program.metadata() else {
                return false;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o111 == 0 {
                    return false;
                }
            }
            metadata.is_file()
        })
}

fn validate_branch(number: u64, branch: &str) -> Result<(), AppError> {
    validate_pr_number(number)?;
    if branch != imported_branch(number) {
        return Err(AppError::InvalidInput("invalid pull request branch".into()));
    }
    Ok(())
}

fn gh_environment(
    hooks: &Path,
) -> (
    [(&'static str, &OsStr); 11],
    impl Iterator<Item = &'static str>,
) {
    let vars = [
        ("GH_PROMPT_DISABLED", OsStr::new("1")),
        ("GH_NO_UPDATE_NOTIFIER", OsStr::new("1")),
        ("GH_SPINNER_DISABLED", OsStr::new("1")),
        ("NO_COLOR", OsStr::new("1")),
        ("GIT_TERMINAL_PROMPT", OsStr::new("0")),
        ("GIT_CONFIG_COUNT", OsStr::new("2")),
        ("GIT_CONFIG_KEY_0", OsStr::new("core.hooksPath")),
        ("GIT_CONFIG_VALUE_0", hooks.as_os_str()),
        ("GIT_CONFIG_KEY_1", OsStr::new("core.fsmonitor")),
        ("GIT_CONFIG_VALUE_1", OsStr::new("false")),
        ("LC_ALL", OsStr::new("C")),
    ];
    let clear = INHERITED_ENV_TO_CLEAR
        .into_iter()
        .chain(["GIT_COMMON_DIR", "GIT_CONFIG_PARAMETERS"]);
    (vars, clear)
}

fn empty_hooks() -> Result<tempfile::TempDir, AppError> {
    tempfile::Builder::new()
        .prefix("nod-gh-hooks-")
        .tempdir()
        .map_err(|err| {
            AppError::Io(format!(
                "could not create empty hooks directory: {}",
                err.kind()
            ))
        })
}

fn gh_label(args: &[&str]) -> &'static str {
    match (args.first().copied(), args.get(1).copied()) {
        (Some("run"), Some("view")) => "gh run view",
        (Some("run"), Some("rerun")) => "gh run rerun",
        (_, Some("list")) => "gh pr list",
        (_, Some("view")) => "gh pr view",
        _ => "gh pr checkout",
    }
}

fn not_github_repo(stderr: &[u8]) -> bool {
    let message = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    [
        "none of the git remotes configured for this repository point to a known github host",
        "no git remotes found",
        "could not determine repository",
        "failed to determine base repo",
        "no default remote repository",
    ]
    .iter()
    .any(|reason| message.contains(reason))
}

fn checkout_reason(stderr: &[u8], branch_existed: bool) -> &'static str {
    let message = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if message.contains("unknown flag") && message.contains("--worktree") {
        "unknown_flag"
    } else if branch_existed
        || (message.contains("branch")
            && (message.contains("already exists")
                || message.contains("already checked out")
                || message.contains("already used by worktree")))
    {
        "branch_exists"
    } else if message.contains("fast-forward") || message.contains("fast forward") {
        "not_fast_forward"
    } else {
        "other"
    }
}

fn exit_error(label: &str, output: &RawOutput, reason: Option<&str>) -> AppError {
    let code = output
        .status
        .code()
        .map_or_else(|| "a signal".into(), |code| code.to_string());
    let mut message = format!("{label} exited with {code}");
    if let Some(reason) = reason {
        message.push_str(": ");
        message.push_str(reason);
    }
    AppError::GitCommandFailed(message)
}

#[cfg(test)]
mod tests;
