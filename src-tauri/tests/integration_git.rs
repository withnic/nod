mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nod_core::features::cleanup::model::{
    BaseBranchState, BaseBranchUpdateOutcome, BaseBranchUpdateTarget, CleanupBlock,
    CleanupFetchOutcome, CleanupGithubStatus, CleanupItem, CleanupKind, CleanupOutcome,
    CleanupPlan, CleanupReason, CleanupStatus, CleanupTarget, DeleteBranchOutcome,
};
use nod_core::features::cleanup::port::CleanupGitPort;
use nod_core::features::diff::model::{
    DiffFileSummary, DiffScopeType, FileStatus, MAX_FILE_TEXT_BYTES, WORKTREE_TARGET_REF,
};
use nod_core::features::root::model::RootOpenTarget;
use nod_core::features::search::model::{SearchMode, SearchQuery};
use nod_core::features::terminal::model::TerminalTargetKind;
use nod_core::shared::hash::sha256_hex;
use nod_core::AppError;
use nod_lib::app::NodService;
use nod_lib::infra::editor_launcher::EditorLauncher;
use nod_lib::infra::git_runner::GitRunner;
use nod_lib::infra::path_guard::normalize_path;
use nod_lib::infra::viewed_repo::ViewedRepo;
use support::GitFixture;

fn start(fixture: &GitFixture, path: &Path) -> NodService {
    fixture.service(path, Arc::new(EditorLauncher))
}

struct CleanupFixture {
    git: GitFixture,
    bare: PathBuf,
    main: PathBuf,
    remote: PathBuf,
    initial: String,
}

fn cleanup_fixture() -> CleanupFixture {
    let git = GitFixture::new();
    let bare = git.init(true);
    git.git(&bare, &["config", "--local", "core.autocrlf", "false"]);
    let tree = git.git(
        &bare,
        &[
            "hash-object",
            "-w",
            "-t",
            "tree",
            "--",
            git.path().join("gitconfig").to_str().unwrap(),
        ],
    );
    let empty = git.git(&bare, &["commit-tree", &tree, "-m", "Empty"]);
    git.git(&bare, &["update-ref", "refs/heads/main", &empty]);
    git.git(&bare, &["worktree", "add", "--", "../main", "main"]);
    let main = git.path().join("main");
    fs::write(main.join(".gitignore"), "build/\n").unwrap();
    fs::write(main.join("shared.txt"), "initial\n").unwrap();
    git.git(&main, &["add", "--", "."]);
    git.git(&main, &["commit", "-m", "Initial files"]);
    let initial = git.git(&main, &["rev-parse", "HEAD"]);
    let remote = git.path().join("remote.git");
    git.git(
        git.path(),
        &[
            "init",
            "--bare",
            "-b",
            "main",
            "--object-format=sha1",
            "remote.git",
        ],
    );
    CleanupFixture {
        git,
        bare,
        main,
        remote,
        initial,
    }
}

impl CleanupFixture {
    fn add_worktree(&self, branch: &str, relative_path: &str) -> PathBuf {
        self.git.git(
            &self.bare,
            &[
                "worktree",
                "add",
                "-b",
                branch,
                "--",
                &format!("../{relative_path}"),
                "refs/heads/main",
            ],
        );
        self.git.path().join(relative_path)
    }

    fn start(&self) -> (NodService, String) {
        let service = start(&self.git, self.git.path());
        let mut settings = service.get_app_settings().unwrap();
        settings.github.enabled = false;
        settings.worktree_cleanup.protected_branches = vec!["release/*".into()];
        service.save_app_settings(settings).unwrap();
        let project_id = service.get_workspace_context("main").unwrap().projects[0]
            .id
            .clone();
        (service, project_id)
    }
}

const CLEANUP_HOOKS: [&str; 3] = ["reference-transaction", "post-checkout", "post-merge"];

fn install_cleanup_hooks(fixture: &CleanupFixture) -> PathBuf {
    let hooks = fixture.git.path().join("cleanup hooks");
    fs::create_dir(&hooks).unwrap();
    for name in CLEANUP_HOOKS {
        let hook = hooks.join(name);
        fs::write(&hook, b"#!/bin/sh\necho invoked >> \"$0-ran\"\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    fixture.git.git(
        &fixture.bare,
        &[
            "config",
            "--local",
            "core.hooksPath",
            hooks.to_str().unwrap(),
        ],
    );
    hooks
}

fn assert_cleanup_hooks_never_ran(hooks: &Path) {
    for name in CLEANUP_HOOKS {
        assert!(!hooks.join(format!("{name}-ran")).exists(), "{name} ran");
    }
}

fn cleanup_branch<'a>(plan: &'a CleanupPlan, branch: &str) -> &'a CleanupItem {
    plan.items
        .iter()
        .find(|item| item.branch.as_deref() == Some(branch))
        .unwrap()
}

fn cleanup_target(item: &CleanupItem) -> CleanupTarget {
    CleanupTarget {
        kind: item.kind,
        worktree_id: item.worktree_id.clone(),
        branch: item.branch.clone(),
    }
}

#[test]
fn cleanup_classifies_and_removes_only_selected_safe_items() {
    let fixture = cleanup_fixture();
    let CleanupFixture {
        git,
        bare,
        main,
        initial,
        ..
    } = &fixture;
    let merged = fixture.add_worktree("merged", "merged worktree");
    let fresh = fixture.add_worktree("fresh", "fresh");
    let dirty = fixture.add_worktree("dirty", "dirty");
    let stale = fixture.add_worktree("stale", "stale");
    git.git(bare, &["branch", "release/one", initial]);
    fs::write(dirty.join("untracked.txt"), "dirty\n").unwrap();
    for name in [".git", ".gitignore", "shared.txt"] {
        fs::remove_file(stale.join(name)).unwrap();
    }
    fs::remove_dir(&stale).unwrap();
    git.git(&merged, &["commit", "--allow-empty", "-m", "Topic"]);
    let merged_tip = git.git(&merged, &["rev-parse", "HEAD"]);
    git.git(
        main,
        &["merge", "--no-ff", "--no-edit", "refs/heads/merged"],
    );
    git.git(main, &["commit", "--allow-empty", "-m", "Advance main"]);
    let tree = git.git(bare, &["rev-parse", "refs/heads/main^{tree}"]);
    let unpushed = git.git(
        bare,
        &["commit-tree", &tree, "-p", initial, "-m", "Unpushed"],
    );
    git.git(bare, &["update-ref", "refs/heads/unpushed", &unpushed]);
    fs::create_dir(merged.join("build")).unwrap();
    fs::write(merged.join("build/artifact"), "ignored\n").unwrap();

    let runner = GitRunner::new(bare);
    assert_eq!(
        runner
            .first_parent_boundary(initial, "refs/heads/main")
            .unwrap(),
        Some(initial.clone())
    );
    assert!(runner
        .first_parent_boundary(&merged_tip, "refs/heads/main")
        .unwrap()
        .is_some_and(|boundary| boundary != merged_tip));
    assert_eq!(
        runner
            .first_parent_boundary("refs/heads/main", "refs/heads/main")
            .unwrap(),
        None
    );
    assert_eq!(
        runner.delete_branch("unpushed", false).unwrap(),
        DeleteBranchOutcome::NotFullyMerged
    );

    let hooks = install_cleanup_hooks(&fixture);
    // Positive control: Git can actually run all three hooks in this fixture.
    let hooks_config = format!("core.hooksPath={}", hooks.display());
    git.git(
        bare,
        &[
            "-c",
            &hooks_config,
            "worktree",
            "add",
            "--detach",
            "--",
            "../hook-probe",
            initial,
        ],
    );
    let probe = git.path().join("hook-probe");
    git.git(
        &probe,
        &["-c", &hooks_config, "merge", "--ff-only", "refs/heads/main"],
    );
    for name in CLEANUP_HOOKS {
        let marker = hooks.join(format!("{name}-ran"));
        assert!(
            marker.is_file(),
            "{name} did not run in the positive control"
        );
        fs::remove_file(marker).unwrap();
    }
    git.git(bare, &["worktree", "remove", "--", probe.to_str().unwrap()]);

    let (service, project) = fixture.start();
    let plan = service
        .list_cleanup_candidates("main", &project, false)
        .unwrap();
    assert_eq!(plan.github, CleanupGithubStatus::Disabled);
    let branch = |name| cleanup_branch(&plan, name);
    assert_eq!(branch("merged").kind, CleanupKind::Worktree);
    assert_eq!(branch("merged").reasons, [CleanupReason::Merged]);
    assert!(branch("merged").selected_by_default);
    assert_eq!(branch("fresh").status, CleanupStatus::Selectable);
    assert!(!branch("fresh").reasons.contains(&CleanupReason::Merged));
    assert!(!branch("fresh").selected_by_default);
    for (name, reason) in [
        ("dirty", CleanupBlock::Dirty),
        ("unpushed", CleanupBlock::Unpushed),
    ] {
        assert_eq!(branch(name).status, CleanupStatus::Blocked);
        assert_eq!(branch(name).blocked_by, [reason]);
    }
    for name in ["main", "release/one"] {
        assert_eq!(branch(name).status, CleanupStatus::Protected);
        assert!(!branch(name).selected_by_default);
    }
    assert_eq!(branch("stale").kind, CleanupKind::Branch);
    let stale_item = plan
        .items
        .iter()
        .find(|item| item.kind == CleanupKind::StaleWorktrees)
        .unwrap();
    assert_eq!(stale_item.stale_count, 1);
    assert_eq!(stale_item.reasons, [CleanupReason::Prunable]);
    assert!(stale_item.selected_by_default);

    let mut targets: Vec<_> = ["merged", "dirty", "unpushed", "release/one", "stale"]
        .into_iter()
        .map(|name| cleanup_target(branch(name)))
        .collect();
    targets.push(cleanup_target(stale_item));
    let result = service
        .delete_cleanup_items("main", &project, &targets)
        .unwrap();
    assert_eq!(result.items[0].target.kind, CleanupKind::StaleWorktrees);
    assert_eq!(result.items[0].outcome, CleanupOutcome::Deleted);
    for item in &result.items[1..] {
        let (outcome, detail) = match item.target.branch.as_deref().unwrap() {
            "merged" | "stale" => (CleanupOutcome::Deleted, None),
            "dirty" => (CleanupOutcome::Skipped, Some("dirty")),
            "unpushed" => (CleanupOutcome::Skipped, Some("unpushed")),
            "release/one" => (CleanupOutcome::Skipped, Some("protected")),
            branch => panic!("unexpected branch {branch}"),
        };
        assert_eq!((item.outcome, item.detail.as_deref()), (outcome, detail));
    }
    assert!(!merged.exists());
    assert!(fresh.is_dir());
    assert!(dirty.join("untracked.txt").is_file());
    let branches = runner.local_branch_refs().unwrap();
    assert_eq!(
        branches
            .iter()
            .map(|branch| branch.name.as_str())
            .collect::<Vec<_>>(),
        ["dirty", "fresh", "main", "release/one", "unpushed"]
    );
    let records = git.git(bare, &["worktree", "list", "--porcelain"]);
    assert!(!records.contains("/stale"), "{records}");
    assert_cleanup_hooks_never_ran(&hooks);
}

