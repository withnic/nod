use super::*;
use crate::features::cleanup::model::CleanupPr;
use crate::features::diff::service::fakes::{diff_service, FakeDiffGit, FakeFs};
use crate::features::github::port::{BrowserPort, GhPort};
use crate::features::repo::{model::LogSpec, port::RepoGitPort, service::worktree_id_for};
use crate::shared::clock::FakeClock;
use serde_json::{json, Value};

const BARE: &str = "worktree /repo/.bare\nbare\n\n";
const BASE: &str = "base-sha";
const PROJECT: &str = "project";

#[derive(Default)]
struct Git {
    entries: Mutex<String>,
    default: Option<&'static str>,
    dirty: Vec<&'static str>,
    branches: Vec<LocalBranch>,
    refs: HashMap<&'static str, &'static str>,
    unreachable: Vec<&'static str>,
    ancestors: Vec<&'static str>,
    first_parent: Vec<&'static str>,
    distances: HashMap<&'static str, (usize, usize)>,
    fetch_fails: bool,
    prune_fails: bool,
    remove_errors: HashMap<&'static str, AppError>,
    refuse_delete: bool,
    calls: Mutex<Vec<String>>,
}

impl Git {
    fn record(&self, call: impl Into<String>) {
        self.calls.lock().unwrap().push(call.into());
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn mutations(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|call| {
                [
                    "fetch", "prune", "remove ", "delete ", "force ", "ref ", "ff ",
                ]
                .iter()
                .any(|prefix| call.starts_with(prefix))
            })
            .collect()
    }
}

impl RepoGitPort for Git {
    fn worktree_list(&self) -> Result<String, AppError> {
        self.record("entries");
        Ok(self.entries.lock().unwrap().clone())
    }

    fn status(&self, path: &str) -> Result<String, AppError> {
        Ok(if self.dirty.contains(&path) {
            "?? dirty\0"
        } else {
            ""
        }
        .into())
    }

    fn origin_head(&self) -> Result<Option<String>, AppError> {
        Ok(self
            .default
            .map(|name| format!("refs/remotes/origin/{name}")))
    }

    fn local_branch_exists(&self, _: &str) -> Result<bool, AppError> {
        Ok(false)
    }

    fn local_branches(&self) -> Result<Vec<String>, AppError> {
        Ok(Vec::new())
    }

