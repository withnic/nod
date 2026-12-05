//! `WorktreeFsPort` implementation: guarded worktree file access.
//!
//! * [`WorktreeFs::read_entry_for_diff`] never follows symlinks: every path
//!   component is inspected with `symlink_metadata`; a symlink entry yields
//!   its `read_link` target string (Git semantics) and an entry below a
//!   symlinked directory does not exist for Git, so it is `NotFound`. The
//!   contents behind a symlink are never read, even when it points outside
//!   the worktree.
//! * [`WorktreeFs::read_file`] resolves through `path_guard`, so a symlink
//!   escaping the worktree is [`AppError::PathOutOfBounds`].
//! * [`WorktreeFs::list_dir`] walks one level with `follow_links(false)` and
//!   drops symlinks and `.git` / `.bare` (and their Windows aliases); hidden
//!   entries such as `.github/` are kept.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use nod_core::features::diff::model::{DiffEntryContent, FileRead, TreeEntry};
use nod_core::features::diff::port::{FileTreeRoot, WorktreeFsPort};
use nod_core::shared::rel_path::validate_rel_path;
use nod_core::AppError;

use super::path_guard::{is_link, resolve_diff_entry, resolve_in_project, resolve_in_worktree};

#[derive(Debug, Clone, Copy, Default)]
pub struct WorktreeFs;

impl WorktreeFs {
    pub fn new() -> Self {
        Self
    }
}

impl WorktreeFsPort for WorktreeFs {
    fn read_entry_for_diff(
        &self,
        worktree_path: &str,
        rel_path: &str,
    ) -> Result<DiffEntryContent, AppError> {
        let (path, kind) = resolve_diff_entry(worktree_path, rel_path)?;
        if kind.is_symlink() {
            let target = fs::read_link(&path).map_err(|e| not_found_or_io(rel_path, &e))?;
            return Ok(DiffEntryContent::Symlink(link_target_string(&target)));
        }
        if kind.is_file() {
            let bytes = fs::read(&path).map_err(|e| not_found_or_io(rel_path, &e))?;
            return Ok(DiffEntryContent::File(bytes));
        }
        // A directory (e.g. a nested repository) has no file contents.
        Err(AppError::NotFound(rel_path.to_string()))
    }

    fn read_file(
        &self,
        root: FileTreeRoot<'_>,
        rel_path: &str,
        max_bytes: usize,
    ) -> Result<FileRead, AppError> {
        let resolved = resolve_tree_path(root, rel_path)?;
        let meta = fs::metadata(&resolved).map_err(|e| not_found_or_io(rel_path, &e))?;
        if !meta.is_file() {
            return Err(AppError::InvalidInput(
                "path is not a regular file".to_string(),
            ));
        }
        let file = fs::File::open(&resolved).map_err(|e| not_found_or_io(rel_path, &e))?;
        let mut bytes = Vec::with_capacity(max_bytes.min(meta.len() as usize));
        file.take(max_bytes as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| io_error("failed to read file", &e))?;
        Ok(FileRead {
            size_bytes: meta.len(),
            bytes,
        })
    }

