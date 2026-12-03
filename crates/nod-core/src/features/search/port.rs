//! Search port. Implemented by Infra `searcher` (`ignore::WalkBuilder` with
//! `follow_links(false)`, `hidden(false)`, `git_ignore(true)`, `.git` / `.bare`
//! excluded, binary and > 2 MiB files skipped in grep mode).

use super::model::{SearchHit, SearchRequest, SearchTarget};
use crate::shared::error::AppError;

pub trait SearchPort: Send + Sync {
    /// Searches one worktree and returns at most `limit` hits.
    fn search(
        &self,
        target: &SearchTarget,
        request: &SearchRequest,
        limit: usize,
    ) -> Result<Vec<SearchHit>, AppError>;
}