#[test]
fn cleanup_fetches_prunes_and_updates_base_branches_before_deleting() {
    let fixture = cleanup_fixture();
    let CleanupFixture {
        git,
        bare,
        main,
        remote,
        initial,
    } = &fixture;
    git.git(bare, &["branch", "master", initial]);
    let tree = git.git(bare, &["rev-parse", "refs/heads/main^{tree}"]);
    let ahead = git.git(bare, &["commit-tree", &tree, "-p", initial, "-m", "Ahead"]);
    git.git(bare, &["branch", "develop", &ahead]);

    let feature = fixture.add_worktree("feature", "feature");
    fs::write(feature.join("shared.txt"), "remote change\n").unwrap();
    git.git(&feature, &["commit", "-am", "Feature"]);
    git.git(
        bare,
        &["worktree", "remove", "--", feature.to_str().unwrap()],
    );
    git.git(
        remote,
        &[
            "fetch",
            "--",
            bare.to_str().unwrap(),
            "refs/heads/main:refs/heads/main",
            "refs/heads/feature:refs/heads/feature",
        ],
    );
    git.git(bare, &["remote", "add", "origin", remote.to_str().unwrap()]);
    git.git(bare, &["fetch", "--", "origin"]);
    for (branch, upstream) in [
        ("main", "main"),
        ("master", "main"),
        ("develop", "main"),
        ("feature", "feature"),
    ] {
        git.git(
            bare,
            &[
                "branch",
                &format!("--set-upstream-to=origin/{upstream}"),
                "--",
                branch,
            ],
        );
    }
    git.git(
        bare,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );

    let publisher = git.path().join("publisher");
    git.git(remote, &["worktree", "add", "--", "../publisher", "main"]);
    git.git(
        &publisher,
        &["merge", "--no-ff", "--no-edit", "refs/heads/feature"],
    );
    let updated = git.git(&publisher, &["rev-parse", "HEAD"]);
    git.git(remote, &["update-ref", "-d", "refs/heads/feature"]);

    let hooks = install_cleanup_hooks(&fixture);
    let (service, project) = fixture.start();
    let plan = service
        .list_cleanup_candidates("main", &project, true)
        .unwrap();
    assert_eq!(plan.fetch, Some(CleanupFetchOutcome::Ok));
    let feature = cleanup_branch(&plan, "feature");
    assert_eq!(feature.status, CleanupStatus::Selectable);
    assert!(feature.reasons.contains(&CleanupReason::UpstreamGone));
    assert!(feature.reasons.contains(&CleanupReason::Merged));
    assert!(feature.selected_by_default);
    let runner = GitRunner::new(bare);
    assert_eq!(
        runner.rev_parse("refs/remotes/origin/feature").unwrap(),
        None
    );
    assert_eq!(
        runner.rev_parse("refs/heads/main").unwrap().as_ref(),
        Some(initial)
    );

    let target = cleanup_target(feature);
    let result = service
        .delete_cleanup_items("main", &project, std::slice::from_ref(&target))
        .unwrap();
    assert_eq!(result.items[0].outcome, CleanupOutcome::Failed);
    assert_eq!(
        result.items[0].detail.as_deref(),
        Some("branch_not_fully_merged")
    );
    assert_eq!(
        runner.rev_parse("refs/heads/feature").unwrap().as_deref(),
        Some(feature.head_sha.as_str())
    );

    let targets: Vec<_> = ["main", "master", "develop"]
        .into_iter()
        .map(|branch| {
            let status = plan
                .base_branches
                .iter()
                .find(|base| base.branch == branch)
                .unwrap();
            assert_eq!(status.worktree_id.is_some(), branch == "main");
            assert_eq!(
                status.state,
                if branch == "develop" {
                    BaseBranchState::Diverged
                } else {
                    BaseBranchState::Updatable
                }
            );
            BaseBranchUpdateTarget {
                branch: branch.into(),
                tip: status.tip.clone(),
                upstream_tip: status.upstream_tip.clone(),
            }
        })
        .collect();
    let result = service
        .update_base_branches("main", &project, &targets)
        .unwrap();
    assert_eq!(result.items[0].outcome, BaseBranchUpdateOutcome::Updated);
    assert_eq!(result.items[1].outcome, BaseBranchUpdateOutcome::Updated);
    assert_eq!(result.items[2].outcome, BaseBranchUpdateOutcome::Skipped);
    assert_eq!(result.items[2].detail.as_deref(), Some("diverged"));
    for branch in ["main", "master"] {
        assert_eq!(
            runner
                .rev_parse(&format!("refs/heads/{branch}"))
                .unwrap()
                .as_ref(),
            Some(&updated)
        );
    }
    assert_eq!(git.git(main, &["status", "--porcelain"]), "");
    assert_eq!(
        fs::read(main.join("shared.txt")).unwrap(),
        b"remote change\n"
    );
    assert_eq!(runner.rev_parse("refs/heads/develop").unwrap(), Some(ahead));
    let result = service
        .delete_cleanup_items("main", &project, &[target])
        .unwrap();
    assert_eq!(result.items[0].outcome, CleanupOutcome::Deleted);
    assert_eq!(runner.rev_parse("refs/heads/feature").unwrap(), None);
    assert_cleanup_hooks_never_ran(&hooks);
}

fn changes(service: &NodService, id: &str) -> Vec<DiffFileSummary> {
    service
        .list_worktree_diff("main", id, DiffScopeType::Uncommitted, None, None)
        .unwrap()
}

#[test]
fn empty_normal_repository_combines_staged_and_untracked() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fs::create_dir(repo.join(".bare")).unwrap();
    fs::write(repo.join("staged.txt"), "staged\n").unwrap();
    fixture.git(&repo, &["add", "staged.txt"]);
    fs::write(repo.join("untracked.txt"), "untracked\n").unwrap();

    let service = start(&fixture, &repo);
    let context = service.get_repo_context("main").unwrap();
    assert!(!context.is_bare);
    assert_eq!(context.root_dir, normalize_path(&repo).unwrap());
    assert_eq!(
        context.bare_dir,
        normalize_path(&repo.join(".git")).unwrap()
    );
    let [wt] = context.worktrees.as_slice() else {
        panic!("expected one worktree")
    };
    assert!(wt.head_sha.is_empty());
    assert_eq!(wt.dirty_count, 2);
    assert!(service
        .list_worktree_commits("main", &wt.id)
        .unwrap()
        .is_empty());
    let results = changes(&service, &wt.id);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].status, FileStatus::A);
    assert_eq!(results[1].status, FileStatus::Untracked);
    for (path, text) in [("staged.txt", "staged\n"), ("untracked.txt", "untracked\n")] {
        let detail = service
            .get_diff_file_detail("main", &wt.id, path, DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert_eq!(detail.target_ref, WORKTREE_TARGET_REF);
        assert_eq!(detail.new_content.as_deref(), Some(text));
        assert!(detail.unified_diff.contains(&format!("+{text}")));
    }
    assert!(matches!(
        service.list_worktree_tree("main", "missing", None),
        Err(AppError::NotFound(_))
    ));
}

#[test]
fn startup_requires_a_valid_repository_even_with_a_bare_named_directory() {
    let fixture = GitFixture::new();
    let start = || {
        NodService::with_dependencies(
            fixture.path(),
            &fixture.path().join("state"),
            Arc::new(nod_core::shared::clock::FakeClock::new(1_700_000_000)),
            Arc::new(EditorLauncher),
        )
    };

    assert!(matches!(start(), Err(AppError::NotFound(_))));
    fs::create_dir(fixture.path().join(".bare")).unwrap();
    assert!(matches!(start(), Err(AppError::NotFound(_))));
}

