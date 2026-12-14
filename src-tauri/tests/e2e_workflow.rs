mod support;

use std::fs;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use nod_core::features::diff::model::{DiffScopeType, FileStatus, WORKTREE_TARGET_REF};
use nod_core::features::editor::{model::ExternalEditor, port::EditorPort};
use nod_core::features::root::model::RootOpenTarget;
use nod_core::features::search::model::{SearchMode, SearchQuery};
use nod_core::features::terminal::model::TerminalTargetKind;
use nod_core::AppError;
use nod_lib::infra::{
    editor_launcher::EditorLauncher, path_guard::normalize_path, pty_manager::PtyManager,
};
use portable_pty::CommandBuilder;
use support::GitFixture;

#[derive(Default)]
struct RecordingEditor {
    launches: Mutex<Vec<(ExternalEditor, String)>>,
}

impl EditorPort for RecordingEditor {
    fn resolve_target(&self, worktree: &str, path: Option<&str>) -> Result<String, AppError> {
        EditorLauncher.resolve_target(worktree, path)
    }

    fn launch(&self, editor: ExternalEditor, path: &str) -> Result<(), AppError> {
        self.launches
            .lock()
            .unwrap()
            .push((editor, path.to_owned()));
        Ok(())
    }
}

#[test]
fn reviews_changes_across_bare_worktrees() {
    use DiffScopeType::{Commit, Range, Uncommitted};

    let fixture = GitFixture::new();
    let bare = fixture.init(true);
    let empty_tree = fixture.git(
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
    let initial = fixture.git(&bare, &["commit-tree", &empty_tree, "-m", "Initial"]);
    fixture.git(&bare, &["update-ref", "refs/heads/main", &initial]);
    fixture.git(&bare, &["worktree", "add", "../main", "main"]);
    fixture.git(
        &bare,
        &["worktree", "add", "-b", "review", "../review", "main"],
    );

    let main = fixture.path().join("main");
    let review = fixture.path().join("review");
    let path = "workflow.txt";
    let editor = Arc::new(RecordingEditor::default());
    let service = fixture.service(fixture.path(), editor.clone());
    let context = service.get_repo_context("main").unwrap();
    assert!(context.is_bare);
    assert_eq!(context.bare_dir, normalize_path(&bare).unwrap());
    let mut names: Vec<_> = context
        .worktrees
        .iter()
        .map(|tree| tree.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["main", "review"]);
    let tree = context
        .worktrees
        .iter()
        .find(|tree| tree.branch == "review")
        .unwrap();
    let id = tree.id.as_str();
    assert_eq!(tree.dirty_count, 0);
    assert_eq!(tree.base_commit_sha, initial);

    let changes = |service: &nod_lib::app::NodService| {
        let files = service
            .list_worktree_diff("main", id, Uncommitted, None, None)
            .unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, path);
        assert_eq!(files[0].status, FileStatus::Untracked);
        files.into_iter().next().unwrap()
    };
    let progress = || {
        let context = service.get_repo_context("main").unwrap();
        let review = context.worktrees.iter().find(|tree| tree.id == id).unwrap();
        (review.dirty_count, review.viewed_count)
    };

    fs::write(review.join(path), "workflow first\n").unwrap();
    let first = changes(&service);
    assert_eq!(progress(), (1, 0));
    service
        .set_file_viewed(
            "main",
            id,
            Uncommitted,
            WORKTREE_TARGET_REF,
            path,
            &first.content_hash,
            true,
        )
        .unwrap();
    assert_eq!(progress(), (1, 1));
    assert!(changes(&fixture.service(&review, editor.clone())).viewed);

    fs::write(review.join(path), "workflow revised\n").unwrap();
    let revised = changes(&service);
    assert_ne!(first.content_hash, revised.content_hash);
    assert!(!revised.viewed);
    assert_eq!(progress(), (1, 0));

    fixture.git(&review, &["add", path]);
    fixture.git(&review, &["commit", "-m", "Add review file"]);
    let from = fixture.git(&review, &["rev-parse", "HEAD"]);
    fs::write(review.join(path), "workflow e2e_review_ok\n").unwrap();
    fixture.git(&review, &["commit", "-am", "Update review file"]);
    let to = fixture.git(&review, &["rev-parse", "HEAD"]);
    assert_eq!(to.len(), 40);
    let commits = service.list_worktree_commits("main", id).unwrap();
    assert_eq!(
        commits
            .iter()
            .map(|commit| commit.sha.as_str())
            .collect::<Vec<_>>(),
        [from.as_str(), to.as_str()]
    );

    let short = fixture.git(&review, &["rev-parse", "--short", "HEAD"]);
    let commit = service
        .get_diff_file_detail("main", id, path, Commit, Some(&short), None)
        .unwrap();
    assert_eq!(commit.target_ref, to);
    assert!(commit.unified_diff.contains("-workflow revised"));
    assert!(commit.unified_diff.contains("+workflow e2e_review_ok"));

    let range = service
        .get_diff_file_detail("main", id, path, Range, Some("review"), Some(&initial))
        .unwrap();
    assert_eq!(range.target_ref, format!("{initial}..{to}"));
    assert_eq!(range.summary.status, FileStatus::A);
    assert_eq!(range.old_content, None);
    assert_eq!(
        range.new_content.as_deref(),
        Some("workflow e2e_review_ok\n")
    );

    fs::write(main.join(path), "workflow main\n").unwrap();
    for (mode, pattern) in [(SearchMode::File, path), (SearchMode::Grep, "workflow")] {
        let query = SearchQuery {
            worktree_id: id.to_owned(),
            pattern: pattern.to_owned(),
            mode,
            case_sensitive: true,
            regex: false,
            max_results: 10,
            extensions: Vec::new(),
            include_tests: true,
        };
        let single = service.search_worktrees("main", &query).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].worktree_id, id);
        assert_eq!(single[0].path, path);
        if mode == SearchMode::Grep {
            assert_eq!(single[0].line, Some(1));
            assert_eq!(
                single[0].line_text.as_deref(),
                Some("workflow e2e_review_ok")
            );
        }
        let all = service
            .search_worktrees(
                "main",
                &SearchQuery {
                    worktree_id: "all".to_owned(),
                    ..query
                },
            )
            .unwrap();
        let mut worktrees: Vec<_> = all.iter().map(|hit| hit.worktree_name.as_str()).collect();
        worktrees.sort_unstable();
        assert_eq!(worktrees, ["main", "review"]);
        assert!(all.iter().all(|hit| hit.path == path));
    }

    let editors = [
        ExternalEditor::Code,
        ExternalEditor::Cursor,
        ExternalEditor::Zed,
    ];
    for choice in editors {
        service
            .open_in_external_editor("main", id, Some(path), choice)
            .unwrap();
    }
    let expected_path = dunce::canonicalize(review.join(path)).unwrap();
    assert!(expected_path.is_absolute());
    {
        let mut calls = editor.launches.lock().unwrap();
        assert_eq!(calls.len(), editors.len());
        for ((actual_editor, actual_path), expected_editor) in calls.iter().zip(editors) {
            assert_eq!(*actual_editor, expected_editor);
            assert_eq!(Path::new(actual_path), expected_path);
        }
        calls.clear();
    }

    for choice in editors {
        service
            .open_in_external_editor("main", id, None, choice)
            .unwrap();
    }
    let expected_worktree_dir = dunce::canonicalize(&review).unwrap();
    {
        let mut calls = editor.launches.lock().unwrap();
        assert_eq!(calls.len(), editors.len());
        for ((actual_editor, actual_path), expected_editor) in calls.iter().zip(editors) {
            assert_eq!(*actual_editor, expected_editor);
            assert_eq!(
                actual_path.as_str(),
                expected_worktree_dir.to_str().unwrap()
            );
        }
        calls.clear();
    }

    let project_id = service
        .get_workspace_context("main")
        .unwrap()
        .active_project_id
        .unwrap();
    for choice in editors {
        service
            .open_repository_root("main", &project_id, RootOpenTarget::Editor(choice))
            .unwrap();
    }
    let expected_root_dir = dunce::canonicalize(fixture.path()).unwrap();
    {
        let calls = editor.launches.lock().unwrap();
        assert_eq!(calls.len(), editors.len());
        for ((actual_editor, actual_path), expected_editor) in calls.iter().zip(editors) {
            assert_eq!(*actual_editor, expected_editor);
            assert_eq!(actual_path.as_str(), expected_root_dir.to_str().unwrap());
        }
    }

    let cwd = service
        .terminal_cwd("main", TerminalTargetKind::Worktree, id)
        .unwrap();
    assert_eq!(
        normalize_path(&cwd).unwrap(),
        normalize_path(&review).unwrap()
    );
    assert_pty_workflow(&cwd);
}

