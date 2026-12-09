//! Diff use cases: scope resolution, diff list / detail assembly, untracked
//! pseudo diffs, `content_hash`, Stale Reset reconciliation with `viewed`,
//! worktree tree listing and file reading.
//!
//! This feature never imports `repo`; callers pass the worktree id and its
//! normalised path resolved by `RepoService::resolve_worktree`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::model::{
    detect_language, is_binary, parse_blame_porcelain, parse_name_status_z, parse_numstat_z,
    parse_status_z, truncate_utf8, untracked_pseudo_diff, validate_single_ref, BlameLine,
    ChangeEntry, DiffDetail, DiffEntryContent, DiffFileSummary, DiffOutput, DiffScopeType,
    DiffSpec, FileContentResponse, FileStatus, ImageFormat, NumstatEntry, ProjectTreeEntry,
    ProjectTreeWorktree, TreeEntry, EMPTY_TREE_SHA, MAX_FILE_TEXT_BYTES, MAX_IMAGE_BYTES,
    MAX_SPLIT_CONTENT_BYTES, WORKTREE_TARGET_REF,
};
use super::port::{DiffGitPort, FileTreeRoot, WorktreeFsPort};
use crate::features::viewed::ViewedService;
use crate::shared::error::AppError;
use crate::shared::hash::{is_lower_hex, sha256_hex};
use crate::shared::rel_path::{is_reserved_component, validate_rel_path};

const COMMIT_SHA_LEN: usize = 40;

pub struct DiffService {
    git: Arc<dyn DiffGitPort>,
    fs: Arc<dyn WorktreeFsPort>,
    viewed: Arc<ViewedService>,
}

/// A scope resolved to concrete Git revisions.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedScope {
    scope: DiffScopeType,
    /// Normalised `target_ref` (`WORKTREE`, `<sha>`, `<from>..<to>`).
    target_ref: String,
    /// Left side: commit or [`EMPTY_TREE_SHA`].
    from: String,
    /// Right side: commit, or `None` for the working tree.
    to: Option<String>,
}

/// One change with the data shared by list and detail assembly.
struct Assembled {
    summary: DiffFileSummary,
    new_content: Option<DiffEntryContent>,
    patch: Option<Vec<u8>>,
}

fn reject_worktree_ancestors(
    worktrees: &HashMap<String, ProjectTreeWorktree>,
    path: &str,
) -> Result<(), AppError> {
    if !path.is_empty()
        && (worktrees.contains_key("")
            || path
                .match_indices('/')
                .any(|(index, _)| worktrees.contains_key(&path[..index])))
    {
        return Err(AppError::InvalidInput(
            "path is inside a worktree".to_string(),
        ));
    }
    Ok(())
}

impl DiffService {
    pub fn new(
        git: Arc<dyn DiffGitPort>,
        fs: Arc<dyn WorktreeFsPort>,
        viewed: Arc<ViewedService>,
    ) -> Self {
        Self { git, fs, viewed }
    }