#[test]
fn startup_rejects_a_regular_file_as_the_repository_path() {
    let fixture = GitFixture::new();
    let path = fixture.path().join("gitconfig");
    let result = NodService::with_dependencies(
        &path,
        &fixture.path().join("state"),
        Arc::new(nod_core::shared::clock::FakeClock::new(1_700_000_000)),
        Arc::new(EditorLauncher),
    );
    assert!(matches!(result, Err(AppError::InvalidInput(_))));
}

#[test]
fn discovers_bare_worktrees_and_refreshes_context() {
    let fixture = GitFixture::new();
    let bare = fixture.init(true);
    // Seed the empty bare repository locally without remotes or network I/O.
    let tree = fixture.git(
        &bare,
        &[
            "hash-object",
            "-w",
            "-t",
            "tree",
            "--",
            fixture.path().join("gitconfig").to_str().unwrap(),
        ],
    );
    let commit = fixture.git(&bare, &["commit-tree", &tree, "-m", "Initial"]);
    fixture.git(&bare, &["update-ref", "refs/heads/main", &commit]);
    fixture.git(&bare, &["worktree", "add", "../main", "main"]);
    fixture.git(
        &bare,
        &["worktree", "add", "-b", "review", "../review", "main"],
    );

    fs::write(fixture.path().join(".git"), "gitdir: ./.bare\n").unwrap();
    fs::write(fixture.path().join("AGENTS.md"), "# Project instructions\n").unwrap();

    let service = start(&fixture, fixture.path());
    let context = service.get_repo_context("main").unwrap();
    assert!(context.is_bare);
    assert_eq!(context.root_dir, normalize_path(fixture.path()).unwrap());
    assert_eq!(context.bare_dir, normalize_path(&bare).unwrap());
    assert_eq!(context.default_branch, "main");
    assert_eq!(context.worktrees.len(), 2);
    assert!(context
        .worktrees
        .iter()
        .all(|wt| wt.head_sha == commit && wt.base_commit_sha == commit));
    assert!(context
        .worktrees
        .iter()
        .all(|wt| wt.dirty_count == 0 && wt.viewed_count == 0));
    assert!(context
        .worktrees
        .iter()
        .any(|wt| wt.branch == "main" && wt.is_main));
    assert!(context
        .worktrees
        .iter()
        .any(|wt| wt.branch == "review" && !wt.is_main));

    fs::create_dir(fixture.path().join("review/src")).unwrap();
    fs::write(
        fixture.path().join("review/src/example.txt"),
        "linked worktree\n",
    )
    .unwrap();
    let project_id = &service.get_workspace_context("main").unwrap().projects[0].id;
    let root = service.list_project_tree("main", project_id, None).unwrap();
    assert!(root
        .iter()
        .all(|entry| !matches!(entry.name.as_str(), ".git" | ".bare")));
    assert_eq!(
        root.iter()
            .filter_map(|entry| entry.worktree.as_ref().map(|wt| (entry, wt)))
            .map(|(entry, wt)| (entry.path.as_str(), wt.branch.as_str()))
            .collect::<Vec<_>>(),
        [("main", "main"), ("review", "review")]
    );
    for entry in root.iter().filter(|entry| entry.worktree.is_some()) {
        let worktree = entry.worktree.as_ref().unwrap();
        assert!(
            entry.is_dir
                && context
                    .worktrees
                    .iter()
                    .any(|wt| wt.id == worktree.worktree_id)
        );
    }
    let instructions = service
        .read_project_file("main", project_id, "AGENTS.md")
        .unwrap();
    assert_eq!(instructions.content, "# Project instructions\n");
    assert_eq!(instructions.language, "markdown");
    assert!(instructions.worktree_id.is_empty());
    for path in [
        "..",
        "review/../AGENTS.md",
        "/AGENTS.md",
        "C:/AGENTS.md",
        ".git",
        ".bare",
        "review/.git",
    ] {
        assert!(
            matches!(
                service.list_project_tree("main", project_id, Some(path)),
                Err(AppError::PathOutOfBounds(_))
            ),
            "{path}"
        );
        assert!(
            matches!(
                service.read_project_file("main", project_id, path),
                Err(AppError::PathOutOfBounds(_))
            ),
            "{path}"
        );
    }
    assert!(matches!(
        service.list_project_tree("main", project_id, Some("review/src")),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        service.read_project_file("main", project_id, "review/src/example.txt"),
        Err(AppError::InvalidInput(_))
    ));
    #[cfg(windows)]
    assert!(matches!(
        service.read_project_file("main", project_id, "REVIEW/src/example.txt"),
        Err(AppError::PathOutOfBounds(_) | AppError::NotFound(_))
    ));
    assert!(matches!(
        service.list_project_tree("main", "unknown", None),
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        service.read_project_file("main", "unknown", "AGENTS.md"),
        Err(AppError::NotFound(_))
    ));

    fixture.git(&bare, &["worktree", "add", "-b", "late", "../late", "main"]);
    let current = service.get_repo_context("main").unwrap();
    assert_eq!(current.worktrees.len(), 3);
    assert!(current.worktrees.iter().any(|wt| wt.name == "late"));
    let linked = start(&fixture, &fixture.path().join("review"))
        .get_repo_context("main")
        .unwrap();
    assert_eq!(linked, current);
}

/// Creates a file symlink; `false` where the platform refuses it
/// (Windows without Developer Mode or privileges).
fn try_symlink_file(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
}

fn first_project_id(service: &NodService) -> String {
    let context = service.get_workspace_context("main").unwrap();
    context.projects[0].id.clone()
}

#[test]
fn repository_root_summarises_and_reads_allow_listed_markdown_in_bare_layout() {
    let fixture = GitFixture::new();
    let bare = fixture.init(true);
    let tree = fixture.git(
        &bare,
        &[
            "hash-object",
            "-w",
            "-t",
            "tree",
            "--",
            fixture.path().join("gitconfig").to_str().unwrap(),
        ],
    );
    let commit = fixture.git(&bare, &["commit-tree", &tree, "-m", "Initial"]);
    fixture.git(&bare, &["update-ref", "refs/heads/main", &commit]);
    fixture.git(&bare, &["worktree", "add", "../main", "main"]);
    let root = fixture.path();
    fs::write(root.join(".git"), "gitdir: ./.bare\n").unwrap();
    fs::write(root.join("STATUS.md"), "# Status\n").unwrap();
    fs::create_dir(root.join("HANDOFF.md")).unwrap();
    fs::write(root.join("BASE.md"), b"\0\x01binary").unwrap();
    let large = vec![b'a'; MAX_FILE_TEXT_BYTES + 10];
    fs::write(root.join("AGENTS.md"), large).unwrap();
    fs::write(root.join("README.md"), "not allowed\n").unwrap();
    fs::write(
        root.join(".reifu.jsonc"),
        "// reifu\n{\n  \"mode\": \"root\",\n}\n",
    )
    .unwrap();
    fs::write(root.join("main").join("STATUS.md"), "worktree\n").unwrap();

    let service = start(&fixture, root);
    let id = first_project_id(&service);
    let summary = service.root_workspace_summary("main", &id).unwrap();
    assert_eq!(summary.root_dir, normalize_path(root).unwrap());
    assert!(summary.is_bare_parent);
    assert!(summary.has_reifu_root);
    assert!(summary.has_status_md);
    assert!(!summary.has_handoff_md);
    let listed = ["STATUS.md", "BASE.md", "AGENTS.md"];
    assert_eq!(summary.markdown_files, listed);

    let read = |name| service.read_root_markdown("main", &id, name);
    let status = read("STATUS.md").unwrap();
    assert_eq!(status.content, "# Status\n");
    assert_eq!(status.worktree_id, "");
    assert_eq!(status.path, "STATUS.md");
    let agents = read("AGENTS.md").unwrap();
    assert!(agents.truncated);
    assert_eq!(agents.content.len(), MAX_FILE_TEXT_BYTES);
    assert_eq!(agents.size_bytes, (MAX_FILE_TEXT_BYTES + 10) as u64);
    let base = read("BASE.md").unwrap();
    assert!(base.is_binary && base.content.is_empty());
    assert!(matches!(read("HANDOFF.md"), Err(AppError::InvalidInput(_))));
    for bad in [
        "status.md",
        "../STATUS.md",
        "main/STATUS.md",
        "README.md",
        "",
    ] {
        assert!(
            matches!(read(bad), Err(AppError::InvalidInput(_))),
            "{bad:?}"
        );
    }

    assert_eq!(
        service
            .terminal_cwd("main", TerminalTargetKind::RepositoryRoot, &id)
            .unwrap(),
        dunce::canonicalize(root).unwrap()
    );
    let unknown = "0000000000000000";
    assert!(matches!(
        service.terminal_cwd("main", TerminalTargetKind::RepositoryRoot, unknown),
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        service.root_workspace_summary("main", "0000000000000000"),
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        service.read_root_markdown("main", "0000000000000000", "STATUS.md"),
        Err(AppError::NotFound(_))
    ));
    for target in [
        RootOpenTarget::FileManager,
        RootOpenTarget::Editor(nod_core::features::editor::model::ExternalEditor::Code),
    ] {
        assert!(matches!(
            service.open_repository_root("main", "0000000000000000", target),
            Err(AppError::NotFound(_))
        ));
    }

    // A STATUS.md link pointing outside root_dir is neither listed nor read.
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.md");
    fs::write(&secret, "secret\n").unwrap();
    fs::remove_file(root.join("STATUS.md")).unwrap();
    if try_symlink_file(&secret, &root.join("STATUS.md")) {
        let summary = service.root_workspace_summary("main", &id).unwrap();
        assert_eq!(summary.markdown_files, ["BASE.md", "AGENTS.md"]);
        assert!(!summary.has_status_md);
        assert!(matches!(
            service.read_root_markdown("main", &id, "STATUS.md"),
            Err(AppError::PathOutOfBounds(_))
        ));
        fs::remove_file(root.join("STATUS.md")).unwrap();
    }

    // A folder named STATUS.md is neither listed nor read (runs on every OS).
    fs::create_dir(root.join("STATUS.md")).unwrap();
    let summary = service.root_workspace_summary("main", &id).unwrap();
    assert_eq!(summary.markdown_files, ["BASE.md", "AGENTS.md"]);
    assert!(!summary.has_status_md);
    assert!(matches!(
        service.read_root_markdown("main", &id, "STATUS.md"),
        Err(AppError::InvalidInput(_))
    ));
}

