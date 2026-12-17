//! Git I/O port of the `repo` feature. Implemented by Infra `GitRunner`.
//!
//! Every method is a single, plain Git invocation; interpretation happens in
//! [`super::service::RepoService`]. Metadata output is returned with `\r\n`
//! normalised to `\n`.

use super::model::{BranchTrackInfo, LogSpec};
use super::projects::ProjectsState;
use crate::shared::error::AppError;

pub trait ProjectsStore: Send + Sync {
    fn load(&self) -> Result<ProjectsState, AppError>;
    fn save(&self, state: &ProjectsState) -> Result<(), AppError>;
}

pub trait RepoGitPort: Send + Sync {
    /// `git worktree list --porcelain` run against the launched repository.
    fn worktree_list(&self) -> Result<String, AppError>;

    /// `git status --porcelain=v1 -z --untracked-files=all` in `worktree_path`.
    fn status(&self, worktree_path: &str) -> Result<String, AppError>;

    /// `git symbolic-ref refs/remotes/origin/HEAD`, e.g.
    /// `Some("refs/remotes/origin/main")`; `None` when not set.
    fn origin_head(&self) -> Result<Option<String>, AppError>;

    /// Whether `refs/heads/<name>` exists (`git show-ref --verify --quiet`).
    fn local_branch_exists(&self, name: &str) -> Result<bool, AppError>;

    /// `git for-each-ref --format=%(refname:short) refs/heads` in output order.
    fn local_branches(&self) -> Result<Vec<String>, AppError>;

    /// `git merge-base <base_ref> HEAD` in `worktree_path`; `None` when unresolved.
    fn merge_base(&self, worktree_path: &str, base_ref: &str) -> Result<Option<String>, AppError>;

    /// `git log --no-color -z --format=<LOG_FORMAT>` with the arguments described
    /// by `spec`, in `worktree_path`. Returns the raw output.
    fn log(&self, worktree_path: &str, spec: &LogSpec) -> Result<String, AppError>;

    /// Upstream and ahead/behind tracking metadata for every local branch.
    fn branch_tracking(&self) -> Result<Vec<BranchTrackInfo>, AppError>;

    /// Configured Git remote names (`git remote`), in output order.
    fn remotes(&self) -> Result<Vec<String>, AppError>;

    /// Safe (non-force) `git push` of `local_branch` to `remote`.
    fn push_branch(
        &self,
        worktree_path: &str,
        remote: &str,
        local_branch: &str,
        remote_ref: Option<&str>,
        set_upstream: bool,
    ) -> Result<(), AppError>;
}
