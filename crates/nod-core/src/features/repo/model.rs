//! Repository domain model.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::features::diff::model::ProjectTreeWorktree;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectContext {
    pub id: String,
    pub name: String,
    pub repo: RepoContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceContext {
    pub projects: Vec<ProjectContext>,
    pub active_project_id: Option<String>,
}

/// Root information of the repository nod was launched for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoContext {
    /// Parent directory of `.bare`, or the regular repository root.
    pub root_dir: String,
    /// `.bare` directory (bare layout) or the `.git` directory (regular repository).
    pub bare_dir: String,
    pub is_bare: bool,
    /// e.g. `"main"`; empty for a freshly initialised repository without branches.
    pub default_branch: String,
    pub worktrees: Vec<WorktreeInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub project_name: String,
    /// First 16 hex chars of SHA-256 of the normalised absolute path.
    pub id: String,
    /// Directory name of the worktree.
    pub name: String,
    /// Normalised absolute path (`/` separated).
    pub path: String,
    /// Short branch name, or `HEAD@<short_sha>` when detached.
    pub branch: String,
    /// 40 hex HEAD commit, empty when no commit exists yet.
    pub head_sha: String,
    /// merge-base with the default branch, empty when unresolved.
    pub base_commit_sha: String,
    /// True when the worktree has the default branch checked out.
    pub is_main: bool,
    pub is_locked: bool,
    /// True when the worktree is on a detached HEAD.
    #[serde(default)]
    pub is_detached: bool,
    /// True when the local branch tracks an existing remote upstream.
    #[serde(default)]
    pub has_upstream: bool,
    /// Commits ahead of the configured upstream (`0` when no upstream).
    #[serde(default)]
    pub ahead_count: usize,
    /// Commits behind the configured upstream (`0` when no upstream).
    #[serde(default)]
    pub behind_count: usize,
    /// Staged + unstaged + untracked file count (untracked capped at [`MAX_UNTRACKED_FILES`]).
    pub dirty_count: usize,
    /// Viewed files in the uncommitted scope.
    pub viewed_count: usize,
    /// RFC3339 (UTC) time this information was computed.
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub sha: String,
    pub short_sha: String,
    pub subject: String,
    pub author: String,
    /// RFC3339 (UTC).
    pub authored_at: String,
    pub is_merge: bool,
}

/// Tracking metadata for a local branch (`refs/heads/<name>`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchTrackInfo {
    pub name: String,
    pub upstream_remote: Option<String>,
    pub upstream_ref: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub upstream_gone: bool,
}

/// Result of pushing a worktree branch to its remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreePushResult {
    pub worktree_id: String,
    pub branch: String,
    pub remote: String,
    pub set_upstream: bool,
}

/// Parses `git for-each-ref` `%(upstream:track)` into `(ahead, behind, gone)`.
pub fn parse_upstream_track(track: &str) -> (usize, usize, bool) {
    let trimmed = track.trim();
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return (0, 0, false);
    };
    if inner == "gone" {
        return (0, 0, true);
    }
    let mut ahead = 0;
    let mut behind = 0;
    for part in inner.split(',') {
        let token = part.trim();
        if let Some(rest) = token.strip_prefix("ahead ") {
            ahead = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = token.strip_prefix("behind ") {
            behind = rest.trim().parse().unwrap_or(0);
        }
    }
    (ahead, behind, false)
}

/// One record of `git worktree list --porcelain`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: String,
    /// `HEAD` line value; `None` when absent or all zeros (no commit yet).
    pub head: Option<String>,
    /// Full ref name from the `branch` line, e.g. `refs/heads/main`.
    pub branch_ref: Option<String>,
    pub is_bare: bool,
    pub is_detached: bool,
    pub is_locked: bool,
    pub is_prunable: bool,
}

/// Resolved default branch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DefaultBranch {
    /// Display name, e.g. `main`. Empty when the repository has no branch.
    pub name: String,
    /// Ref used for `merge-base`, e.g. `origin/main` or `main`. Empty when none.
    pub merge_base_ref: String,
}

/// What `RepoGitPort::log` must list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogSpec {
    /// `git log --reverse <base_sha>..HEAD`
    Range { base_sha: String },
    /// `git log -n <limit> --reverse HEAD`
    Recent { limit: usize },
}

/// `--format` that `RepoGitPort::log` must pass together with `-z`.
/// Output is a flat NUL-separated token stream of [`LOG_FIELD_COUNT`] fields
/// per commit: full sha, short sha, author name, author UNIX time, parents, subject.
pub const LOG_FORMAT: &str = "%H%x00%h%x00%an%x00%at%x00%P%x00%s";
pub const LOG_FIELD_COUNT: usize = 6;

/// Commits listed by the fallback when no merge-base range is usable.
pub const RECENT_COMMIT_LIMIT: usize = 50;

/// Untracked entries counted / processed per worktree at most (owned by `diff`).
pub use crate::features::diff::model::MAX_UNTRACKED_FILES;

/// Maps normalized project-relative paths to worktrees. An empty key is the root.
pub fn project_tree_worktrees(
    root_dir: &str,
    worktrees: &[WorktreeInfo],
) -> HashMap<String, ProjectTreeWorktree> {
    let prefix = format!("{}/", root_dir.trim_end_matches('/'));
    worktrees
        .iter()
        .filter_map(|worktree| {
            let relative = if worktree.path == root_dir {
                ""
            } else {
                worktree.path.strip_prefix(&prefix)?
            };
            Some((
                relative.to_string(),
                ProjectTreeWorktree {
                    worktree_id: worktree.id.clone(),
                    branch: worktree.branch.clone(),
                },
            ))
        })
        .collect()
}

/// Normalises an absolute path string without I/O: strips the Windows
/// verbatim prefix (`\\?\`), converts `\` to `/`, upper-cases the drive letter
/// and removes trailing `/` (except for a root such as `/` or `C:/`).
///
/// Infra canonicalises paths with `dunce::canonicalize` first; this keeps the
/// string form identical between Infra and `git worktree list` output so that
/// `worktree_id` is stable.
pub fn normalize_abs_path(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_lowercase() && bytes[1] == b':' {
        let mut upper = s[..1].to_ascii_uppercase();
        upper.push_str(&s[1..]);
        s = upper;
    }
    while s.len() > 1 && s.ends_with('/') && !is_drive_root(&s) {
        s.pop();
    }
    s
}

fn is_drive_root(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/'
}