/// Removes CSI escape sequences (cursor moves, colours) that ConPTY or the
/// shell may insert between the characters of a printed line.
fn strip_csi(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == 0x1b && bytes.get(index + 1) == Some(&b'[') {
            index += 2;
            while index < bytes.len() && !(0x40..=0x7e).contains(&bytes[index]) {
                index += 1;
            }
            index += 1;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn repository_root_terminal_starts_in_root_dir() {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use nod_lib::infra::pty_manager::PtyManager;
    use portable_pty::CommandBuilder;

    let fixture = GitFixture::new();
    let bare = fixture.init(true);
    let tree = fixture.git(
        &bare,
        &[
            "hash-object",
            "-w",
            "-t",
            "tree",
            "--",
            fixture.path().join("gitconfig").to_str().unwrap(),
        ],
    );
    let commit = fixture.git(&bare, &["commit-tree", &tree, "-m", "Initial"]);
    fixture.git(&bare, &["update-ref", "refs/heads/main", &commit]);
    fixture.git(&bare, &["worktree", "add", "../main", "main"]);
    let root = fixture.path();
    fs::write(root.join(".git"), "gitdir: ./.bare\n").unwrap();

    let service = start(&fixture, root);
    let id = first_project_id(&service);
    let cwd = service
        .terminal_cwd("main", TerminalTargetKind::RepositoryRoot, &id)
        .unwrap();

    let mut shell = CommandBuilder::new(if cfg!(windows) {
        "powershell.exe"
    } else {
        "/bin/sh"
    });
    if cfg!(windows) {
        shell.args(["-NoLogo", "-NoProfile"]);
    }
    shell.env_remove("ENV");
    let manager = PtyManager::with_shell_override(shell);
    let (output, chunks) = mpsc::channel();
    let pty = manager
        .spawn(
            "main",
            &cwd,
            1000,
            24,
            move |_, data| {
                let _ = output.send(data);
            },
            |_| {},
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut seen = Vec::new();
    let receive = |seen: &mut Vec<u8>| {
        let chunk = chunks
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|err| panic!("{err}: {}", String::from_utf8_lossy(seen)));
        seen.extend(chunk);
    };
    if cfg!(windows) {
        // Answer ConPTY's cursor reports until PowerShell shows its prompt.
        let mut scanned = 0;
        while !seen.windows(3).any(|part| part == b"PS ") {
            receive(&mut seen);
            while let Some(offset) = seen[scanned..]
                .windows(4)
                .position(|part| part == b"\x1b[6n")
            {
                manager.write("main", &pty, b"\x1b[1;1R").unwrap();
                scanned += offset + 4;
            }
            scanned = scanned.max(seen.len().saturating_sub(3));
        }
    }
    // The marker is assembled by the shell, so the echoed input never
    // contains `nod_cwd=`.
    let command: &[u8] = if cfg!(windows) {
        b"Write-Output ('nod_cwd' + '=' + (Get-Location).Path + '|')\r"
    } else {
        b"printf '%s=%s|\\n' nod_cwd \"$(pwd -P)\"\n"
    };
    manager.write("main", &pty, command).unwrap();
    let printed = loop {
        let text = strip_csi(&seen);
        if let Some(start) = text.find("nod_cwd=") {
            let rest = &text[start + "nod_cwd=".len()..];
            if let Some(end) = rest.find('|') {
                break rest[..end].trim().to_owned();
            }
        }
        receive(&mut seen);
    };
    manager.close("main", &pty, 0).unwrap();

    let expected = dunce::canonicalize(root).unwrap();
    assert_eq!(cwd, expected);
    assert_eq!(
        dunce::canonicalize(&printed).unwrap_or_else(|err| panic!("{err}: {printed:?}")),
        expected
    );
}

#[test]
fn repository_root_of_a_regular_repository_is_its_worktree() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fs::write(repo.join("AGENTS.md"), "# Agents\n").unwrap();
    fs::write(repo.join(".reifu.jsonc"), "{\"mode\": 1}").unwrap();

    let service = start(&fixture, &repo);
    let id = first_project_id(&service);
    let summary = service.root_workspace_summary("main", &id).unwrap();
    assert!(!summary.is_bare_parent);
    assert!(!summary.has_reifu_root);
    assert_eq!(summary.markdown_files, ["AGENTS.md"]);
    assert_eq!(
        service
            .read_root_markdown("main", &id, "AGENTS.md")
            .unwrap()
            .content,
        "# Agents\n"
    );
    let context = service.get_repo_context("main").unwrap();
    let worktree = &context.worktrees[0];
    assert_eq!(
        service
            .terminal_cwd("main", TerminalTargetKind::RepositoryRoot, &id)
            .unwrap(),
        service
            .terminal_cwd("main", TerminalTargetKind::Worktree, &worktree.id)
            .unwrap()
    );
}

#[test]
fn normal_project_tree_represents_the_root_worktree_as_one_entry() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fs::write(repo.join("README.md"), "worktree file").unwrap();
    let service = start(&fixture, &repo);
    let workspace = service.get_workspace_context("main").unwrap();
    let project = &workspace.projects[0];
    let entries = service
        .list_project_tree("main", &project.id, None)
        .unwrap();
    let [root] = entries.as_slice() else {
        panic!("expected the root worktree as the only entry");
    };
    assert_eq!(root.name, "repo");
    assert!(root.path.is_empty() && root.is_dir);
    assert_eq!(
        root.worktree.as_ref().unwrap().worktree_id,
        project.repo.worktrees[0].id
    );
    assert!(matches!(
        service.read_project_file("main", &project.id, "README.md"),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        service.list_project_tree("main", &project.id, Some("src")),
        Err(AppError::InvalidInput(_))
    ));
}

#[test]
fn lists_and_reads_all_diff_scopes_including_renames_and_conflicts() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    for path in ["conflict.txt", "old name.txt", "staged.txt", "unstaged.txt"] {
        fs::write(repo.join(path), format!("baseline {path}\n")).unwrap();
    }
    fixture.git(&repo, &["add", "."]);
    fixture.git(&repo, &["commit", "-m", "baseline"]);
    let from = fixture.git(&repo, &["rev-parse", "HEAD"]);
    fixture.git(&repo, &["tag", "from"]);

    fixture.git(&repo, &["switch", "-c", "side"]);
    fs::write(repo.join("conflict.txt"), "side\n").unwrap();
    fixture.git(&repo, &["commit", "-am", "side"]);
    fixture.git(&repo, &["switch", "main"]);
    fs::write(repo.join("conflict.txt"), "main\n").unwrap();
    fixture.git(&repo, &["commit", "-am", "main"]);
    let to = fixture.git(&repo, &["rev-parse", "HEAD"]);
    fixture.git(&repo, &["tag", "to"]);
    assert_eq!(
        fixture.run(&repo, &["merge", "side"]).status.code(),
        Some(1)
    );
    assert!(fixture
        .git(&repo, &["status", "--porcelain=v1"])
        .contains("UU conflict.txt"));

    fixture.git(&repo, &["mv", "old name.txt", "new name.txt"]);
    fs::write(repo.join("staged.txt"), "index\n").unwrap();
    fixture.git(&repo, &["add", "staged.txt"]);
    fs::write(repo.join("unstaged.txt"), "worktree\n").unwrap();
    fs::create_dir_all(repo.join("untracked_dir/sub")).unwrap();
    fs::write(repo.join("untracked_dir/sub/file.txt"), "nested\n").unwrap();

    let service = start(&fixture, &repo);
    let id = &service.get_repo_context("main").unwrap().worktrees[0].id;
    let results = changes(&service, id);
    let expected = [
        ("conflict.txt", FileStatus::U, "<<<<<<< HEAD"),
        ("new name.txt", FileStatus::R, "baseline old name.txt"),
        ("staged.txt", FileStatus::M, "index"),
        ("unstaged.txt", FileStatus::M, "worktree"),
        (
            "untracked_dir/sub/file.txt",
            FileStatus::Untracked,
            "nested",
        ),
    ];
    assert_eq!(results.len(), expected.len());
    for (path, status, text) in expected {
        let summary = results.iter().find(|file| file.path == path).unwrap();
        assert_eq!(summary.status, status, "{path}");
        let detail = service
            .get_diff_file_detail("main", id, path, DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert_eq!(&detail.summary, summary);
        assert!(detail.new_content.unwrap().contains(text));
        if status == FileStatus::R {
            assert_eq!(summary.old_path.as_deref(), Some("old name.txt"));
            assert!(detail.unified_diff.contains("rename from old name.txt"));
        }
    }

    for (scope, base, reference) in [
        (DiffScopeType::Commit, None, to.clone()),
        (DiffScopeType::Range, Some("from"), format!("{from}..{to}")),
    ] {
        let files = service
            .list_worktree_diff("main", id, scope, Some("to"), base)
            .unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "conflict.txt");
        assert_eq!(files[0].content_hash, sha256_hex(b"main\n"));
        let detail = service
            .get_diff_file_detail("main", id, "conflict.txt", scope, Some("to"), base)
            .unwrap();
        assert_eq!(detail.target_ref, reference);
        assert_eq!(detail.summary, files[0]);
        assert_eq!(
            detail.old_content.as_deref(),
            Some("baseline conflict.txt\n")
        );
        assert_eq!(detail.new_content.as_deref(), Some("main\n"));
        assert!(detail.unified_diff.contains("+main\n"));
    }
    assert_eq!(to.len(), 40);
    let commits = service.list_worktree_commits("main", id).unwrap();
    assert_eq!(
        commits.iter().map(|commit| &commit.sha).collect::<Vec<_>>(),
        [&from, &to]
    );
}

