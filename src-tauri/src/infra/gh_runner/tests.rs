use super::*;
use crate::infra::git_runner::tests::Fixture;
use crate::infra::process_test::compile_program;
use std::collections::HashMap;
use std::fs;

const FAKE_GH: &str = r##"
use std::{env, fs, process::{self, Command}, thread};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    assert!(args[0] == "pr" || args[0] == "run");
    let hooks = env::var_os("GIT_CONFIG_VALUE_0").unwrap();
    assert!(fs::read_dir(&hooks).unwrap().next().is_none());
    if let Some(record) = env::var_os("NOD_TEST_HOOKS_RECORD") {
        fs::write(record, hooks.to_str().unwrap()).unwrap();
    }
    let mode = env::var("NOD_TEST_GH_MODE").unwrap();
    match mode.as_str() {
        "list" => {
            assert_eq!(args[1..7], ["list", "--state", "open", "--limit", "100", "--json"]);
            let fields: Vec<_> = args[7].split(',').collect();
            assert!(fields.contains(&"statusCheckRollup"));
            assert!(!fields.contains(&"state"));
            assert_eq!(args.len(), 8);
            println!("[]");
        }
        "list_all" => {
            assert_eq!(
                args,
                ["pr", "list", "--state", "all", "--limit", "200", "--json",
                 "number,state,headRefName,headRefOid,isCrossRepository"]
            );
            println!("[]");
        }
        "view" => {
            assert_eq!(args[1..4], ["view", "7", "--json"]);
            assert!(args[4].ends_with(",state"));
            assert_eq!(args.len(), 5);
            println!(r#"{{"number":7,"state":"OPEN"}}"#);
        }
        "run_log_failed" => {
            assert_eq!(args, ["run", "view", "987654", "--log-failed"]);
            println!("test\tstep\t2026-01-01T00:00:00Z error[E0308]: mismatched types");
        }
        "run_rerun_failed" => {
            assert_eq!(args, ["run", "rerun", "987654", "--failed"]);
        }
        "auth" => process::exit(4),
        "remote" => {
            eprintln!("none of the git remotes configured for this repository point to a known GitHub host");
            process::exit(1);
        }
        "fail" => {
            eprintln!("secret-token-and-path");
            process::exit(2);
        }
        "old" => {
            eprintln!("unknown flag: --worktree");
            process::exit(1);
        }
        "diverged" => {
            assert_eq!(args, ["pr", "checkout", "7", "--branch", "pr/7"]);
            eprintln!("fatal: Not possible to fast-forward, aborting.");
            process::exit(1);
        }
        "timeout" => loop { thread::park(); },
        "partially_created" => {
            assert_eq!(args[1], "checkout");
            let number = &args[2];
            let branch = &args[4];
            assert_eq!(branch, &format!("pr/{number}"));
            assert_eq!(args[5], "--worktree");
            let path = &args[6];
            let mut git = Command::new("git");
            git.args(["worktree", "add", "--quiet"]);
            if number == "7" {
                git.args(["-b", branch, "--", path, "HEAD"]);
            } else {
                git.args(["--", path, branch]);
            }
            assert!(git.status().unwrap().success());
            fs::write(std::path::Path::new(path).join("partial"), b"incomplete").unwrap();
            eprintln!("failed after creating worktree");
            process::exit(3);
        }
        _ => panic!("unknown test mode"),
    }
}
"##;

fn with_mode(program: &Path, mode: &str) -> GhRunner {
    let mut runner = GhRunner::new(program);
    runner
        .test_env
        .push(("NOD_TEST_GH_MODE".into(), mode.into()));
    runner
}

#[test]
fn assembles_non_interactive_environment_and_disables_git_hooks() {
    let hook_dir = Path::new("empty hook directory");
    let (vars, clear) = gh_environment(hook_dir);
    let vars: HashMap<_, _> = vars.into_iter().collect();
    for key in [
        "GH_PROMPT_DISABLED",
        "GH_NO_UPDATE_NOTIFIER",
        "GH_SPINNER_DISABLED",
        "NO_COLOR",
    ] {
        assert_eq!(vars[key], "1");
    }
    assert_eq!(vars["GIT_TERMINAL_PROMPT"], "0");
    assert_eq!(vars["GIT_CONFIG_COUNT"], "2");
    assert_eq!(vars["GIT_CONFIG_KEY_0"], "core.hooksPath");
    assert_eq!(vars["GIT_CONFIG_VALUE_0"], hook_dir.as_os_str());
    assert_eq!(vars["GIT_CONFIG_KEY_1"], "core.fsmonitor");
    assert_eq!(vars["GIT_CONFIG_VALUE_1"], "false");
    let clear: Vec<_> = clear.collect();
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_PREFIX",
        "GIT_COMMON_DIR",
        "GIT_CONFIG_PARAMETERS",
    ] {
        assert!(clear.contains(&key));
    }
    for token in ["GH_TOKEN", "GITHUB_TOKEN"] {
        assert!(!clear.contains(&token));
        assert!(!vars.contains_key(token));
    }
}

