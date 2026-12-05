//! I/O ports of the `diff` feature.
//!
//! * [`DiffGitPort`] - implemented by Infra `GitRunner` (plain Git invocations only).
//! * [`WorktreeFsPort`] - implemented by Infra `worktree_fs` (guarded file access).
//!
//! Every interpretation (scope resolution, empty tree fallback, hashing,
//! Stale Reset) happens in [`super::service::DiffService`].

use super::model::{DiffEntryContent, DiffSpec, FileRead, TreeEntry};
use crate::shared::error::AppError;

pub trait DiffGitPort: Send + Sync {
    /// Blame output for a regular file, if Git can annotate it.
    fn blame(
        &self,
        worktree_path: &str,
        rel_path: &str,
        target_rev: Option<&str>,
    ) -> Result<Option<String>, AppError>;

    /// Paths ignored by Git, preserving input spelling and directory suffixes.
    fn check_ignore(&self, worktree_path: &str, paths: &[String]) -> Result<Vec<String>, AppError>;

    /// `git status --porcelain=v1 -z --untracked-files=all` in `worktree_path`
    /// (metadata output, `\r\n` normalised).
    fn status(&self, worktree_path: &str) -> Result<String, AppError>;

    /// `git rev-parse --verify <rev>^{commit}` in `worktree_path`.
    /// Returns the resolved commit id, or `None` when `rev` does not resolve.
    /// `rev` has already been validated by Core (user refs never start with `-`).
    fn rev_parse_commit(&self, worktree_path: &str, rev: &str) -> Result<Option<String>, AppError>;

    /// `git diff --no-ext-diff --no-textconv --no-color -M <output flags> <from> [<to>] -- <paths>`
    /// in `worktree_path`. `NameStatus` / `Numstat` add `-z`. Returns the raw
    /// output bytes (patch bodies are never LF-normalised).
    fn diff(&self, worktree_path: &str, spec: &DiffSpec) -> Result<Vec<u8>, AppError>;

    /// `git show <rev>:<path>` raw blob bytes, or `None` when `path` does not
    /// exist in `rev`. A symlink blob is its link target string.
    fn show(&self, worktree_path: &str, rev: &str, path: &str)
        -> Result<Option<Vec<u8>>, AppError>;
}

/// The registered root used for listings and previews.
#[derive(Debug, Clone, Copy)]
pub enum FileTreeRoot<'a> {
    Worktree(&'a str),
    Project(&'a str),
}

pub trait WorktreeFsPort: Send + Sync {
    /// Reads `rel_path` for diffing / hashing **without following symlinks**
    /// (`symlink_metadata` + `read_link`): a regular file yields its bytes, a
    /// symlink its link target string - even when it points outside the
    /// worktree, whose contents must never be read. A missing entry is
    /// [`AppError::NotFound`].
    fn read_entry_for_diff(
        &self,
        worktree_path: &str,
        rel_path: &str,
    ) -> Result<DiffEntryContent, AppError>;

    /// Reads up to `max_bytes` leading bytes of a regular file. Project
    /// paths reject links and alternate spellings, while worktree paths
    /// may resolve links within that worktree.
    fn read_file(
        &self,
        root: FileTreeRoot<'_>,
        rel_path: &str,
        max_bytes: usize,
    ) -> Result<FileRead, AppError>;

    /// Direct children of `rel_dir` (`""` = root), excluding links and
    /// `.git` / `.bare`.
    fn list_dir(&self, root: FileTreeRoot<'_>, rel_dir: &str) -> Result<Vec<TreeEntry>, AppError>;
}