#[test]
fn persists_viewed_removes_it_and_resets_after_edits() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fs::write(repo.join("review.txt"), "review\n").unwrap();
    let service = start(&fixture, &repo);
    let context = service.get_repo_context("main").unwrap();
    let id = &context.worktrees[0].id;
    let initial = changes(&service, id).remove(0);
    let set = |service: &NodService, viewed| {
        service
            .set_file_viewed(
                "main",
                id,
                DiffScopeType::Uncommitted,
                WORKTREE_TARGET_REF,
                "review.txt",
                &initial.content_hash,
                viewed,
            )
            .unwrap();
    };
    set(&service, true);
    let reopened = start(&fixture, &repo);
    assert!(changes(&reopened, id)[0].viewed);
    assert_eq!(
        reopened.get_repo_context("main").unwrap().worktrees[0].viewed_count,
        1
    );

    set(&reopened, false);
    assert!(!changes(&start(&fixture, &repo), id)[0].viewed);
    let state = ViewedRepo::with_state_dir(fixture.path().join("state"), &context.root_dir);
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(state.file_path()).unwrap()).unwrap();
    assert!(saved["entries"].as_object().unwrap().is_empty());

    set(&reopened, true);
    fs::write(repo.join("review.txt"), "review edited\n").unwrap();
    let edited = changes(&reopened, id).remove(0);
    assert_ne!(edited.content_hash, initial.content_hash);
    assert!(!edited.viewed);
    assert_eq!(
        reopened.get_repo_context("main").unwrap().worktrees[0].viewed_count,
        0
    );

    for path in ["../x", ".git/config"] {
        assert!(matches!(
            service.set_file_viewed(
                "main",
                id,
                DiffScopeType::Uncommitted,
                WORKTREE_TARGET_REF,
                path,
                &initial.content_hash,
                true
            ),
            Err(AppError::PathOutOfBounds(_))
        ));
    }
    assert!(matches!(
        service.set_file_viewed(
            "main",
            "missing",
            DiffScopeType::Uncommitted,
            WORKTREE_TARGET_REF,
            "review.txt",
            &initial.content_hash,
            true
        ),
        Err(AppError::NotFound(_))
    ));
}

#[test]
fn browses_files_and_searches_one_or_all_worktrees() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fixture.git(&repo, &["commit", "--allow-empty", "-m", "Initial"]);
    let other = fixture.path().join("other");
    fixture.git(
        &repo,
        &["worktree", "add", "-b", "other", other.to_str().unwrap()],
    );

    fs::create_dir_all(repo.join(".github/workflows")).unwrap();
    let line = format!("Needle42{}", "界".repeat(600));
    fs::write(
        repo.join(".github/workflows/ci.yml"),
        format!("first\n{line}\n"),
    )
    .unwrap();
    fs::write(other.join("ci.yml"), "Needle31\nneedle32\n").unwrap();
    fs::write(repo.join(".gitignore"), "ignored/\n").unwrap();
    fs::create_dir(repo.join("ignored")).unwrap();
    fs::write(repo.join("ignored/ci.yml"), "Needle99\n").unwrap();
    fs::write(repo.join("binary"), b"\0Needle55").unwrap();
    let large = format!("Needle66{}界", "a".repeat(MAX_FILE_TEXT_BYTES - 9));
    fs::write(repo.join("large.txt"), &large).unwrap();

    let service = start(&fixture, &repo);
    let context = service.get_repo_context("main").unwrap();
    let wt = context
        .worktrees
        .iter()
        .find(|wt| wt.name == "repo")
        .unwrap();
    let id = &wt.id;
    let root = service.list_worktree_tree("main", id, None).unwrap();
    assert!(root
        .iter()
        .any(|entry| entry.name == ".github" && entry.is_dir));
    assert!(root
        .iter()
        .any(|entry| entry.name == "ignored" && entry.is_dir));
    assert!(root.iter().all(|entry| entry.name != ".git"));
    let workflows = service
        .list_worktree_tree("main", id, Some(".github/workflows"))
        .unwrap();
    assert_eq!(workflows[0].path, ".github/workflows/ci.yml");
    let file = service
        .read_worktree_file("main", id, &workflows[0].path)
        .unwrap();
    assert_eq!(file.language, "yaml");
    assert_eq!(file.content, format!("first\n{line}\n"));
    let binary = service.read_worktree_file("main", id, "binary").unwrap();
    assert!(binary.is_binary && binary.content.is_empty());
    let trimmed = service.read_worktree_file("main", id, "large.txt").unwrap();
    assert!(trimmed.truncated && !trimmed.is_binary);
    assert_eq!(trimmed.content.len(), MAX_FILE_TEXT_BYTES - 1);
    assert!(large.starts_with(&trimmed.content));
    assert!(matches!(
        service.read_worktree_file("main", id, ".git/config"),
        Err(AppError::PathOutOfBounds(_))
    ));

    let mut query = SearchQuery {
        worktree_id: id.clone(),
        pattern: "CI.YML".to_owned(),
        mode: SearchMode::File,
        case_sensitive: false,
        regex: false,
        max_results: 100,
        extensions: Vec::new(),
        include_tests: true,
    };
    let results = service.search_worktrees("main", &query).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].path, ".github/workflows/ci.yml");
    assert_eq!(results[0].line, None);
    assert_eq!(results[0].match_ranges, vec![[18, 24]]);
    query.worktree_id = "all".to_owned();
    assert_eq!(service.search_worktrees("main", &query).unwrap().len(), 2);
    query.pattern = "Needle[0-9]{2}".to_owned();
    query.mode = SearchMode::Grep;
    query.regex = true;
    query.case_sensitive = true;
    let results = service.search_worktrees("main", &query).unwrap();
    assert_eq!(results.len(), 2);
    let hidden = results.iter().find(|hit| hit.worktree_id == *id).unwrap();
    assert_eq!(hidden.path, ".github/workflows/ci.yml");
    assert_eq!((hidden.line, hidden.column), (Some(2), Some(1)));
    assert_eq!(hidden.match_ranges, vec![[0, 8]]);
    let text = hidden.line_text.as_deref().unwrap();
    assert_eq!(text.chars().count(), 512);
    assert!(line.starts_with(text));
    query.case_sensitive = false;
    assert_eq!(service.search_worktrees("main", &query).unwrap().len(), 3);
    query.max_results = 1;
    assert_eq!(service.search_worktrees("main", &query).unwrap().len(), 1);
    query.worktree_id.clone_from(id);
    assert_eq!(
        service.search_worktrees("main", &query).unwrap()[0].path,
        hidden.path
    );
}

#[test]
fn app_state_pins_launch_repo_and_resolves_worktree_for_terminal_and_review() {
    use nod_lib::{infra::pty_manager::PtyManager, AppState};

    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fixture.git(&repo, &["commit", "--allow-empty", "-m", "Initial"]);
    let other = fixture.path().join("other");
    fixture.git(
        &repo,
        &["worktree", "add", "-b", "other", other.to_str().unwrap()],
    );
    for (dir, text) in [(&repo, "main review\n"), (&other, "other review\n")] {
        fs::write(dir.join("review.txt"), text).unwrap();
    }

    let state = AppState::new(start(&fixture, &other), PtyManager::default());
    let service = state.service();
    let context = service.get_repo_context("main").unwrap();
    assert_eq!(
        state.repository_root(),
        Some(normalize_path(&repo).unwrap())
    );
    assert_eq!(Some(context.root_dir), state.repository_root());
    assert_eq!(context.worktrees.len(), 2);
    for wt in &context.worktrees {
        let is_other = wt.branch == "other";
        let cwd = if is_other { &other } else { &repo };
        assert_eq!(
            service
                .terminal_cwd("main", TerminalTargetKind::Worktree, &wt.id)
                .unwrap(),
            dunce::canonicalize(cwd).unwrap()
        );
        let results = service
            .search_worktrees(
                "main",
                &SearchQuery {
                    worktree_id: wt.id.clone(),
                    pattern: "review".into(),
                    mode: SearchMode::Grep,
                    case_sensitive: true,
                    regex: false,
                    max_results: 10,
                    extensions: Vec::new(),
                    include_tests: true,
                },
            )
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].line_text.as_deref(),
            Some(if is_other {
                "other review"
            } else {
                "main review"
            })
        );
        assert!(matches!(
            service.read_worktree_file("main", &wt.id, "../review.txt"),
            Err(AppError::PathOutOfBounds(_))
        ));

        let initial = changes(service, &wt.id).remove(0);
        for viewed in [true, false] {
            service
                .set_file_viewed(
                    "main",
                    &wt.id,
                    DiffScopeType::Uncommitted,
                    WORKTREE_TARGET_REF,
                    &initial.path,
                    &initial.content_hash,
                    viewed,
                )
                .unwrap();
            assert_eq!(changes(service, &wt.id)[0].viewed, viewed);
        }
    }
    assert!(matches!(
        service.terminal_cwd("main", TerminalTargetKind::Worktree, "../other"),
        Err(AppError::NotFound(_))
    ));
}

