use super::model::GhOutcome;
use crate::AppError;

pub trait GhPort: Send + Sync {
    fn list_open_prs(&self, cwd: &str) -> Result<GhOutcome<String>, AppError>;
    fn list_all_prs(&self, cwd: &str) -> Result<GhOutcome<String>, AppError>;
    fn view_pr(&self, cwd: &str, number: u64) -> Result<GhOutcome<String>, AppError>;
    fn path_exists(&self, path: &str) -> Result<bool, AppError>;
    fn checkout_into_worktree(
        &self,
        cwd: &str,
        number: u64,
        branch: &str,
        path: &str,
    ) -> Result<(), AppError>;
    fn update_worktree(
        &self,
        worktree_path: &str,
        number: u64,
        branch: &str,
    ) -> Result<(), AppError>;
    fn view_run_failed_log(&self, cwd: &str, run_id: u64) -> Result<GhOutcome<String>, AppError>;
    fn rerun_failed_jobs(&self, cwd: &str, run_id: u64) -> Result<GhOutcome<()>, AppError>;
}

pub trait BrowserPort: Send + Sync {
    fn open(&self, url: &str) -> Result<(), AppError>;
}