    fn merge_base(&self, _: &str, _: &str) -> Result<Option<String>, AppError> {
        Ok(None)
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

impl CleanupGitPort for Git {
    fn local_branch_refs(&self) -> Result<Vec<LocalBranch>, AppError> {
        self.record("branches");
        Ok(self.branches.clone())
    }

    fn is_ancestor(&self, tip: &str, reference: &str) -> Result<bool, AppError> {
        self.record(format!("ancestor {tip} {reference}"));
        Ok(self.ancestors.contains(&tip))
    }

    fn rev_parse(&self, reference: &str) -> Result<Option<String>, AppError> {
        self.record(format!("resolve {reference}"));
        Ok(self.refs.get(reference).map(|&tip| tip.into()))
    }

    fn first_parent_boundary(
        &self,
        tip: &str,
        reference: &str,
    ) -> Result<Option<String>, AppError> {
        self.record(format!("boundary {tip} {reference}"));
        Ok(Some(
            if self.first_parent.contains(&tip) {
                tip
            } else {
                BASE
            }
            .into(),
        ))
    }

    fn count_unreachable(&self, tip: &str, reference: Option<&str>) -> Result<usize, AppError> {
        self.record(format!("count {tip} {}", reference.unwrap_or("-")));
        Ok(usize::from(self.unreachable.contains(&tip)))
    }

    fn fetch_prune(&self) -> Result<(), AppError> {
        self.record("fetch");
        if self.fetch_fails {
            Err(git_error())
        } else {
            Ok(())
        }
    }

    fn remove_worktree(&self, path: &str) -> Result<(), AppError> {
        self.record(format!("remove {path}"));
        self.remove_errors.get(path).cloned().map_or(Ok(()), Err)
    }

    fn delete_branch(&self, branch: &str, force: bool) -> Result<DeleteBranchOutcome, AppError> {
        self.record(format!(
            "{} {branch}",
            if force { "force" } else { "delete" }
        ));
        Ok(if self.refuse_delete && !force {
            DeleteBranchOutcome::NotFullyMerged
        } else {
            DeleteBranchOutcome::Deleted
        })
    }

    fn prune_worktrees(&self) -> Result<(), AppError> {
        self.record("prune");
        if self.prune_fails {
            Err(git_error())
        } else {
            Ok(())
        }
    }

    fn ahead_behind(&self, branch: &str, upstream: &str) -> Result<(usize, usize), AppError> {
        assert_eq!(
            upstream,
            format!(
                "refs/remotes/origin/{}",
                branch.strip_prefix("refs/heads/").unwrap()
            )
        );
        Ok(self.distances[branch])
    }

    fn update_branch_ref(&self, branch: &str, new: &str, old: &str) -> Result<(), AppError> {
        self.record(format!("ref {branch} {new} {old}"));
        Ok(())
    }

    fn fast_forward_worktree(&self, path: &str, new: &str) -> Result<(), AppError> {
        self.record(format!("ff {path} {new}"));
        Ok(())
    }
}

struct Gh {
    outcome: Result<GhOutcome<String>, AppError>,
    calls: Mutex<Vec<String>>,
}

impl GhPort for Gh {
    fn list_all_prs(&self, cwd: &str) -> Result<GhOutcome<String>, AppError> {
        self.calls.lock().unwrap().push(cwd.into());
        self.outcome.clone()
    }

    fn list_open_prs(&self, _: &str) -> Result<GhOutcome<String>, AppError> {
        unreachable!()
    }
    fn view_pr(&self, _: &str, _: u64) -> Result<GhOutcome<String>, AppError> {
        unreachable!()
    }
    fn path_exists(&self, _: &str) -> Result<bool, AppError> {
        unreachable!()
    }
    fn checkout_into_worktree(&self, _: &str, _: u64, _: &str, _: &str) -> Result<(), AppError> {
        unreachable!()
    }
    fn update_worktree(&self, _: &str, _: u64, _: &str) -> Result<(), AppError> {
        unreachable!()
    }
    fn view_run_failed_log(&self, _: &str, _: u64) -> Result<GhOutcome<String>, AppError> {
        unreachable!()
    }
    fn rerun_failed_jobs(&self, _: &str, _: u64) -> Result<GhOutcome<()>, AppError> {
        unreachable!()
    }
}

impl BrowserPort for Gh {
    fn open(&self, _: &str) -> Result<(), AppError> {
        unreachable!()
    }
}

fn github(outcome: Result<GhOutcome<String>, AppError>) -> (GithubService, Arc<Gh>) {
    let gh = Arc::new(Gh {
        outcome,
        calls: Mutex::default(),
    });
    (GithubService::new(gh.clone(), gh.clone()), gh)
}

fn fixture(git: Git) -> (CleanupService, RepoService, Arc<Git>) {
    let git = Arc::new(git);
    let (diff, _, _, _) = diff_service(FakeDiffGit::default(), FakeFs::default());
    let repo = RepoService::new(
        git.clone(),
        Arc::new(diff),
        Arc::new(FakeClock::default()),
        "/repo",
        "/repo/.git",
    );
    (CleanupService::new(git.clone()), repo, git)
}

fn git_error() -> AppError {
    AppError::GitCommandFailed("fixture failure".into())
}

fn branch(name: &str, tip: &str) -> LocalBranch {
    LocalBranch {
        name: name.into(),
        tip: tip.into(),
        upstream: None,
        upstream_gone: false,
    }
}

fn tracking(name: &str, tip: &str, gone: bool) -> LocalBranch {
    LocalBranch {
        upstream: Some(format!("refs/remotes/origin/{name}")),
        upstream_gone: gone,
        ..branch(name, tip)
    }
}

fn entry(path: &str, branch: &str, tip: &str, flag: &str) -> String {
    let checkout = if branch.is_empty() {
        "detached".into()
    } else {
        format!("branch refs/heads/{branch}")
    };
    format!("worktree {path}\nHEAD {tip}\n{checkout}\n{flag}\n\n")
}

fn pr(number: u64, state: &str, branch: &str, tip: &str, cross: bool) -> Value {
    json!({"number": number, "state": state, "headRefName": branch, "headRefOid": tip, "isCrossRepository": cross})
}

fn listed<'a>(plan: &'a CleanupPlan, branch: &str) -> &'a CleanupItem {
    plan.items
        .iter()
        .find(|item| item.branch.as_deref() == Some(branch))
        .unwrap()
}

