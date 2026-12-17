//! Repository use cases: worktree discovery / resolution, default branch
//! resolution and commit listing.

use std::collections::HashMap;
use std::sync::Arc;

use super::model::{
    normalize_abs_path, BranchTrackInfo, CommitInfo, DefaultBranch, LogSpec, RepoContext,
    WorktreeEntry, WorktreeInfo, WorktreePushResult, LOG_FIELD_COUNT, RECENT_COMMIT_LIMIT,
};
use super::port::RepoGitPort;
use crate::features::diff::model::parse_status_z;
use crate::features::diff::DiffService;
use crate::shared::clock::{unix_to_rfc3339, Clock};
use crate::shared::error::AppError;
use crate::shared::hash::short_hash16;

const ORIGIN_HEAD_PREFIX: &str = "refs/remotes/origin/";
const BRANCH_REF_PREFIX: &str = "refs/heads/";
const SHORT_SHA_LEN: usize = 7;

pub struct RepoService {
    git: Arc<dyn RepoGitPort>,
    diff: Arc<DiffService>,
    clock: Arc<dyn Clock>,
    root_dir: String,
    git_dir: String,
}

impl RepoService {
    /// `root_dir` / `git_dir` are the launch repository root and its `.git`
    /// (or `.bare`) directory, fixed and validated by Infra at CLI start-up.
    /// `diff` aggregates `viewed_count` (`repo` -> `diff` -> `viewed`).
    pub fn new(
        git: Arc<dyn RepoGitPort>,
        diff: Arc<DiffService>,
        clock: Arc<dyn Clock>,
        root_dir: impl Into<String>,
        git_dir: impl Into<String>,
    ) -> Self {
        Self {
            git,
            diff,
            clock,
            root_dir: normalize_abs_path(&root_dir.into()),
            git_dir: normalize_abs_path(&git_dir.into()),
        }
    }

    pub fn project_name(&self) -> String {
        dir_name(&self.root_dir)
    }

    pub fn root_dir(&self) -> &str {
        &self.root_dir
    }

    /// Whether `git worktree list` reports a bare entry (the `.bare` layout),
    /// without the per-worktree aggregation of [`Self::get_repo_context`].
    pub fn is_bare(&self) -> Result<bool, AppError> {
        let entries = parse_worktree_list(&self.git.worktree_list()?);
        Ok(entries.iter().any(|e| e.is_bare))
    }

    /// Recomputes the repository context (worktrees, `dirty_count`,
    /// `viewed_count`) on every call. `viewed_count` counts uncommitted-scope
    /// files whose viewed record still matches the current `content_hash`
    /// (Stale Reset entries are not counted).
    pub fn get_repo_context(&self) -> Result<RepoContext, AppError> {
        let entries = parse_worktree_list(&self.git.worktree_list()?);
        let bare_entry = entries.iter().find(|e| e.is_bare);
        let is_bare = bare_entry.is_some();
        let bare_dir = bare_entry
            .map(|e| normalize_abs_path(&e.path))
            .unwrap_or_else(|| self.git_dir.clone());
        let default_branch = self.resolve_default_branch()?;
        let tracking = self.branch_tracking_map()?;
        let mut worktrees = listable(&entries)
            .map(|entry| self.build_worktree_info(entry, &default_branch, &tracking))
            .collect::<Result<Vec<_>, _>>()?;
        for wt in &mut worktrees {
            wt.viewed_count = self.diff.count_viewed_uncommitted(&wt.id, &wt.path)?;
        }
        Ok(RepoContext {
            root_dir: self.root_dir.clone(),
            bare_dir,
            is_bare,
            default_branch: default_branch.name,
            worktrees,
        })
    }

    /// Raw Git worktree entries, including bare and prunable records.
    pub fn worktree_entries(&self) -> Result<Vec<WorktreeEntry>, AppError> {
        Ok(parse_worktree_list(&self.git.worktree_list()?))
    }

    /// Every listable worktree (bare / prunable entries excluded) from a fresh
    /// `git worktree list`, without the `viewed_count` aggregation (always `0`).
    /// Used as the target list of an `"all"` search.
    pub fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>, AppError> {
        let entries = self.worktree_entries()?;
        let default_branch = self.resolve_default_branch()?;
        self.list_worktrees_from_entries(&entries, &default_branch)
    }

    pub(crate) fn list_worktrees_from_entries(
        &self,
        entries: &[WorktreeEntry],
        default_branch: &DefaultBranch,
    ) -> Result<Vec<WorktreeInfo>, AppError> {
        let tracking = self.branch_tracking_map()?;
        listable(entries)
            .map(|entry| self.build_worktree_info(entry, default_branch, &tracking))
            .collect()
    }

    /// Resolves `worktree_id` against a fresh `git worktree list`.
    ///
    /// Called before every worktree-scoped command, so it skips the
    /// `viewed_count` aggregation (always `0` here; see [`Self::get_repo_context`]).
    pub fn resolve_worktree(&self, worktree_id: &str) -> Result<WorktreeInfo, AppError> {
        let entries = parse_worktree_list(&self.git.worktree_list()?);
        let entry = listable(&entries)
            .find(|e| worktree_id_for(&normalize_abs_path(&e.path)) == worktree_id)
            .ok_or_else(|| AppError::NotFound(format!("worktree {worktree_id}")))?;
        let default_branch = self.resolve_default_branch()?;
        let tracking = self.branch_tracking_map()?;
        self.build_worktree_info(entry, &default_branch, &tracking)
    }