#[test]
fn injected_gh_exercises_arguments_statuses_and_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().to_str().unwrap();
    let program = compile_program(dir.path(), "fake_gh", FAKE_GH);
    assert_eq!(
        GhRunner::new(dir.path().join("missing"))
            .list_open_prs(cwd)
            .unwrap(),
        GhOutcome::GhNotFound
    );
    assert!(
        matches!(with_mode(&program, "list").list_open_prs(cwd).unwrap(), GhOutcome::Ok(json) if json.trim() == "[]")
    );
    assert!(
        matches!(with_mode(&program, "list_all").list_all_prs(cwd).unwrap(), GhOutcome::Ok(json) if json.trim() == "[]")
    );
    let pr = with_mode(&program, "view").view_pr(cwd, 7).unwrap();
    assert!(matches!(pr, GhOutcome::Ok(json) if json.trim() == r#"{"number":7,"state":"OPEN"}"#));
    let ci_log = with_mode(&program, "run_log_failed")
        .view_run_failed_log(cwd, 987654)
        .unwrap();
    assert!(matches!(ci_log, GhOutcome::Ok(text) if text.contains("error[E0308]")));
    assert_eq!(
        with_mode(&program, "run_rerun_failed")
            .rerun_failed_jobs(cwd, 987654)
            .unwrap(),
        GhOutcome::Ok(())
    );
    assert_eq!(
        with_mode(&program, "auth").list_open_prs(cwd).unwrap(),
        GhOutcome::NotAuthenticated
    );
    assert_eq!(
        with_mode(&program, "auth").list_all_prs(cwd).unwrap(),
        GhOutcome::NotAuthenticated
    );
    assert_eq!(
        with_mode(&program, "remote").list_open_prs(cwd).unwrap(),
        GhOutcome::NotGithubRepo
    );
    assert_eq!(
        with_mode(&program, "fail").list_open_prs(cwd),
        Err(AppError::GitCommandFailed(
            "gh pr list exited with 2".into()
        ))
    );
    assert_eq!(
        with_mode(&program, "diverged").update_worktree(cwd, 7, "pr/7"),
        Err(AppError::GitCommandFailed(
            "gh pr checkout exited with 1: not_fast_forward".into()
        ))
    );
    assert_eq!(
        checkout_reason(b"unknown flag: --worktree", false),
        "unknown_flag"
    );
    assert_eq!(
        checkout_reason(b"fatal: a branch named 'pr/7' already exists", false),
        "branch_exists"
    );
    let record = dir.path().join("hooks_path");
    let mut runner = with_mode(&program, "timeout")
        .with_timeouts(Duration::from_millis(500), Duration::from_secs(1));
    runner.test_env.push((
        "NOD_TEST_HOOKS_RECORD".into(),
        record.clone().into_os_string(),
    ));
    assert!(matches!(
        runner.list_open_prs(cwd),
        Err(AppError::Timeout(_))
    ));
    let hooks = fs::read_to_string(&record).unwrap();
    assert!(!Path::new(&hooks).exists());
}

#[test]
fn failed_checkout_rolls_back_created_git_state_and_preserves_preexisting_state() {
    let fixture = Fixture::new();
    let (repo, first, head) = fixture.normal_repo();
    let cwd = repo.to_str().unwrap();
    let program = compile_program(&fixture.path(""), "fake_gh", FAKE_GH);
    let mut runner = with_mode(&program, "partially_created");
    runner.test_env.extend([
        (
            "GIT_CONFIG_GLOBAL".into(),
            fixture.global_config.clone().into_os_string(),
        ),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ]);
    let target = fixture.path("new worktree");
    let path = target.to_str().unwrap();
    assert_eq!(
        runner.checkout_into_worktree(cwd, 7, "pr/7", path),
        Err(AppError::GitCommandFailed(
            "gh pr checkout exited with 3: other".into()
        ))
    );
    assert!(!target.exists());
    assert_eq!(fixture.git(&repo, &["branch", "--list", "pr/7"]), "");
    assert!(!fixture
        .git(&repo, &["worktree", "list", "--porcelain"])
        .contains("new worktree"));

    fixture.git(&repo, &["branch", "pr/8", &first]);
    assert_eq!(
        runner.checkout_into_worktree(cwd, 8, "pr/8", path),
        Err(AppError::GitCommandFailed(
            "gh pr checkout exited with 3: branch_exists".into()
        ))
    );
    assert!(!target.exists());
    assert_eq!(fixture.git(&repo, &["rev-parse", "pr/8"]), first);
    let existing = fixture.path("existing worktree");
    fixture.git(
        &repo,
        &["worktree", "add", "-b", "pr/9", existing.to_str().unwrap()],
    );
    fs::write(existing.join("user-edit"), b"keep").unwrap();
    assert_eq!(
        runner.checkout_into_worktree(cwd, 9, "pr/9", existing.to_str().unwrap()),
        Err(AppError::InvalidInput(
            "checkout path already exists".into()
        ))
    );
    assert_eq!(fixture.git(&repo, &["rev-parse", "pr/9"]), head);
    assert_eq!(fs::read(existing.join("user-edit")).unwrap(), b"keep");

    let mut old = with_mode(&program, "old");
    old.test_env.extend(
        runner
            .test_env
            .into_iter()
            .filter(|(key, _)| key != "NOD_TEST_GH_MODE"),
    );
    assert_eq!(
        old.checkout_into_worktree(cwd, 7, "pr/7", path),
        Err(AppError::GitCommandFailed(
            "gh pr checkout exited with 1: unknown_flag".into()
        ))
    );
}