fn stale() -> CleanupTarget {
    CleanupTarget {
        kind: CleanupKind::StaleWorktrees,
        worktree_id: None,
        branch: None,
    }
}

fn branch_target(name: &str) -> CleanupTarget {
    CleanupTarget {
        kind: CleanupKind::Branch,
        worktree_id: None,
        branch: Some(name.into()),
    }
}

fn worktree_target(path: &str, name: Option<&str>) -> CleanupTarget {
    CleanupTarget {
        kind: CleanupKind::Worktree,
        worktree_id: Some(worktree_id_for(path)),
        branch: name.map(str::to_owned),
    }
}

fn delete_results(result: &CleanupResult) -> Vec<(CleanupOutcome, Option<&str>)> {
    result
        .items
        .iter()
        .map(|item| (item.outcome, item.detail.as_deref()))
        .collect()
}

#[test]
fn protected_branches_and_normal_repository_root_take_precedence() {
    let (service, repo, _) = fixture(Git {
        entries: entry("/repo", "root-topic", "root", "locked").into(),
        default: Some("trunk"),
        branches: ["trunk", "main", "master", "develop", "release/x/y", "topic"]
            .into_iter()
            .map(|name| branch(name, "head"))
            .collect(),
        dirty: vec!["/repo"],
        unreachable: vec!["root", "head"],
        ..Git::default()
    });
    let plan = service
        .plan(PROJECT, &repo, None, &["release/*".into()], false)
        .unwrap();
    for name in [
        "trunk",
        "main",
        "master",
        "develop",
        "release/x/y",
        "root-topic",
    ] {
        let item = listed(&plan, name);
        assert_eq!(item.status, CleanupStatus::Protected, "{name}");
        assert!(!item.selected_by_default, "{name}");
        assert!(item.blocked_by.is_empty(), "{name}");
    }
    assert_eq!(listed(&plan, "topic").status, CleanupStatus::Blocked);
}

#[test]
fn collects_each_block_and_disables_the_default_check() {
    let (service, repo, _) = fixture(Git {
        entries: format!(
            "{BARE}{}{}{}",
            entry("/repo/dirty", "dirty", "pushed", ""),
            entry("/repo/locked", "locked", "pushed", "locked"),
            entry("/repo/all", "all", "local", "locked")
        )
        .into(),
        branches: vec![
            tracking("dirty", "pushed", true),
            tracking("locked", "pushed", true),
            tracking("local", "local", true),
            tracking("all", "local", true),
        ],
        dirty: vec!["/repo/dirty", "/repo/all"],
        unreachable: vec!["local"],
        ..Git::default()
    });
    use CleanupBlock::{Dirty, Locked, Unpushed};
    let plan = service.plan(PROJECT, &repo, None, &[], false).unwrap();
    for (name, blocks) in [
        ("dirty", vec![Dirty]),
        ("locked", vec![Locked]),
        ("local", vec![Unpushed]),
        ("all", vec![Dirty, Locked, Unpushed]),
    ] {
        let item = listed(&plan, name);
        assert_eq!(item.status, CleanupStatus::Blocked);
        assert_eq!(item.blocked_by, blocks);
        assert_eq!(item.reasons, [CleanupReason::UpstreamGone]);
        assert!(!item.selected_by_default);
    }
}

#[test]
fn first_parent_exclusions_and_default_reasons_preserve_list_order() {
    let (service, repo, git) = fixture(Git {
        entries: format!(
            "{BARE}{}{}{}",
            entry("/repo/z", "z", "side", ""),
            entry("/repo/a", "a", "first", ""),
            entry("/repo/gone", "stale", "old", "prunable missing")
        )
        .into(),
        default: Some("main"),
        refs: HashMap::from([("refs/remotes/origin/main", BASE)]),
        ancestors: vec!["first", "side"],
        first_parent: vec!["first"],
        branches: vec![
            branch("z", "side"),
            tracking("upstream", "old", true),
            branch("same", BASE),
            branch("a", "first"),
            branch("stale", "old"),
        ],
        ..Git::default()
    });
    let plan = service.plan(PROJECT, &repo, None, &[], false).unwrap();
    assert_eq!(
        plan.items
            .iter()
            .map(|item| item.branch.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("z"),
            Some("a"),
            Some("same"),
            Some("stale"),
            Some("upstream"),
            None
        ]
    );
    assert_eq!(listed(&plan, "z").reasons, [CleanupReason::Merged]);
    assert!(listed(&plan, "z").selected_by_default);
    for name in ["same", "a"] {
        assert!(listed(&plan, name).reasons.is_empty());
        assert!(!listed(&plan, name).selected_by_default);
    }
    assert_eq!(listed(&plan, "stale").kind, CleanupKind::Branch);
    assert_eq!(
        listed(&plan, "upstream").reasons,
        [CleanupReason::UpstreamGone]
    );
    assert!(listed(&plan, "upstream").selected_by_default);
    let stale = plan.items.last().unwrap();
    assert_eq!(stale.kind, CleanupKind::StaleWorktrees);
    assert_eq!(stale.stale_count, 1);
    assert_eq!(stale.reasons, [CleanupReason::Prunable]);
    assert!(stale.selected_by_default);
    assert!(git
        .calls()
        .contains(&"boundary first refs/remotes/origin/main".into()));
}

