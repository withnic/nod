use std::sync::Arc;

use super::model::{
    checkout_path, extract_ci_error_excerpt, imported_branch, imported_pr_number, match_worktree,
    parse_open_pr, parse_pr_list, parse_pr_states, validate_github_url, validate_pr_number,
    validate_run_id, CiFailureLogResult, GhOutcome, GithubStatus, PrState,
    PullRequestCheckoutResult, PullRequestListResponse,
};
use super::port::{BrowserPort, GhPort};
use crate::features::repo::model::WorktreeInfo;
use crate::features::repo::service::RepoService;
use crate::AppError;

pub struct GithubService {
    gh: Arc<dyn GhPort>,
    browser: Arc<dyn BrowserPort>,
}

impl GithubService {
    pub fn new(gh: Arc<dyn GhPort>, browser: Arc<dyn BrowserPort>) -> Self {
        Self { gh, browser }
    }

    pub fn list_pull_requests(
        &self,
        project_id: &str,
        repo: &RepoService,
    ) -> Result<PullRequestListResponse, AppError> {
        let worktrees = repo.list_worktrees()?;
        let mut response = PullRequestListResponse {
            project_id: project_id.into(),
            status: GithubStatus::NoWorktree,
            items: Vec::new(),
        };
        if let Some(worktree) = gh_worktree(&worktrees) {
            response.status = match self.gh.list_open_prs(&worktree.path)? {
                GhOutcome::Ok(json) => {
                    response.items = parse_pr_list(&json)?;
                    for pr in &mut response.items {
                        match_worktree(pr, project_id, &worktrees);
                    }
                    GithubStatus::Ok
                }
                GhOutcome::GhNotFound => GithubStatus::GhNotFound,
                GhOutcome::NotAuthenticated => GithubStatus::NotAuthenticated,
                GhOutcome::NotGithubRepo => GithubStatus::NotGithubRepo,
            };
        }
        Ok(response)
    }

    pub fn list_pr_states(
        &self,
        repo: &RepoService,
    ) -> Result<Option<GhOutcome<Vec<PrState>>>, AppError> {
        let worktrees = repo.list_worktrees()?;
        let Some(worktree) = gh_worktree(&worktrees) else {
            return Ok(None);
        };
        let outcome = match self.gh.list_all_prs(&worktree.path)? {
            GhOutcome::Ok(json) => GhOutcome::Ok(parse_pr_states(&json)?),
            GhOutcome::GhNotFound => GhOutcome::GhNotFound,
            GhOutcome::NotAuthenticated => GhOutcome::NotAuthenticated,
            GhOutcome::NotGithubRepo => GhOutcome::NotGithubRepo,
        };
        Ok(Some(outcome))
    }

    pub fn checkout_pull_request(
        &self,
        project_id: &str,
        repo_service: &RepoService,
        number: u64,
    ) -> Result<PullRequestCheckoutResult, AppError> {
        validate_pr_number(number)?;
        let repo = repo_service.get_repo_context()?;
        let worktree = gh_worktree(&repo.worktrees)
            .ok_or_else(|| AppError::NotFound("project worktree".into()))?;
        let json = match self.gh.view_pr(&worktree.path, number)? {
            GhOutcome::Ok(json) => json,
            GhOutcome::GhNotFound => return Err(AppError::NotFound("gh".into())),
            GhOutcome::NotAuthenticated => {
                return Err(AppError::GitCommandFailed(
                    "gh pr view: not_authenticated".into(),
                ))
            }
            GhOutcome::NotGithubRepo => {
                return Err(AppError::GitCommandFailed(
                    "gh pr view: not_github_repo".into(),
                ))
            }
        };
        let mut pr = parse_open_pr(&json)?;
        if pr.number != number {
            return Err(AppError::GitCommandFailed(
                "unexpected gh pr view number".into(),
            ));
        }
        match_worktree(&mut pr, project_id, &repo.worktrees);
        if let Some(worktree_id) = pr.local_worktree_id {
            return Ok(PullRequestCheckoutResult {
                worktree_id,
                created: false,
            });
        }
        let path = checkout_path(&repo, number)?;
        if self.gh.path_exists(&path)? {
            return Err(AppError::InvalidInput(
                "checkout path already exists".into(),
            ));
        }
        self.gh
            .checkout_into_worktree(&worktree.path, number, &imported_branch(number), &path)?;
        let created = repo_service
            .list_worktrees()?
            .into_iter()
            .find(|worktree| worktree.path == path)
            .ok_or_else(|| AppError::NotFound("new pull request worktree".into()))?;
        Ok(PullRequestCheckoutResult {
            worktree_id: created.id,
            created: true,
        })
    }

    pub fn update_pull_request_worktree(&self, worktree: &WorktreeInfo) -> Result<(), AppError> {
        let number = imported_pr_number(&worktree.branch).ok_or_else(|| {
            AppError::InvalidInput("worktree is not an imported pull request".into())
        })?;
        if worktree.dirty_count > 0 {
            return Err(AppError::InvalidInput("uncommitted changes".into()));
        }
        self.gh
            .update_worktree(&worktree.path, number, &worktree.branch)
    }

    pub fn open_github_url(&self, url: &str) -> Result<(), AppError> {
        validate_github_url(url)?;
        self.browser.open(url)
    }

    pub fn get_ci_failure_log(
        &self,
        repo: &RepoService,
        run_id: u64,
        workflow_name: Option<String>,
        check_names: Vec<String>,
    ) -> Result<CiFailureLogResult, AppError> {
        validate_run_id(run_id)?;
        let worktrees = repo.list_worktrees()?;
        let worktree =
            gh_worktree(&worktrees).ok_or_else(|| AppError::NotFound("project worktree".into()))?;
        let raw_log = match self.gh.view_run_failed_log(&worktree.path, run_id)? {
            GhOutcome::Ok(log) => log,
            GhOutcome::GhNotFound => return Err(AppError::NotFound("gh".into())),
            GhOutcome::NotAuthenticated => {
                return Err(AppError::GitCommandFailed(
                    "gh run view: not_authenticated".into(),
                ))
            }
            GhOutcome::NotGithubRepo => {
                return Err(AppError::GitCommandFailed(
                    "gh run view: not_github_repo".into(),
                ))
            }
        };
        let (total_lines, excerpt_lines, truncated, excerpt) = extract_ci_error_excerpt(&raw_log);
        Ok(CiFailureLogResult {
            run_id,
            workflow_name,
            check_names,
            total_lines,
            excerpt_lines,
            truncated,
            excerpt,
        })
    }

    pub fn rerun_failed_ci(&self, repo: &RepoService, run_id: u64) -> Result<(), AppError> {
        validate_run_id(run_id)?;
        let worktrees = repo.list_worktrees()?;
        let worktree =
            gh_worktree(&worktrees).ok_or_else(|| AppError::NotFound("project worktree".into()))?;
        match self.gh.rerun_failed_jobs(&worktree.path, run_id)? {
            GhOutcome::Ok(()) => Ok(()),
            GhOutcome::GhNotFound => Err(AppError::NotFound("gh".into())),
            GhOutcome::NotAuthenticated => Err(AppError::GitCommandFailed(
                "gh run rerun: not_authenticated".into(),
            )),
            GhOutcome::NotGithubRepo => Err(AppError::GitCommandFailed(
                "gh run rerun: not_github_repo".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests;

fn gh_worktree(worktrees: &[WorktreeInfo]) -> Option<&WorktreeInfo> {
    worktrees
        .iter()
        .find(|worktree| worktree.is_main)
        .or_else(|| worktrees.first())
}
