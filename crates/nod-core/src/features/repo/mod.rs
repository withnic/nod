//! Repository / worktree discovery, default branch and commit listing.

pub mod model;
pub mod port;
pub mod projects;
pub mod service;

pub use model::{CommitInfo, DefaultBranch, LogSpec, RepoContext, WorktreeEntry, WorktreeInfo};
pub use port::RepoGitPort;
pub use service::RepoService;
