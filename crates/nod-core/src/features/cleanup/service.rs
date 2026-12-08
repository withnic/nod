use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use super::model::{
    base_branch_state, classify, is_base_branch, BaseBranchState, BaseBranchStatus,
    BaseBranchUpdateItem, BaseBranchUpdateOutcome, BaseBranchUpdateResult, BaseBranchUpdateTarget,
    ClassifyInput, CleanupBlock, CleanupFetchOutcome, CleanupGithubStatus, CleanupItem,
    CleanupItemResult, CleanupKind, CleanupOutcome, CleanupPlan, CleanupReason, CleanupResult,
    CleanupStatus, CleanupTarget, CleanupWorktree, DeleteBranchOutcome, LocalBranch, TipFacts,
};
use super::port::CleanupGitPort;
use crate::features::github::model::{GhOutcome, PrState};
use crate::features::github::service::GithubService;
use crate::features::repo::model::{
    normalize_abs_path, DefaultBranch, WorktreeEntry, WorktreeInfo,
};
use crate::features::repo::service::{worktree_id_for, RepoService};
use crate::AppError;

pub struct CleanupService {
    git: Arc<dyn CleanupGitPort>,
    operation: Mutex<()>,
}

struct Snapshot {
    entries: Vec<WorktreeEntry>,
    worktrees: Vec<WorktreeInfo>,
    branches: Vec<LocalBranch>,
    default_branch: DefaultBranch,
}

impl Snapshot {
    fn worktree_candidates(&self) -> Vec<CleanupWorktree<'_>> {
        let branches_by_id: HashMap<_, _> = self
            .entries
            .iter()
            .filter(|entry| !entry.is_bare && !entry.is_prunable)
            .map(|entry| {
                (
                    worktree_id_for(&normalize_abs_path(&entry.path)),
                    entry_branch(entry),
                )
            })
            .collect();
        self.worktrees
            .iter()
            .map(|info| CleanupWorktree {
                info,
                branch: branches_by_id.get(&info.id).copied().flatten(),
            })
            .collect()
    }

    fn worktree(&self, id: &str) -> Option<&WorktreeInfo> {
        self.worktrees.iter().find(|worktree| worktree.id == id)
    }
}

impl CleanupService {
    pub fn new(git: Arc<dyn CleanupGitPort>) -> Self {
        Self {
            git,
            operation: Mutex::new(()),
        }
    }

    pub fn plan(
        &self,
        project_id: &str,
        repo: &RepoService,
        github: Option<&GithubService>,
        protected: &[String],
        fetch: bool,
    ) -> Result<CleanupPlan, AppError> {
        let _guard = self.lock()?;
        let fetch = fetch.then(|| match self.git.fetch_prune() {
            Ok(()) => CleanupFetchOutcome::Ok,
            Err(_) => CleanupFetchOutcome::Failed,
        });
        let snapshot = self.snapshot(repo)?;
        let mut plan = self.classify_snapshot(project_id, repo, github, protected, &snapshot)?;
        plan.fetch = fetch;
        Ok(plan)
    }

    pub fn delete(
        &self,
        project_id: &str,
        repo: &RepoService,
        github: Option<&GithubService>,
        protected: &[String],
        targets: &[CleanupTarget],
    ) -> Result<CleanupResult, AppError> {
        let _guard = self.lock()?;
        let snapshot = self.snapshot(repo)?;
        let plan = self.classify_snapshot(project_id, repo, github, protected, &snapshot)?;
        let stale_branches: HashSet<_> = snapshot
            .entries
            .iter()
            .filter(|entry| entry.is_prunable)
            .filter_map(entry_branch)
            .collect();

        let mut seen = HashSet::new();
        let mut targets: Vec<_> = targets
            .iter()
            .filter(|target| seen.insert(target_key(target)))
            .collect();
        targets.sort_by_key(|target| match target.kind {
            CleanupKind::StaleWorktrees => 0,
            CleanupKind::Worktree => 1,
            CleanupKind::Branch => 2,
        });
        let mut pruned = false;
        let mut items = Vec::new();
        for target in targets {
            let item = plan.items.iter().find(|item| {
                (
                    item.kind,
                    match item.kind {
                        CleanupKind::Worktree => item.worktree_id.as_deref(),
                        CleanupKind::Branch => item.branch.as_deref(),
                        CleanupKind::StaleWorktrees => None,
                    },
                ) == target_key(target)
            });
            let (outcome, detail) = match item {
                None => skipped("not_found"),
                Some(item) => self.delete_item(target, item, &snapshot, &stale_branches, pruned),
            };
            if target.kind == CleanupKind::StaleWorktrees && outcome == CleanupOutcome::Deleted {
                pruned = true;
            }
            items.push(CleanupItemResult {
                target: target.clone(),
                outcome,
                detail: detail.map(str::to_owned),
            });
        }
        Ok(CleanupResult {
            project_id: project_id.into(),
            items,
        })
    }

