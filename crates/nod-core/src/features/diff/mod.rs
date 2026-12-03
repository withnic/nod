//! Diff listing / detail for the uncommitted, commit and range scopes,
//! worktree tree listing and file reading. Depends on `viewed` only.

pub mod model;
pub mod port;
pub mod service;

pub use model::{
    DiffDetail, DiffEntryContent, DiffFileSummary, DiffOutput, DiffScopeType, DiffSpec,
    FileContentResponse, FileRead, FileStatus, TreeEntry,
};
pub use port::{DiffGitPort, WorktreeFsPort};
pub use service::DiffService;
