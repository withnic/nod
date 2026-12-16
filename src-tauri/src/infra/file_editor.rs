//! `FileEditPort` implementation: guarded worktree file writes and `.nod/` AI edit history.

use std::fs;
use std::io;

use nod_core::features::edit::model::NOD_DIR_NAME;
use nod_core::features::edit::port::FileEditPort;
use nod_core::shared::rel_path::validate_rel_path;
use nod_core::AppError;

use super::atomic_fs::write_atomic;
use super::path_guard::{is_link, resolve_in_worktree};

#[derive(Debug, Clone, Copy, Default)]
pub struct WorktreeFileEditor;

impl WorktreeFileEditor {
    pub fn new() -> Self {
        Self
    }
}

impl FileEditPort for WorktreeFileEditor {
    fn read_existing(
        &self,
        worktree_path: &str,
        rel_path: &str,
    ) -> Result<Option<Vec<u8>>, AppError> {
        let resolved = resolve_in_worktree(worktree_path, rel_path)?;
        match fs::symlink_metadata(&resolved) {
            Ok(meta) => {
                if is_link(&meta) {
                    return Err(AppError::PathOutOfBounds(
                        "editing symbolic links is not allowed".into(),
                    ));
                }
                if !meta.is_file() {
                    return Err(AppError::InvalidInput("path is not a regular file".into()));
                }
                fs::read(&resolved)
                    .map(Some)
                    .map_err(|e| AppError::Io(format!("failed to read file: {}", e.kind())))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(AppError::Io(format!("failed to access file: {}", e.kind()))),
        }
    }

    fn write_worktree_file(
        &self,
        worktree_path: &str,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<(), AppError> {
        let resolved = resolve_in_worktree(worktree_path, rel_path)?;
        if let Ok(meta) = fs::symlink_metadata(&resolved) {
            if is_link(&meta) {
                return Err(AppError::PathOutOfBounds(
                    "writing through a symbolic link is not allowed".into(),
                ));
            }
            if !meta.is_file() {
                return Err(AppError::InvalidInput(
                    "target is not a regular file".into(),
                ));
            }
        }
        write_atomic(&resolved, bytes)
    }

    fn read_nod_file(
        &self,
        worktree_path: &str,
        nod_rel_path: &str,
    ) -> Result<Option<String>, AppError> {
        let full_rel = format!("{NOD_DIR_NAME}/{nod_rel_path}");
        validate_rel_path(&full_rel)?;
        let resolved = resolve_in_worktree(worktree_path, &full_rel)?;
        match fs::read_to_string(&resolved) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(AppError::Io(format!(
                "failed to read .nod file: {}",
                e.kind()
            ))),
        }
    }

    fn write_nod_file(
        &self,
        worktree_path: &str,
        nod_rel_path: &str,
        content: &str,
    ) -> Result<(), AppError> {
        let full_rel = format!("{NOD_DIR_NAME}/{nod_rel_path}");
        validate_rel_path(&full_rel)?;
        let resolved = resolve_in_worktree(worktree_path, &full_rel)?;
        if let Ok(meta) = fs::symlink_metadata(&resolved) {
            if is_link(&meta) {
                return Err(AppError::PathOutOfBounds(
                    "writing through a symbolic link in .nod is not allowed".into(),
                ));
            }
        }
        write_atomic(&resolved, content.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::path_guard::normalize_path;

    #[test]
    fn writes_worktree_file_and_nod_history_and_blocks_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let wt = normalize_path(dir.path()).unwrap();
        let editor = WorktreeFileEditor::new();

        editor
            .write_worktree_file(&wt, "src/lib.rs", b"pub fn hi() {}\n")
            .unwrap();
        assert_eq!(
            editor.read_existing(&wt, "src/lib.rs").unwrap().as_deref(),
            Some(b"pub fn hi() {}\n".as_slice())
        );

        editor
            .write_nod_file(&wt, "edits/LATEST.md", "# Edits\n")
            .unwrap();
        assert_eq!(
            editor
                .read_nod_file(&wt, "edits/LATEST.md")
                .unwrap()
                .as_deref(),
            Some("# Edits\n")
        );

        assert!(matches!(
            editor.write_worktree_file(&wt, "../escape.rs", b"x"),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            editor.write_worktree_file(&wt, ".git/config", b"x"),
            Err(AppError::PathOutOfBounds(_))
        ));
    }
}
