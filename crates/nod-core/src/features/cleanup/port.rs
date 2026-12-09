use super::model::{DeleteBranchOutcome, LocalBranch};
use crate::AppError;

pub trait CleanupGitPort: Send + Sync {
    fn local_branch_refs(&self) -> Result<Vec<LocalBranch>, AppError>;
    fn is_ancestor(&self, tip: &str, of_ref: &str) -> Result<bool, AppError>;
    fn rev_parse(&self, rev: &str) -> Result<Option<String>, AppError>;
    fn first_parent_boundary(&self, tip: &str, of_ref: &str) -> Result<Option<String>, AppError>;
    fn count_unreachable(&self, tip: &str, merge_base_ref: Option<&str>)
        -> Result<usize, AppError>;
    fn fetch_prune(&self) -> Result<(), AppError>;
    fn remove_worktree(&self, path: &str) -> Result<(), AppError>;
    fn delete_branch(&self, branch: &str, force: bool) -> Result<DeleteBranchOutcome, AppError>;
    fn prune_worktrees(&self) -> Result<(), AppError>;
    /// The branch and upstream arguments are fully qualified refs.
    fn ahead_behind(&self, branch: &str, upstream: &str) -> Result<(usize, usize), AppError>;
    /// The branch argument is a short local branch name. Git must compare the old SHA.
    fn update_branch_ref(&self, branch: &str, new_sha: &str, old_sha: &str)
        -> Result<(), AppError>;
    fn fast_forward_worktree(&self, worktree_path: &str, new_sha: &str) -> Result<(), AppError>;
}
