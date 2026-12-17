use std::sync::Mutex;

use super::*;
use crate::features::diff::service::fakes::{diff_service, FakeDiffGit, FakeFs};
use crate::features::repo::model::LogSpec;
use crate::features::repo::port::RepoGitPort;
use crate::features::repo::projects::project_id_for;
use crate::features::repo::service::worktree_id_for;
use crate::shared::clock::FakeClock;

const BARE: &str = "worktree /repo/.bare\nbare\n\n";
const MAIN: &str = "worktree /repo/main\nbranch refs/heads/main\n\n";
const FEATURE: &str = "worktree /repo/feature\nbranch refs/heads/feature\n\n";
const OPEN: &str = r#"{"number":7,"state":"OPEN","headRefName":"feature"}"#;

#[derive(Default)]
struct FakeRepo(Mutex<String>);

impl RepoGitPort for FakeRepo {
    fn worktree_list(&self) -> Result<String, AppError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn status(&self, _: &str) -> Result<String, AppError> {
        Ok(String::new())
    }
    fn origin_head(&self) -> Result<Option<String>, AppError> {
        Ok(None)
    }
    fn local_branch_exists(&self, name: &str) -> Result<bool, AppError> {
        Ok(name == "main")
    }
    fn local_branches(&self) -> Result<Vec<String>, AppError> {
        unreachable!()
    }
    fn merge_base(&self, _: &str, _: &str) -> Result<Option<String>, AppError> {
        unreachable!()
    }
    fn log(&self, _: &str, _: &LogSpec) -> Result<String, AppError> {
        unreachable!()
    }
    fn branch_tracking(
        &self,
    ) -> Result<Vec<crate::features::repo::model::BranchTrackInfo>, AppError> {
        Ok(Vec::new())
    }
    fn remotes(&self) -> Result<Vec<String>, AppError> {
        Ok(Vec::new())
    }
    fn push_branch(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: bool,
    ) -> Result<(), AppError> {
        unreachable!()
    }
}

struct FakeGh {
    repo: Arc<FakeRepo>,
    list: GhOutcome<String>,
    view: &'static str,
    occupied: bool,
    calls: Mutex<Vec<String>>,
}

impl FakeGh {
    fn record(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }
}

impl GhPort for FakeGh {
    fn list_all_prs(&self, _cwd: &str) -> Result<GhOutcome<String>, AppError> {
        unreachable!("open PR tests do not request all PR states")
    }

    fn list_open_prs(&self, cwd: &str) -> Result<GhOutcome<String>, AppError> {
        self.record(format!("list {cwd}"));
        Ok(self.list.clone())
    }

    fn view_pr(&self, cwd: &str, number: u64) -> Result<GhOutcome<String>, AppError> {
        self.record(format!("view {cwd} {number}"));
        Ok(GhOutcome::Ok(self.view.into()))
    }

    fn path_exists(&self, path: &str) -> Result<bool, AppError> {
        self.record(format!("exists {path}"));
        Ok(self.occupied)
    }

    fn checkout_into_worktree(
        &self,
        cwd: &str,
        number: u64,
        branch: &str,
        path: &str,
    ) -> Result<(), AppError> {
        self.record(format!("checkout {cwd} {number} {branch} {path}"));
        self.repo
            .0
            .lock()
            .unwrap()
            .push_str(&format!("worktree {path}\nbranch refs/heads/{branch}\n\n"));
        Ok(())
    }

    fn update_worktree(&self, path: &str, number: u64, branch: &str) -> Result<(), AppError> {
        self.record(format!("update {path} {number} {branch}"));
        Ok(())
    }

    fn view_run_failed_log(&self, cwd: &str, run_id: u64) -> Result<GhOutcome<String>, AppError> {
        self.record(format!("run-log {cwd} {run_id}"));
        Ok(GhOutcome::Ok(
            "build\tRun tests\t2026-12-17T01:02:03.000Z ok line\n\
             build\tRun tests\t2026-12-17T01:02:04.000Z error[E0425]: cannot find value `x`\n\
             build\tRun tests\t2026-12-17T01:02:05.000Z Process completed with exit code 101.\n"
                .into(),
        ))
    }

