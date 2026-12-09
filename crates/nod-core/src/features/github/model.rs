use serde::{Deserialize, Serialize};

use crate::features::repo::model::{normalize_abs_path, RepoContext, WorktreeInfo};
use crate::AppError;

pub const GITHUB_URL_PREFIX: &str = "https://github.com/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubStatus {
    Ok,
    GhNotFound,
    NotAuthenticated,
    NotGithubRepo,
    NoWorktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
    None,
}

impl From<&str> for ReviewDecision {
    fn from(value: &str) -> Self {
        match value {
            "APPROVED" => Self::Approved,
            "CHANGES_REQUESTED" => Self::ChangesRequested,
            "REVIEW_REQUIRED" => Self::ReviewRequired,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiState {
    Success,
    Failure,
    Pending,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestSummary {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
    pub ci_url: Option<String>,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub is_draft: bool,
    pub is_cross_repository: bool,
    pub review_decision: ReviewDecision,
    pub ci_state: CiState,
    pub updated_at: String,
    pub local_worktree_id: Option<String>,
    pub is_imported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestListResponse {
    pub project_id: String,
    pub status: GithubStatus,
    pub items: Vec<PullRequestSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestCheckoutResult {
    pub worktree_id: String,
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhOutcome<T> {
    Ok(T),
    GhNotFound,
    NotAuthenticated,
    NotGithubRepo,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct GhPullRequest {
    number: u64,
    title: String,
    author: Option<GhAuthor>,
    url: String,
    head_ref_name: String,
    head_ref_oid: String,
    base_ref_name: String,
    is_draft: bool,
    is_cross_repository: bool,
    review_decision: Option<String>,
    status_check_rollup: Option<Vec<GhCheck>>,
    updated_at: String,
    state: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct GhAuthor {
    login: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct GhCheck {
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    details_url: Option<String>,
    target_url: Option<String>,
}

impl GhCheck {
    fn ci_state(&self) -> CiState {
        match self.state.as_deref() {
            Some("FAILURE" | "ERROR") => CiState::Failure,
            Some("SUCCESS") => CiState::Success,
            Some(_) => CiState::Pending,
            None => match (self.status.as_deref(), self.conclusion.as_deref()) {
                (
                    _,
                    Some(
                        "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
                        | "STARTUP_FAILURE",
                    ),
                ) => CiState::Failure,
                (Some("COMPLETED"), Some("SUCCESS" | "NEUTRAL" | "SKIPPED")) => CiState::Success,
                _ => CiState::Pending,
            },
        }
    }

    fn url(&self) -> Option<&str> {
        if self.state.is_some() {
            self.target_url.as_deref()
        } else {
            self.details_url.as_deref()
        }
    }
}

fn summarize_ci(checks: &[GhCheck], pr_url: &str) -> (CiState, Option<String>) {
    if checks.is_empty() {
        return (CiState::None, None);
    }
    let failure = checks
        .iter()
        .find(|check| check.ci_state() == CiState::Failure);
    let pending = checks
        .iter()
        .find(|check| check.ci_state() == CiState::Pending);
    let state = if failure.is_some() {
        CiState::Failure
    } else if pending.is_some() {
        CiState::Pending
    } else {
        CiState::Success
    };
    let url = failure
        .or(pending)
        .and_then(GhCheck::url)
        .filter(|url| validate_github_url(url).is_ok())
        .map_or_else(
            || format!("{}/checks", pr_url.trim_end_matches('/')),
            str::to_owned,
        );
    (state, Some(url))
}

impl From<GhPullRequest> for PullRequestSummary {
    fn from(pr: GhPullRequest) -> Self {
        let (ci_state, ci_url) = summarize_ci(
            pr.status_check_rollup.as_deref().unwrap_or_default(),
            &pr.url,
        );
        Self {
            number: pr.number,
            title: pr.title,
            author: pr.author.unwrap_or_default().login,
            url: pr.url,
            ci_url,
            head_ref: pr.head_ref_name,
            head_sha: pr.head_ref_oid,
            base_ref: pr.base_ref_name,
            is_draft: pr.is_draft,
            is_cross_repository: pr.is_cross_repository,
            review_decision: pr.review_decision.as_deref().unwrap_or_default().into(),
            ci_state,
            updated_at: pr.updated_at,
            local_worktree_id: None,
            is_imported: false,
        }
    }
}

pub fn parse_pr_list(json: &str) -> Result<Vec<PullRequestSummary>, AppError> {
    let raw: Vec<GhPullRequest> = serde_json::from_str(json)
        .map_err(|_| AppError::GitCommandFailed("unexpected gh pr list output".into()))?;
    let mut items: Vec<PullRequestSummary> = raw.into_iter().map(Into::into).collect();
    // GitHub emits UTC timestamps in a fixed format.
    items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(items)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrState {
    pub number: u64,
    pub state: String,
    pub head_ref: String,
    pub head_sha: String,
    pub is_cross_repository: bool,
}

pub fn parse_pr_states(json: &str) -> Result<Vec<PrState>, AppError> {
    #[derive(Default, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct StateRow {
        number: Option<u64>,
        state: Option<String>,
        head_ref_name: Option<String>,
        head_ref_oid: Option<String>,
        is_cross_repository: Option<bool>,
    }

    let rows: Vec<StateRow> = serde_json::from_str(json)
        .map_err(|_| AppError::GitCommandFailed("unexpected gh pr list output".into()))?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let number = row.number.filter(|&number| number > 0)?;
            let state = row.state?;
            matches!(state.as_str(), "MERGED" | "CLOSED" | "OPEN").then(|| PrState {
                number,
                state,
                head_ref: row.head_ref_name.unwrap_or_default(),
                head_sha: row.head_ref_oid.unwrap_or_default(),
                // Require positive evidence that an ordinary branch is from this repository.
                is_cross_repository: row.is_cross_repository.unwrap_or(true),
            })
        })
        .collect())
}

pub fn parse_open_pr(json: &str) -> Result<PullRequestSummary, AppError> {
    let pr: GhPullRequest = serde_json::from_str(json)
        .map_err(|_| AppError::GitCommandFailed("unexpected gh pr view output".into()))?;
    if pr.state != "OPEN" {
        return Err(AppError::InvalidInput("pull request is not open".into()));
    }
    Ok(pr.into())
}

pub fn validate_github_url(url: &str) -> Result<(), AppError> {
    if url.starts_with(GITHUB_URL_PREFIX)
        && url.len() <= 2048
        && url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~/?#&=%:+@!$,;".contains(&b))
    {
        Ok(())
    } else {
        Err(AppError::InvalidInput("invalid GitHub URL".into()))
    }
}

pub fn validate_pr_number(number: u64) -> Result<(), AppError> {
    if (1..=u64::from(u32::MAX)).contains(&number) {
        Ok(())
    } else {
        Err(AppError::InvalidInput("invalid pull request number".into()))
    }
}

pub fn imported_branch(number: u64) -> String {
    format!("pr/{number}")
}

pub fn imported_pr_number(branch: &str) -> Option<u64> {
    let digits = branch.strip_prefix("pr/")?;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = digits.parse().ok()?;
    validate_pr_number(number).ok().map(|()| number)
}

pub fn match_worktree(pr: &mut PullRequestSummary, project_id: &str, worktrees: &[WorktreeInfo]) {
    let candidates = || {
        worktrees
            .iter()
            .filter(|worktree| worktree.project_id == project_id)
    };
    let branch = imported_branch(pr.number);
    let imported = candidates().find(|worktree| worktree.branch == branch);
    let matched = imported.or_else(|| {
        candidates().find(|worktree| {
            !pr.is_cross_repository && !pr.head_ref.is_empty() && worktree.branch == pr.head_ref
        })
    });
    pr.local_worktree_id = matched.map(|worktree| worktree.id.clone());
    pr.is_imported = imported.is_some();
}

pub fn checkout_path(repo: &RepoContext, number: u64) -> Result<String, AppError> {
    let root = normalize_abs_path(&repo.root_dir);
    let (parent, name) = root
        .rsplit_once('/')
        .filter(|(_, name)| !name.is_empty())
        .filter(|(parent, _)| {
            // A UNC share itself has no parent directory.
            !parent.starts_with("//") || parent[2..].contains('/')
        })
        .ok_or_else(|| AppError::InvalidInput("repository root has no parent directory".into()))?;
    if repo.is_bare {
        Ok(format!("{root}/pr-{number}"))
    } else {
        Ok(format!("{parent}/{name}.pr-{number}"))
    }
}

#[cfg(test)]
mod tests;
