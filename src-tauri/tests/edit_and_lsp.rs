//! Integration tests for in-app file editing, unsaved draft restore across restarts,
//! `.nod/` AI edit history recording, and LSP diagnostic / installer safeguards.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use nod_core::features::diff::model::DiffScopeType;
use nod_core::features::editor::model::ExternalEditor;
use nod_core::features::editor::port::EditorPort;
use nod_core::shared::clock::FakeClock;
use nod_core::AppError;
use nod_lib::app::NodService;

struct NoopEditor;

impl EditorPort for NoopEditor {
    fn resolve_target(&self, _: &str, _: Option<&str>) -> Result<String, AppError> {
        Err(AppError::InvalidInput("noop".into()))
    }
    fn launch(&self, _: ExternalEditor, _: &str) -> Result<(), AppError> {
        Ok(())
    }
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "tester@example.com")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "tester@example.com")
        .status()
        .expect("run git");
    assert!(status.success(), "git {args:?} failed");
}

fn init_repo(dir: &Path) {
    git(dir, &["init", "-b", "main"]);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/main.rs"),
        "fn main() {\n    println!(\"v1\");\n}\n",
    )
    .unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "init"]);
}

#[test]
fn medium_draft_persists_across_restart_and_save_records_nod_history_ignored_by_git() {
    let repo_dir = tempfile::tempdir().unwrap();
    let state_dir = tempfile::tempdir().unwrap();
    init_repo(repo_dir.path());

    let clock = Arc::new(FakeClock::new(1_735_689_600));
    let svc1 = NodService::with_dependencies(
        repo_dir.path(),
        state_dir.path(),
        clock.clone(),
        Arc::new(NoopEditor),
    )
    .unwrap();
    let ctx = svc1.get_repo_context("main").unwrap();
    let wt_id = ctx.worktrees[0].id.clone();

    // Edit without saving -> stored as draft
    let draft_text = "fn main() {\n    println!(\"v2-draft\");\n}\n";
    svc1.save_worktree_draft(
        "main",
        &wt_id,
        "src/main.rs",
        draft_text.into(),
        String::new(),
    )
    .unwrap();

    // Disk file is still unchanged
    assert_eq!(
        fs::read_to_string(repo_dir.path().join("src/main.rs")).unwrap(),
        "fn main() {\n    println!(\"v1\");\n}\n"
    );

    // Simulate closing and reopening nod (fresh NodService instance on same state_dir)
    drop(svc1);
    let svc2 = NodService::with_dependencies(
        repo_dir.path(),
        state_dir.path(),
        clock,
        Arc::new(NoopEditor),
    )
    .unwrap();
    let restored = svc2.list_worktree_drafts("main", &wt_id).unwrap();
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].path, "src/main.rs");
    assert_eq!(restored[0].content, draft_text);

    // Save the file with an AI coding note
    let saved = svc2
        .save_worktree_file(
            "main",
            &wt_id,
            "src/main.rs",
            draft_text,
            Some("Prefer v2-draft log label"),
        )
        .unwrap();
    assert!(saved.changed);
    assert!(saved
        .edit_log_path
        .as_deref()
        .unwrap()
        .starts_with(".nod/edits/"));

    // Draft is cleared after save
    assert!(svc2
        .list_worktree_drafts("main", &wt_id)
        .unwrap()
        .is_empty());

    // Disk file updated
    assert_eq!(
        fs::read_to_string(repo_dir.path().join("src/main.rs")).unwrap(),
        draft_text
    );

    // `.nod/` contains .gitignore, LATEST.md, history.jsonl, and the individual markdown diff
    assert!(repo_dir.path().join(".nod/.gitignore").is_file());
    let latest_md = fs::read_to_string(repo_dir.path().join(".nod/edits/LATEST.md")).unwrap();
    assert!(latest_md.contains("src/main.rs"));
    assert!(latest_md.contains("Prefer v2-draft log label"));
    assert!(latest_md.contains("+    println!(\"v2-draft\");"));

    let edits = svc2.list_manual_edits("main", &wt_id).unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].path, "src/main.rs");

    // `.nod/` is ignored by Git and does not pollute uncommitted changed files
    let diffs = svc2
        .list_worktree_diff("main", &wt_id, DiffScopeType::Uncommitted, None, None)
        .unwrap();
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].path, "src/main.rs");
}

#[test]
fn medium_save_and_draft_reject_path_traversal_and_git_metadata() {
    let repo_dir = tempfile::tempdir().unwrap();
    let state_dir = tempfile::tempdir().unwrap();
    init_repo(repo_dir.path());

    let svc = NodService::with_dependencies(
        repo_dir.path(),
        state_dir.path(),
        Arc::new(FakeClock::new(1_735_689_600)),
        Arc::new(NoopEditor),
    )
    .unwrap();
    let wt_id = svc.get_repo_context("main").unwrap().worktrees[0]
        .id
        .clone();

    for bad in ["../outside.txt", ".git/config", "src/../../outside.txt"] {
        assert!(
            matches!(
                svc.save_worktree_file("main", &wt_id, bad, "evil", None),
                Err(AppError::PathOutOfBounds(_))
            ),
            "{bad}"
        );
        assert!(
            matches!(
                svc.save_worktree_draft("main", &wt_id, bad, "evil".into(), String::new()),
                Err(AppError::PathOutOfBounds(_))
            ),
            "{bad}"
        );
    }
}