#[test]
fn handles_unborn_and_detached_worktrees_without_a_default_branch() {
    let (service, repo, git) = fixture(Git {
        entries: format!(
            "{BARE}{}{}{}",
            entry("/repo/unborn", "unborn", "0000", ""),
            entry("/repo/local", "", "local", ""),
            entry("/repo/pushed", "", "pushed", "")
        )
        .into(),
        unreachable: vec!["", "local"],
        ..Git::default()
    });
    let plan = service.plan(PROJECT, &repo, None, &[], false).unwrap();
    assert!(plan.default_branch.is_empty());
    assert!(plan.items[0].head_sha.is_empty());
    assert_eq!(plan.items[0].status, CleanupStatus::Selectable);
    assert_eq!(plan.items[1].branch, None);
    assert_eq!(plan.items[1].blocked_by, [CleanupBlock::Unpushed]);
    assert_eq!(plan.items[2].status, CleanupStatus::Selectable);
    for item in &plan.items {
        assert!(item.reasons.is_empty());
        assert!(!item.selected_by_default);
    }
    assert!(git.calls().contains(&"count local -".into()));
    assert!(!git
        .calls()
        .iter()
        .any(|call| call.starts_with("ancestor") || call == "count  -"));
}

#[test]
fn open_and_finished_prs_match_by_number_or_same_repository_head() {
    let (service, repo, _) = fixture(Git {
        entries: format!(
            "{BARE}{}{}",
            entry("/repo/first", "first", "other", ""),
            entry("/repo/trunk", "trunk", BASE, "")
        )
        .into(),
        default: Some("trunk"),
        branches: vec![
            tracking("open", "pushed", true),
            branch("pr/7", "merged"),
            branch("merged-pushed", "pushed"),
            branch("closed-local", "closed"),
            branch("closed-pushed", "pushed"),
            branch("reused", "pushed"),
            branch("new-local", "local"),
            branch("fork-only", "pushed"),
        ],
        unreachable: vec!["merged", "closed", "local"],
        ..Git::default()
    });
    let prs = json!([
        pr(7, "MERGED", "contributor", "merged", true),
        pr(10, "MERGED", "merged-pushed", "pushed", false),
        pr(11, "CLOSED", "closed-local", "closed", false),
        pr(12, "CLOSED", "closed-pushed", "pushed", false),
        pr(13, "MERGED", "reused", "old", false),
        pr(14, "CLOSED", "new-local", "old", false),
        pr(15, "CLOSED", "open", "pushed", false),
        pr(16, "OPEN", "open", "old", false),
        pr(17, "MERGED", "open", "pushed", true),
        pr(18, "MERGED", "fork-only", "pushed", true),
        pr(19, "OPEN", "pr/7", "merged", false)
    ]);
    let (github, gh) = github(Ok(GhOutcome::Ok(prs.to_string())));
    let plan = service
        .plan(PROJECT, &repo, Some(&github), &[], false)
        .unwrap();
    assert_eq!(plan.github, CleanupGithubStatus::Ok);
    assert_eq!(*gh.calls.lock().unwrap(), ["/repo/trunk"]);
    for (name, number, reason) in [
        ("pr/7", 7, CleanupReason::PrMerged),
        ("merged-pushed", 10, CleanupReason::PrMerged),
        ("closed-local", 11, CleanupReason::PrClosed),
        ("closed-pushed", 12, CleanupReason::PrClosed),
    ] {
        let item = listed(&plan, name);
        assert_eq!(item.pr.as_ref().unwrap().number, number);
        assert_eq!(item.status, CleanupStatus::Selectable);
        assert_eq!(item.reasons, [reason]);
        assert!(item.selected_by_default);
    }
    for (name, state) in [("reused", "merged"), ("new-local", "closed")] {
        let item = listed(&plan, name);
        assert_eq!(item.pr.as_ref().unwrap().state, state);
        assert!(item.reasons.is_empty());
        assert!(!item.selected_by_default);
    }
    assert_eq!(
        listed(&plan, "new-local").blocked_by,
        [CleanupBlock::Unpushed]
    );
    assert!(listed(&plan, "fork-only").pr.is_none());
    let open = listed(&plan, "open");
    assert_eq!(
        open.pr.as_ref().unwrap(),
        &CleanupPr {
            number: 16,
            state: "open".into()
        }
    );
    assert_eq!(open.reasons, [CleanupReason::UpstreamGone]);
    assert!(!open.selected_by_default);
}

