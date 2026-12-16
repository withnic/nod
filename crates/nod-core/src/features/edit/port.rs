//! Ports for draft persistence and guarded worktree file writing.

use super::model::DraftDocument;
use crate::shared::error::AppError;

/// Local JSON persistence for unsaved editor drafts.
pub trait DraftStore: Send + Sync {
    fn load(&self) -> Result<Option<DraftDocument>, AppError>;
    fn save(&self, doc: &DraftDocument) -> Result<(), AppError>;
}

/// Guarded worktree file read/write and `.nod/` history writer.
pub trait FileEditPort: Send + Sync {
    /// Reads existing bytes of `rel_path` inside `worktree_path`, or `None` if missing.
    fn read_existing(
        &self,
        worktree_path: &str,
        rel_path: &str,
    ) -> Result<Option<Vec<u8>>, AppError>;

    /// Atomically writes `bytes` to `rel_path` inside `worktree_path` (validated by `path_guard`).
    fn write_worktree_file(
        &self,
        worktree_path: &str,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<(), AppError>;

    /// Reads an optional UTF-8 file under `<worktree_path>/.nod/`.
    fn read_nod_file(
        &self,
        worktree_path: &str,
        nod_rel_path: &str,
    ) -> Result<Option<String>, AppError>;

    /// Atomically writes a UTF-8 file under `<worktree_path>/.nod/` (creating parent dirs).
    fn write_nod_file(
        &self,
        worktree_path: &str,
        nod_rel_path: &str,
        content: &str,
    ) -> Result<(), AppError>;
}