    fn rerun_failed_jobs(&self, cwd: &str, run_id: u64) -> Result<GhOutcome<()>, AppError> {
        self.record(format!("run-rerun {cwd} {run_id}"));
        Ok(GhOutcome::Ok(()))
    }
}

#[derive(Default)]
struct FakeBrowser(Mutex<Vec<String>>);

impl BrowserPort for FakeBrowser {
    fn open(&self, url: &str) -> Result<(), AppError> {
        self.0.lock().unwrap().push(url.into());
        Ok(())
    }
}

fn fixture(
    entries: &str,
    list: GhOutcome<String>,
    view: &'static str,
    occupied: bool,
) -> (RepoService, GithubService, Arc<FakeGh>, Arc<FakeBrowser>) {
    let git = Arc::new(FakeRepo(Mutex::new(entries.into())));
    let (diff, _, _, _) = diff_service(FakeDiffGit::default(), FakeFs::default());
    let repo = RepoService::new(
        git.clone(),
        Arc::new(diff),
        Arc::new(FakeClock::default()),
        "/repo",
        "/repo/.bare",
    );
    let gh = Arc::new(FakeGh {
        repo: git,
        list,
        view,
        occupied,
        calls: Mutex::default(),
    });
    let browser = Arc::new(FakeBrowser::default());
    let service = GithubService::new(gh.clone(), browser.clone());
    (repo, service, gh, browser)
}

#[test]
fn list_reports_all_statuses_and_uses_main_or_first_worktree() {
    let project = project_id_for("/repo");
    for (result, status) in [
        (GhOutcome::Ok(format!("[{OPEN}]")), GithubStatus::Ok),
        (GhOutcome::GhNotFound, GithubStatus::GhNotFound),
        (GhOutcome::NotAuthenticated, GithubStatus::NotAuthenticated),
        (GhOutcome::NotGithubRepo, GithubStatus::NotGithubRepo),
    ] {
        let (repo, svc, gh, _) = fixture(&format!("{BARE}{FEATURE}{MAIN}"), result, OPEN, false);
        let response = svc.list_pull_requests(&project, &repo).unwrap();
        assert_eq!(response.project_id, project);
        assert_eq!(response.status, status);
        if status == GithubStatus::Ok {
            assert_eq!(
                response.items[0].local_worktree_id,
                Some(worktree_id_for("/repo/feature"))
            );
        } else {
            assert!(response.items.is_empty());
        }
        assert_eq!(*gh.calls.lock().unwrap(), ["list /repo/main"]);
    }

    let (repo, svc, gh, _) = fixture(BARE, GhOutcome::GhNotFound, OPEN, false);
    let response = svc.list_pull_requests(&project, &repo).unwrap();
    assert_eq!(response.status, GithubStatus::NoWorktree);
    assert!(response.items.is_empty());
    assert!(gh.calls.lock().unwrap().is_empty());
    let (repo, svc, gh, _) = fixture(FEATURE, GhOutcome::Ok("[]".into()), OPEN, false);
    svc.list_pull_requests(&project, &repo).unwrap();
    assert_eq!(*gh.calls.lock().unwrap(), ["list /repo/feature"]);
}

#[test]
fn checkout_reuses_matching_worktree_or_finds_the_new_worktree_after_creation() {
    let project = project_id_for("/repo");
    let (repo, svc, gh, _) = fixture(
        &format!("{BARE}{MAIN}{FEATURE}"),
        GhOutcome::GhNotFound,
        OPEN,
        false,
    );
    assert_eq!(
        svc.checkout_pull_request(&project, &repo, 7).unwrap(),
        PullRequestCheckoutResult {
            worktree_id: worktree_id_for("/repo/feature"),
            created: false
        }
    );
    assert_eq!(*gh.calls.lock().unwrap(), ["view /repo/main 7"]);
    let (repo, svc, gh, _) = fixture(&format!("{BARE}{MAIN}"), GhOutcome::GhNotFound, OPEN, false);
    assert_eq!(
        svc.checkout_pull_request(&project, &repo, 7).unwrap(),
        PullRequestCheckoutResult {
            worktree_id: worktree_id_for("/repo/pr-7"),
            created: true
        }
    );
    assert_eq!(
        *gh.calls.lock().unwrap(),
        [
            "view /repo/main 7",
            "exists /repo/pr-7",
            "checkout /repo/main 7 pr/7 /repo/pr-7"
        ]
    );
}