#[test]
fn github_errors_are_reported_without_discarding_candidates() {
    use CleanupGithubStatus as Status;
    let (service, repo, git) = fixture(Git {
        entries: format!("{BARE}{}", entry("/repo/topic", "topic", "tip", "")).into(),
        branches: vec![branch("other", "tip")],
        ..Git::default()
    });
    for (result, status) in [
        (Ok(GhOutcome::GhNotFound), Status::GhNotFound),
        (Ok(GhOutcome::NotAuthenticated), Status::NotAuthenticated),
        (Ok(GhOutcome::NotGithubRepo), Status::NotGithubRepo),
        (Ok(GhOutcome::Ok("invalid json".into())), Status::Failed),
        (Err(AppError::Timeout("gh pr list".into())), Status::Failed),
    ] {
        let (github, gh) = github(result);
        let plan = service
            .plan(PROJECT, &repo, Some(&github), &[], false)
            .unwrap();
        assert_eq!(plan.github, status);
        assert_eq!(plan.items.len(), 2);
        assert!(plan.items.iter().all(|item| item.pr.is_none()));
        assert_eq!(*gh.calls.lock().unwrap(), ["/repo/topic"]);
    }
    *git.entries.lock().unwrap() = BARE.into();
    let (github, gh) = github(Ok(GhOutcome::Ok("[]".into())));
    let plan = service
        .plan(PROJECT, &repo, Some(&github), &[], false)
        .unwrap();
    assert_eq!(plan.github, Status::NoWorktree);
    assert_eq!(plan.items.len(), 1);
    let plan = service.plan(PROJECT, &repo, None, &[], false).unwrap();
    assert_eq!(plan.github, Status::Disabled);
    assert!(gh.calls.lock().unwrap().is_empty());
}

#[test]
fn fetch_failure_is_reported_and_fetch_precedes_the_snapshot() {
    let (service, repo, git) = fixture(Git {
        fetch_fails: true,
        branches: vec![branch("topic", "tip")],
        ..Git::default()
    });
    let plan = service.plan(PROJECT, &repo, None, &[], true).unwrap();
    assert_eq!(plan.fetch, Some(CleanupFetchOutcome::Failed));
    assert_eq!(plan.items.len(), 1);
    assert_eq!(git.calls()[..2], ["fetch", "entries"]);
}

