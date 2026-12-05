//! Security tests: worktree path boundary (`path_guard`) and option-like Git refs.

mod support;

use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use nod_core::features::diff::model::{validate_single_ref, DiffScopeType, FileStatus};
use nod_core::features::diff::port::DiffGitPort;
use nod_core::features::editor::{model::ExternalEditor, port::EditorPort};
use nod_core::features::search::model::{SearchMode, SearchQuery};
use nod_core::shared::hash::sha256_hex;
use nod_core::AppError;
use nod_lib::infra::editor_launcher::EditorLauncher;
use nod_lib::infra::git_runner::GitRunner;
use nod_lib::infra::path_guard::{normalize_path, resolve_in_worktree};
use support::GitFixture;
use tempfile::TempDir;

/// `<tmp>/wt` (the worktree, with `src/main.rs` and a `.git` dir) and
/// `<tmp>/outside/secret.txt`.
struct Layout {
    tmp: TempDir,
    wt: String,
}

impl Layout {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let wt_dir = tmp.path().join("wt");
        fs::create_dir_all(wt_dir.join("src")).unwrap();
        fs::create_dir_all(wt_dir.join(".git")).unwrap();
        fs::write(wt_dir.join(".git/config"), b"[core]\n").unwrap();
        fs::write(wt_dir.join("src/main.rs"), b"fn main() {}\n").unwrap();
        fs::write(wt_dir.join("foo..bar"), b"ok\n").unwrap();
        fs::create_dir_all(tmp.path().join("outside")).unwrap();
        fs::write(tmp.path().join("outside/secret.txt"), b"secret\n").unwrap();
        let wt = normalize_path(&wt_dir).unwrap();
        Self { tmp, wt }
    }

    fn wt_path(&self) -> std::path::PathBuf {
        self.tmp.path().join("wt")
    }

    fn outside(&self) -> std::path::PathBuf {
        self.tmp.path().join("outside")
    }
}

#[cfg(unix)]
fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Windows: a real directory symlink needs Developer Mode or admin rights
/// (`ERROR_PRIVILEGE_NOT_HELD`); fall back to a directory junction, a reparse
/// point that is resolved the same way and needs no privilege.
#[cfg(windows)]
fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    match std::os::windows::fs::symlink_dir(target, link) {
        Err(e) if e.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) => {
            let status = std::process::Command::new("cmd.exe")
                // A UNC cwd (e.g. a WSL checkout) makes cmd.exe print a warning.
                .current_dir(link.parent().unwrap_or(target))
                .raw_arg(format!(
                    "/C mklink /J \"{}\" \"{}\" >NUL",
                    link.display(),
                    target.display()
                ))
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other("mklink /J failed"))
            }
        }
        other => other,
    }
}

#[cfg(windows)]
const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