    /// Safely pushes the worktree's checked-out branch without force.
    pub fn push_worktree(&self, worktree_id: &str) -> Result<WorktreePushResult, AppError> {
        let entries = parse_worktree_list(&self.git.worktree_list()?);
        let entry = listable(&entries)
            .find(|e| worktree_id_for(&normalize_abs_path(&e.path)) == worktree_id)
            .ok_or_else(|| AppError::NotFound(format!("worktree {worktree_id}")))?;
        if entry.is_detached || entry.branch_ref.is_none() {
            return Err(AppError::InvalidInput(
                "cannot push a detached HEAD worktree".into(),
            ));
        }
        if entry.head.as_deref().unwrap_or_default().is_empty() {
            return Err(AppError::InvalidInput(
                "worktree has no commits to push".into(),
            ));
        }
        let branch = display_branch(entry);
        validate_git_token("branch name", &branch)?;
        let path = normalize_abs_path(&entry.path);
        let tracking = self.branch_tracking_map()?;
        let tracked = tracking.get(&branch).filter(|info| {
            !info.upstream_gone
                && info
                    .upstream_remote
                    .as_deref()
                    .is_some_and(|r| !r.is_empty())
        });
        let (remote, remote_ref, set_upstream) = if let Some(info) = tracked {
            let remote = info.upstream_remote.clone().unwrap_or_default();
            validate_git_token("remote name", &remote)?;
            let remote_ref = info.upstream_ref.as_deref().filter(|r| !r.is_empty());
            if let Some(r) = remote_ref {
                validate_git_token("remote ref", r)?;
            }
            (remote, remote_ref.map(str::to_owned), false)
        } else {
            let remote = self.resolve_push_remote()?;
            validate_git_token("remote name", &remote)?;
            (remote, None, true)
        };
        self.git
            .push_branch(&path, &remote, &branch, remote_ref.as_deref(), set_upstream)?;
        Ok(WorktreePushResult {
            worktree_id: worktree_id_for(&path),
            branch,
            remote,
            set_upstream,
        })
    }

    fn branch_tracking_map(&self) -> Result<HashMap<String, BranchTrackInfo>, AppError> {
        Ok(self
            .git
            .branch_tracking()?
            .into_iter()
            .map(|info| (info.name.clone(), info))
            .collect())
    }

    fn resolve_push_remote(&self) -> Result<String, AppError> {
        let remotes: Vec<String> = self
            .git
            .remotes()?
            .into_iter()
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .collect();
        if remotes.iter().any(|r| r == "origin") {
            return Ok("origin".to_string());
        }
        match remotes.as_slice() {
            [single] => Ok(single.clone()),
            [] => Err(AppError::InvalidInput(
                "no Git remote is configured for this repository".into(),
            )),
            _ => Err(AppError::InvalidInput(
                "multiple Git remotes exist and no upstream is set for this branch".into(),
            )),
        }
    }

    /// Commits of the worktree in ascending (oldest first) order.
    ///
    /// * no `HEAD` yet -> `[]`
    /// * merge-base resolved and `!= HEAD` -> `<merge_base>..HEAD`
    /// * otherwise -> the latest [`RECENT_COMMIT_LIMIT`] commits
    pub fn list_worktree_commits(&self, worktree_id: &str) -> Result<Vec<CommitInfo>, AppError> {
        let worktree = self.resolve_worktree(worktree_id)?;
        self.list_resolved_worktree_commits(&worktree)
    }

    pub fn list_resolved_worktree_commits(
        &self,
        worktree: &WorktreeInfo,
    ) -> Result<Vec<CommitInfo>, AppError> {
        if worktree.head_sha.is_empty() {
            return Ok(Vec::new());
        }
        let spec = if !worktree.base_commit_sha.is_empty()
            && worktree.base_commit_sha != worktree.head_sha
        {
            LogSpec::Range {
                base_sha: worktree.base_commit_sha.clone(),
            }
        } else {
            LogSpec::Recent {
                limit: RECENT_COMMIT_LIMIT,
            }
        };
        parse_log(&self.git.log(&worktree.path, &spec)?)
    }

    /// Default branch: `origin/HEAD` -> `main` -> `master` -> first local branch -> none.
    pub fn resolve_default_branch(&self) -> Result<DefaultBranch, AppError> {
        if let Some(origin_head) = self.git.origin_head()? {
            if let Some(name) = origin_head.trim().strip_prefix(ORIGIN_HEAD_PREFIX) {
                if !name.is_empty() {
                    return Ok(DefaultBranch {
                        name: name.to_string(),
                        merge_base_ref: format!("origin/{name}"),
                    });
                }
            }
        }
        for candidate in ["main", "master"] {
            if self.git.local_branch_exists(candidate)? {
                return Ok(local_default(candidate));
            }
        }
        Ok(self
            .git
            .local_branches()?
            .into_iter()
            .map(|b| b.trim().to_string())
            .find(|b| !b.is_empty())
            .map(|b| local_default(&b))
            .unwrap_or_default())
    }