    fn list_dir(&self, root: FileTreeRoot<'_>, rel_dir: &str) -> Result<Vec<TreeEntry>, AppError> {
        let dir = resolve_tree_path(root, rel_dir)?;
        let meta = fs::metadata(&dir).map_err(|e| not_found_or_io(rel_dir, &e))?;
        if !meta.is_dir() {
            return Err(AppError::InvalidInput(
                "path is not a directory".to_string(),
            ));
        }
        let walker = WalkBuilder::new(&dir)
            .standard_filters(false)
            .hidden(false)
            .follow_links(false)
            .max_depth(Some(1))
            .build();
        let mut out = Vec::new();
        for entry in walker {
            let entry = entry.map_err(|_| AppError::Io("failed to list directory".to_string()))?;
            if entry.depth() == 0 || entry.path_is_symlink() {
                continue;
            }
            let Some(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink()
                || (matches!(root, FileTreeRoot::Project(_))
                    && fs::symlink_metadata(entry.path()).is_ok_and(|meta| is_link(&meta)))
            {
                continue;
            }
            let Some(name) = entry.file_name().to_str() else {
                continue;
            };
            let is_dir = file_type.is_dir();
            let size_bytes = if is_dir {
                None
            } else {
                entry.metadata().ok().map(|m| m.len())
            };
            let path = if rel_dir.is_empty() {
                name.to_string()
            } else {
                format!("{rel_dir}/{name}")
            };
            if validate_rel_path(&path).is_err() {
                continue;
            }
            out.push(TreeEntry {
                name: name.to_string(),
                path,
                is_dir,
                is_ignored: false,
                size_bytes,
            });
        }
        Ok(out)
    }
}

fn resolve_tree_path(root: FileTreeRoot<'_>, rel_path: &str) -> Result<PathBuf, AppError> {
    match root {
        FileTreeRoot::Worktree(root) => resolve_in_worktree(root, rel_path),
        FileTreeRoot::Project(root) => resolve_in_project(root, rel_path),
    }
}

/// Link target as Git stores it (`/` separators on Windows).
fn link_target_string(target: &Path) -> String {
    let text = target.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

fn not_found_or_io(rel_path: &str, e: &io::Error) -> AppError {
    match e.kind() {
        io::ErrorKind::NotFound => AppError::NotFound(rel_path.to_string()),
        _ => io_error("failed to access path", e),
    }
}

fn io_error(context: &str, e: &io::Error) -> AppError {
    AppError::Io(format!("{context}: {}", e.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::path_guard::normalize_path;

    fn setup() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/config"), b"[core]\n").unwrap();
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::write(root.join(".github/workflows/ci.yml"), b"on: push\n").unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.rs"), b"fn main() {}\n").unwrap();
        fs::write(root.join("README.md"), b"hello\n").unwrap();
        let wt = normalize_path(root).unwrap();
        (dir, wt)
    }

    #[test]
    fn reads_regular_files_for_diff() {
        let (_dir, wt) = setup();
        let fs_port = WorktreeFs::new();
        assert_eq!(
            fs_port.read_entry_for_diff(&wt, "src/main.rs").unwrap(),
            DiffEntryContent::File(b"fn main() {}\n".to_vec())
        );
        assert!(matches!(
            fs_port.read_entry_for_diff(&wt, "src/missing.rs"),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            fs_port.read_entry_for_diff(&wt, "src"),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            fs_port.read_entry_for_diff(&wt, ".git/config"),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            fs_port.read_entry_for_diff(&wt, "../x"),
            Err(AppError::PathOutOfBounds(_))
        ));
    }

    #[test]
    fn reads_bounded_prefix_and_reports_full_size() {
        let (_dir, wt) = setup();
        let read = WorktreeFs::new()
            .read_file(FileTreeRoot::Worktree(&wt), "README.md", 3)
            .unwrap();
        assert_eq!(read.size_bytes, 6);
        assert_eq!(read.bytes, b"hel");
        assert!(matches!(
            WorktreeFs::new().read_file(FileTreeRoot::Worktree(&wt), "src", 10),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            WorktreeFs::new().read_file(FileTreeRoot::Worktree(&wt), "nope.txt", 10),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn lists_direct_children_including_hidden_but_not_git() {
        let (_dir, wt) = setup();
        let mut names: Vec<(String, String, bool)> = WorktreeFs::new()
            .list_dir(FileTreeRoot::Worktree(&wt), "")
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.path, e.is_dir))
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                (".github".into(), ".github".into(), true),
                ("README.md".into(), "README.md".into(), false),
                ("src".into(), "src".into(), true),
            ]
        );
        let nested = WorktreeFs::new()
            .list_dir(FileTreeRoot::Worktree(&wt), ".github/workflows")
            .unwrap();
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].path, ".github/workflows/ci.yml");
        assert_eq!(nested[0].size_bytes, Some(9));
        assert!(matches!(
            WorktreeFs::new().list_dir(FileTreeRoot::Worktree(&wt), ".git"),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            WorktreeFs::new().list_dir(FileTreeRoot::Worktree(&wt), "README.md"),
            Err(AppError::InvalidInput(_))
        ));
    }
}