struct QueuedFolderPicker(std::sync::Mutex<std::collections::VecDeque<Option<std::path::PathBuf>>>);

impl nod_lib::infra::folder_picker::FolderPicker for QueuedFolderPicker {
    fn pick_folder(&self) -> Option<std::path::PathBuf> {
        self.0.lock().unwrap().pop_front().unwrap()
    }
}

fn start_workspace(
    state: &Path,
    paths: &[std::path::PathBuf],
    selections: impl IntoIterator<Item = Option<std::path::PathBuf>>,
) -> Result<NodService, AppError> {
    use nod_core::shared::clock::FakeClock;
    use nod_lib::infra::projects_repo::ProjectsRepo;

    NodService::with_workspace_dependencies(
        paths,
        state,
        Arc::new(ProjectsRepo::with_base_dir(state)),
        Arc::new(FakeClock::new(1_700_000_000)),
        Arc::new(EditorLauncher),
        Arc::new(QueuedFolderPicker(std::sync::Mutex::new(
            selections.into_iter().collect(),
        ))),
    )
}

#[test]
fn workspace_routes_diff_and_viewed_to_each_repository() {
    let first = GitFixture::new();
    let second = GitFixture::new();
    let roots = [first.init(false), second.init(false)];
    for root in &roots {
        fs::write(root.join("shared.txt"), "same change\n").unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    let service = start_workspace(state.path(), &roots, []).unwrap();
    let workspace = service.get_workspace_context("main").unwrap();
    assert_eq!(workspace.projects.len(), 2);
    let [a, b] = workspace.projects.as_slice() else {
        panic!("expected two projects");
    };
    assert_eq!(workspace.active_project_id.as_deref(), Some(a.id.as_str()));
    assert_eq!(a.repo.root_dir, normalize_path(&roots[0]).unwrap());
    assert_eq!(b.repo.root_dir, normalize_path(&roots[1]).unwrap());
    for project in [a, b] {
        let [wt] = project.repo.worktrees.as_slice() else {
            panic!("expected one worktree per project");
        };
        assert_eq!(wt.project_id, project.id);
        assert_eq!(wt.project_name, project.name);
    }
    let first_id = &a.repo.worktrees[0].id;
    let second_id = &b.repo.worktrees[0].id;
    assert_ne!(first_id, second_id);

    let matches = service
        .search_worktrees(
            "main",
            &SearchQuery {
                worktree_id: "all".into(),
                pattern: "shared.txt".into(),
                mode: SearchMode::File,
                case_sensitive: false,
                regex: false,
                max_results: 10,
                extensions: Vec::new(),
                include_tests: true,
            },
        )
        .unwrap();
    let worktree_ids: Vec<_> = matches.iter().map(|hit| hit.worktree_id.as_str()).collect();
    assert_eq!(worktree_ids, [first_id.as_str(), second_id.as_str()]);

    let mark = |id: &str| {
        let files = changes(&service, id);
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.path, "shared.txt");
        assert!(!file.viewed);
        service
            .set_file_viewed(
                "main",
                id,
                DiffScopeType::Uncommitted,
                WORKTREE_TARGET_REF,
                &file.path,
                &file.content_hash,
                true,
            )
            .unwrap();
    };
    std::thread::scope(|scope| {
        let first = scope.spawn(|| mark(first_id));
        let second = scope.spawn(|| mark(second_id));
        first.join().unwrap();
        second.join().unwrap();
    });
    assert!(changes(&service, first_id)[0].viewed);
    assert!(changes(&service, second_id)[0].viewed);

    service.remove_project("main", &a.id).unwrap();
    assert_eq!(
        service.get_repo_context("main").unwrap().root_dir,
        b.repo.root_dir
    );
    assert!(matches!(
        service.list_worktree_commits("main", first_id),
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        service.remove_project("main", &a.id),
        Err(AppError::NotFound(_))
    ));
    let reopened = start_workspace(state.path(), &roots[1..], []).unwrap();
    let reopened_workspace = reopened.get_workspace_context("main").unwrap();
    assert_eq!(reopened_workspace.projects.len(), 1);
    assert_eq!(reopened_workspace.projects[0].id, b.id);
    assert_eq!(
        reopened_workspace.projects[0].repo.worktrees[0].viewed_count,
        1
    );
    service.remove_project("main", &b.id).unwrap();
    assert!(service
        .get_workspace_context("main")
        .unwrap()
        .projects
        .is_empty());
    assert_eq!(service.repository_root("main"), None);
    assert!(matches!(
        service.get_repo_context("main"),
        Err(AppError::NotFound(_))
    ));
}

#[test]
fn workspace_restores_saved_order_and_skips_unavailable_repositories() {
    let first = GitFixture::new();
    let second = GitFixture::new();
    let third = GitFixture::new();
    let roots = [first.init(false), second.init(false), third.init(false)];
    let state = tempfile::tempdir().unwrap();
    start_workspace(state.path(), &roots, []).unwrap();
    let registry = state.path().join("projects.json");
    let before = fs::read(&registry).unwrap();
    fs::rename(&roots[1], second.path().join("relocated")).unwrap();

    let reopened = start_workspace(state.path(), &roots[2..], []).unwrap();
    let workspace = reopened.get_workspace_context("main").unwrap();
    let roots_in_order: Vec<_> = workspace
        .projects
        .iter()
        .map(|project| project.repo.root_dir.clone())
        .collect();
    assert_eq!(
        roots_in_order,
        [
            normalize_path(&roots[0]).unwrap(),
            normalize_path(&roots[2]).unwrap()
        ]
    );
    assert_eq!(
        workspace.active_project_id,
        Some(workspace.projects[1].id.clone())
    );
    assert_eq!(fs::read(registry).unwrap(), before);
}

#[test]
fn workspace_restores_and_saves_only_the_first_window() {
    use nod_core::features::repo::port::ProjectsStore;
    use nod_core::features::repo::projects::{ProjectEntry, ProjectsState, WindowEntry};
    use nod_lib::infra::projects_repo::ProjectsRepo;

    let first = GitFixture::new();
    let second = GitFixture::new();
    let third = GitFixture::new();
    let first_path = first.init(false);
    let a = normalize_path(&first_path).unwrap();
    let b = normalize_path(&second.init(false)).unwrap();
    let other = normalize_path(&third.init(false)).unwrap();
    let state = tempfile::tempdir().unwrap();
    let missing = format!("{}/missing", normalize_path(state.path()).unwrap());
    let store = ProjectsRepo::with_base_dir(state.path());
    let mut saved = ProjectsState::default();
    saved.prepend([&other, &a, &b, &missing].map(|root| ProjectEntry {
        root_dir: root.clone(),
    }));
    saved.windows = vec![
        WindowEntry {
            projects: vec![missing.clone(), a.clone(), b.clone()],
            active: Some(b.clone()),
        },
        WindowEntry {
            projects: vec![other.clone()],
            active: Some(other),
        },
    ];
    store.save(&saved).unwrap();
    let reopened = start_workspace(state.path(), &[], [Some(first_path.clone())]).unwrap();
    assert_eq!(reopened.repository_root("main"), Some(b.clone()));
    let workspace = reopened.get_workspace_context("main").unwrap();
    assert_eq!(
        workspace
            .projects
            .iter()
            .map(|project| &project.repo.root_dir)
            .collect::<Vec<_>>(),
        [&a, &b]
    );
    reopened.add_project_via_dialog("main").unwrap().unwrap();
    reopened.save_windows().unwrap();
    saved.windows[0].active = Some(a.clone());
    assert_eq!(store.load().unwrap(), saved);
    assert_eq!(
        start_workspace(state.path(), &[], [])
            .unwrap()
            .repository_root("main"),
        Some(a.clone())
    );

    saved.windows[0].active = Some(missing.clone());
    store.save(&saved).unwrap();
    let fallback = start_workspace(state.path(), &[], []).unwrap();
    assert_eq!(fallback.repository_root("main"), Some(a.clone()));
    fallback.save_windows().unwrap();
    assert_eq!(
        store.load().unwrap().windows[0].projects,
        saved.windows[0].projects
    );

    saved.windows[0].projects = vec![missing.clone()];
    store.save(&saved).unwrap();
    let fallback = start_workspace(state.path(), &[first_path], []).unwrap();
    assert_eq!(fallback.repository_root("main"), Some(a.clone()));
    assert_eq!(
        fallback
            .get_workspace_context("main")
            .unwrap()
            .projects
            .len(),
        1
    );
    assert_eq!(store.load().unwrap().windows[0].projects, [a, missing]);
}