    fn build_worktree_info(
        &self,
        entry: &WorktreeEntry,
        default_branch: &DefaultBranch,
        tracking: &HashMap<String, BranchTrackInfo>,
    ) -> Result<WorktreeInfo, AppError> {
        let path = normalize_abs_path(&entry.path);
        let head_sha = entry.head.clone().unwrap_or_default();
        let is_detached = entry.is_detached || entry.branch_ref.is_none();
        let branch = display_branch(entry);
        let (has_upstream, ahead_count, behind_count) = if is_detached {
            (false, 0, 0)
        } else if let Some(info) = tracking.get(&branch).filter(|info| {
            !info.upstream_gone
                && info
                    .upstream_remote
                    .as_deref()
                    .is_some_and(|r| !r.is_empty())
        }) {
            (true, info.ahead, info.behind)
        } else {
            (false, 0, 0)
        };
        let base_commit_sha = if head_sha.is_empty() || default_branch.merge_base_ref.is_empty() {
            String::new()
        } else {
            self.git
                .merge_base(&path, &default_branch.merge_base_ref)?
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let dirty_count = count_dirty(&self.git.status(&path)?);
        Ok(WorktreeInfo {
            id: worktree_id_for(&path),
            project_id: super::projects::project_id_for(&self.root_dir),
            project_name: dir_name(&self.root_dir),
            name: dir_name(&path),
            is_main: !default_branch.name.is_empty()
                && entry.branch_ref.as_deref().and_then(short_branch)
                    == Some(default_branch.name.as_str()),
            path,
            branch,
            head_sha,
            base_commit_sha,
            is_locked: entry.is_locked,
            is_detached,
            has_upstream,
            ahead_count,
            behind_count,
            dirty_count,
            viewed_count: 0,
            updated_at: unix_to_rfc3339(self.clock.now_unix()),
        })
    }
}

/// `worktree_id` from an already normalised absolute path.
pub fn worktree_id_for(normalized_path: &str) -> String {
    short_hash16(normalized_path.as_bytes())
}

/// Parses `git worktree list --porcelain`. Bare entries are kept (the caller
/// uses them for `is_bare` / `bare_dir` only).
pub fn parse_worktree_list(output: &str) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    for raw_line in output.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            entries.extend(current.take());
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            entries.extend(current.take());
            current = Some(WorktreeEntry {
                path: value.to_string(),
                ..WorktreeEntry::default()
            });
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        match key {
            "HEAD" => {
                entry.head = (!value.is_empty() && !value.bytes().all(|b| b == b'0'))
                    .then(|| value.to_string());
            }
            "branch" => entry.branch_ref = Some(value.to_string()),
            "bare" => entry.is_bare = true,
            "detached" => entry.is_detached = true,
            "locked" => entry.is_locked = true,
            "prunable" => entry.is_prunable = true,
            _ => {}
        }
    }
    entries.extend(current);
    entries
}

/// Number of dirty files in `git status --porcelain=v1 -z --untracked-files=all`
/// output. Untracked entries are capped at
/// [`MAX_UNTRACKED_FILES`](crate::features::diff::model::MAX_UNTRACKED_FILES).
pub fn count_dirty(status_z: &str) -> usize {
    parse_status_z(status_z).len()
}

/// Parses `git log -z --format=<LOG_FORMAT>` output.
pub fn parse_log(output: &str) -> Result<Vec<CommitInfo>, AppError> {
    let body = output.trim_end_matches('\n');
    if body.trim_matches(['\0', '\n']).is_empty() {
        return Ok(Vec::new());
    }
    let mut tokens: Vec<&str> = body.split('\0').collect();
    // `--format` is a terminator under `-z`, so a trailing NUL yields one empty token.
    if tokens.len() % LOG_FIELD_COUNT == 1 && tokens.last() == Some(&"") {
        tokens.pop();
    }
    if tokens.len() % LOG_FIELD_COUNT != 0 {
        return Err(AppError::GitCommandFailed(
            "unexpected git log output".to_string(),
        ));
    }
    tokens
        .chunks(LOG_FIELD_COUNT)
        .map(|f| {
            let sha = f[0].trim_start_matches('\n').to_string();
            let authored_unix: i64 = f[3].trim().parse().map_err(|_| {
                AppError::GitCommandFailed("unexpected git log timestamp".to_string())
            })?;
            Ok(CommitInfo {
                short_sha: f[1].to_string(),
                author: f[2].to_string(),
                authored_at: unix_to_rfc3339(authored_unix),
                is_merge: f[4].split_whitespace().count() > 1,
                subject: f[5].to_string(),
                sha,
            })
        })
        .collect()
}

fn listable(entries: &[WorktreeEntry]) -> impl Iterator<Item = &WorktreeEntry> {
    // Bare entries are not worktrees; prunable ones have no directory left.
    entries.iter().filter(|e| !e.is_bare && !e.is_prunable)
}

fn local_default(name: &str) -> DefaultBranch {
    DefaultBranch {
        name: name.to_string(),
        merge_base_ref: name.to_string(),
    }
}

fn short_branch(branch_ref: &str) -> Option<&str> {
    branch_ref.strip_prefix(BRANCH_REF_PREFIX)
}

fn display_branch(entry: &WorktreeEntry) -> String {
    if let Some(branch_ref) = entry.branch_ref.as_deref() {
        return short_branch(branch_ref).unwrap_or(branch_ref).to_string();
    }
    match entry.head.as_deref() {
        Some(head) => format!("HEAD@{}", &head[..head.len().min(SHORT_SHA_LEN)]),
        None => "HEAD".to_string(),
    }
}

