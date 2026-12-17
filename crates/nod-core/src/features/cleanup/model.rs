use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::features::github::model::{imported_pr_number, PrState};
use crate::features::repo::model::WorktreeInfo;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupKind {
    Worktree,
    Branch,
    StaleWorktrees,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupStatus {
    Protected,
    Blocked,
    Selectable,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupReason {
    Merged,
    PrMerged,
    PrClosed,
    UpstreamGone,
    Prunable,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupBlock {
    Dirty,
    Locked,
    Unpushed,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupPr {
    pub number: u64,
    pub state: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupItem {
    pub kind: CleanupKind,
    pub branch: Option<String>,
    pub worktree_id: Option<String>,
    pub worktree_name: Option<String>,
    pub head_sha: String,
    pub stale_count: usize,
    pub status: CleanupStatus,
    pub reasons: Vec<CleanupReason>,
    pub blocked_by: Vec<CleanupBlock>,
    pub pr: Option<CleanupPr>,
    pub selected_by_default: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupGithubStatus {
    Ok,
    Disabled,
    GhNotFound,
    NotAuthenticated,
    NotGithubRepo,
    NoWorktree,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupFetchOutcome {
    Ok,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupPlan {
    pub project_id: String,
    pub default_branch: String,
    pub github: CleanupGithubStatus,
    pub fetch: Option<CleanupFetchOutcome>,
    pub base_branches: Vec<BaseBranchStatus>,
    pub items: Vec<CleanupItem>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum BaseBranchState {
    Updatable,
    Diverged,
    Dirty,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct BaseBranchStatus {
    pub branch: String,
    pub upstream: String,
    pub tip: String,
    pub upstream_tip: String,
    pub ahead: usize,
    pub behind: usize,
    pub worktree_id: Option<String>,
    pub state: BaseBranchState,
    pub selected_by_default: bool, // state == Updatable
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct BaseBranchUpdateTarget {
    pub branch: String,
    pub tip: String,
    pub upstream_tip: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum BaseBranchUpdateOutcome {
    Updated,
    Skipped,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct BaseBranchUpdateItem {
    pub branch: String,
    pub outcome: BaseBranchUpdateOutcome,
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct BaseBranchUpdateResult {
    pub project_id: String,
    pub items: Vec<BaseBranchUpdateItem>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupTarget {
    pub kind: CleanupKind,
    pub worktree_id: Option<String>,
    pub branch: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupOutcome {
    Deleted,
    Skipped,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupItemResult {
    pub target: CleanupTarget,
    pub outcome: CleanupOutcome,
    /// Stable reason code, without Git stderr.
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupResult {
    pub project_id: String,
    pub items: Vec<CleanupItemResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeUsage {
    pub worktree_id: String,
    pub lsp_servers: Vec<String>,
    pub terminal_sessions_current_window: usize,
    pub terminal_sessions_other_windows: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalBranch {
    pub name: String,
    pub tip: String,
    /// Fully qualified upstream ref as reported by Git.
    pub upstream: Option<String>,
    pub upstream_gone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteBranchOutcome {
    Deleted,
    NotFullyMerged,
}

#[derive(Debug, Default)]
pub struct TipFacts {
    pub unreachable: usize,
    pub is_ancestor: bool,
    pub first_parent_boundary: Option<String>,
}

pub struct CleanupWorktree<'a> {
    pub info: &'a WorktreeInfo,
    pub branch: Option<&'a str>,
}

pub struct ClassifyInput<'a> {
    pub default_branch: &'a str,
    pub comparison_tip: Option<&'a str>,
    pub root_dir: &'a str,
    pub is_bare: bool,
    pub protected: &'a [String],
    pub worktrees: &'a [CleanupWorktree<'a>],
    pub branches: &'a [LocalBranch],
    pub stale_count: usize,
    pub tips: &'a HashMap<String, TipFacts>,
    pub prs: &'a [PrState],
}

pub fn matches_protected_pattern(pattern: &str, branch: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else {
        return pattern == branch;
    };
    let (middle, suffix) = rest.rsplit_once('*').unwrap_or(("", rest));
    let Some(mut remaining) = branch
        .strip_prefix(prefix)
        .and_then(|branch| branch.strip_suffix(suffix))
    else {
        return false;
    };
    for fragment in middle.split('*').filter(|fragment| !fragment.is_empty()) {
        let Some((_, rest)) = remaining.split_once(fragment) else {
            return false;
        };
        remaining = rest;
    }
    true
}

pub(super) fn is_base_branch(branch: &str, default_branch: &str) -> bool {
    branch == default_branch || matches!(branch, "main" | "master" | "develop")
}

pub(super) fn base_branch_state(ahead: usize, worktrees: &[&WorktreeInfo]) -> BaseBranchState {
    if ahead > 0 {
        BaseBranchState::Diverged
    } else if worktrees
        .iter()
        .any(|worktree| worktree.dirty_count > 0 || worktree.is_locked)
    {
        BaseBranchState::Dirty
    } else {
        BaseBranchState::Updatable
    }
}

pub fn classify(input: &ClassifyInput<'_>) -> Vec<CleanupItem> {
    let mut items = Vec::new();
    let mut checked_out = HashSet::new();
    for worktree in input.worktrees {
        if let Some(branch) = worktree.branch {
            checked_out.insert(branch);
        }
        items.push(classify_candidate(
            input,
            worktree.branch,
            &worktree.info.head_sha,
            Some(worktree.info),
            worktree.branch.is_some_and(|name| {
                input
                    .branches
                    .iter()
                    .any(|branch| branch.name == name && branch.upstream_gone)
            }),
        ));
    }

    let mut branches: Vec<_> = input
        .branches
        .iter()
        .filter(|branch| !checked_out.contains(branch.name.as_str()))
        .collect();
    branches.sort_by(|a, b| a.name.cmp(&b.name));
    items.extend(branches.into_iter().map(|branch| {
        classify_candidate(
            input,
            Some(&branch.name),
            &branch.tip,
            None,
            branch.upstream_gone,
        )
    }));

    if input.stale_count > 0 {
        items.push(CleanupItem {
            kind: CleanupKind::StaleWorktrees,
            branch: None,
            worktree_id: None,
            worktree_name: None,
            head_sha: String::new(),
            stale_count: input.stale_count,
            status: CleanupStatus::Selectable,
            reasons: vec![CleanupReason::Prunable],
            blocked_by: Vec::new(),
            pr: None,
            selected_by_default: true,
        });
    }
    items
}

fn classify_candidate(
    input: &ClassifyInput<'_>,
    branch: Option<&str>,
    head: &str,
    worktree: Option<&WorktreeInfo>,
    upstream_gone: bool,
) -> CleanupItem {
    let protected = branch.is_some_and(|branch| {
        is_base_branch(branch, input.default_branch)
            || input
                .protected
                .iter()
                .any(|pattern| matches_protected_pattern(pattern, branch))
    }) || worktree
        .is_some_and(|worktree| !input.is_bare && input.root_dir == worktree.path);
    let pr = branch.and_then(|branch| matching_pr(input.prs, branch));
    let pr_reason = pr
        .filter(|pr| !head.is_empty() && pr.head_sha == head)
        .and_then(|pr| match pr.state.as_str() {
            "MERGED" => Some(CleanupReason::PrMerged),
            "CLOSED" => Some(CleanupReason::PrClosed),
            _ => None,
        });
    let facts = input.tips.get(head);
    let mut blocked_by = Vec::new();
    if !protected {
        if worktree.is_some_and(|worktree| worktree.dirty_count > 0) {
            blocked_by.push(CleanupBlock::Dirty);
        }
        if worktree.is_some_and(|worktree| worktree.is_locked) {
            blocked_by.push(CleanupBlock::Locked);
        }
        if !head.is_empty()
            && pr_reason.is_none()
            && facts.is_some_and(|facts| facts.unreachable > 0)
        {
            blocked_by.push(CleanupBlock::Unpushed);
        }
    }

    let mut reasons = Vec::new();
    if branch.is_some() {
        if !head.is_empty()
            && !input.default_branch.is_empty()
            && input.comparison_tip.is_some_and(|tip| tip != head)
            && facts.is_some_and(|facts| {
                facts.is_ancestor && facts.first_parent_boundary.as_deref() != Some(head)
            })
        {
            reasons.push(CleanupReason::Merged);
        }
        reasons.extend(pr_reason);
        if upstream_gone {
            reasons.push(CleanupReason::UpstreamGone);
        }
    }
    let status = if protected {
        CleanupStatus::Protected
    } else if blocked_by.is_empty() {
        CleanupStatus::Selectable
    } else {
        CleanupStatus::Blocked
    };
    let selected_by_default = status == CleanupStatus::Selectable
        && !reasons.is_empty()
        && !pr.is_some_and(|pr| pr.state == "OPEN");
    CleanupItem {
        kind: if worktree.is_some() {
            CleanupKind::Worktree
        } else {
            CleanupKind::Branch
        },
        branch: branch.map(str::to_owned),
        worktree_id: worktree.map(|worktree| worktree.id.clone()),
        worktree_name: worktree.map(|worktree| worktree.name.clone()),
        head_sha: head.into(),
        stale_count: 0,
        status,
        reasons,
        blocked_by,
        pr: pr.map(|pr| CleanupPr {
            number: pr.number,
            state: pr.state.to_ascii_lowercase(),
        }),
        selected_by_default,
    }
}

fn matching_pr<'a>(prs: &'a [PrState], branch: &str) -> Option<&'a PrState> {
    let imported = imported_pr_number(branch);
    prs.iter()
        .filter(|pr| match imported {
            Some(number) => pr.number == number,
            None => !pr.is_cross_repository && pr.head_ref == branch,
        })
        .max_by_key(|pr| pr.number)
}

#[cfg(test)]
mod tests {
    use super::matches_protected_pattern;

    #[test]
    fn star_matches_across_slashes_and_other_characters_are_literal() {
        for (pattern, branch, expected) in [
            ("release/*", "release/1.0", true),
            ("release/*", "release/a/b", true),
            ("release/*", "releases/1", false),
            ("*", "any/branch", true),
            ("*", "", true),
            ("release-*", "release-", true),
            ("*a**b*c", "xxa/bxxc", true),
            ("a*a", "a", false),
            ("*ab*bc*", "abc", false),
            ("*ab*bc*", "abbc", true),
            ("*終", "始/終", true),
            ("v[1]?", "v[1]?", true),
            ("v[1]?", "v1a", false),
            ("release/*", "Release/1", false),
        ] {
            assert_eq!(
                matches_protected_pattern(pattern, branch),
                expected,
                "{pattern} against {branch}"
            );
        }
    }
}
