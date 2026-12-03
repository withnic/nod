//! Composition root for the repository selected at startup.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nod_core::features::diff::model::{
    DiffDetail, DiffFileSummary, DiffScopeType, FileContentResponse, TreeEntry,
};
use nod_core::features::diff::service::DiffService;
use nod_core::features::editor::{model::ExternalEditor, port::EditorPort, service::EditorService};
use nod_core::features::repo::model::{CommitInfo, RepoContext};
use nod_core::features::repo::service::RepoService;
use nod_core::features::search::model::{SearchMatch, SearchQuery, SearchTarget, ALL_WORKTREES};
use nod_core::features::search::service::SearchService;
use nod_core::features::viewed::service::ViewedService;
use nod_core::shared::clock::Clock;
use nod_core::AppError;

use crate::infra::clock::SystemClock;
use crate::infra::editor_launcher::EditorLauncher;
use crate::infra::git_runner::GitRunner;
use crate::infra::path_guard::resolve_in_worktree;
use crate::infra::searcher::Searcher;
use crate::infra::viewed_repo::{default_state_dir, ViewedRepo};
use crate::infra::worktree_fs::WorktreeFs;

pub struct NodService {
    repo: RepoService,
    diff: Arc<DiffService>,
    viewed: Arc<ViewedService>,
    search: SearchService,
    editor: EditorService,
}

impl NodService {
    /// Called once with the launch path supplied by the CLI.
    pub fn new(start: &Path) -> Result<Self, AppError> {
        Self::with_dependencies(
            start,
            &default_state_dir()?,
            Arc::new(SystemClock),
            Arc::new(EditorLauncher),
        )
    }

    /// Allows callers to supply an isolated state directory and replace time and editor I/O.
    pub fn with_dependencies(
        start: &Path,
        state_dir: &Path,
        clock: Arc<dyn Clock>,
        editor: Arc<dyn EditorPort>,
    ) -> Result<Self, AppError> {
        let location = GitRunner::new(start).detect_repo(start)?;
        let git = Arc::new(GitRunner::new(&location.git_dir));
        let viewed = Arc::new(ViewedService::new(
            Arc::new(ViewedRepo::with_state_dir(state_dir, &location.root_dir)),
            clock.clone(),
            &location.root_dir,
        ));
        let diff = Arc::new(DiffService::new(
            git.clone(),
            Arc::new(WorktreeFs::new()),
            viewed.clone(),
        ));
        let repo = RepoService::new(
            git,
            diff.clone(),
            clock,
            location.root_dir,
            location.git_dir,
        );
        Ok(Self {
            repo,
            diff,
            viewed,
            search: SearchService::new(Arc::new(Searcher)),
            editor: EditorService::new(editor),
        })
    }

    pub fn repository_root(&self) -> &str {
        self.repo.root_dir()
    }

    pub fn terminal_cwd(&self, worktree_id: &str) -> Result<PathBuf, AppError> {
        let worktree = self.repo.resolve_worktree(worktree_id)?;
        resolve_in_worktree(&worktree.path, "")
    }

    pub fn get_repo_context(&self) -> Result<RepoContext, AppError> {
        self.repo.get_repo_context()
    }

    pub fn list_worktree_commits(&self, worktree_id: &str) -> Result<Vec<CommitInfo>, AppError> {
        self.repo.list_worktree_commits(worktree_id)
    }

    pub fn list_worktree_diff(
        &self,
        worktree_id: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<Vec<DiffFileSummary>, AppError> {
        let wt = self.repo.resolve_worktree(worktree_id)?;
        self.diff
            .list_worktree_diff(&wt.id, &wt.path, scope, target_ref, base_ref)
    }

    pub fn get_diff_file_detail(
        &self,
        worktree_id: &str,
        path: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<DiffDetail, AppError> {
        let wt = self.repo.resolve_worktree(worktree_id)?;
        self.diff
            .get_diff_file_detail(&wt.id, &wt.path, path, scope, target_ref, base_ref)
    }

    pub fn set_file_viewed(
        &self,
        worktree_id: &str,
        scope: DiffScopeType,
        target_ref: &str,
        path: &str,
        content_hash: &str,
        viewed: bool,
    ) -> Result<(), AppError> {
        let wt = self.repo.resolve_worktree(worktree_id)?;
        self.viewed
            .set_viewed(&wt.id, scope, target_ref, path, content_hash, viewed)
    }

    pub fn list_worktree_tree(
        &self,
        worktree_id: &str,
        dir: Option<&str>,
    ) -> Result<Vec<TreeEntry>, AppError> {
        let wt = self.repo.resolve_worktree(worktree_id)?;
        self.diff.list_worktree_tree(&wt.path, dir)
    }

    pub fn read_worktree_file(
        &self,
        worktree_id: &str,
        path: &str,
    ) -> Result<FileContentResponse, AppError> {
        let wt = self.repo.resolve_worktree(worktree_id)?;
        self.diff.read_worktree_file(&wt.id, &wt.path, path)
    }

    pub fn search_worktrees(&self, query: &SearchQuery) -> Result<Vec<SearchMatch>, AppError> {
        let worktrees = if query.worktree_id == ALL_WORKTREES {
            self.repo.list_worktrees()?
        } else {
            vec![self.repo.resolve_worktree(&query.worktree_id)?]
        };
        let targets = worktrees
            .into_iter()
            .map(|wt| SearchTarget {
                id: wt.id,
                name: wt.name,
                path: wt.path,
            })
            .collect::<Vec<_>>();
        self.search.search(query, &targets)
    }

    pub fn open_in_external_editor(
        &self,
        worktree_id: &str,
        path: Option<&str>,
        editor: ExternalEditor,
    ) -> Result<(), AppError> {
        let wt = self.repo.resolve_worktree(worktree_id)?;
        self.editor.open(&wt.path, path, editor)
    }
}