#[test]
fn window_labels_scope_projects_search_worktrees_and_pull_requests() {
    use nod_core::features::repo::windows::OpenMode;
    use nod_lib::app::detect_repositories;

    let first = GitFixture::new();
    let second = GitFixture::new();
    let a = first.init(false);
    let b = second.init(false);
    for root in [&a, &b] {
        fs::write(
            root.join("window.txt"),
            "window search
",
        )
        .unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    let service = start_workspace(state.path(), &[a], []).unwrap();
    let open = |mode| {
        service
            .open_repositories(mode, detect_repositories(std::slice::from_ref(&b)).unwrap())
            .unwrap()
    };
    let second_window = open(OpenMode::Existing);
    assert_eq!(second_window.label, "win-1");
    assert!(second_window.created);
    let workspace = |label| service.get_workspace_context(label).unwrap();
    let main = workspace("main");
    let second = workspace("win-1");
    let [a] = main.projects.as_slice() else {
        panic!("expected one project in main")
    };
    let [b] = second.projects.as_slice() else {
        panic!("expected one project in win-1")
    };
    for (label, visible, hidden) in [("main", a, b), ("win-1", b, a)] {
        assert_eq!(
            service
                .list_project_tree(label, &visible.id, None)
                .unwrap()
                .len(),
            1
        );
        assert!(matches!(
            service.list_project_tree(label, &hidden.id, None),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.read_project_file(label, &hidden.id, "window.txt"),
            Err(AppError::NotFound(_))
        ));
        let mut query = SearchQuery {
            worktree_id: format!("project:{}", visible.id),
            pattern: "window.txt".into(),
            mode: SearchMode::File,
            case_sensitive: false,
            regex: false,
            max_results: 10,
            extensions: Vec::new(),
            include_tests: true,
        };
        for scope in [
            query.worktree_id.clone(),
            "all".into(),
            visible.repo.worktrees[0].id.clone(),
        ] {
            query.worktree_id = scope;
            let matches = service.search_worktrees(label, &query).unwrap();
            assert_eq!(matches.len(), 1);
            assert_eq!(matches[0].worktree_id, visible.repo.worktrees[0].id);
        }
        query.worktree_id = format!("project:{}", hidden.id);
        assert!(matches!(
            service.search_worktrees(label, &query),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.terminal_cwd(
                label,
                TerminalTargetKind::Worktree,
                &hidden.repo.worktrees[0].id,
            ),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.terminal_cwd(label, TerminalTargetKind::RepositoryRoot, &hidden.id),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.root_workspace_summary(label, &hidden.id),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.read_root_markdown(label, &hidden.id, "AGENTS.md"),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.open_repository_root(label, &hidden.id, RootOpenTarget::FileManager),
            Err(AppError::NotFound(_))
        ));
        assert_eq!(
            service
                .terminal_cwd(label, TerminalTargetKind::RepositoryRoot, &visible.id)
                .unwrap(),
            dunce::canonicalize(&visible.repo.root_dir).unwrap()
        );
        assert!(matches!(
            service.list_pull_requests(label, &hidden.id),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.list_cleanup_candidates(label, &hidden.id, false),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.delete_cleanup_items(label, &hidden.id, &[]),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.update_base_branches(label, &hidden.id, &[]),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            service.remove_project(label, &hidden.id),
            Err(AppError::NotFound(_))
        ));
    }
    service.focus_window("main").unwrap();
    let added = open(OpenMode::Add);
    assert_eq!(added.label, "main");
    assert_eq!(added.select_project_id.as_deref(), Some(b.id.as_str()));
    assert_eq!(workspace("main").projects.len(), 2);
    service.remove_project("main", &b.id).unwrap();
    assert_eq!(workspace("main"), main);
    assert_eq!(workspace("win-1"), second);
    assert_eq!(open(OpenMode::Reuse).label, "main");
    assert_eq!(workspace("main"), second);
    assert_eq!(open(OpenMode::Existing).label, "main");
}

#[test]
fn restores_open_windows_and_saves_window_closures() {
    use nod_core::features::repo::port::ProjectsStore;
    use nod_core::features::repo::projects::{ProjectsState, WindowEntry};
    use nod_lib::infra::projects_repo::ProjectsRepo;

    let first = GitFixture::new();
    let second = GitFixture::new();
    let first = normalize_path(&first.init(false)).unwrap();
    let second = normalize_path(&second.init(false)).unwrap();
    let state = tempfile::tempdir().unwrap();
    let missing = normalize_path(state.path()).unwrap() + "/missing";
    let window = |projects, active| WindowEntry {
        projects,
        active: Some(active),
    };
    let dormant = window(vec![missing.clone()], missing.clone());
    let primary = window(vec![first.clone(), missing.clone()], missing.clone());
    let secondary = window(vec![second.clone(), first.clone()], first.clone());
    let store = ProjectsRepo::with_base_dir(state.path());
    store
        .save(&ProjectsState {
            windows: vec![dormant.clone(), primary, secondary.clone()],
            ..ProjectsState::default()
        })
        .unwrap();

    let restore = || start_workspace(state.path(), &[], []).unwrap();
    let service = restore();
    assert_eq!(service.window_labels().unwrap(), ["main", "win-1"]);
    assert_eq!(
        service
            .get_workspace_context("main")
            .unwrap()
            .projects
            .len(),
        1
    );
    assert_eq!(
        service
            .get_workspace_context("win-1")
            .unwrap()
            .projects
            .len(),
        2
    );
    assert_eq!(
        service.repository_root("main").as_deref(),
        Some(first.as_str())
    );
    assert_eq!(
        service.repository_root("win-1").as_deref(),
        Some(first.as_str())
    );
    service.save_windows().unwrap();
    assert_eq!(restore().window_labels().unwrap(), ["main", "win-1"]);
    assert_eq!(
        store.load().unwrap().windows,
        [
            dormant.clone(),
            window(vec![first.clone(), missing], first),
            secondary.clone(),
        ]
    );

    service.close_window("main").unwrap();
    assert_eq!(service.window_labels().unwrap(), ["win-1"]);
    assert_eq!(
        store.load().unwrap().windows,
        [dormant.clone(), secondary.clone()]
    );
    service.close_window("win-1").unwrap();
    service.save_windows().unwrap();
    assert!(service.window_labels().unwrap().is_empty());
    assert_eq!(store.load().unwrap().windows, [dormant, secondary]);
    let restarted = restore();
    assert_eq!(restarted.window_labels().unwrap(), ["main"]);
    assert_eq!(
        restarted.get_workspace_context("main").unwrap().projects[0]
            .repo
            .root_dir,
        second
    );
}

#[test]
fn invalid_explicit_path_does_not_touch_the_registry() {
    let fixture = GitFixture::new();
    let valid = fixture.init(false);
    let state = tempfile::tempdir().unwrap();
    let registry = state.path().join("projects.json");
    let invalid = fixture.path().join("missing");
    let paths = [valid, invalid];
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_nod"))
        .args(&paths)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{:?}", output);
    for contents in [&b"{\"version\":1,\"projects\":[]}"[..], &b"{broken"[..]] {
        fs::write(&registry, contents).unwrap();
        assert!(matches!(
            start_workspace(state.path(), &paths, []),
            Err(AppError::NotFound(_))
        ));
        assert_eq!(fs::read(&registry).unwrap(), contents);
        assert!(!registry.with_extension("json.bak").exists());
    }
}

#[test]
fn dialog_adds_activates_and_cancels_without_duplicate_registration() {
    let first = GitFixture::new();
    let second = GitFixture::new();
    let a = first.init(false);
    let b = second.init(false);
    let state = tempfile::tempdir().unwrap();
    let service = start_workspace(
        state.path(),
        std::slice::from_ref(&a),
        [Some(b.clone()), Some(a.clone()), None],
    )
    .unwrap();
    let added = service.add_project_via_dialog("main").unwrap().unwrap();
    assert_eq!(added.repo.root_dir, normalize_path(&b).unwrap());
    assert_eq!(
        service
            .get_workspace_context("main")
            .unwrap()
            .active_project_id,
        Some(added.id)
    );

    let registry = state.path().join("projects.json");
    let before = fs::read(&registry).unwrap();
    let existing = service.add_project_via_dialog("main").unwrap().unwrap();
    assert_eq!(existing.repo.root_dir, normalize_path(&a).unwrap());
    assert_eq!(service.add_project_via_dialog("main").unwrap(), None);
    let workspace = service.get_workspace_context("main").unwrap();
    assert_eq!(workspace.projects.len(), 2);
    assert_eq!(workspace.active_project_id, Some(existing.id));
    assert_eq!(fs::read(registry).unwrap(), before);
}

#[test]
fn search_filters_and_scopes_work_across_projects_in_both_modes() {
    let first = GitFixture::new();
    let second = GitFixture::new();
    let roots = [first.init(false), second.init(false)];
    first.git(&roots[0], &["commit", "--allow-empty", "-m", "initial"]);
    let linked = first.path().join("linked");
    first.git(
        &roots[0],
        &["worktree", "add", "-b", "linked", linked.to_str().unwrap()],
    );

    for root in roots.iter().chain(std::iter::once(&linked)) {
        for file in [
            "needle.go",
            "needle_test.go",
            "needle.py",
            "test_needle.py",
            "needle.md",
        ] {
            fs::write(root.join(file), "first line\nneedle\n").unwrap();
        }
    }

    let state = tempfile::tempdir().unwrap();
    let service = start_workspace(state.path(), &roots, []).unwrap();
    let workspace = service.get_workspace_context("main").unwrap();
    let a = &workspace.projects[0];
    let b = &workspace.projects[1];
    assert_eq!(a.repo.worktrees.len(), 2);
    let b_worktree = &b.repo.worktrees[0];

    for mode in [SearchMode::File, SearchMode::Grep] {
        let mut query = SearchQuery {
            worktree_id: "all".into(),
            pattern: "needle".into(),
            mode,
            case_sensitive: true,
            regex: false,
            max_results: 0,
            extensions: vec![".GO".into(), "py".into(), " ".into(), "go".into()],
            include_tests: false,
        };
        let hits = service.search_worktrees("main", &query).unwrap();
        assert_eq!(hits.len(), 6);
        for (project, worktree) in workspace.projects.iter().flat_map(|project| {
            project
                .repo
                .worktrees
                .iter()
                .map(move |worktree| (project, worktree))
        }) {
            let mut paths: Vec<_> = hits
                .iter()
                .filter(|hit| hit.worktree_id == worktree.id)
                .map(|hit| {
                    assert_eq!(hit.project_id, project.id);
                    assert_eq!(hit.project_name, project.name);
                    assert_eq!(hit.worktree_name, worktree.name);
                    assert_eq!(hit.line, (mode == SearchMode::Grep).then_some(2));
                    hit.path.as_str()
                })
                .collect();
            paths.sort_unstable();
            assert_eq!(paths, ["needle.go", "needle.py"]);
        }

        query.include_tests = true;
        let hits = service.search_worktrees("main", &query).unwrap();
        assert_eq!(hits.len(), 12);
        for test_file in ["needle_test.go", "test_needle.py"] {
            assert_eq!(hits.iter().filter(|hit| hit.path == test_file).count(), 3);
        }
        assert!(hits.iter().all(|hit| hit.path != "needle.md"));

        query.extensions = vec![" MD ".into()];
        query.worktree_id = format!("project:{}", a.id);
        let hits = service.search_worktrees("main", &query).unwrap();
        let mut ids: Vec<_> = hits
            .iter()
            .map(|hit| {
                assert_eq!(hit.project_id, a.id);
                assert_eq!(hit.path, "needle.md");
                hit.worktree_id.as_str()
            })
            .collect();
        ids.sort_unstable();
        let mut expected: Vec<_> = a
            .repo
            .worktrees
            .iter()
            .map(|tree| tree.id.as_str())
            .collect();
        expected.sort_unstable();
        assert_eq!(ids, expected);

        query.worktree_id = b_worktree.id.clone();
        let hits = service.search_worktrees("main", &query).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].worktree_id, b_worktree.id);
        assert_eq!(hits[0].project_id, b.id);
        assert_eq!(hits[0].path, "needle.md");

        query.worktree_id = "project:missing".into();
        assert!(matches!(
            service.search_worktrees("main", &query),
            Err(AppError::NotFound(_))
        ));
    }

    service.remove_project("main", &a.id).unwrap();
    service.remove_project("main", &b.id).unwrap();
    for mode in [SearchMode::File, SearchMode::Grep] {
        let query = SearchQuery {
            worktree_id: "all".into(),
            pattern: "needle".into(),
            mode,
            case_sensitive: false,
            regex: false,
            max_results: 0,
            extensions: Vec::new(),
            include_tests: true,
        };
        assert!(service.search_worktrees("main", &query).unwrap().is_empty());
    }
}