#[test]
fn delete_checks_fresh_candidates_and_deduplicates_by_candidate_identity() {
    let (service, repo, git) = fixture(Git {
        entries: format!(
            "{BARE}{}{}{}",
            entry("/repo/dirty", "dirty", "tip", ""),
            entry("/repo/current", "before", "tip", ""),
            entry("/repo/clean", "clean", "tip", "")
        )
        .into(),
        dirty: vec!["/repo/dirty"],
        branches: vec![branch("main", "tip"), branch("topic", "tip")],
        ..Git::default()
    });
    let plan = service.plan(PROJECT, &repo, None, &[], false).unwrap();
    assert_eq!(listed(&plan, "before").status, CleanupStatus::Selectable);
    *git.entries.lock().unwrap() = format!(
        "{BARE}{}{}{}",
        entry("/repo/dirty", "dirty", "tip", ""),
        entry("/repo/current", "after", "tip", ""),
        entry("/repo/clean", "clean", "tip", "")
    );
    let result = service
        .delete(
            PROJECT,
            &repo,
            None,
            &[],
            &[
                branch_target("main"),
                branch_target("missing"),
                branch_target("topic"),
                branch_target("topic"),
                worktree_target("/repo/dirty", Some("dirty")),
                worktree_target("/repo/current", Some("before")),
                worktree_target("/repo/current", Some("after")),
                worktree_target("/repo/clean", Some("clean")),
                worktree_target("/repo/clean", None),
            ],
        )
        .unwrap();
    use CleanupOutcome::{Deleted, Skipped};
    assert_eq!(
        delete_results(&result),
        [
            (Skipped, Some("dirty")),
            (Skipped, Some("changed")),
            (Deleted, None),
            (Skipped, Some("protected")),
            (Skipped, Some("not_found")),
            (Deleted, None)
        ]
    );
    assert_eq!(
        git.mutations(),
        ["remove /repo/clean", "delete clean", "delete topic"]
    );
}

#[test]
fn prunable_branch_requires_successful_prune_prior_to_worktree_and_branch_removals() {
    for prune_fails in [false, true] {
        let (service, repo, git) = fixture(Git {
            entries: format!(
                "{BARE}{}{}{}",
                entry("/repo/stale", "stale", "tip", "prunable missing"),
                entry("/repo/unselected", "unselected", "tip", "prunable missing"),
                entry("/repo/live", "", "tip", "")
            )
            .into(),
            branches: vec![branch("stale", "tip"), branch("unselected", "tip")],
            prune_fails,
            ..Git::default()
        });
        let result = service
            .delete(PROJECT, &repo, None, &[], &[branch_target("stale")])
            .unwrap();
        assert_eq!(
            delete_results(&result),
            [(CleanupOutcome::Skipped, Some("stale_worktree_record"))]
        );
        assert!(git.mutations().is_empty());

        let result = service
            .delete(
                PROJECT,
                &repo,
                None,
                &[],
                &[
                    branch_target("stale"),
                    worktree_target("/repo/live", None),
                    stale(),
                    stale(),
                ],
            )
            .unwrap();
        assert_eq!(
            result
                .items
                .iter()
                .map(|item| item.target.kind)
                .collect::<Vec<_>>(),
            [
                CleanupKind::StaleWorktrees,
                CleanupKind::Worktree,
                CleanupKind::Branch
            ]
        );
        if prune_fails {
            assert_eq!(
                delete_results(&result),
                [
                    (CleanupOutcome::Failed, Some("prune_failed")),
                    (CleanupOutcome::Deleted, None),
                    (CleanupOutcome::Skipped, Some("stale_worktree_record"))
                ]
            );
            assert_eq!(git.mutations(), ["prune", "remove /repo/live"]);
        } else {
            assert_eq!(
                delete_results(&result),
                [(CleanupOutcome::Deleted, None); 3]
            );
            assert_eq!(
                git.mutations(),
                ["prune", "remove /repo/live", "delete stale"]
            );
        }
    }
}

#[test]
fn worktree_remove_errors_skip_branch_deletion_and_do_not_stop_the_batch() {
    let (service, repo, git) = fixture(Git {
        entries: format!(
            "{BARE}{}{}{}",
            entry("/repo/fails", "fails", "tip", ""),
            entry("/repo/timeout", "timeout", "tip", ""),
            entry("/repo/removed", "removed", "tip", "")
        )
        .into(),
        branches: vec![branch("other", "tip")],
        remove_errors: HashMap::from([
            ("/repo/fails", git_error()),
            ("/repo/timeout", AppError::Timeout("remove".into())),
        ]),
        refuse_delete: true,
        ..Git::default()
    });
    let result = service
        .delete(
            PROJECT,
            &repo,
            None,
            &[],
            &[
                worktree_target("/repo/fails", Some("fails")),
                worktree_target("/repo/timeout", Some("timeout")),
                worktree_target("/repo/removed", Some("removed")),
                branch_target("other"),
            ],
        )
        .unwrap();
    assert_eq!(
        delete_results(&result),
        [
            (CleanupOutcome::Failed, Some("worktree_remove_failed")),
            (CleanupOutcome::Failed, Some("worktree_remove_timeout")),
            (CleanupOutcome::Failed, Some("branch_not_fully_merged")),
            (CleanupOutcome::Failed, Some("branch_not_fully_merged")),
        ]
    );
    assert_eq!(
        git.mutations(),
        [
            "remove /repo/fails",
            "remove /repo/timeout",
            "remove /repo/removed",
            "delete removed",
            "delete other"
        ]
    );
}

