//! External editor port. Implemented by Infra `editor_launcher`.

use super::model::ExternalEditor;
use crate::shared::error::AppError;

pub trait EditorPort: Send + Sync {
    /// Resolves the launch target with `path_guard` + `dunce::canonicalize`:
    /// the worktree root when `rel_path` is `None`, otherwise the file /
    /// directory below it. Returns an absolute path without the `\\?\`
    /// prefix; escapes are [`AppError::PathOutOfBounds`].
    fn resolve_target(
        &self,
        worktree_path: &str,
        rel_path: Option<&str>,
    ) -> Result<String, AppError>;

    /// Starts `editor` detached with `abs_path` as its only argument (no shell).
    fn launch(&self, editor: ExternalEditor, abs_path: &str) -> Result<(), AppError>;
}

/// Opens a folder in the OS file manager. Implemented by Infra `folder_opener`.
pub trait FolderOpenerPort: Send + Sync {
    /// Re-checks that `abs_path` (already validated by
    /// `EditorService::open_folder`) is an existing directory, then starts the
    /// file manager with it as a single argument (no shell).
    fn open_folder(&self, abs_path: &str) -> Result<(), AppError>;
}