fn validate_git_token(label: &str, value: &str) -> Result<(), AppError> {
    if value.is_empty()
        || value.starts_with('-')
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::InvalidInput(format!("invalid {label}")));
    }
    Ok(())
}

fn dir_name(normalized_path: &str) -> String {
    normalized_path
        .rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or(normalized_path)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::diff::model::DiffEntryContent;
    use crate::features::diff::service::fakes::{FakeDiffGit, FakeFs};
    use crate::features::repo::model::MAX_UNTRACKED_FILES;
    use crate::features::viewed::{DiffScopeType, ViewedService};
    use crate::shared::clock::FakeClock;
    use crate::shared::hash::sha256_hex;
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccc";

    type PushCall = (String, String, String, Option<String>, bool);

    #[derive(Default)]
    struct FakeGit {
        worktree_list: String,
        status: HashMap<String, String>,
        origin_head: Option<String>,
        branches: Vec<String>,
        tracking: Vec<BranchTrackInfo>,
        remotes: Vec<String>,
        merge_bases: HashMap<(String, String), String>,
        log_output: String,
        merge_base_calls: Mutex<Vec<(String, String)>>,
        log_calls: Mutex<Vec<(String, LogSpec)>>,
        push_calls: Mutex<Vec<PushCall>>,
    }

    impl RepoGitPort for FakeGit {
        fn worktree_list(&self) -> Result<String, AppError> {
            Ok(self.worktree_list.clone())
        }
        fn status(&self, worktree_path: &str) -> Result<String, AppError> {
            Ok(self.status.get(worktree_path).cloned().unwrap_or_default())
        }
        fn origin_head(&self) -> Result<Option<String>, AppError> {
            Ok(self.origin_head.clone())
        }
        fn local_branch_exists(&self, name: &str) -> Result<bool, AppError> {
            Ok(self.branches.iter().any(|b| b == name))
        }
        fn local_branches(&self) -> Result<Vec<String>, AppError> {
            Ok(self.branches.clone())
        }
        fn merge_base(
            &self,
            worktree_path: &str,
            base_ref: &str,
        ) -> Result<Option<String>, AppError> {
            self.merge_base_calls
                .lock()
                .unwrap()
                .push((worktree_path.to_string(), base_ref.to_string()));
            Ok(self
                .merge_bases
                .get(&(worktree_path.to_string(), base_ref.to_string()))
                .cloned())
        }
        fn log(&self, worktree_path: &str, spec: &LogSpec) -> Result<String, AppError> {
            self.log_calls
                .lock()
                .unwrap()
                .push((worktree_path.to_string(), spec.clone()));
            Ok(self.log_output.clone())
        }
        fn branch_tracking(&self) -> Result<Vec<BranchTrackInfo>, AppError> {
            Ok(self.tracking.clone())
        }
        fn remotes(&self) -> Result<Vec<String>, AppError> {
            Ok(self.remotes.clone())
        }
        fn push_branch(
            &self,
            worktree_path: &str,
            remote: &str,
            local_branch: &str,
            remote_ref: Option<&str>,
            set_upstream: bool,
        ) -> Result<(), AppError> {
            self.push_calls.lock().unwrap().push((
                worktree_path.to_string(),
                remote.to_string(),
                local_branch.to_string(),
                remote_ref.map(str::to_owned),
                set_upstream,
            ));
            Ok(())
        }
    }

    fn service(git: FakeGit) -> (RepoService, Arc<FakeGit>) {
        let (svc, git, _, _) = service_with_diff(git, FakeDiffGit::default(), FakeFs::default());
        (svc, git)
    }

    fn service_with_diff(
        git: FakeGit,
        diff_git: FakeDiffGit,
        fs: FakeFs,
    ) -> (RepoService, Arc<FakeGit>, Arc<FakeFs>, Arc<ViewedService>) {
        let git = Arc::new(git);
        let (diff, _, fs, viewed) =
            crate::features::diff::service::fakes::diff_service(diff_git, fs);
        let svc = RepoService::new(
            git.clone(),
            Arc::new(diff),
            Arc::new(FakeClock::new(1_735_689_600)),
            "/repo",
            "/repo/.bare",
        );
        (svc, git, fs, viewed)
    }

    fn bare_layout_list() -> String {
        format!(
            "worktree /repo/.bare\nbare\n\n\
             worktree /repo/main\nHEAD {SHA_A}\nbranch refs/heads/main\n\n\
             worktree /repo/feat\nHEAD {SHA_B}\nbranch refs/heads/feat/auth\n\n"
        )
    }

    #[test]
    fn parses_porcelain_with_bare_detached_locked_and_prunable() {
        let output = format!(
            "worktree /repo/.bare\r\nbare\r\n\r\n\
             worktree /repo/main\nHEAD {SHA_A}\nbranch refs/heads/main\n\n\
             worktree /repo/det\nHEAD {SHA_B}\ndetached\n\n\
             worktree /repo/lock\nHEAD {SHA_C}\nbranch refs/heads/wip\nlocked reason text\n\n\
             worktree /repo/gone\nHEAD {SHA_C}\ndetached\nprunable gitdir file points to non-existent location\n"
        );
        let entries = parse_worktree_list(&output);
        assert_eq!(entries.len(), 5);
        assert!(entries[0].is_bare);
        assert_eq!(entries[0].path, "/repo/.bare");
        assert_eq!(entries[0].head, None);

        assert_eq!(entries[1].path, "/repo/main");
        assert_eq!(entries[1].head.as_deref(), Some(SHA_A));
        assert_eq!(entries[1].branch_ref.as_deref(), Some("refs/heads/main"));
        assert!(!entries[1].is_detached && !entries[1].is_locked);

        assert!(entries[2].is_detached);
        assert_eq!(entries[2].branch_ref, None);

        assert!(entries[3].is_locked);
        assert_eq!(entries[3].branch_ref.as_deref(), Some("refs/heads/wip"));

        assert!(entries[4].is_prunable);
    }

    #[test]
    fn porcelain_zero_head_means_no_commit_and_paths_with_spaces_are_kept() {
        let output = format!(
            "worktree /repo/my tree\nHEAD {}\nbranch refs/heads/main\n",
            "0".repeat(40)
        );
        let entries = parse_worktree_list(&output);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "/repo/my tree");
        assert_eq!(entries[0].head, None);
    }

    #[test]
    fn worktree_id_is_stable_16_hex_from_normalized_path() {
        let id = worktree_id_for("/repo/main");
        assert_eq!(id.len(), 16);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(id, worktree_id_for("/repo/main"));
        assert_ne!(id, worktree_id_for("/repo/feat"));
        assert_eq!(id, short_hash16(b"/repo/main"));
        // Windows variants normalise to the same string and thus the same id.
        assert_eq!(
            worktree_id_for(&normalize_abs_path(r"\\?\c:\work\repo\")),
            worktree_id_for(&normalize_abs_path("C:/work/repo"))
        );
    }

    #[test]
    fn normalizes_absolute_path_strings() {
        assert_eq!(normalize_abs_path(r"\\?\c:\a\b"), "C:/a/b");
        assert_eq!(normalize_abs_path("c:/a/b/"), "C:/a/b");
        assert_eq!(normalize_abs_path("C:/"), "C:/");
        assert_eq!(normalize_abs_path("/"), "/");
        assert_eq!(normalize_abs_path("/home/u/repo//"), "/home/u/repo");
    }

    #[test]
    fn repo_context_excludes_bare_entry_and_counts_dirty_files() {
        let mut status = HashMap::new();
        status.insert(
            "/repo/feat".to_string(),
            " M src/a.rs\0R  new.rs\0old.rs\0?? notes.txt\0A  added.rs\0".to_string(),
        );
        let (svc, _) = service(FakeGit {
            worktree_list: bare_layout_list(),
            status,
            branches: vec!["feat/auth".into(), "main".into()],
            ..FakeGit::default()
        });
        let ctx = svc.get_repo_context().unwrap();
        assert!(ctx.is_bare);
        assert_eq!(ctx.bare_dir, "/repo/.bare");
        assert_eq!(ctx.root_dir, "/repo");
        assert_eq!(ctx.default_branch, "main");
        assert_eq!(ctx.worktrees.len(), 2);

        let main = &ctx.worktrees[0];
        assert_eq!(main.name, "main");
        assert_eq!(main.branch, "main");
        assert!(main.is_main);
        assert_eq!(main.dirty_count, 0);
        assert_eq!(main.id, worktree_id_for("/repo/main"));
        assert_eq!(main.updated_at, "2025-01-01T00:00:00Z");

        let feat = &ctx.worktrees[1];
        assert_eq!(feat.branch, "feat/auth");
        assert!(!feat.is_main);
        assert_eq!(feat.dirty_count, 4);
        assert_eq!(feat.viewed_count, 0);
    }

    #[test]
    fn repo_context_for_regular_repository_uses_git_dir() {
        let (svc, _) = service(FakeGit {
            worktree_list: format!("worktree /repo\nHEAD {SHA_A}\nbranch refs/heads/master\n\n"),
            branches: vec!["master".into()],
            ..FakeGit::default()
        });
        let ctx = svc.get_repo_context().unwrap();
        assert!(!ctx.is_bare);
        assert_eq!(ctx.bare_dir, "/repo/.bare");
        assert_eq!(ctx.default_branch, "master");
        assert_eq!(ctx.worktrees.len(), 1);
    }

    #[test]
    fn detached_and_locked_worktree_info() {
        let (svc, _) = service(FakeGit {
            worktree_list: format!(
                "worktree /repo/det\nHEAD {SHA_B}\ndetached\nlocked\n\n\
                 worktree /repo/gone\nHEAD {SHA_C}\ndetached\nprunable stale\n\n"
            ),
            ..FakeGit::default()
        });
        let ctx = svc.get_repo_context().unwrap();
        assert_eq!(ctx.worktrees.len(), 1, "prunable worktree is excluded");
        let wt = &ctx.worktrees[0];
        assert_eq!(wt.branch, "HEAD@bbbbbbb");
        assert!(wt.is_locked);
        assert!(!wt.is_main);
        assert_eq!(ctx.default_branch, "");
        assert_eq!(wt.base_commit_sha, "");
    }

    #[test]
    fn dirty_count_caps_untracked_entries() {
        let mut status = String::from("UU conflict.rs\0 T link\0");
        for i in 0..1_005 {
            status.push_str(&format!("?? u{i}.txt\0"));
        }
        assert_eq!(count_dirty(&status), 2 + MAX_UNTRACKED_FILES);
        assert_eq!(count_dirty(""), 0);
    }

    #[test]
    fn resolve_worktree_finds_entry_or_not_found() {
        let (svc, _) = service(FakeGit {
            worktree_list: bare_layout_list(),
            branches: vec!["main".into()],
            ..FakeGit::default()
        });
        let id = worktree_id_for("/repo/feat");
        let wt = svc.resolve_worktree(&id).unwrap();
        assert_eq!(wt.path, "/repo/feat");
        assert_eq!(wt.head_sha, SHA_B);

        let bare_id = worktree_id_for("/repo/.bare");
        assert!(matches!(
            svc.resolve_worktree(&bare_id),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            svc.resolve_worktree("0000000000000000"),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn project_tree_worktrees_use_paths_relative_to_the_registered_root() {
        use crate::features::repo::model::project_tree_worktrees;

        let (svc, _) = service(FakeGit {
            worktree_list: bare_layout_list(),
            ..FakeGit::default()
        });
        let original = svc.list_worktrees().unwrap().remove(0);
        let worktrees = [
            "/repo",
            "/repo/main",
            "/repo/worktrees/feat",
            "/repo-other/main",
        ]
        .into_iter()
        .map(|path| WorktreeInfo {
            id: worktree_id_for(path),
            branch: path.rsplit('/').next().unwrap().to_string(),
            path: path.to_string(),
            ..original.clone()
        })
        .collect::<Vec<_>>();

        let paths = project_tree_worktrees("/repo", &worktrees);
        assert_eq!(paths.len(), 3);
        for (relative, worktree) in ["", "main", "worktrees/feat"].into_iter().zip(&worktrees) {
            assert_eq!(paths[relative].worktree_id, worktree.id);
            assert_eq!(paths[relative].branch, worktree.branch);
        }
        let paths_from_fs_root = project_tree_worktrees("/", &worktrees);
        assert_eq!(paths_from_fs_root["repo/worktrees/feat"].branch, "feat");
    }

    #[test]
    fn list_worktrees_excludes_bare_entry() {
        let (svc, _) = service(FakeGit {
            worktree_list: bare_layout_list(),
            branches: vec!["main".into()],
            ..FakeGit::default()
        });
        let worktrees = svc.list_worktrees().unwrap();
        assert!(!worktrees.is_empty());
        assert!(worktrees.iter().all(|w| !w.path.ends_with("/.bare")));
        assert!(worktrees.iter().any(|w| w.path == "/repo/feat"));
        assert!(worktrees.iter().all(|w| w.viewed_count == 0));
    }

    #[test]
    fn default_branch_prefers_origin_head_and_uses_origin_ref_for_merge_base() {
        let mut merge_bases = HashMap::new();
        merge_bases.insert(
            ("/repo/feat".to_string(), "origin/develop".to_string()),
            SHA_C.to_string(),
        );
        let (svc, git) = service(FakeGit {
            worktree_list: bare_layout_list(),
            origin_head: Some("refs/remotes/origin/develop\n".into()),
            branches: vec!["main".into(), "master".into()],
            merge_bases,
            ..FakeGit::default()
        });
        let db = svc.resolve_default_branch().unwrap();
        assert_eq!(db.name, "develop");
        assert_eq!(db.merge_base_ref, "origin/develop");

        let wt = svc
            .resolve_worktree(&worktree_id_for("/repo/feat"))
            .unwrap();
        assert_eq!(wt.base_commit_sha, SHA_C);
        let calls = git.merge_base_calls.lock().unwrap();
        assert!(calls.iter().all(|(_, r)| r == "origin/develop"));
    }

    #[test]
    fn default_branch_fallback_order() {
        let cases: [(Vec<&str>, &str); 4] = [
            (vec!["zeta", "master", "main"], "main"),
            (vec!["zeta", "master"], "master"),
            (vec!["zeta", "alpha"], "zeta"),
            (vec![], ""),
        ];
        for (branches, expected) in cases {
            let (svc, _) = service(FakeGit {
                origin_head: None,
                branches: branches.iter().map(|s| s.to_string()).collect(),
                ..FakeGit::default()
            });
            let db = svc.resolve_default_branch().unwrap();
            assert_eq!(db.name, expected, "branches {branches:?}");
            assert_eq!(db.merge_base_ref, expected);
        }
    }

    #[test]
    fn origin_head_with_unexpected_ref_falls_back_to_local() {
        let (svc, _) = service(FakeGit {
            origin_head: Some("refs/heads/odd".into()),
            branches: vec!["master".into()],
            ..FakeGit::default()
        });
        assert_eq!(svc.resolve_default_branch().unwrap().name, "master");
    }

    fn log_line(sha: &str, subject: &str, time: i64, parents: &str) -> String {
        format!(
            "{sha}\0{}\0Test User\0{time}\0{parents}\0{subject}\0",
            &sha[..7]
        )
    }

    #[test]
    fn commits_use_merge_base_range_in_ascending_order() {
        let mut merge_bases = HashMap::new();
        merge_bases.insert(
            ("/repo/feat".to_string(), "main".to_string()),
            SHA_A.to_string(),
        );
        let log_output = format!(
            "{}{}",
            log_line(SHA_C, "first", 1_735_689_600, SHA_A),
            log_line(
                SHA_B,
                "second: merge",
                1_735_689_660,
                &format!("{SHA_C} {SHA_A}")
            )
        );
        let (svc, git) = service(FakeGit {
            worktree_list: bare_layout_list(),
            branches: vec!["main".into()],
            merge_bases,
            log_output,
            ..FakeGit::default()
        });
        let commits = svc
            .list_worktree_commits(&worktree_id_for("/repo/feat"))
            .unwrap();
        assert_eq!(
            git.log_calls.lock().unwrap().as_slice(),
            &[(
                "/repo/feat".to_string(),
                LogSpec::Range {
                    base_sha: SHA_A.to_string()
                }
            )]
        );
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].sha, SHA_C);
        assert_eq!(commits[0].short_sha, "ccccccc");
        assert_eq!(commits[0].subject, "first");
        assert_eq!(commits[0].author, "Test User");
        assert_eq!(commits[0].authored_at, "2025-01-01T00:00:00Z");
        assert!(!commits[0].is_merge);
        assert_eq!(commits[1].subject, "second: merge");
        assert!(commits[1].is_merge);
    }

    #[test]
    fn commits_fall_back_to_recent_50_when_merge_base_equals_head() {
        let mut merge_bases = HashMap::new();
        merge_bases.insert(
            ("/repo/main".to_string(), "main".to_string()),
            SHA_A.to_string(),
        );
        let (svc, git) = service(FakeGit {
            worktree_list: bare_layout_list(),
            branches: vec!["main".into()],
            merge_bases,
            log_output: log_line(SHA_A, "init", 0, ""),
            ..FakeGit::default()
        });
        let commits = svc
            .list_worktree_commits(&worktree_id_for("/repo/main"))
            .unwrap();
        assert_eq!(commits.len(), 1);
        assert_eq!(
            git.log_calls.lock().unwrap()[0].1,
            LogSpec::Recent { limit: 50 }
        );
    }

    #[test]
    fn commits_fall_back_to_recent_50_when_merge_base_unresolved() {
        let (svc, git) = service(FakeGit {
            worktree_list: bare_layout_list(),
            branches: vec!["main".into()],
            ..FakeGit::default()
        });
        svc.list_worktree_commits(&worktree_id_for("/repo/feat"))
            .unwrap();
        assert_eq!(
            git.log_calls.lock().unwrap()[0].1,
            LogSpec::Recent { limit: 50 }
        );
    }

    #[test]
    fn commits_of_empty_repository_are_empty_without_git_log() {
        let (svc, git) = service(FakeGit {
            worktree_list: format!(
                "worktree /repo\nHEAD {}\nbranch refs/heads/main\n\n",
                "0".repeat(40)
            ),
            ..FakeGit::default()
        });
        let id = worktree_id_for("/repo");
        assert_eq!(svc.list_worktree_commits(&id).unwrap(), Vec::new());
        assert!(git.log_calls.lock().unwrap().is_empty());
        assert!(git.merge_base_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn commits_for_unknown_worktree_are_not_found() {
        let (svc, _) = service(FakeGit {
            worktree_list: bare_layout_list(),
            ..FakeGit::default()
        });
        assert!(matches!(
            svc.list_worktree_commits("ffffffffffffffff"),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn parse_log_rejects_malformed_output() {
        assert!(matches!(
            parse_log("abc\0def\0"),
            Err(AppError::GitCommandFailed(_))
        ));
        assert_eq!(parse_log("").unwrap(), Vec::new());
        assert_eq!(parse_log("\n").unwrap(), Vec::new());
    }

    #[test]
    fn parse_log_accepts_separator_or_terminator_and_empty_subject() {
        let without_trailing_nul = format!("{SHA_A}\0aaaaaaa\0Test User\00\0\0");
        let commits = parse_log(&without_trailing_nul).unwrap();
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].subject, "");
        let with_trailing_nul = format!("{without_trailing_nul}\0");
        assert_eq!(parse_log(&with_trailing_nul).unwrap(), commits);
    }

    #[test]
    fn worktree_ids_are_unique_per_path() {
        let (svc, _) = service(FakeGit {
            worktree_list: bare_layout_list(),
            ..FakeGit::default()
        });
        let ctx = svc.get_repo_context().unwrap();
        let ids: HashSet<_> = ctx.worktrees.iter().map(|w| w.id.clone()).collect();
        assert_eq!(ids.len(), ctx.worktrees.len());
    }

    #[test]
    fn repo_context_aggregates_viewed_count_with_stale_reset() {
        let mut status = HashMap::new();
        let feat_status = " M a.rs\0 M b.rs\0?? new.txt\0".to_string();
        status.insert("/repo/feat".to_string(), feat_status.clone());
        let mut diff_git = FakeDiffGit::default().rev("/repo/feat", "HEAD", SHA_B);
        diff_git.status.insert("/repo/feat".into(), feat_status);
        diff_git
            .name_status
            .insert((SHA_B.into(), None), "M\0a.rs\0M\0b.rs\0".into());
        let fs = FakeFs::default()
            .file("/repo/feat", "a.rs", b"a1")
            .file("/repo/feat", "b.rs", b"b1")
            .file("/repo/feat", "new.txt", b"n1");
        let (svc, _, fs, viewed) = service_with_diff(
            FakeGit {
                worktree_list: bare_layout_list(),
                status,
                branches: vec!["main".into()],
                ..FakeGit::default()
            },
            diff_git,
            fs,
        );
        let feat_id = worktree_id_for("/repo/feat");
        let main_id = worktree_id_for("/repo/main");
        for (path, content) in [("a.rs", "a1"), ("b.rs", "b1"), ("new.txt", "n1")] {
            viewed
                .set_viewed(
                    &feat_id,
                    DiffScopeType::Uncommitted,
                    "WORKTREE",
                    path,
                    &sha256_hex(content.as_bytes()),
                    true,
                )
                .unwrap();
        }
        // A commit-scope record must not count towards the uncommitted progress.
        viewed
            .set_viewed(
                &feat_id,
                DiffScopeType::Commit,
                SHA_B,
                "c.rs",
                &sha256_hex(b"c"),
                true,
            )
            .unwrap();

        let ctx = svc.get_repo_context().unwrap();
        let count = |ctx: &RepoContext, id: &str| {
            ctx.worktrees
                .iter()
                .find(|w| w.id == id)
                .unwrap()
                .viewed_count
        };
        assert_eq!(count(&ctx, &feat_id), 3);
        assert_eq!(count(&ctx, &main_id), 0);
        assert_eq!(
            ctx.worktrees
                .iter()
                .find(|w| w.id == feat_id)
                .unwrap()
                .dirty_count,
            3
        );

        // Re-editing a file resets its viewed state and the count drops.
        fs.put("/repo/feat", "a.rs", DiffEntryContent::File(b"a2".to_vec()));
        let ctx = svc.get_repo_context().unwrap();
        assert_eq!(count(&ctx, &feat_id), 2);

        // Unmarking removes it as well.
        viewed
            .set_viewed(
                &feat_id,
                DiffScopeType::Uncommitted,
                "WORKTREE",
                "new.txt",
                &sha256_hex(b"n1"),
                false,
            )
            .unwrap();
        assert_eq!(count(&svc.get_repo_context().unwrap(), &feat_id), 1);
        // `resolve_worktree` does not aggregate.
        assert_eq!(svc.resolve_worktree(&feat_id).unwrap().viewed_count, 0);
    }

    #[test]
    fn parses_upstream_track_counts_and_gone() {
        use crate::features::repo::model::parse_upstream_track;

        assert_eq!(parse_upstream_track(""), (0, 0, false));
        assert_eq!(parse_upstream_track("[ahead 3]"), (3, 0, false));
        assert_eq!(parse_upstream_track("[behind 2]"), (0, 2, false));
        assert_eq!(parse_upstream_track("[ahead 4, behind 1]"), (4, 1, false));
        assert_eq!(parse_upstream_track("[gone]"), (0, 0, true));
    }

    #[test]
    fn push_worktree_pushes_tracked_branch_and_sets_upstream_when_untracked() {
        let (svc, git) = service(FakeGit {
            worktree_list: bare_layout_list(),
            branches: vec!["main".into(), "feat/auth".into()],
            remotes: vec!["upstream".into(), "origin".into()],
            tracking: vec![BranchTrackInfo {
                name: "main".into(),
                upstream_remote: Some("upstream".into()),
                upstream_ref: Some("refs/heads/main".into()),
                ahead: 2,
                behind: 0,
                upstream_gone: false,
            }],
            ..FakeGit::default()
        });

        let ctx = svc.get_repo_context().unwrap();
        let main = ctx.worktrees.iter().find(|w| w.branch == "main").unwrap();
        assert!(main.has_upstream);
        assert_eq!(main.ahead_count, 2);
        assert!(!main.is_detached);
        let feat = ctx
            .worktrees
            .iter()
            .find(|w| w.branch == "feat/auth")
            .unwrap();
        assert!(!feat.has_upstream);
        assert_eq!(feat.ahead_count, 0);

        let pushed_main = svc.push_worktree(&main.id).unwrap();
        assert_eq!(pushed_main.remote, "upstream");
        assert!(!pushed_main.set_upstream);

        let pushed_feat = svc.push_worktree(&feat.id).unwrap();
        assert_eq!(pushed_feat.remote, "origin");
        assert!(pushed_feat.set_upstream);

        let calls = git.push_calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0],
            (
                "/repo/main".into(),
                "upstream".into(),
                "main".into(),
                Some("refs/heads/main".into()),
                false,
            )
        );
        assert_eq!(
            calls[1],
            (
                "/repo/feat".into(),
                "origin".into(),
                "feat/auth".into(),
                None,
                true,
            )
        );
    }

    #[test]
    fn push_worktree_rejects_detached_unborn_and_ambiguous_remotes() {
        let list = format!(
            "worktree /repo/det\nHEAD {SHA_A}\ndetached\n\n\
             worktree /repo/unborn\nHEAD {}\nbranch refs/heads/wip\n\n\
             worktree /repo/feat\nHEAD {SHA_B}\nbranch refs/heads/feat\n\n",
            "0".repeat(40)
        );
        let (svc, _) = service(FakeGit {
            worktree_list: list,
            remotes: vec!["a".into(), "b".into()],
            ..FakeGit::default()
        });
        assert!(matches!(
            svc.push_worktree(&worktree_id_for("/repo/det")),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            svc.push_worktree(&worktree_id_for("/repo/unborn")),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            svc.push_worktree(&worktree_id_for("/repo/feat")),
            Err(AppError::InvalidInput(_))
        ));
    }
}