/// File symlink, or `Ok(false)` when the OS refuses it for lack of privilege
/// (Windows without Developer Mode; junctions cannot point at files).
fn try_symlink_file(target: &Path, link: &Path) -> io::Result<bool> {
    match symlink_file(target, link) {
        Ok(()) => Ok(true),
        #[cfg(windows)]
        Err(e) if e.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
fn symlink_file(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn symlink_file(target: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

fn assert_out_of_bounds(wt: &str, rel: &str) {
    let result = resolve_in_worktree(wt, rel);
    assert!(
        matches!(result, Err(AppError::PathOutOfBounds(_))),
        "expected PathOutOfBounds for {rel:?}, got {result:?}"
    );
}

#[test]
fn syntactically_invalid_paths_are_out_of_bounds() {
    let layout = Layout::new();
    let abs_outside = layout.outside().join("secret.txt");
    let abs_outside = abs_outside.to_str().unwrap();
    let abs_normalized = normalize_path(&layout.outside().join("secret.txt")).unwrap();
    for rel in [
        "..",
        "../outside/secret.txt",
        "src/../../outside/secret.txt",
        "src/..",
        abs_outside,
        abs_normalized.as_str(),
        "/etc/passwd",
        "C:/Windows/win.ini",
        "\\\\server\\share\\x",
        "//server/share/x",
        "src\\main.rs",
        "..\\outside\\secret.txt",
        "src/main.rs\0",
        "a\0b",
        ".git/config",
        ".GIT/config",
        ".bare/config",
        ".Bare/HEAD",
        ".git./config",
        ".git /config",
        "GIT~1/config",
        "src/.git/config",
    ] {
        assert_out_of_bounds(&layout.wt, rel);
    }
}

#[test]
fn file_names_containing_dots_are_allowed() {
    let layout = Layout::new();
    let root = dunce::canonicalize(layout.wt_path()).unwrap();
    assert_eq!(
        resolve_in_worktree(&layout.wt, "foo..bar").unwrap(),
        root.join("foo..bar")
    );
    assert_eq!(
        resolve_in_worktree(&layout.wt, "src/main.rs").unwrap(),
        root.join("src").join("main.rs")
    );
    assert!(resolve_in_worktree(&layout.wt, "src/not..yet..created").is_ok());
    assert!(resolve_in_worktree(&layout.wt, ".github/workflows/ci.yml").is_ok());
}

#[test]
fn symlinks_escaping_the_worktree_are_out_of_bounds() {
    let layout = Layout::new();
    let wt = layout.wt_path();
    symlink_dir(&layout.outside(), &wt.join("out_dir")).expect("create directory symlink");
    symlink_dir(&wt.join(".git"), &wt.join("meta")).expect("create metadata symlink");
    symlink_dir(&layout.outside().join("gone"), &wt.join("dangling"))
        .expect("create dangling symlink");
    let has_file_link =
        try_symlink_file(&layout.outside().join("secret.txt"), &wt.join("out_file"))
            .expect("create file symlink");

    if has_file_link {
        assert_out_of_bounds(&layout.wt, "out_file");
    } else {
        eprintln!("file symlinks need Developer Mode on Windows; directory junctions cover escape");
    }
    assert_out_of_bounds(&layout.wt, "out_dir");
    assert_out_of_bounds(&layout.wt, "out_dir/secret.txt");
    // Not yet existing file reached through an escaping directory symlink.
    assert_out_of_bounds(&layout.wt, "out_dir/new/created.txt");
    // Dangling symlink whose target cannot be verified.
    assert_out_of_bounds(&layout.wt, "dangling");
    // In-worktree symlink into Git metadata.
    assert_out_of_bounds(&layout.wt, "meta/config");
}

#[test]
fn symlinks_inside_the_worktree_are_allowed() {
    let layout = Layout::new();
    let wt = layout.wt_path();
    symlink_dir(&wt.join("src"), &wt.join("src_link")).expect("create directory symlink");
    let root = dunce::canonicalize(&wt).unwrap();
    assert_eq!(
        resolve_in_worktree(&layout.wt, "src_link/main.rs").unwrap(),
        root.join("src").join("main.rs")
    );
}

#[test]
fn option_like_git_refs_are_invalid_input() {
    for bad in ["-x", "--exec=evil", "--output=/tmp/x", "-"] {
        assert!(
            matches!(
                validate_single_ref("target_ref", bad),
                Err(AppError::InvalidInput(_))
            ),
            "core accepted {bad:?}"
        );
    }
    let tmp = tempfile::tempdir().unwrap();
    let wt = normalize_path(tmp.path()).unwrap();
    // Infra rejects too (defence in depth) without ever starting Git.
    let runner = GitRunner::new(tmp.path()).with_program("nod-test-no-such-git");
    assert!(matches!(
        runner.rev_parse_commit(&wt, "--exec=evil"),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        runner.show(&wt, "-p", "a.txt"),
        Err(AppError::InvalidInput(_))
    ));
    assert!(validate_single_ref("target_ref", "main").is_ok());
}

#[derive(Default)]
struct RecordingEditor {
    launches: Mutex<Vec<(ExternalEditor, String)>>,
}

impl EditorPort for RecordingEditor {
    fn resolve_target(&self, path: &str, relative: Option<&str>) -> Result<String, AppError> {
        EditorLauncher.resolve_target(path, relative)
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
fn search_and_tree_hide_external_symlinks_and_metadata_aliases() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    let outside = fixture.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("outside.txt"), "search-marker").unwrap();
    fs::write(repo.join("inside.txt"), "search-marker").unwrap();
    symlink_dir(&outside, &repo.join("external")).unwrap();
    for reserved in [".bare", "GIT~123"] {
        fs::create_dir(repo.join(reserved)).unwrap();
        fs::write(repo.join(reserved).join("outside.txt"), "search-marker").unwrap();
    }
    let file_link = try_symlink_file(&outside.join("outside.txt"), &repo.join("link.txt")).unwrap();

    let service = fixture.service(&repo, Arc::new(RecordingEditor::default()));
    let id = &service.get_repo_context("main").unwrap().worktrees[0].id;
    let tree = service.list_worktree_tree("main", id, None).unwrap();
    assert_eq!(
        tree.iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["inside.txt"]
    );
    assert!(matches!(
        service.list_worktree_tree("main", id, Some("external")),
        Err(AppError::PathOutOfBounds(_))
    ));
    for (mode, pattern) in [
        (SearchMode::File, ".txt"),
        (SearchMode::Grep, "search-marker"),
    ] {
        let results = service
            .search_worktrees(
                "main",
                &SearchQuery {
                    worktree_id: id.clone(),
                    pattern: pattern.to_owned(),
                    mode,
                    case_sensitive: true,
                    regex: false,
                    max_results: 10,
                    extensions: Vec::new(),
                    include_tests: true,
                },
            )
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].path, "inside.txt");
    }
    if file_link {
        assert!(matches!(
            service.read_worktree_file("main", id, "link.txt"),
            Err(AppError::PathOutOfBounds(_))
        ));
    }
}

#[test]
fn project_tree_never_follows_directory_links() {
    let fixture = GitFixture::new();
    let bare = fixture.init(true);
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("example.txt"), "outside").unwrap();
    let inside = fixture.path().join("inside");
    fs::create_dir(&inside).unwrap();
    fs::write(inside.join("example.txt"), "inside").unwrap();
    symlink_dir(outside.path(), &fixture.path().join("external")).unwrap();
    symlink_dir(&inside, &fixture.path().join("alias")).unwrap();
    let service = fixture.service(&bare, Arc::new(RecordingEditor::default()));
    let workspace = service.get_workspace_context("main").unwrap();
    let project = &workspace.projects[0];
    let root = service
        .list_project_tree("main", &project.id, None)
        .unwrap();
    for name in ["external", "alias"] {
        assert!(!root.iter().any(|entry| entry.name == name));
        assert!(matches!(
            service.list_project_tree("main", &project.id, Some(name)),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            service.read_project_file("main", &project.id, &format!("{name}/example.txt")),
            Err(AppError::PathOutOfBounds(_))
        ));
    }
}

#[test]
fn untracked_symlink_diff_displays_only_link_target() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    let outside = fixture.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let secret = "contents of the external dummy file";
    fs::write(outside.join("secret.txt"), secret).unwrap();
    let target = "../outside/secret.txt";
    if !try_symlink_file(Path::new(target), &repo.join("link.txt")).unwrap() {
        eprintln!("Windows file symlinks require Developer Mode or elevated privileges");
        return;
    }
    let service = fixture.service(&repo, Arc::new(RecordingEditor::default()));
    let id = &service.get_repo_context("main").unwrap().worktrees[0].id;
    let results = service
        .list_worktree_diff("main", id, DiffScopeType::Uncommitted, None, None)
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].path, "link.txt");
    assert_eq!(results[0].status, FileStatus::Untracked);
    assert_eq!(results[0].content_hash, sha256_hex(target.as_bytes()));
    let detail = service
        .get_diff_file_detail(
            "main",
            id,
            "link.txt",
            DiffScopeType::Uncommitted,
            None,
            None,
        )
        .unwrap();
    assert_eq!(detail.new_content.as_deref(), Some(target));
    assert!(detail.unified_diff.contains(&format!("+{target}")));
    assert!(!detail.unified_diff.contains(secret));
    assert!(matches!(
        service.read_worktree_file("main", id, "link.txt"),
        Err(AppError::PathOutOfBounds(_))
    ));
}