    pub fn update_base_branches(
        &self,
        project_id: &str,
        repo: &RepoService,
        targets: &[BaseBranchUpdateTarget],
    ) -> Result<BaseBranchUpdateResult, AppError> {
        let _guard = self.lock()?;
        let snapshot = self.snapshot(repo)?;
        let bases = self.base_branches(&snapshot)?;
        let mut seen = HashSet::new();
        let items = targets
            .iter()
            .filter(|target| seen.insert(target.branch.as_str()))
            .map(|target| {
                let status = bases.iter().find(|base| base.branch == target.branch);
                let (outcome, detail) = self.update_base_branch(target, status, &snapshot);
                BaseBranchUpdateItem {
                    branch: target.branch.clone(),
                    outcome,
                    detail: detail.map(str::to_owned),
                }
            })
            .collect();
        Ok(BaseBranchUpdateResult {
            project_id: project_id.into(),
            items,
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, ()>, AppError> {
        self.operation
            .lock()
            .map_err(|_| AppError::Io("cleanup lock poisoned".into()))
    }

    fn snapshot(&self, repo: &RepoService) -> Result<Snapshot, AppError> {
        let entries = repo.worktree_entries()?;
        let default_branch = repo.resolve_default_branch()?;
        // Use the same raw entries for checkout identity and worktree status.
        let worktrees = repo.list_worktrees_from_entries(&entries, &default_branch)?;
        let branches = self.git.local_branch_refs()?;
        Ok(Snapshot {
            entries,
            worktrees,
            branches,
            default_branch,
        })
    }

    fn classify_snapshot(
        &self,
        project_id: &str,
        repo: &RepoService,
        github: Option<&GithubService>,
        protected: &[String],
        snapshot: &Snapshot,
    ) -> Result<CleanupPlan, AppError> {
        let worktrees = snapshot.worktree_candidates();
        let (github, prs) = list_prs(github, repo);
        let default_branch = &snapshot.default_branch;
        let comparison_ref = match default_branch.merge_base_ref.as_str() {
            "" => None,
            _ if default_branch.name.is_empty() => None,
            name if name == default_branch.name => Some(local_ref(name)),
            name => Some(format!("refs/remotes/{name}")),
        };
        let comparison_tip = match comparison_ref.as_deref() {
            Some(reference) => self.git.rev_parse(reference)?,
            None => None,
        };
        let comparison_ref = comparison_ref
            .as_deref()
            .filter(|_| comparison_tip.is_some());

        let mut heads = HashMap::new();
        for worktree in &worktrees {
            heads
                .entry(worktree.info.head_sha.as_str())
                .and_modify(|has_branch| *has_branch |= worktree.branch.is_some())
                .or_insert(worktree.branch.is_some());
        }
        for branch in &snapshot.branches {
            heads.insert(branch.tip.as_str(), true);
        }
        heads.remove("");
        let mut tips = HashMap::new();
        for (head, has_branch) in heads {
            let unreachable = self.git.count_unreachable(head, comparison_ref)?;
            let mut facts = TipFacts {
                unreachable,
                ..TipFacts::default()
            };
            if let Some(reference) = comparison_ref
                .filter(|_| has_branch && comparison_tip.as_deref().is_some_and(|tip| tip != head))
            {
                facts.is_ancestor = self.git.is_ancestor(head, reference)?;
                if facts.is_ancestor {
                    facts.first_parent_boundary =
                        self.git.first_parent_boundary(head, reference)?;
                }
            }
            tips.insert(head.to_owned(), facts);
        }

        let items = classify(&ClassifyInput {
            default_branch: &default_branch.name,
            comparison_tip: comparison_tip.as_deref(),
            root_dir: repo.root_dir(),
            is_bare: snapshot.entries.iter().any(|entry| entry.is_bare),
            protected,
            worktrees: &worktrees,
            branches: &snapshot.branches,
            stale_count: snapshot
                .entries
                .iter()
                .filter(|entry| entry.is_prunable)
                .count(),
            tips: &tips,
            prs: &prs,
        });
        let base_branches = self
            .base_branches(snapshot)?
            .into_iter()
            .filter(|base| base.behind > 0)
            .collect();
        Ok(CleanupPlan {
            project_id: project_id.into(),
            default_branch: default_branch.name.clone(),
            github,
            fetch: None,
            base_branches,
            items,
        })
    }

    fn base_branches(&self, snapshot: &Snapshot) -> Result<Vec<BaseBranchStatus>, AppError> {
        let worktrees = snapshot.worktree_candidates();
        let mut bases = Vec::new();
        for branch in &snapshot.branches {
            if !is_base_branch(&branch.name, &snapshot.default_branch.name) || branch.upstream_gone
            {
                continue;
            }
            let Some(upstream) = branch.upstream.as_deref() else {
                continue;
            };
            let Some(upstream_tip) = self.git.rev_parse(upstream)? else {
                continue;
            };
            let (ahead, behind) = self.git.ahead_behind(&local_ref(&branch.name), upstream)?;
            let checkouts: Vec<_> = worktrees
                .iter()
                .filter(|worktree| worktree.branch == Some(branch.name.as_str()))
                .map(|worktree| worktree.info)
                .collect();
            let state = base_branch_state(ahead, &checkouts);
            bases.push(BaseBranchStatus {
                branch: branch.name.clone(),
                upstream: upstream
                    .strip_prefix("refs/remotes/")
                    .or_else(|| upstream.strip_prefix("refs/heads/"))
                    .unwrap_or(upstream)
                    .into(),
                tip: branch.tip.clone(),
                upstream_tip,
                ahead,
                behind,
                worktree_id: checkouts.first().map(|worktree| worktree.id.clone()),
                state,
                selected_by_default: state == BaseBranchState::Updatable,
            });
        }
        Ok(bases)
    }

    fn update_base_branch(
        &self,
        target: &BaseBranchUpdateTarget,
        status: Option<&BaseBranchStatus>,
        snapshot: &Snapshot,
    ) -> (BaseBranchUpdateOutcome, Option<&'static str>) {
        use BaseBranchUpdateOutcome::{Failed, Skipped, Updated};
        let Some(base) = status else {
            return (Skipped, Some("not_found"));
        };
        if base.behind == 0 {
            return (Skipped, Some("up_to_date"));
        }
        match base.state {
            BaseBranchState::Diverged => return (Skipped, Some("diverged")),
            BaseBranchState::Dirty => return (Skipped, Some("dirty")),
            BaseBranchState::Updatable => {}
        }
        if base.tip != target.tip || base.upstream_tip != target.upstream_tip {
            return (Skipped, Some("changed"));
        }
        if !matches!(
            self.git.is_ancestor(&base.tip, &base.upstream_tip),
            Ok(true)
        ) {
            return (Failed, Some("update_failed"));
        }
        let result = if let Some(id) = &base.worktree_id {
            let Some(worktree) = snapshot.worktree(id) else {
                return (Skipped, Some("changed"));
            };
            if worktree.head_sha != base.tip {
                return (Skipped, Some("changed"));
            }
            self.git
                .fast_forward_worktree(&worktree.path, &base.upstream_tip)
        } else {
            self.git
                .update_branch_ref(&base.branch, &base.upstream_tip, &base.tip)
        };
        match result {
            Ok(()) => (Updated, None),
            Err(_) => (Failed, Some("update_failed")),
        }
    }

    fn delete_item(
        &self,
        target: &CleanupTarget,
        item: &CleanupItem,
        snapshot: &Snapshot,
        stale_branches: &HashSet<&str>,
        pruned: bool,
    ) -> DeleteResult {
        if target.kind == CleanupKind::Worktree && target.branch != item.branch {
            return skipped("changed");
        }
        match item.status {
            CleanupStatus::Protected => return skipped("protected"),
            CleanupStatus::Blocked => {
                return skipped(match item.blocked_by[0] {
                    CleanupBlock::Dirty => "dirty",
                    CleanupBlock::Locked => "locked",
                    CleanupBlock::Unpushed => "unpushed",
                })
            }
            CleanupStatus::Selectable => {}
        }
        match item.kind {
            CleanupKind::StaleWorktrees => {
                return match self.git.prune_worktrees() {
                    Ok(()) => deleted(),
                    Err(_) => failed("prune_failed"),
                };
            }
            CleanupKind::Worktree => {
                let Some(worktree) = item
                    .worktree_id
                    .as_deref()
                    .and_then(|id| snapshot.worktree(id))
                else {
                    return skipped("not_found");
                };
                match self.git.remove_worktree(&worktree.path) {
                    Ok(()) => {}
                    Err(AppError::Timeout(_)) => return failed("worktree_remove_timeout"),
                    Err(_) => return failed("worktree_remove_failed"),
                }
            }
            CleanupKind::Branch => {
                if !pruned
                    && item
                        .branch
                        .as_deref()
                        .is_some_and(|branch| stale_branches.contains(branch))
                {
                    return skipped("stale_worktree_record");
                }
            }
        }

        match &item.branch {
            Some(branch) => self.delete_branch(branch, item),
            None => deleted(),
        }
    }

    fn delete_branch(&self, branch: &str, item: &CleanupItem) -> DeleteResult {
        match self.git.delete_branch(branch, false) {
            Ok(DeleteBranchOutcome::Deleted) => return deleted(),
            Ok(DeleteBranchOutcome::NotFullyMerged) => {}
            Err(_) => return failed("branch_delete_failed"),
        }
        if !item.reasons.contains(&CleanupReason::PrMerged) {
            return failed("branch_not_fully_merged");
        }
        match self.git.rev_parse(&local_ref(branch)) {
            Ok(tip) if tip.as_deref() == Some(item.head_sha.as_str()) => {}
            Ok(_) => return skipped("changed"),
            Err(_) => return failed("branch_delete_failed"),
        }
        match self.git.delete_branch(branch, true) {
            Ok(DeleteBranchOutcome::Deleted) => deleted(),
            _ => failed("branch_delete_failed"),
        }
    }
}

fn entry_branch(entry: &WorktreeEntry) -> Option<&str> {
    if entry.is_detached {
        return None;
    }
    entry.branch_ref.as_deref()?.strip_prefix("refs/heads/")
}

fn local_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

fn target_key(target: &CleanupTarget) -> (CleanupKind, Option<&str>) {
    let id = match target.kind {
        CleanupKind::Worktree => target.worktree_id.as_deref(),
        CleanupKind::Branch => target.branch.as_deref(),
        CleanupKind::StaleWorktrees => None,
    };
    (target.kind, id)
}

fn list_prs(
    github: Option<&GithubService>,
    repo: &RepoService,
) -> (CleanupGithubStatus, Vec<PrState>) {
    use CleanupGithubStatus as Status;
    let Some(github) = github else {
        return (Status::Disabled, Vec::new());
    };
    let status = match github.list_pr_states(repo) {
        Ok(Some(GhOutcome::Ok(prs))) => return (Status::Ok, prs),
        Ok(Some(GhOutcome::GhNotFound)) => Status::GhNotFound,
        Ok(Some(GhOutcome::NotAuthenticated)) => Status::NotAuthenticated,
        Ok(Some(GhOutcome::NotGithubRepo)) => Status::NotGithubRepo,
        Ok(None) => Status::NoWorktree,
        Err(_) => Status::Failed,
    };
    (status, Vec::new())
}

type DeleteResult = (CleanupOutcome, Option<&'static str>);

fn deleted() -> DeleteResult {
    (CleanupOutcome::Deleted, None)
}

fn skipped(detail: &'static str) -> DeleteResult {
    (CleanupOutcome::Skipped, Some(detail))
}

fn failed(detail: &'static str) -> DeleteResult {
    (CleanupOutcome::Failed, Some(detail))
}

#[cfg(test)]
mod tests;