#[test]
fn force_delete_requires_a_matching_merged_pr_and_a_fresh_branch_tip() {
    let (service, repo, git) = fixture(Git {
        entries: format!("{BARE}{}", entry("/repo/feature", "feature", "tip", "")).into(),
        branches: ["merged", "changed", "closed", "pushed", "reused"]
            .into_iter()
            .map(|name| branch(name, "tip"))
            .collect(),
        refs: HashMap::from([
            ("refs/heads/merged", "tip"),
            ("refs/heads/changed", "new-tip"),
        ]),
        refuse_delete: true,
        ..Git::default()
    });
    let prs = json!([
        pr(1, "MERGED", "merged", "tip", false),
        pr(2, "MERGED", "changed", "tip", false),
        pr(3, "CLOSED", "closed", "tip", false),
        pr(4, "MERGED", "reused", "old", false)
    ]);
    let (github, _) = github(Ok(GhOutcome::Ok(prs.to_string())));
    let result = service
        .delete(
            PROJECT,
            &repo,
            Some(&github),
            &[],
            &["merged", "changed", "closed", "pushed", "reused"].map(branch_target),
        )
        .unwrap();
    use CleanupOutcome::{Deleted, Failed, Skipped};
    assert_eq!(
        delete_results(&result),
        [
            (Deleted, None),
            (Skipped, Some("changed")),
            (Failed, Some("branch_not_fully_merged")),
            (Failed, Some("branch_not_fully_merged")),
            (Failed, Some("branch_not_fully_merged"))
        ]
    );
    assert_eq!(
        git.mutations(),
        [
            "delete merged",
            "force merged",
            "delete changed",
            "delete closed",
            "delete pushed",
            "delete reused"
        ]
    );
    let calls = git.calls();
    let start = calls
        .iter()
        .position(|call| call == "delete merged")
        .unwrap();
    assert_eq!(
        calls[start..start + 5],
        [
            "delete merged",
            "resolve refs/heads/merged",
            "force merged",
            "delete changed",
            "resolve refs/heads/changed"
        ]
    );
}

fn bases() -> Git {
    Git {
        entries: format!(
            "{BARE}{}{}{}",
            entry("/repo/master", "master", "old-master", "locked"),
            entry("/repo/main", "main", "old-main", ""),
            entry("/repo/trunk", "trunk", "old-trunk", "")
        )
        .into(),
        default: Some("trunk"),
        branches: vec![
            tracking("main", "old-main", false),
            tracking("master", "old-master", false),
            tracking("develop", "old-develop", false),
            tracking("trunk", "old-trunk", false),
            tracking("release/1", "release", false),
        ],
        refs: HashMap::from([
            ("refs/remotes/origin/main", "new-main"),
            ("refs/remotes/origin/master", "new-master"),
            ("refs/remotes/origin/develop", "new-develop"),
            ("refs/remotes/origin/trunk", "new-trunk"),
            ("refs/remotes/origin/release/1", "new-release"),
        ]),
        distances: HashMap::from([
            ("refs/heads/main", (2, 3)),
            ("refs/heads/master", (0, 2)),
            ("refs/heads/develop", (0, 4)),
            ("refs/heads/trunk", (0, 1)),
            ("refs/heads/release/1", (0, 7)),
        ]),
        dirty: vec!["/repo/main", "/repo/trunk"],
        ancestors: vec!["old-main", "old-develop", "old-trunk"],
        ..Git::default()
    }
}