fn assert_pty_workflow(cwd: &Path) {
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
    let (exit, exited) = mpsc::channel();
    let id = manager
        .spawn(
            "main",
            cwd,
            80,
            24,
            move |_, data| {
                let _ = output.send(data);
            },
            move |id| {
                let _ = exit.send(id.to_owned());
            },
        )
        .unwrap();

    let (read, quit): (&[u8], &[u8]) = if cfg!(windows) {
        (b"Get-Content workflow.txt\r", b"exit\r")
    } else {
        (b"read line < workflow.txt; echo \"$line\"\n", b"exit\n")
    };
    let deadline = Instant::now() + Duration::from_secs(4);
    let marker = b"workflow e2e_review_ok";
    let mut data = Vec::new();
    if cfg!(windows) {
        // ConPTY waits for the terminal emulator to report the cursor position
        // before PowerShell can finish drawing its first prompt.
        let mut scanned = 0;
        while !data.windows(3).any(|part| part == b"PS ") {
            data.extend(
                chunks
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&data))),
            );
            while let Some(offset) = data[scanned..]
                .windows(4)
                .position(|part| part == b"\x1b[6n")
            {
                manager.write("main", &id, b"\x1b[1;1R").unwrap();
                scanned += offset + 4;
            }
            scanned = scanned.max(data.len().saturating_sub(3));
        }
    }
    manager.write("main", &id, read).unwrap();
    while !data.windows(marker.len()).any(|window| window == marker) {
        data.extend(
            chunks
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&data))),
        );
    }
    manager.write("main", &id, quit).unwrap();
    assert_eq!(
        exited
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap(),
        id
    );
    assert!(matches!(
        manager.write("main", &id, b"x"),
        Err(AppError::NotFound(_))
    ));
    manager.close("main", &id, 0).unwrap();
}

#[test]
fn opening_settings_creates_the_file_and_launches_the_selected_editor() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    let editor = Arc::new(RecordingEditor::default());
    let service = fixture.service(&repo, editor.clone());

    service
        .open_settings_in_editor(ExternalEditor::Code)
        .unwrap();
    let launches = editor.launches.lock().unwrap();
    let [(selected, path)] = launches.as_slice() else {
        panic!("expected one editor launch");
    };
    assert_eq!(*selected, ExternalEditor::Code);
    assert!(path.ends_with("/settings.jsonc"));
    assert_eq!(*path, normalize_path(Path::new(path)).unwrap());
    let defaults = service.get_app_settings().unwrap();
    assert_eq!(
        jsonc_parser::parse_to_serde_value::<nod_core::features::settings::model::AppSettings>(
            &fs::read_to_string(path).unwrap(),
            &jsonc_parser::ParseOptions::default(),
        )
        .unwrap(),
        defaults
    );
    let mut changed = defaults;
    changed.layout.project_bar.size = 999;
    assert_eq!(
        service
            .save_app_settings(changed)
            .unwrap()
            .layout
            .project_bar
            .size,
        320
    );
    assert_eq!(
        service.get_app_settings().unwrap().layout.project_bar.size,
        320
    );
}