    /// Changed files of `scope`, sorted by path, with `viewed` reconciled
    /// against the persisted `content_hash` (mismatch -> Stale Reset `false`).
    ///
    /// * `uncommitted`: `diff <HEAD or empty tree>` (staged + unstaged) plus
    ///   untracked `??` entries of `status`, de-duplicated by path.
    /// * `commit`: `target_ref` against its first parent (root -> empty tree).
    /// * `range`: `base_ref` (from) against `target_ref` (to).
    pub fn list_worktree_diff(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<Vec<DiffFileSummary>, AppError> {
        let rs = self.resolve_scope(worktree_path, scope, target_ref, base_ref)?;
        let changes = self.changes(worktree_path, &rs)?;
        let numstats = self.numstats(worktree_path, &rs, Vec::new())?;
        let viewed = self
            .viewed
            .viewed_hashes(worktree_id, rs.scope, &rs.target_ref)?;
        let mut out = Vec::with_capacity(changes.len());
        for entry in &changes {
            if let Some(a) = self.assemble(worktree_path, &rs, entry, &numstats, &viewed)? {
                out.push(a.summary);
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// Diff of one file. `path` must be a valid relative path
    /// (`PathOutOfBounds` otherwise) listed in the scope (`NotFound` otherwise).
    pub fn get_diff_file_detail(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        path: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<DiffDetail, AppError> {
        validate_rel_path(path)?;
        if path.is_empty() {
            return Err(AppError::InvalidInput("path must not be empty".to_string()));
        }
        let rs = self.resolve_scope(worktree_path, scope, target_ref, base_ref)?;
        let entry = self
            .changes(worktree_path, &rs)?
            .into_iter()
            .find(|e| e.path == path)
            .ok_or_else(|| AppError::NotFound(format!("no change for {path}")))?;
        let numstats = if entry.status == FileStatus::Untracked {
            HashMap::new()
        } else {
            self.numstats(worktree_path, &rs, patch_paths(&entry))?
        };
        let viewed = self
            .viewed
            .viewed_hashes(worktree_id, rs.scope, &rs.target_ref)?;
        let Assembled {
            summary,
            new_content,
            patch,
        } = self
            .assemble(worktree_path, &rs, &entry, &numstats, &viewed)?
            .ok_or_else(|| AppError::NotFound(format!("no change for {path}")))?;

        let patch = match patch {
            Some(p) => p,
            None => self.patch_bytes(worktree_path, &rs, &entry, new_content.as_ref())?,
        };
        let (unified_diff, diff_truncated) = truncate_utf8(&patch, MAX_FILE_TEXT_BYTES);

        let (mut old_content, mut new_text) = (None, None);
        let mut truncated = diff_truncated;
        if !summary.is_binary {
            if let Some(old) = self.old_side(worktree_path, &rs, &entry)? {
                let (text, cut) = truncate_utf8(&old, MAX_SPLIT_CONTENT_BYTES);
                truncated |= cut;
                old_content = Some(text);
            }
            if let Some(new) = &new_content {
                let (text, cut) = truncate_utf8(new.bytes(), MAX_SPLIT_CONTENT_BYTES);
                truncated |= cut;
                new_text = Some(text);
            }
        }
        Ok(DiffDetail {
            worktree_id: worktree_id.to_string(),
            scope: rs.scope,
            target_ref: rs.target_ref,
            base_commit_sha: (rs.from != EMPTY_TREE_SHA).then_some(rs.from),
            target_commit_sha: rs.to,
            summary,
            unified_diff,
            old_content,
            new_content: new_text,
            truncated,
        })
    }

    /// Number of files of the uncommitted scope whose persisted viewed record
    /// still matches the current `content_hash` (`WorktreeInfo.viewed_count`).
    /// Only files with a viewed record are read.
    pub fn count_viewed_uncommitted(
        &self,
        worktree_id: &str,
        worktree_path: &str,
    ) -> Result<usize, AppError> {
        let viewed = self.viewed.viewed_hashes(
            worktree_id,
            DiffScopeType::Uncommitted,
            WORKTREE_TARGET_REF,
        )?;
        if viewed.is_empty() {
            return Ok(0);
        }
        let rs = self.resolve_scope(worktree_path, DiffScopeType::Uncommitted, None, None)?;
        let mut count = 0;
        for entry in self.changes(worktree_path, &rs)? {
            let Some(stored) = viewed.get(&entry.path) else {
                continue;
            };
            let new = self.new_side(worktree_path, &rs, &entry)?;
            if entry.status == FileStatus::Untracked && new.is_none() {
                continue;
            }
            let hash = match &new {
                Some(c) => sha256_hex(c.bytes()),
                None => sha256_hex(&self.patch_bytes(worktree_path, &rs, &entry, None)?),
            };
            if *stored == hash {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Annotates text lines in the worktree or at the target revision.
    pub fn get_file_blame(
        &self,
        worktree_path: &str,
        path: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
    ) -> Result<Vec<BlameLine>, AppError> {
        validate_rel_path(path)?;
        if path.is_empty() {
            return Err(AppError::PathOutOfBounds(path.into()));
        }
        let binary = |bytes: &[u8]| {
            is_binary(bytes)
                || ImageFormat::from_path(path)
                    .and_then(|format| format.mime(bytes))
                    .is_some()
        };
        let rev = if scope == DiffScopeType::Uncommitted {
            match self.fs.read_file(
                FileTreeRoot::Worktree(worktree_path),
                path,
                super::model::BINARY_SNIFF_BYTES,
            ) {
                Ok(read)
                    if read.size_bytes <= MAX_FILE_TEXT_BYTES as u64 && !binary(&read.bytes) => {}
                Ok(_) | Err(AppError::NotFound(_)) => return Ok(Vec::new()),
                Err(err) => return Err(err),
            }
            None
        } else {
            let target = required("target_ref", target_ref)?;
            let target = if scope == DiffScopeType::Range {
                target.split_once("..").map_or(target, |(_, to)| to)
            } else {
                target
            };
            let sha = match self.resolve_commit(worktree_path, "target_ref", target) {
                Ok(sha) => sha,
                Err(AppError::NotFound(_)) => return Ok(Vec::new()),
                Err(err) => return Err(err),
            };
            match self.git.show(worktree_path, &sha, path)? {
                Some(bytes) if bytes.len() <= MAX_FILE_TEXT_BYTES && !binary(&bytes) => {}
                _ => return Ok(Vec::new()),
            }
            Some(sha)
        };
        Ok(self
            .git
            .blame(worktree_path, path, rev.as_deref())?
            .map_or_else(Vec::new, |output| parse_blame_porcelain(&output)))
    }

    /// Direct children of `dir` (`None` / `""` = root): directories first, then
    /// by name. `.git` / `.bare` (and their aliases) are never returned.
    pub fn list_worktree_tree(
        &self,
        worktree_path: &str,
        dir: Option<&str>,
    ) -> Result<Vec<TreeEntry>, AppError> {
        let dir = dir.unwrap_or("");
        validate_rel_path(dir)?;
        let mut entries = self.list_tree(FileTreeRoot::Worktree(worktree_path), dir)?;
        let paths: Vec<_> = entries
            .iter()
            .map(|entry| {
                if entry.is_dir {
                    format!("{}/", entry.path)
                } else {
                    entry.path.clone()
                }
            })
            .collect();
        let ignored: HashSet<_> = self
            .git
            .check_ignore(worktree_path, &paths)
            .unwrap_or_default()
            .into_iter()
            .collect();
        for (entry, path) in entries.iter_mut().zip(paths) {
            entry.is_ignored = ignored.contains(&path) || ignored.contains(&entry.path);
        }
        Ok(entries)
    }

    pub fn list_project_tree(
        &self,
        root_dir: &str,
        worktrees: &HashMap<String, ProjectTreeWorktree>,
        dir: Option<&str>,
    ) -> Result<Vec<ProjectTreeEntry>, AppError> {
        let dir = dir.unwrap_or("");
        validate_rel_path(dir)?;
        if let Some(worktree) = worktrees.get("").filter(|_| dir.is_empty()) {
            let name = root_dir
                .rsplit('/')
                .find(|part| !part.is_empty())
                .unwrap_or(root_dir);
            return Ok(vec![ProjectTreeEntry {
                name: name.to_string(),
                path: String::new(),
                is_dir: true,
                size_bytes: None,
                worktree: Some(worktree.clone()),
            }]);
        }
        reject_worktree_ancestors(worktrees, dir)?;
        let entries = self.list_tree(FileTreeRoot::Project(root_dir), dir)?;
        Ok(entries
            .into_iter()
            .map(|entry| ProjectTreeEntry {
                worktree: if entry.is_dir {
                    worktrees.get(&entry.path).cloned()
                } else {
                    None
                },
                name: entry.name,
                path: entry.path,
                is_dir: entry.is_dir,
                size_bytes: entry.size_bytes,
            })
            .collect())
    }

    pub fn read_project_file(
        &self,
        root_dir: &str,
        worktrees: &HashMap<String, ProjectTreeWorktree>,
        path: &str,
    ) -> Result<FileContentResponse, AppError> {
        validate_rel_path(path)?;
        reject_worktree_ancestors(worktrees, path)?;
        self.read_tree_file("", FileTreeRoot::Project(root_dir), path)
    }

    /// Reads a file directly below `root_dir` without the worktree ancestor
    /// check of [`Self::read_project_file`]. The caller (`root`) validates
    /// `name` against its allow list; `worktree_id` is empty.
    pub fn read_root_file(
        &self,
        root_dir: &str,
        name: &str,
    ) -> Result<FileContentResponse, AppError> {
        self.read_tree_file("", FileTreeRoot::Project(root_dir), name)
    }

    fn list_tree(&self, root: FileTreeRoot<'_>, dir: &str) -> Result<Vec<TreeEntry>, AppError> {
        let mut entries = self.fs.list_dir(root, dir)?;
        entries.retain(|entry| !is_reserved_component(&entry.name));
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(entries)
    }

    /// Bounded file preview with a language id for text or a data URL for images.
    pub fn read_worktree_file(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        path: &str,
    ) -> Result<FileContentResponse, AppError> {
        validate_rel_path(path)?;
        self.read_tree_file(worktree_id, FileTreeRoot::Worktree(worktree_path), path)
    }

    fn read_tree_file(
        &self,
        worktree_id: &str,
        root: FileTreeRoot<'_>,
        path: &str,
    ) -> Result<FileContentResponse, AppError> {
        if path.is_empty() {
            return Err(AppError::InvalidInput("path must not be empty".to_string()));
        }
        let image_format = ImageFormat::from_path(path);
        // The extra text byte lets truncation preserve a UTF-8 boundary.
        let limit = image_format.map_or(MAX_FILE_TEXT_BYTES + 1, |_| MAX_IMAGE_BYTES);
        let read = self.fs.read_file(root, path, limit)?;
        if let Some(format) = image_format {
            let truncated = read.size_bytes > MAX_IMAGE_BYTES as u64;
            let url = if truncated {
                None
            } else {
                format.data_url(&read.bytes)
            };
            if truncated || url.is_some() {
                return Ok(FileContentResponse {
                    worktree_id: worktree_id.into(),
                    path: path.into(),
                    size_bytes: read.size_bytes,
                    is_binary: true,
                    truncated,
                    language: detect_language(path),
                    content: String::new(),
                    image_data_url: url,
                });
            }
        }
        let binary = is_binary(&read.bytes);
        let (content, truncated) = if binary {
            (String::new(), false)
        } else {
            let (text, cut) = truncate_utf8(&read.bytes, MAX_FILE_TEXT_BYTES);
            (text, cut || read.size_bytes > MAX_FILE_TEXT_BYTES as u64)
        };
        Ok(FileContentResponse {
            worktree_id: worktree_id.to_string(),
            path: path.to_string(),
            size_bytes: read.size_bytes,
            is_binary: binary,
            truncated,
            language: detect_language(path),
            content,
            image_data_url: None,
        })
    }

    fn resolve_scope(
        &self,
        worktree_path: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<ResolvedScope, AppError> {
        match scope {
            DiffScopeType::Uncommitted => {
                let from = match self.git.rev_parse_commit(worktree_path, "HEAD")? {
                    Some(sha) => normalize_sha(&sha)?,
                    None => EMPTY_TREE_SHA.to_string(),
                };
                Ok(ResolvedScope {
                    scope,
                    target_ref: WORKTREE_TARGET_REF.to_string(),
                    from,
                    to: None,
                })
            }
            DiffScopeType::Commit => {
                let target = required("target_ref", target_ref)?;
                let sha = self.resolve_commit(worktree_path, "target_ref", target)?;
                let from = match self
                    .git
                    .rev_parse_commit(worktree_path, &format!("{sha}^1"))?
                {
                    Some(parent) => normalize_sha(&parent)?,
                    None => EMPTY_TREE_SHA.to_string(),
                };
                Ok(ResolvedScope {
                    scope,
                    target_ref: sha.clone(),
                    from,
                    to: Some(sha),
                })
            }
            DiffScopeType::Range => {
                let base = required("base_ref", base_ref)?;
                let target = required("target_ref", target_ref)?;
                let from = self.resolve_commit(worktree_path, "base_ref", base)?;
                let to = self.resolve_commit(worktree_path, "target_ref", target)?;
                Ok(ResolvedScope {
                    scope,
                    target_ref: format!("{from}..{to}"),
                    from,
                    to: Some(to),
                })
            }
        }
    }

    fn resolve_commit(
        &self,
        worktree_path: &str,
        name: &str,
        value: &str,
    ) -> Result<String, AppError> {
        validate_single_ref(name, value)?;
        let sha = self
            .git
            .rev_parse_commit(worktree_path, value)?
            .ok_or_else(|| AppError::NotFound(format!("{name} does not resolve to a commit")))?;
        normalize_sha(&sha)
    }

    /// Changed entries of the scope (tracked diff + untracked for uncommitted).
    fn changes(
        &self,
        worktree_path: &str,
        rs: &ResolvedScope,
    ) -> Result<Vec<ChangeEntry>, AppError> {
        let raw = self.git.diff(
            worktree_path,
            &DiffSpec {
                from: rs.from.clone(),
                to: rs.to.clone(),
                output: DiffOutput::NameStatus,
                paths: Vec::new(),
            },
        )?;
        let mut entries = parse_name_status_z(&String::from_utf8_lossy(&raw));
        if rs.to.is_none() {
            // `git diff HEAD` can report a conflicted file as modified.
            // Porcelain status is authoritative for unresolved index entries.
            let tracked: HashMap<_, _> = entries
                .iter()
                .enumerate()
                .map(|(index, entry)| (entry.path.clone(), index))
                .collect();
            for entry in parse_status_z(&self.git.status(worktree_path)?) {
                match (entry.status, tracked.get(&entry.path)) {
                    (FileStatus::U, Some(&index)) => entries[index] = entry,
                    (FileStatus::U | FileStatus::Untracked, None) => entries.push(entry),
                    _ => {}
                }
            }
        }
        Ok(entries)
    }

    fn numstats(
        &self,
        worktree_path: &str,
        rs: &ResolvedScope,
        paths: Vec<String>,
    ) -> Result<HashMap<String, NumstatEntry>, AppError> {
        let raw = self.git.diff(
            worktree_path,
            &DiffSpec {
                from: rs.from.clone(),
                to: rs.to.clone(),
                output: DiffOutput::Numstat,
                paths,
            },
        )?;
        Ok(parse_numstat_z(&String::from_utf8_lossy(&raw))
            .into_iter()
            .map(|n| (n.path.clone(), n))
            .collect())
    }

    /// Builds the summary of one change. `None` when an untracked file
    /// vanished in the meantime.
    fn assemble(
        &self,
        worktree_path: &str,
        rs: &ResolvedScope,
        entry: &ChangeEntry,
        numstats: &HashMap<String, NumstatEntry>,
        viewed: &HashMap<String, String>,
    ) -> Result<Option<Assembled>, AppError> {
        let new_content = self.new_side(worktree_path, rs, entry)?;
        let untracked = entry.status == FileStatus::Untracked;
        if untracked && new_content.is_none() {
            return Ok(None);
        }
        let (additions, deletions, numstat_binary) = if untracked {
            let bytes = new_content.as_ref().map(|c| c.bytes()).unwrap_or_default();
            (count_lines(bytes), 0, false)
        } else {
            numstats
                .get(&entry.path)
                .map(|n| (n.additions, n.deletions, n.is_binary))
                .unwrap_or((0, 0, false))
        };
        let (content_hash, patch) = match &new_content {
            Some(c) => (sha256_hex(c.bytes()), None),
            None => {
                // Deleted (or missing on disk): hash the unified diff text.
                let patch = self.patch_bytes(worktree_path, rs, entry, None)?;
                (sha256_hex(&patch), Some(patch))
            }
        };
        let is_binary =
            numstat_binary || new_content.as_ref().is_some_and(|c| is_binary(c.bytes()));
        let viewed = viewed.get(&entry.path) == Some(&content_hash);
        Ok(Some(Assembled {
            summary: DiffFileSummary {
                path: entry.path.clone(),
                old_path: entry.old_path.clone(),
                status: entry.status,
                additions,
                deletions,
                is_binary,
                content_hash,
                viewed,
            },
            new_content,
            patch,
        }))
    }

    /// Post-change content: working tree entry without following symlinks
    /// (uncommitted) or `show <to_sha>:<path>` (commit / range). `None` for
    /// deletions and entries missing on the right side.
    fn new_side(
        &self,
        worktree_path: &str,
        rs: &ResolvedScope,
        entry: &ChangeEntry,
    ) -> Result<Option<DiffEntryContent>, AppError> {
        if entry.status == FileStatus::D {
            return Ok(None);
        }
        match &rs.to {
            None => match self.fs.read_entry_for_diff(worktree_path, &entry.path) {
                Ok(content) => Ok(Some(content)),
                Err(AppError::NotFound(_)) => Ok(None),
                Err(e) => Err(e),
            },
            Some(to) => Ok(self
                .git
                .show(worktree_path, to, &entry.path)?
                .map(DiffEntryContent::File)),
        }
    }

    /// Pre-change content for the split view (`None` when the file is new).
    fn old_side(
        &self,
        worktree_path: &str,
        rs: &ResolvedScope,
        entry: &ChangeEntry,
    ) -> Result<Option<Vec<u8>>, AppError> {
        if matches!(entry.status, FileStatus::A | FileStatus::Untracked)
            || rs.from == EMPTY_TREE_SHA
        {
            return Ok(None);
        }
        let old_path = entry.old_path.as_deref().unwrap_or(&entry.path);
        self.git.show(worktree_path, &rs.from, old_path)
    }

    fn patch_bytes(
        &self,
        worktree_path: &str,
        rs: &ResolvedScope,
        entry: &ChangeEntry,
        new_content: Option<&DiffEntryContent>,
    ) -> Result<Vec<u8>, AppError> {
        if entry.status == FileStatus::Untracked {
            let empty = DiffEntryContent::File(Vec::new());
            let (text, _) = untracked_pseudo_diff(&entry.path, new_content.unwrap_or(&empty));
            return Ok(text.into_bytes());
        }
        self.git.diff(
            worktree_path,
            &DiffSpec {
                from: rs.from.clone(),
                to: rs.to.clone(),
                output: DiffOutput::Patch,
                paths: patch_paths(entry),
            },
        )
    }
}

/// Pathspecs of a single-file diff (rename / copy sources included so that
/// `-M` still pairs them).
fn patch_paths(entry: &ChangeEntry) -> Vec<String> {
    let mut paths = Vec::with_capacity(2);
    if let Some(old) = &entry.old_path {
        paths.push(old.clone());
    }
    paths.push(entry.path.clone());
    paths
}

fn required<'a>(name: &str, value: Option<&'a str>) -> Result<&'a str, AppError> {
    value.ok_or_else(|| AppError::InvalidInput(format!("{name} is required for this scope")))
}

fn normalize_sha(raw: &str) -> Result<String, AppError> {
    let sha = raw.trim().to_ascii_lowercase();
    if is_lower_hex(&sha, COMMIT_SHA_LEN) {
        Ok(sha)
    } else {
        Err(AppError::GitCommandFailed(
            "unexpected rev-parse output".to_string(),
        ))
    }
}

/// Lines of a text blob as counted by a unified diff (binary -> 0).
fn count_lines(bytes: &[u8]) -> usize {
    if bytes.is_empty() || is_binary(bytes) {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    newlines + usize::from(bytes.last() != Some(&b'\n'))
}

/// In-memory fakes of the `diff` and `viewed` ports, shared with the `repo`
/// tests (which exercise `viewed_count`).
#[cfg(test)]
pub(crate) mod fakes {
    use super::FileTreeRoot;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use super::super::model::{DiffEntryContent, DiffOutput, DiffSpec, FileRead, TreeEntry};
    use super::super::port::{DiffGitPort, WorktreeFsPort};
    use super::DiffService;
    use crate::features::viewed::{ViewedDocument, ViewedService, ViewedStore};
    use crate::shared::clock::FakeClock;
    use crate::shared::error::AppError;

    pub const T0: i64 = 1_735_689_600;

    #[derive(Default)]
    pub struct FakeDiffGit {
        /// worktree path -> `status -z` output
        pub status: HashMap<String, String>,
        /// (worktree path, rev) -> commit id
        pub revs: HashMap<(String, String), String>,
        /// (from, to) -> `--name-status -z` output
        pub name_status: HashMap<(String, Option<String>), String>,
        /// (from, to) -> `--numstat -z` output
        pub numstat: HashMap<(String, Option<String>), String>,
        /// (from, to, joined pathspecs) -> patch bytes
        pub patches: HashMap<(String, Option<String>, String), Vec<u8>>,
        /// (rev, path) -> blob bytes
        pub blobs: HashMap<(String, String), Vec<u8>>,
        pub diff_calls: Mutex<Vec<DiffSpec>>,
        pub show_calls: Mutex<Vec<(String, String)>>,
    }

    impl FakeDiffGit {
        pub fn rev(mut self, wt: &str, rev: &str, sha: &str) -> Self {
            self.revs
                .insert((wt.to_string(), rev.to_string()), sha.to_string());
            self
        }
    }

    impl DiffGitPort for FakeDiffGit {
        fn blame(&self, _: &str, _: &str, _: Option<&str>) -> Result<Option<String>, AppError> {
            Ok(None)
        }

        fn check_ignore(&self, _: &str, _: &[String]) -> Result<Vec<String>, AppError> {
            Ok(Vec::new())
        }

        fn status(&self, worktree_path: &str) -> Result<String, AppError> {
            Ok(self.status.get(worktree_path).cloned().unwrap_or_default())
        }
        fn rev_parse_commit(
            &self,
            worktree_path: &str,
            rev: &str,
        ) -> Result<Option<String>, AppError> {
            Ok(self
                .revs
                .get(&(worktree_path.to_string(), rev.to_string()))
                .cloned())
        }
        fn diff(&self, _worktree_path: &str, spec: &DiffSpec) -> Result<Vec<u8>, AppError> {
            self.diff_calls.lock().unwrap().push(spec.clone());
            let key = (spec.from.clone(), spec.to.clone());
            Ok(match spec.output {
                DiffOutput::NameStatus => self
                    .name_status
                    .get(&key)
                    .cloned()
                    .unwrap_or_default()
                    .into_bytes(),
                DiffOutput::Numstat => self
                    .numstat
                    .get(&key)
                    .cloned()
                    .unwrap_or_default()
                    .into_bytes(),
                DiffOutput::Patch => self
                    .patches
                    .get(&(key.0, key.1, spec.paths.join(",")))
                    .cloned()
                    .unwrap_or_default(),
            })
        }
        fn show(
            &self,
            _worktree_path: &str,
            rev: &str,
            path: &str,
        ) -> Result<Option<Vec<u8>>, AppError> {
            self.show_calls
                .lock()
                .unwrap()
                .push((rev.to_string(), path.to_string()));
            Ok(self
                .blobs
                .get(&(rev.to_string(), path.to_string()))
                .cloned())
        }
    }

    #[derive(Default)]
    pub struct FakeFs {
        /// (worktree path, rel path) -> entry
        pub entries: Mutex<HashMap<(String, String), DiffEntryContent>>,
        /// (worktree path, rel dir) -> children
        pub dirs: HashMap<(String, String), Vec<TreeEntry>>,
    }

    impl FakeFs {
        pub fn put(&self, wt: &str, path: &str, content: DiffEntryContent) {
            self.entries
                .lock()
                .unwrap()
                .insert((wt.to_string(), path.to_string()), content);
        }
        pub fn file(self, wt: &str, path: &str, bytes: &[u8]) -> Self {
            self.put(wt, path, DiffEntryContent::File(bytes.to_vec()));
            self
        }
    }

    impl WorktreeFsPort for FakeFs {
        fn read_entry_for_diff(
            &self,
            worktree_path: &str,
            rel_path: &str,
        ) -> Result<DiffEntryContent, AppError> {
            self.entries
                .lock()
                .unwrap()
                .get(&(worktree_path.to_string(), rel_path.to_string()))
                .cloned()
                .ok_or_else(|| AppError::NotFound(rel_path.to_string()))
        }
        fn read_file(
            &self,
            root: FileTreeRoot<'_>,
            rel_path: &str,
            max_bytes: usize,
        ) -> Result<FileRead, AppError> {
            let (FileTreeRoot::Worktree(worktree_path) | FileTreeRoot::Project(worktree_path)) =
                root;
            match self.read_entry_for_diff(worktree_path, rel_path)? {
                DiffEntryContent::File(bytes) => Ok(FileRead {
                    size_bytes: bytes.len() as u64,
                    bytes: bytes[..bytes.len().min(max_bytes)].to_vec(),
                }),
                // Every symlink in the fakes points outside the worktree.
                DiffEntryContent::Symlink(_) => {
                    Err(AppError::PathOutOfBounds("symlink escape".to_string()))
                }
            }
        }
        fn list_dir(
            &self,
            root: FileTreeRoot<'_>,
            rel_dir: &str,
        ) -> Result<Vec<TreeEntry>, AppError> {
            let (FileTreeRoot::Worktree(worktree_path) | FileTreeRoot::Project(worktree_path)) =
                root;
            self.dirs
                .get(&(worktree_path.to_string(), rel_dir.to_string()))
                .cloned()
                .ok_or_else(|| AppError::NotFound(rel_dir.to_string()))
        }
    }

    #[derive(Default)]
    pub struct MemStore {
        doc: Mutex<Option<ViewedDocument>>,
    }

    impl ViewedStore for MemStore {
        fn load(&self) -> Result<ViewedDocument, AppError> {
            Ok(self
                .doc
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| ViewedDocument::empty("/repo")))
        }
        fn save(&self, doc: &ViewedDocument) -> Result<(), AppError> {
            *self.doc.lock().unwrap() = Some(doc.clone());
            Ok(())
        }
    }

    pub fn viewed_service() -> Arc<ViewedService> {
        Arc::new(ViewedService::new(
            Arc::new(MemStore::default()),
            Arc::new(FakeClock::new(T0)),
            "/repo",
        ))
    }

    pub fn diff_service(
        git: FakeDiffGit,
        fs: FakeFs,
    ) -> (
        DiffService,
        Arc<FakeDiffGit>,
        Arc<FakeFs>,
        Arc<ViewedService>,
    ) {
        let git = Arc::new(git);
        let fs = Arc::new(fs);
        let viewed = viewed_service();
        let svc = DiffService::new(git.clone(), fs.clone(), viewed.clone());
        (svc, git, fs, viewed)
    }
}

#[cfg(test)]
mod tests {
    use super::fakes::*;
    use super::*;
    use crate::features::diff::model::{BINARY_SNIFF_BYTES, MAX_UNTRACKED_FILES};

    const WT: &str = "/repo/feat";
    const WT_ID: &str = "a1b2c3d4e5f60708";
    const HEAD: &str = "1111111111111111111111111111111111111111";
    const PARENT: &str = "2222222222222222222222222222222222222222";
    const OTHER: &str = "3333333333333333333333333333333333333333";

    fn key(from: &str, to: Option<&str>) -> (String, Option<String>) {
        (from.to_string(), to.map(str::to_string))
    }

    fn h(bytes: &[u8]) -> String {
        sha256_hex(bytes)
    }

    // ---- parsers ------------------------------------------------------------

    #[test]
    fn status_parser_handles_rename_copy_typechange_unmerged_and_untracked() {
        let out =
            "R  new.rs\0old.rs\0C  copy.rs\0src.rs\0 T link\0UU both.rs\0AA add.rs\0DU del.rs\0\
                   ?? dir/nested/u.txt\0 M mod.rs\0MD gone.rs\0!! ignored\0";
        let entries = parse_status_z(out);
        let simple: Vec<(&str, Option<&str>, FileStatus)> = entries
            .iter()
            .map(|e| (e.path.as_str(), e.old_path.as_deref(), e.status))
            .collect();
        assert_eq!(
            simple,
            vec![
                ("new.rs", Some("old.rs"), FileStatus::R),
                ("copy.rs", Some("src.rs"), FileStatus::C),
                ("link", None, FileStatus::T),
                ("both.rs", None, FileStatus::U),
                ("add.rs", None, FileStatus::U),
                ("del.rs", None, FileStatus::U),
                ("dir/nested/u.txt", None, FileStatus::Untracked),
                ("mod.rs", None, FileStatus::M),
                ("gone.rs", None, FileStatus::M),
            ]
        );
    }

    #[test]
    fn status_parser_caps_untracked_entries() {
        let mut out = String::from("UU c.rs\0");
        for i in 0..MAX_UNTRACKED_FILES + 5 {
            out.push_str(&format!("?? u{i}.txt\0"));
        }
        out.push_str(" M late.rs\0");
        let entries = parse_status_z(&out);
        let untracked = entries
            .iter()
            .filter(|e| e.status == FileStatus::Untracked)
            .count();
        assert_eq!(untracked, MAX_UNTRACKED_FILES);
        assert_eq!(entries.len(), MAX_UNTRACKED_FILES + 2);
        assert_eq!(entries.last().unwrap().path, "late.rs");
        assert!(parse_status_z("").is_empty());
    }

    #[test]
    fn name_status_parser_handles_three_field_rename_copy_and_codes() {
        let out = "M\0a.rs\0R100\0old name.rs\0new name.rs\0C075\0src.rs\0dst.rs\0T\0link\0U\0conflict.rs\0A\0added.rs\0D\0deleted.rs\0X\0weird\0";
        let entries = parse_name_status_z(out);
        let simple: Vec<(&str, Option<&str>, FileStatus)> = entries
            .iter()
            .map(|e| (e.path.as_str(), e.old_path.as_deref(), e.status))
            .collect();
        assert_eq!(
            simple,
            vec![
                ("a.rs", None, FileStatus::M),
                ("new name.rs", Some("old name.rs"), FileStatus::R),
                ("dst.rs", Some("src.rs"), FileStatus::C),
                ("link", None, FileStatus::T),
                ("conflict.rs", None, FileStatus::U),
                ("added.rs", None, FileStatus::A),
                ("deleted.rs", None, FileStatus::D),
            ]
        );
        assert!(parse_name_status_z("").is_empty());
    }

    #[test]
    fn numstat_parser_handles_rename_and_binary() {
        let out = "3\t1\ta.rs\0-\t-\timg.png\0\t\0".to_string() + "2\t0\t\0old.rs\0new.rs\0";
        let entries = parse_numstat_z(&out);
        assert_eq!(entries.len(), 3);
        assert_eq!(
            (
                entries[0].path.as_str(),
                entries[0].additions,
                entries[0].deletions
            ),
            ("a.rs", 3, 1)
        );
        assert!(entries[1].is_binary && entries[1].additions == 0);
        assert_eq!(entries[2].path, "new.rs");
        assert_eq!(entries[2].additions, 2);
    }

    // ---- pure helpers ------------------------------------------------------

    #[test]
    fn binary_detection_only_looks_at_first_8kb() {
        let mut inside = vec![b'a'; BINARY_SNIFF_BYTES];
        inside[BINARY_SNIFF_BYTES - 1] = 0;
        assert!(is_binary(&inside));
        let mut outside = vec![b'a'; BINARY_SNIFF_BYTES + 10];
        outside[BINARY_SNIFF_BYTES] = 0;
        assert!(!is_binary(&outside));
        assert!(!is_binary(b""));
        assert!(is_binary(b"\0"));
    }

    #[test]
    fn truncation_respects_utf8_boundaries_at_2mb_and_1mb() {
        for limit in [MAX_FILE_TEXT_BYTES, MAX_SPLIT_CONTENT_BYTES] {
            // 'あ' is 3 bytes; limit - 1 is not a multiple of 3 for these limits.
            let mut bytes = vec![b'a'; limit - 1];
            bytes.extend_from_slice("あい".as_bytes());
            let (text, truncated) = truncate_utf8(&bytes, limit);
            assert!(truncated);
            assert_eq!(text.len(), limit - 1);
            assert!(text.ends_with('a'));
            assert!(!text.contains('\u{FFFD}'));

            let exact = vec![b'b'; limit];
            let (text, truncated) = truncate_utf8(&exact, limit);
            assert!(!truncated);
            assert_eq!(text.len(), limit);
        }
        let (text, truncated) = truncate_utf8("日本語".as_bytes(), 7);
        assert_eq!((text.as_str(), truncated), ("日本", true));
    }

    #[test]
    fn untracked_pseudo_diff_for_text_symlink_empty_and_binary() {
        let (text, adds) =
            untracked_pseudo_diff("dir/a.txt", &DiffEntryContent::File(b"one\ntwo\n".to_vec()));
        assert_eq!(
            text,
            "diff --git a/dir/a.txt b/dir/a.txt\nnew file mode 100644\n--- /dev/null\n+++ b/dir/a.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n"
        );
        assert_eq!(adds, 2);

        let (text, adds) =
            untracked_pseudo_diff("link", &DiffEntryContent::Symlink("/etc/secret".into()));
        assert_eq!(
            text,
            "diff --git a/link b/link\nnew file mode 120000\n--- /dev/null\n+++ b/link\n@@ -0,0 +1,1 @@\n+/etc/secret\n\\ No newline at end of file\n"
        );
        assert_eq!(adds, 1);

        let (text, adds) = untracked_pseudo_diff("e", &DiffEntryContent::File(Vec::new()));
        assert_eq!(text, "diff --git a/e b/e\nnew file mode 100644\n");
        assert_eq!(adds, 0);

        let (text, adds) = untracked_pseudo_diff("b.bin", &DiffEntryContent::File(vec![1, 0, 2]));
        assert!(text.ends_with("Binary files /dev/null and b/b.bin differ\n"));
        assert_eq!(adds, 0);
    }

    // ---- uncommitted --------------------------------------------------------

    fn uncommitted_git() -> FakeDiffGit {
        let mut git = FakeDiffGit::default().rev(WT, "HEAD", HEAD);
        git.name_status.insert(
            key(HEAD, None),
            "M\0src/a.rs\0D\0gone.rs\0R100\0old.rs\0new.rs\0".into(),
        );
        git.numstat.insert(
            key(HEAD, None),
            "2\t1\tsrc/a.rs\0\
             0\t4\tgone.rs\0\
             0\t0\t\0old.rs\0new.rs\0"
                .into(),
        );
        git.patches.insert(
            (HEAD.into(), None, "gone.rs".into()),
            b"diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n".to_vec(),
        );
        // `src/a.rs` also appears as untracked-looking noise to prove de-duplication.
        git.status.insert(
            WT.into(),
            " M src/a.rs\0?? notes/todo.txt\0?? link\0?? src/a.rs\0".into(),
        );
        git
    }

    fn uncommitted_fs() -> FakeFs {
        let fs = FakeFs::default()
            .file(WT, "src/a.rs", b"fn a() {}\n")
            .file(WT, "new.rs", b"renamed\n")
            .file(WT, "notes/todo.txt", b"x\ny");
        fs.put(
            WT,
            "link",
            DiffEntryContent::Symlink("../../outside/secret".into()),
        );
        fs
    }

    #[test]
    fn uncommitted_list_merges_tracked_and_untracked() {
        let (svc, git, _, _) = diff_service(uncommitted_git(), uncommitted_fs());
        let list = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Uncommitted, Some("ignored"), None)
            .unwrap();
        let paths: Vec<&str> = list.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["gone.rs", "link", "new.rs", "notes/todo.txt", "src/a.rs"]
        );

        let a = &list[4];
        assert_eq!((a.status, a.additions, a.deletions), (FileStatus::M, 2, 1));
        assert_eq!(a.content_hash, h(b"fn a() {}\n"));
        assert!(!a.viewed);

        let gone = &list[0];
        assert_eq!(gone.status, FileStatus::D);
        assert_eq!(
            gone.content_hash,
            h(b"diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n")
        );

        let renamed = &list[2];
        assert_eq!(renamed.status, FileStatus::R);
        assert_eq!(renamed.old_path.as_deref(), Some("old.rs"));

        let link = &list[1];
        assert_eq!(link.status, FileStatus::Untracked);
        assert_eq!(link.content_hash, h(b"../../outside/secret"));
        assert_eq!(link.additions, 1);

        let todo = &list[3];
        assert_eq!(todo.status, FileStatus::Untracked);
        assert_eq!(todo.additions, 2);

        // Tracked changes against the resolved HEAD, working tree on the right.
        let calls = git.diff_calls.lock().unwrap();
        assert!(calls.iter().all(|c| c.from == HEAD && c.to.is_none()));
        // Uncommitted hashes never come from `git show`.
        assert!(git.show_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn uncommitted_without_head_compares_against_empty_tree() {
        let mut git = FakeDiffGit::default();
        git.name_status
            .insert(key(EMPTY_TREE_SHA, None), "A\0staged.rs\0".into());
        git.status
            .insert(WT.into(), "A  staged.rs\0?? new.txt\0".into());
        let fs = FakeFs::default()
            .file(WT, "staged.rs", b"s\n")
            .file(WT, "new.txt", b"n\n");
        let (svc, git, _, _) = diff_service(git, fs);
        let list = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].path, "staged.rs");
        assert_eq!(list[1].status, FileStatus::A);
        assert!(git
            .diff_calls
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.from == EMPTY_TREE_SHA));

        let detail = svc
            .get_diff_file_detail(
                WT_ID,
                WT,
                "staged.rs",
                DiffScopeType::Uncommitted,
                None,
                None,
            )
            .unwrap();
        assert_eq!(detail.old_content, None);
        assert_eq!(detail.new_content.as_deref(), Some("s\n"));
        assert_eq!(detail.target_ref, "WORKTREE");
    }

    #[test]
    fn untracked_list_respects_max_untracked_files() {
        let mut status = String::new();
        let fs = FakeFs::default();
        for i in 0..MAX_UNTRACKED_FILES + 3 {
            status.push_str(&format!("?? u{i:04}.txt\0"));
            fs.put(
                WT,
                &format!("u{i:04}.txt"),
                DiffEntryContent::File(b"x".to_vec()),
            );
        }
        let mut git = FakeDiffGit::default().rev(WT, "HEAD", HEAD);
        git.status.insert(WT.into(), status);
        let (svc, _, _, _) = diff_service(git, fs);
        let list = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert_eq!(list.len(), MAX_UNTRACKED_FILES);
    }

    #[test]
    fn untracked_file_that_vanished_is_skipped() {
        let mut git = FakeDiffGit::default().rev(WT, "HEAD", HEAD);
        git.status.insert(WT.into(), "?? ghost.txt\0".into());
        let (svc, _, _, _) = diff_service(git, FakeFs::default());
        assert!(svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Uncommitted, None, None)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn untracked_detail_uses_pseudo_diff_and_symlink_target() {
        let (svc, _, _, _) = diff_service(uncommitted_git(), uncommitted_fs());
        let detail = svc
            .get_diff_file_detail(WT_ID, WT, "link", DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert_eq!(detail.summary.status, FileStatus::Untracked);
        assert!(detail.unified_diff.contains("new file mode 120000"));
        assert!(detail.unified_diff.contains("+../../outside/secret"));
        assert_eq!(detail.old_content, None);
        assert_eq!(detail.new_content.as_deref(), Some("../../outside/secret"));
        assert!(!detail.truncated);
    }

    #[test]
    fn stale_reset_in_list_after_re_edit() {
        let (svc, _, fs, viewed) = diff_service(uncommitted_git(), uncommitted_fs());
        let hash = h(b"fn a() {}\n");
        viewed
            .set_viewed(
                WT_ID,
                DiffScopeType::Uncommitted,
                "WORKTREE",
                "src/a.rs",
                &hash,
                true,
            )
            .unwrap();
        let list = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert!(list.iter().find(|s| s.path == "src/a.rs").unwrap().viewed);
        assert_eq!(list.iter().filter(|s| s.viewed).count(), 1);
        assert_eq!(svc.count_viewed_uncommitted(WT_ID, WT).unwrap(), 1);

        fs.put(
            WT,
            "src/a.rs",
            DiffEntryContent::File(b"fn a() { edited }\n".to_vec()),
        );
        let list = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert!(!list.iter().find(|s| s.path == "src/a.rs").unwrap().viewed);
        assert_eq!(svc.count_viewed_uncommitted(WT_ID, WT).unwrap(), 0);
    }

    #[test]
    fn viewed_deleted_and_untracked_files_are_counted() {
        let (svc, _, _, viewed) = diff_service(uncommitted_git(), uncommitted_fs());
        let list = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Uncommitted, None, None)
            .unwrap();
        for s in list
            .iter()
            .filter(|s| s.path == "gone.rs" || s.path == "link")
        {
            viewed
                .set_viewed(
                    WT_ID,
                    DiffScopeType::Uncommitted,
                    "WORKTREE",
                    &s.path,
                    &s.content_hash,
                    true,
                )
                .unwrap();
        }
        assert_eq!(svc.count_viewed_uncommitted(WT_ID, WT).unwrap(), 2);
        // Viewed state of another worktree / scope does not leak in.
        viewed
            .set_viewed(
                "ffffffffffffffff",
                DiffScopeType::Uncommitted,
                "WORKTREE",
                "src/a.rs",
                &h(b"fn a() {}\n"),
                true,
            )
            .unwrap();
        assert_eq!(svc.count_viewed_uncommitted(WT_ID, WT).unwrap(), 2);
    }

    #[test]
    fn count_viewed_skips_git_when_nothing_is_viewed() {
        let (svc, git, _, _) = diff_service(uncommitted_git(), uncommitted_fs());
        assert_eq!(svc.count_viewed_uncommitted(WT_ID, WT).unwrap(), 0);
        assert!(git.diff_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn uncommitted_detail_has_split_contents_and_tracked_patch() {
        let mut git = uncommitted_git();
        git.patches.insert(
            (HEAD.into(), None, "src/a.rs".into()),
            b"@@ -1 +1 @@\n-old\n+fn a() {}\n".to_vec(),
        );
        git.blobs
            .insert((HEAD.into(), "src/a.rs".into()), b"old\n".to_vec());
        git.blobs
            .insert((HEAD.into(), "old.rs".into()), b"renamed\n".to_vec());
        let (svc, git, _, _) = diff_service(git, uncommitted_fs());
        let detail = svc
            .get_diff_file_detail(
                WT_ID,
                WT,
                "src/a.rs",
                DiffScopeType::Uncommitted,
                None,
                None,
            )
            .unwrap();
        assert_eq!(detail.worktree_id, WT_ID);
        assert_eq!(detail.unified_diff, "@@ -1 +1 @@\n-old\n+fn a() {}\n");
        assert_eq!(detail.old_content.as_deref(), Some("old\n"));
        assert_eq!(detail.new_content.as_deref(), Some("fn a() {}\n"));
        assert_eq!(detail.summary.additions, 2);

        // Renames read the old side from the source path and pass both pathspecs.
        let detail = svc
            .get_diff_file_detail(WT_ID, WT, "new.rs", DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert_eq!(detail.old_content.as_deref(), Some("renamed\n"));
        assert!(git
            .diff_calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.output == DiffOutput::Patch && c.paths == ["old.rs", "new.rs"]));
    }

    #[test]
    fn detail_of_binary_file_has_no_split_contents() {
        let mut git = FakeDiffGit::default().rev(WT, "HEAD", HEAD);
        git.name_status
            .insert(key(HEAD, None), "M\0img.png\0".into());
        git.numstat
            .insert(key(HEAD, None), "-\t-\timg.png\0".into());
        git.blobs
            .insert((HEAD.into(), "img.png".into()), vec![0x89, 0, 1]);
        let fs = FakeFs::default().file(WT, "img.png", &[0x89, 0, 2]);
        let (svc, _, _, _) = diff_service(git, fs);
        let detail = svc
            .get_diff_file_detail(WT_ID, WT, "img.png", DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert!(detail.summary.is_binary);
        assert_eq!(detail.old_content, None);
        assert_eq!(detail.new_content, None);
    }

    #[test]
    fn detail_truncates_split_contents_at_1mb() {
        let mut big = vec![b'a'; MAX_SPLIT_CONTENT_BYTES - 1];
        big.extend_from_slice("é".as_bytes());
        let mut git = FakeDiffGit::default().rev(WT, "HEAD", HEAD);
        git.name_status
            .insert(key(HEAD, None), "M\0big.txt\0".into());
        let fs = FakeFs::default().file(WT, "big.txt", &big);
        let (svc, _, _, _) = diff_service(git, fs);
        let detail = svc
            .get_diff_file_detail(WT_ID, WT, "big.txt", DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert!(detail.truncated);
        assert_eq!(
            detail.new_content.unwrap().len(),
            MAX_SPLIT_CONTENT_BYTES - 1
        );
        // The hash still covers the full content.
        assert_eq!(detail.summary.content_hash, h(&big));
    }

    #[test]
    fn detail_rejects_bad_paths_and_unknown_files() {
        let (svc, _, _, _) = diff_service(uncommitted_git(), uncommitted_fs());
        for bad in ["../x", ".git/config", "/abs", "a\\b", "GIT~1/x"] {
            assert!(
                matches!(
                    svc.get_diff_file_detail(
                        WT_ID,
                        WT,
                        bad,
                        DiffScopeType::Uncommitted,
                        None,
                        None
                    ),
                    Err(AppError::PathOutOfBounds(_))
                ),
                "{bad:?}"
            );
        }
        assert!(matches!(
            svc.get_diff_file_detail(WT_ID, WT, "", DiffScopeType::Uncommitted, None, None),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            svc.get_diff_file_detail(
                WT_ID,
                WT,
                "untouched.rs",
                DiffScopeType::Uncommitted,
                None,
                None
            ),
            Err(AppError::NotFound(_))
        ));
    }

    // ---- commit / range -----------------------------------------------------

    fn commit_git() -> FakeDiffGit {
        let mut git = FakeDiffGit::default()
            .rev(WT, "HEAD~1", &HEAD.to_uppercase())
            .rev(WT, &format!("{HEAD}^1"), PARENT)
            .rev(WT, "main", OTHER)
            .rev(WT, "feat", HEAD);
        git.name_status
            .insert(key(PARENT, Some(HEAD)), "M\0a.rs\0D\0d.rs\0".into());
        git.numstat
            .insert(key(PARENT, Some(HEAD)), "1\t1\ta.rs\0".into());
        git.name_status
            .insert(key(OTHER, Some(HEAD)), "A\0a.rs\0".into());
        git.blobs
            .insert((HEAD.into(), "a.rs".into()), b"in commit\n".to_vec());
        git.blobs
            .insert((PARENT.into(), "a.rs".into()), b"in parent\n".to_vec());
        git.patches.insert(
            (PARENT.into(), Some(HEAD.into()), "d.rs".into()),
            b"deleted patch".to_vec(),
        );
        git
    }

    fn commit_fs() -> FakeFs {
        // Working tree content differs: commit hashes must not use it.
        FakeFs::default().file(WT, "a.rs", b"working tree\n")
    }

    #[test]
    fn commit_scope_normalizes_sha_and_hashes_show_bytes() {
        let (svc, git, _, _) = diff_service(commit_git(), commit_fs());
        let list = svc
            .list_worktree_diff(
                WT_ID,
                WT,
                DiffScopeType::Commit,
                Some("HEAD~1"),
                Some("ignored"),
            )
            .unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].content_hash, h(b"in commit\n"));
        assert_eq!(list[1].content_hash, h(b"deleted patch"));
        assert!(git
            .show_calls
            .lock()
            .unwrap()
            .contains(&(HEAD.to_string(), "a.rs".to_string())));
        assert!(git
            .diff_calls
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.from == PARENT && c.to.as_deref() == Some(HEAD)));

        let detail = svc
            .get_diff_file_detail(
                WT_ID,
                WT,
                "a.rs",
                DiffScopeType::Commit,
                Some("HEAD~1"),
                None,
            )
            .unwrap();
        assert_eq!(detail.target_ref, HEAD);
        assert_eq!(detail.base_commit_sha.as_deref(), Some(PARENT));
        assert_eq!(detail.target_commit_sha.as_deref(), Some(HEAD));
        assert_eq!(detail.scope, DiffScopeType::Commit);
        assert_eq!(detail.old_content.as_deref(), Some("in parent\n"));
        assert_eq!(detail.new_content.as_deref(), Some("in commit\n"));
    }

    #[test]
    fn root_commit_compares_against_empty_tree() {
        let mut git = FakeDiffGit::default().rev(WT, "root", HEAD);
        git.name_status
            .insert(key(EMPTY_TREE_SHA, Some(HEAD)), "A\0init.rs\0".into());
        git.blobs
            .insert((HEAD.into(), "init.rs".into()), b"i".to_vec());
        let (svc, _, _, _) = diff_service(git, FakeFs::default());
        let list = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Commit, Some("root"), None)
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].content_hash, h(b"i"));
    }

    #[test]
    fn range_scope_uses_base_as_from_and_target_as_to() {
        let (svc, git, _, viewed) = diff_service(commit_git(), commit_fs());
        let list = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Range, Some("feat"), Some("main"))
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].status, FileStatus::A);
        assert_eq!(list[0].content_hash, h(b"in commit\n"));
        assert!(git
            .diff_calls
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.from == OTHER && c.to.as_deref() == Some(HEAD)));

