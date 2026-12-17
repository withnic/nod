use serde::{Deserialize, Serialize};

use crate::features::repo::model::{normalize_abs_path, RepoContext, WorktreeInfo};
use crate::AppError;

pub const GITHUB_URL_PREFIX: &str = "https://github.com/";
const MAX_CI_EXCERPT_LINES: usize = 120;
const MAX_CI_EXCERPT_BYTES: usize = 6 * 1024;
const CI_CONTEXT_BEFORE: usize = 2;
const CI_CONTEXT_AFTER: usize = 6;
const CI_FALLBACK_TAIL_LINES: usize = 60;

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
pub struct FailedCiCheck {
    pub name: String,
    pub workflow_name: Option<String>,
    pub run_id: Option<u64>,
    pub job_id: Option<u64>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiFailureLogResult {
    pub run_id: u64,
    pub workflow_name: Option<String>,
    pub check_names: Vec<String>,
    pub total_lines: usize,
    pub excerpt_lines: usize,
    pub truncated: bool,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestSummary {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
    pub ci_url: Option<String>,
    #[serde(default)]
    pub failed_checks: Vec<FailedCiCheck>,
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
    name: Option<String>,
    context: Option<String>,
    workflow_name: Option<String>,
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

fn summarize_ci(checks: &[GhCheck], pr_url: &str) -> (CiState, Option<String>, Vec<FailedCiCheck>) {
    if checks.is_empty() {
        return (CiState::None, None, Vec::new());
    }
    let failed_checks: Vec<FailedCiCheck> = checks
        .iter()
        .filter(|check| check.ci_state() == CiState::Failure)
        .map(|check| {
            let valid_url = check
                .url()
                .filter(|url| validate_github_url(url).is_ok())
                .map(str::to_owned);
            let (run_id, job_id) = valid_url
                .as_deref()
                .map(parse_actions_ids)
                .unwrap_or((None, None));
            let name = check
                .name
                .as_deref()
                .or(check.context.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("CI check")
                .to_owned();
            let workflow_name = check
                .workflow_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            FailedCiCheck {
                name,
                workflow_name,
                run_id,
                job_id,
                url: valid_url,
            }
        })
        .collect();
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
    (state, Some(url), failed_checks)
}

impl From<GhPullRequest> for PullRequestSummary {
    fn from(pr: GhPullRequest) -> Self {
        let (ci_state, ci_url, failed_checks) = summarize_ci(
            pr.status_check_rollup.as_deref().unwrap_or_default(),
            &pr.url,
        );
        Self {
            number: pr.number,
            title: pr.title,
            author: pr.author.unwrap_or_default().login,
            url: pr.url,
            ci_url,
            failed_checks,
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

pub fn validate_run_id(run_id: u64) -> Result<(), AppError> {
    if run_id > 0 {
        Ok(())
    } else {
        Err(AppError::InvalidInput(
            "invalid GitHub Actions run ID".into(),
        ))
    }
}

/// Extracts `(run_id, job_id)` from a GitHub Actions URL (`/actions/runs/<run_id>[/job/<job_id>]`).
pub fn parse_actions_ids(url: &str) -> (Option<u64>, Option<u64>) {
    let Some((_, after_runs)) = url.split_once("/actions/runs/") else {
        return (None, None);
    };
    let mut parts = after_runs.split('/');
    let run_id = parts
        .next()
        .and_then(|s| s.split(['?', '#']).next())
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&id| id > 0);
    let job_id = match (parts.next(), parts.next()) {
        (Some("job" | "jobs"), Some(raw)) => raw
            .split(['?', '#'])
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&id| id > 0),
        _ => None,
    };
    (run_id, job_id)
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if matches!(chars.peek(), Some('[')) {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        if ch != '\r' {
            out.push(ch);
        }
    }
    out
}

fn strip_leading_timestamp(line: &str) -> &str {
    // GitHub Actions log lines begin with ISO-8601 UTC timestamps like "2026-12-17T01:02:03.1234567Z ".
    let bytes = line.as_bytes();
    if bytes.len() >= 21
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[16] == b':'
    {
        if let Some(space) = line.find(' ') {
            if line[..space].ends_with('Z') {
                return line[space + 1..].trim_start_matches('\u{feff}');
            }
        }
    }
    line
}

fn is_ci_error_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let trimmed = lower.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    [
        "##[error]",
        "error:",
        "error[e",
        "fatal:",
        "exception:",
        "traceback (most recent call last)",
        "panicked at",
        "thread '",
        "assertion",
        "test result: failed",
        "--- fail:",
        "failures:",
        "failed:",
        "npm err!",
        "pnpm err",
        "could not compile",
        "compilation failed",
        "process completed with exit code",
        "syntaxerror",
        "typeerror",
        "referenceerror",
        "cannot find ",
        "undefined reference",
        "segmentation fault",
    ]
    .iter()
    .any(|needle| trimmed.contains(needle))
        || trimmed.starts_with("fail ")
        || trimmed.starts_with("failed ")
        || trimmed.ends_with("... failed")
}

/// Extracts token-budgeted error excerpts from `gh run view --log-failed` output.
pub fn extract_ci_error_excerpt(raw_log: &str) -> (usize, usize, bool, String) {
    struct ParsedLine {
        section: Option<String>,
        text: String,
        is_error: bool,
    }

    let mut parsed: Vec<ParsedLine> = Vec::new();
    for raw in raw_log.lines() {
        let clean = strip_ansi(raw);
        let mut fields = clean.splitn(3, '\t');
        let (section, body) = match (fields.next(), fields.next(), fields.next()) {
            (Some(job), Some(step), Some(rest)) => (
                Some(format!("{} / {}", job.trim(), step.trim())),
                strip_leading_timestamp(rest),
            ),
            _ => (None, strip_leading_timestamp(&clean)),
        };
        let text = body.trim_end().to_owned();
        let is_error = is_ci_error_line(&text);
        parsed.push(ParsedLine {
            section,
            text,
            is_error,
        });
    }

    let total_lines = parsed.len();
    if total_lines == 0 {
        return (0, 0, false, String::new());
    }

    let mut keep = vec![false; total_lines];
    let mut any_error = false;
    for (idx, line) in parsed.iter().enumerate() {
        if line.is_error {
            any_error = true;
            let start = idx.saturating_sub(CI_CONTEXT_BEFORE);
            let end = (idx + CI_CONTEXT_AFTER + 1).min(total_lines);
            for slot in &mut keep[start..end] {
                *slot = true;
            }
        }
    }

    if !any_error {
        let mut remaining = CI_FALLBACK_TAIL_LINES;
        for idx in (0..total_lines).rev() {
            if !parsed[idx].text.trim().is_empty() {
                keep[idx] = true;
                remaining = remaining.saturating_sub(1);
                if remaining == 0 {
                    break;
                }
            }
        }
    }

    let mut out = String::new();
    let mut emitted_lines = 0usize;
    let mut truncated = false;
    let mut last_section: Option<&str> = None;
    let mut last_emitted_idx: Option<usize> = None;
    let mut last_text: Option<&str> = None;

    for (idx, line) in parsed.iter().enumerate() {
        if !keep[idx] {
            continue;
        }
        if line.text.trim().is_empty() && last_text.is_some_and(|t| t.trim().is_empty()) {
            continue;
        }
        if last_text == Some(line.text.as_str()) && line.is_error {
            continue;
        }
        let mut pending = String::new();
        if let Some(section) = line.section.as_deref() {
            if last_section != Some(section) {
                if !out.is_empty() {
                    pending.push('\n');
                }
                pending.push_str("=== ");
                pending.push_str(section);
                pending.push_str(" ===\n");
                last_section = Some(section);
                last_emitted_idx = Some(idx);
            }
        }
        if let Some(prev) = last_emitted_idx {
            if idx > prev + 1 && pending.is_empty() && !out.is_empty() {
                pending.push_str("...\n");
            }
        }
        pending.push_str(&line.text);
        pending.push('\n');

        if emitted_lines >= MAX_CI_EXCERPT_LINES || out.len() + pending.len() > MAX_CI_EXCERPT_BYTES
        {
            truncated = true;
            break;
        }
        out.push_str(&pending);
        emitted_lines += 1;
        last_emitted_idx = Some(idx);
        last_text = Some(line.text.as_str());
    }

    (
        total_lines,
        emitted_lines,
        truncated,
        out.trim_end().to_owned(),
    )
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