#[test]
fn lists_only_late_base_branches_and_prioritizes_divergence_over_dirty_or_locked() {
    let (service, repo, _) = fixture(bases());
    let plan = service
        .plan(PROJECT, &repo, None, &["release/*".into()], false)
        .unwrap();
    assert_eq!(
        plan.base_branches
            .iter()
            .map(|base| (base.branch.as_str(), base.state, base.selected_by_default))
            .collect::<Vec<_>>(),
        [
            ("main", BaseBranchState::Diverged, false),
            ("master", BaseBranchState::Dirty, false),
            ("develop", BaseBranchState::Updatable, true),
            ("trunk", BaseBranchState::Dirty, false)
        ]
    );
    let develop = &plan.base_branches[2];
    assert_eq!(develop.upstream, "origin/develop");
    assert_eq!(develop.behind, 4);
    assert_eq!(develop.upstream_tip, "new-develop");
    assert_eq!(develop.worktree_id, None);

    let mut git = bases();
    git.branches[0].upstream = None;
    git.branches[1].upstream_gone = true;
    git.distances.insert("refs/heads/trunk", (0, 0));
    let (service, repo, _) = fixture(git);
    let plan = service
        .plan(PROJECT, &repo, None, &["release/*".into()], false)
        .unwrap();
    assert_eq!(
        plan.base_branches
            .iter()
            .map(|base| base.branch.as_str())
            .collect::<Vec<_>>(),
        ["develop"]
    );
}

fn base_target(name: &str) -> BaseBranchUpdateTarget {
    BaseBranchUpdateTarget {
        branch: name.into(),
        tip: format!("old-{name}"),
        upstream_tip: format!("new-{name}"),
    }
}

#[test]
fn base_updates_check_fresh_tips_status_and_fast_forward_before_writing() {
    let (service, repo, git) = fixture(bases());
    let plan = service.plan(PROJECT, &repo, None, &[], false).unwrap();
    assert_eq!(plan.base_branches.len(), 4);
    let stale = BaseBranchUpdateTarget {
        upstream_tip: "stale".into(),
        ..base_target("develop")
    };
    let result = service
        .update_base_branches(
            PROJECT,
            &repo,
            &[
                base_target("missing"),
                base_target("main"),
                base_target("master"),
                stale,
            ],
        )
        .unwrap();
    assert_eq!(
        result
            .items
            .iter()
            .map(|item| (item.outcome, item.detail.as_deref()))
            .collect::<Vec<_>>(),
        [("not_found"), ("diverged"), ("dirty"), ("changed")]
            .map(|detail| (BaseBranchUpdateOutcome::Skipped, Some(detail)))
    );
    assert_eq!(
        git.calls()
            .iter()
            .filter(|call| call.as_str() == "branches")
            .count(),
        2
    );
    assert!(git.mutations().is_empty());

    let mut git = bases();
    git.dirty.clear();
    git.distances.insert("refs/heads/master", (0, 0));
    git.distances.insert("refs/heads/main", (0, 3));
    git.ancestors.retain(|&tip| tip != "old-main");
    let (service, repo, git) = fixture(git);
    let result = service
        .update_base_branches(
            PROJECT,
            &repo,
            &["main", "master", "trunk", "develop"].map(base_target),
        )
        .unwrap();
    use BaseBranchUpdateOutcome::{Failed, Skipped, Updated};
    assert_eq!(
        result
            .items
            .iter()
            .map(|item| (item.outcome, item.detail.as_deref()))
            .collect::<Vec<_>>(),
        [
            (Failed, Some("update_failed")),
            (Skipped, Some("up_to_date")),
            (Updated, None),
            (Updated, None)
        ]
    );
    assert_eq!(
        git.mutations(),
        [
            "ff /repo/trunk new-trunk",
            "ref develop new-develop old-develop"
        ]
    );
    for (name, write) in [
        ("trunk", "ff /repo/trunk new-trunk"),
        ("develop", "ref develop new-develop old-develop"),
    ] {
        let calls = git.calls();
        let index = calls.iter().position(|call| call == write).unwrap();
        assert_eq!(calls[index - 1], format!("ancestor old-{name} new-{name}"));
    }
}

#[test]
fn a_missing_default_tracking_ref_does_not_hide_cleanup_candidates() {
    let (service, repo, git) = fixture(Git {
        default: Some("main"),
        branches: vec![branch("main", BASE), branch("topic", "tip")],
        unreachable: vec!["tip"],
        ..Git::default()
    });
    let plan = service.plan(PROJECT, &repo, None, &[], false).unwrap();
    assert_eq!(listed(&plan, "main").status, CleanupStatus::Protected);
    assert_eq!(listed(&plan, "topic").blocked_by, [CleanupBlock::Unpushed]);
    assert!(git
        .calls()
        .contains(&"resolve refs/remotes/origin/main".into()));
    assert!(git.calls().contains(&"count tip -".into()));
    assert!(!git.calls().iter().any(|call| call.starts_with("ancestor")));
}