#[test]
fn checkout_rejects_invalid_numbers_closed_prs_and_occupied_paths() {
    for (number, view, occupied, calls) in [
        (0, OPEN, false, &[][..]),
        (u64::from(u32::MAX) + 1, OPEN, false, &[]),
        (
            7,
            r#"{"number":7,"state":"CLOSED"}"#,
            false,
            &["view /repo/main 7"],
        ),
        (
            7,
            r#"{"number":7,"state":"MERGED"}"#,
            false,
            &["view /repo/main 7"],
        ),
        (7, OPEN, true, &["view /repo/main 7", "exists /repo/pr-7"]),
    ] {
        let (repo, svc, gh, _) = fixture(
            &format!("{BARE}{MAIN}"),
            GhOutcome::GhNotFound,
            view,
            occupied,
        );
        assert!(matches!(
            svc.checkout_pull_request(&project_id_for("/repo"), &repo, number),
            Err(AppError::InvalidInput(_))
        ));
        assert_eq!(*gh.calls.lock().unwrap(), calls);
    }
}

#[test]
fn update_requires_a_clean_imported_worktree() {
    let (repo, svc, gh, _) = fixture(MAIN, GhOutcome::GhNotFound, OPEN, false);
    let mut wt = repo.list_worktrees().unwrap().remove(0);
    assert!(matches!(
        svc.update_pull_request_worktree(&wt),
        Err(AppError::InvalidInput(_))
    ));
    wt.branch = "pr/7".into();
    wt.dirty_count = 1;
    assert_eq!(
        svc.update_pull_request_worktree(&wt),
        Err(AppError::InvalidInput("uncommitted changes".into()))
    );
    assert!(gh.calls.lock().unwrap().is_empty());
    wt.dirty_count = 0;
    svc.update_pull_request_worktree(&wt).unwrap();
    assert_eq!(*gh.calls.lock().unwrap(), ["update /repo/main 7 pr/7"]);
}

#[test]
fn only_validated_urls_reach_the_browser_port() {
    let (_, svc, _, browser) = fixture(BARE, GhOutcome::GhNotFound, OPEN, false);
    let url = "https://github.com/o/r/pull/7";
    svc.open_github_url(url).unwrap();
    assert!(matches!(
        svc.open_github_url("https://example.org/"),
        Err(AppError::InvalidInput(_))
    ));
    assert_eq!(*browser.0.lock().unwrap(), [url]);
}

#[test]
fn fetches_ci_error_excerpt_and_reruns_failed_jobs() {
    let (repo, svc, gh, _) = fixture(&format!("{BARE}{MAIN}"), GhOutcome::GhNotFound, OPEN, false);
    assert!(matches!(
        svc.get_ci_failure_log(&repo, 0, None, Vec::new()),
        Err(AppError::InvalidInput(_))
    ));
    let log = svc
        .get_ci_failure_log(&repo, 12345, Some("CI".into()), vec!["cargo test".into()])
        .unwrap();
    assert_eq!(log.run_id, 12345);
    assert_eq!(log.workflow_name.as_deref(), Some("CI"));
    assert_eq!(log.check_names, ["cargo test"]);
    assert!(log.excerpt.contains("=== build / Run tests ==="));
    assert!(log.excerpt.contains("error[E0425]: cannot find value `x`"));
    assert!(!log.excerpt.contains("2026-12-17T01:02:04"));

    assert!(matches!(
        svc.rerun_failed_ci(&repo, 0),
        Err(AppError::InvalidInput(_))
    ));
    svc.rerun_failed_ci(&repo, 12345).unwrap();
    assert_eq!(
        *gh.calls.lock().unwrap(),
        ["run-log /repo/main 12345", "run-rerun /repo/main 12345"]
    );
}