#[test]
fn annotates_worktree_commit_and_range_and_skips_unavailable_files() {
    use DiffScopeType::{Commit, Range, Uncommitted};

    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fs::write(repo.join("tracked.txt"), "first\nsecond\n").unwrap();
    fs::write(repo.join("deleted.txt"), "will disappear\n").unwrap();
    fs::write(repo.join("binary.bin"), [0, 42]).unwrap();
    fs::write(repo.join("large.txt"), vec![b'x'; MAX_FILE_TEXT_BYTES + 1]).unwrap();
    fixture.git(&repo, &["add", "."]);
    fixture.git(&repo, &["commit", "-m", "Initial"]);
    let initial = fixture.git(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("tracked.txt"), "first\nupdated\n").unwrap();
    fixture.git(&repo, &["commit", "-am", "Update"]);
    let edited = fixture.git(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("tracked.txt"), "first\nupdated\nlocal edit\n").unwrap();
    fs::write(repo.join("untracked.txt"), "untracked\n").unwrap();
    fs::remove_file(repo.join("deleted.txt")).unwrap();

    let service = start(&fixture, &repo);
    let context = service.get_repo_context("main").unwrap();
    let id = &context.worktrees[0].id;
    let blame = |path, scope, target| service.get_file_blame("main", id, path, scope, target);

    let worktree = blame("tracked.txt", Uncommitted, None).unwrap();
    assert_eq!(worktree.len(), 3);
    assert_eq!(worktree[0].sha, initial);
    assert_eq!(worktree[1].sha, edited);
    assert_eq!(worktree[2].short_sha, "uncomm.");

    // Historical scopes must use the blob even when the worktree file is binary.
    fs::write(repo.join("tracked.txt"), [0, 42]).unwrap();
    let commit = blame("tracked.txt", Commit, Some("HEAD^")).unwrap();
    assert_eq!(commit.len(), 2);
    assert!(commit.iter().all(|line| line.sha == initial));
    let range = format!("{initial}..{edited}");
    let range_blame = blame("tracked.txt", Range, Some(&range)).unwrap();
    assert_eq!(range_blame.len(), 2);
    assert_eq!(range_blame[1].summary, "Update");
    assert_eq!(
        blame("tracked.txt", Range, Some("HEAD")).unwrap(),
        range_blame
    );

    for path in ["untracked.txt", "deleted.txt", "binary.bin", "large.txt"] {
        assert!(blame(path, Uncommitted, None).unwrap().is_empty(), "{path}");
    }
    for path in ["untracked.txt", "binary.bin", "large.txt"] {
        assert!(
            blame(path, Commit, Some("HEAD")).unwrap().is_empty(),
            "{path}"
        );
    }
    assert!(blame("tracked.txt", Commit, Some("absent-ref"))
        .unwrap()
        .is_empty());
    assert!(matches!(
        blame("tracked.txt", Commit, Some("--help")),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        blame("tracked.txt", Range, Some("HEAD..--help")),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        blame("../tracked.txt", Uncommitted, None),
        Err(AppError::PathOutOfBounds(_))
    ));
}

#[test]
fn tree_reports_ignored_files_and_directories_and_reads_image_previews() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fs::write(repo.join(".gitignore"), "*.tmp\nignored/\n").unwrap();
    fs::write(repo.join("scratch.tmp"), "temporary\n").unwrap();
    fs::create_dir(repo.join("ignored")).unwrap();
    fs::write(repo.join("ignored/child"), "ignored by parent\n").unwrap();
    fs::create_dir(repo.join("visible")).unwrap();
    fs::write(repo.join("visible/child"), "visible\n").unwrap();
    fs::write(repo.join("preview.png"), b"\x89PNG").unwrap();
    fs::write(repo.join("preview.jpeg"), b"\xff\xd8\xff").unwrap();

    let service = start(&fixture, &repo);
    let context = service.get_repo_context("main").unwrap();
    let id = &context.worktrees[0].id;
    let entries = service.list_worktree_tree("main", id, None).unwrap();
    let is_ignored = |name| {
        entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap()
            .is_ignored
    };
    assert!(is_ignored("scratch.tmp"));
    assert!(is_ignored("ignored"));
    assert!(!is_ignored("visible"));
    assert!(!is_ignored("preview.png"));
    assert!(
        service
            .list_worktree_tree("main", id, Some("ignored"))
            .unwrap()[0]
            .is_ignored
    );
    assert!(
        !service
            .list_worktree_tree("main", id, Some("visible"))
            .unwrap()[0]
            .is_ignored
    );
    for (path, expected) in [
        ("preview.png", "data:image/png;base64,iVBORw=="),
        ("preview.jpeg", "data:image/jpeg;base64,/9j/"),
    ] {
        let content = service.read_worktree_file("main", id, path).unwrap();
        assert!(content.is_binary && !content.truncated);
        assert_eq!(content.image_data_url.as_deref(), Some(expected));
    }
}

#[test]
fn check_ignore_drains_matches_while_writing_a_large_batch() {
    use nod_core::features::diff::port::DiffGitPort;
    use nod_lib::infra::git_runner::GitRunner;

    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fs::write(repo.join(".gitignore"), "*.tmp\n").unwrap();
    let runner = GitRunner::new(repo.join(".git"));
    let root = normalize_path(&repo).unwrap();
    let mut paths: Vec<_> = (0..2048)
        .map(|i| format!("directory/nested/temporary-file-{i}.tmp"))
        .collect();
    #[cfg(unix)]
    paths.push(":literal.tmp".into());
    let expected = paths.clone();
    paths.push("directory/keep.txt".into());
    assert_eq!(runner.check_ignore(&root, &paths).unwrap(), expected);
}
