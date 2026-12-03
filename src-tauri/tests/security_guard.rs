//! Security tests: worktree path boundary (`path_guard`) and option-like Git refs.

use std::fs;
use std::io;
use std::path::Path;

use nod_core::features::diff::model::validate_single_ref;
use nod_core::features::diff::port::DiffGitPort;
use nod_core::AppError;
use nod_lib::infra::git_runner::GitRunner;
use nod_lib::infra::path_guard::{normalize_path, resolve_in_worktree};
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