#[test]
fn editor_dispatches_only_allowed_editors_and_validated_absolute_paths() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    let file = repo.join("source file.txt");
    fs::write(&file, "content").unwrap();
    let outside = fixture.path().join("outside");
    fs::create_dir(&outside).unwrap();
    symlink_dir(&outside, &repo.join("external")).unwrap();

    let editor = Arc::new(RecordingEditor::default());
    let service = fixture.service(&repo, editor.clone());
    let id = &service.get_repo_context("main").unwrap().worktrees[0].id;
    let allowed = [
        ExternalEditor::Code,
        ExternalEditor::Cursor,
        ExternalEditor::Zed,
    ];
    for candidate in allowed {
        assert_eq!(
            serde_json::from_value::<ExternalEditor>(serde_json::json!(candidate.program()))
                .unwrap(),
            candidate
        );
        service
            .open_in_external_editor("main", id, Some("source file.txt"), candidate)
            .unwrap();
    }
    assert!(serde_json::from_str::<ExternalEditor>(r#""arbitrary-editor""#).is_err());
    for denied in ["../outside", ".git/config", "external"] {
        assert!(matches!(
            service.open_in_external_editor("main", id, Some(denied), ExternalEditor::Code),
            Err(AppError::PathOutOfBounds(_))
        ));
    }
    for character in ['%', '&', '!'] {
        let path = format!("bad{character}file.txt");
        fs::write(repo.join(&path), "content").unwrap();
        assert!(matches!(
            service.open_in_external_editor("main", id, Some(&path), ExternalEditor::Code),
            Err(AppError::InvalidInput(_))
        ));
    }
    // Some cmd.exe metacharacters cannot occur in Windows filenames.
    for character in nod_core::features::editor::model::CMD_META_CHARS {
        let path = format!("{}{character}", file.display());
        assert!(matches!(
            EditorLauncher.launch(ExternalEditor::Code, &path),
            Err(AppError::InvalidInput(_))
        ));
    }
    let canonical = dunce::canonicalize(&file).unwrap();
    let launches = editor.launches.lock().unwrap();
    assert_eq!(launches.len(), allowed.len());
    for ((actual, path), expected) in launches.iter().zip(allowed) {
        assert_eq!(*actual, expected);
        assert!(Path::new(path).is_absolute());
        assert_eq!(Path::new(path), canonical);
        assert!(!path.starts_with(r"\\?\"));
    }
}

#[test]
fn search_applies_worktree_ignore_rules_without_reading_linked_rules() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    fs::create_dir(repo.join("nested")).unwrap();
    fs::write(repo.join("nested/keep.txt"), "visible").unwrap();
    fs::write(repo.join("nested/hide.txt"), "ignored").unwrap();
    fs::write(repo.join(".gitignore"), "**/hide.txt\n").unwrap();
    let outside_rules = fixture.path().join("outside-rules");
    fs::write(&outside_rules, "keep.txt\n").unwrap();

    let service = fixture.service(&repo, Arc::new(RecordingEditor::default()));
    let id = service
        .get_repo_context("main")
        .unwrap()
        .worktrees
        .remove(0)
        .id;
    let query = SearchQuery {
        worktree_id: id,
        pattern: ".txt".to_owned(),
        mode: SearchMode::File,
        case_sensitive: true,
        regex: false,
        max_results: 10,
        extensions: Vec::new(),
        include_tests: true,
    };
    let assert_visible = || {
        let results = service.search_worktrees("main", &query).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].path, "nested/keep.txt");
    };
    assert_visible();

    let linked = try_symlink_file(&outside_rules, &repo.join("nested/.gitignore")).unwrap();
    assert_visible();

    fs::write(fixture.path().join(".gitignore"), "keep.txt\n").unwrap();
    assert_visible();
    if linked {
        fs::remove_file(repo.join(".gitignore")).unwrap();
        fs::rename(repo.join("nested/.gitignore"), repo.join(".gitignore")).unwrap();
        let results = service.search_worktrees("main", &query).unwrap();
        assert_eq!(results.len(), 2);
    }
}

#[test]
fn image_previews_cannot_follow_links_outside_the_worktree() {
    let fixture = GitFixture::new();
    let repo = fixture.init(false);
    let outside = fixture.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("photo.png"), b"\x89PNG").unwrap();
    symlink_dir(&outside, &repo.join("external")).unwrap();
    let service = fixture.service(&repo, Arc::new(RecordingEditor::default()));
    let id = &service.get_repo_context("main").unwrap().worktrees[0].id;
    assert!(matches!(
        service.read_worktree_file("main", id, "external/photo.png"),
        Err(AppError::PathOutOfBounds(_))
    ));
}