        let range = format!("{OTHER}..{HEAD}");
        viewed
            .set_viewed(
                WT_ID,
                DiffScopeType::Range,
                &range,
                "a.rs",
                &list[0].content_hash,
                true,
            )
            .unwrap();
        let detail = svc
            .get_diff_file_detail(
                WT_ID,
                WT,
                "a.rs",
                DiffScopeType::Range,
                Some("feat"),
                Some("main"),
            )
            .unwrap();
        assert_eq!(detail.target_ref, range);
        assert!(detail.summary.viewed);
        assert_eq!(detail.old_content, None, "added file has no old side");

        // Stale Reset: the same path viewed under the uncommitted scope does not count.
        let uncommitted = svc
            .list_worktree_diff(WT_ID, WT, DiffScopeType::Uncommitted, None, None)
            .unwrap();
        assert!(uncommitted.iter().all(|s| !s.viewed));
    }

    #[test]
    fn ref_arguments_are_validated_and_required() {
        let (svc, git, _, _) = diff_service(commit_git(), commit_fs());
        for bad in [
            "-x",
            "--output=/tmp/x",
            "a..b",
            "HEAD..",
            "a b",
            "a\tb",
            "a\0b",
            "a\u{1b}b",
        ] {
            assert!(
                matches!(
                    svc.list_worktree_diff(WT_ID, WT, DiffScopeType::Commit, Some(bad), None),
                    Err(AppError::InvalidInput(_))
                ),
                "commit {bad:?}"
            );
            assert!(
                matches!(
                    svc.list_worktree_diff(
                        WT_ID,
                        WT,
                        DiffScopeType::Range,
                        Some("feat"),
                        Some(bad)
                    ),
                    Err(AppError::InvalidInput(_))
                ),
                "range base {bad:?}"
            );
            assert!(
                matches!(
                    svc.list_worktree_diff(
                        WT_ID,
                        WT,
                        DiffScopeType::Range,
                        Some(bad),
                        Some("main")
                    ),
                    Err(AppError::InvalidInput(_))
                ),
                "range target {bad:?}"
            );
        }
        assert!(git.diff_calls.lock().unwrap().is_empty());
        assert!(matches!(
            svc.list_worktree_diff(WT_ID, WT, DiffScopeType::Commit, None, None),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            svc.list_worktree_diff(WT_ID, WT, DiffScopeType::Range, Some("feat"), None),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            svc.list_worktree_diff(WT_ID, WT, DiffScopeType::Commit, Some("nope"), None),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn malformed_rev_parse_output_is_a_git_error() {
        let git = FakeDiffGit::default().rev(WT, "bad", "not-a-sha");
        let (svc, _, _, _) = diff_service(git, FakeFs::default());
        assert!(matches!(
            svc.list_worktree_diff(WT_ID, WT, DiffScopeType::Commit, Some("bad"), None),
            Err(AppError::GitCommandFailed(_))
        ));
    }

    // ---- tree / file --------------------------------------------------------

    #[test]
    fn tree_is_sorted_and_hides_git_metadata() {
        let entry = |name: &str, is_dir: bool| TreeEntry {
            name: name.into(),
            path: name.into(),
            is_dir,
            is_ignored: false,
            size_bytes: (!is_dir).then_some(1),
        };
        let mut fs = FakeFs::default();
        fs.dirs.insert(
            (WT.into(), String::new()),
            vec![
                entry("b.rs", false),
                entry(".git", true),
                entry("src", true),
                entry(".github", true),
                entry("a.rs", false),
                entry("GIT~1", true),
            ],
        );
        let (svc, _, _, _) = diff_service(FakeDiffGit::default(), fs);
        let names: Vec<String> = svc
            .list_worktree_tree(WT, None)
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, vec![".github", "src", "a.rs", "b.rs"]);
        assert!(matches!(
            svc.list_worktree_tree(WT, Some("../x")),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            svc.list_worktree_tree(WT, Some(".git")),
            Err(AppError::PathOutOfBounds(_))
        ));
    }

    #[test]
    fn image_preview_limits_and_fallback() {
        let mut png = vec![0; MAX_IMAGE_BYTES];
        png[..4].copy_from_slice(b"\x89PNG");
        let fs = FakeFs::default().file(WT, "limit.png", &png);
        png.push(0);
        let fs = fs
            .file(WT, "big.png", &png)
            .file(WT, "fake.png", b"plain text");
        let (svc, _, _, _) = diff_service(FakeDiffGit::default(), fs);
        let read = svc.read_worktree_file(WT_ID, WT, "limit.png").unwrap();
        assert!(read.is_binary && !read.truncated);
        assert!(read
            .image_data_url
            .unwrap()
            .starts_with("data:image/png;base64,"));
        let read = svc.read_worktree_file(WT_ID, WT, "big.png").unwrap();
        assert!(read.is_binary && read.truncated);
        assert_eq!(read.image_data_url, None);
        let read = svc.read_worktree_file(WT_ID, WT, "fake.png").unwrap();
        assert_eq!(read.image_data_url, None);
        assert_eq!(read.content, "plain text");
    }

    #[test]
    fn read_worktree_file_detects_language_binary_and_truncates_at_2mb() {
        let mut big = vec![b'x'; MAX_FILE_TEXT_BYTES - 1];
        big.extend_from_slice("ü!".as_bytes());
        let fs = FakeFs::default()
            .file(WT, "src/main.rs", b"fn main() {}\n")
            .file(WT, "img.bin", &[1, 0, 2])
            .file(WT, "big.txt", &big);
        fs.put(
            WT,
            "escape",
            DiffEntryContent::Symlink("/etc/passwd".into()),
        );
        let (svc, _, _, _) = diff_service(FakeDiffGit::default(), fs);

        let small = svc.read_worktree_file(WT_ID, WT, "src/main.rs").unwrap();
        assert_eq!(small.language, "rust");
        assert_eq!(small.content, "fn main() {}\n");
        assert_eq!(small.size_bytes, 13);
        assert!(!small.truncated && !small.is_binary);

        let bin = svc.read_worktree_file(WT_ID, WT, "img.bin").unwrap();
        assert!(bin.is_binary);
        assert_eq!(bin.content, "");

        let big_read = svc.read_worktree_file(WT_ID, WT, "big.txt").unwrap();
        assert!(big_read.truncated);
        assert_eq!(big_read.content.len(), MAX_FILE_TEXT_BYTES - 1);
        assert_eq!(big_read.size_bytes, big.len() as u64);

        assert!(matches!(
            svc.read_worktree_file(WT_ID, WT, "escape"),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            svc.read_worktree_file(WT_ID, WT, ".git/config"),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            svc.read_worktree_file(WT_ID, WT, ""),
            Err(AppError::InvalidInput(_))
        ));
    }
}
