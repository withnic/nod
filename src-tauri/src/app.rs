//! Composition root for the registered repositories.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use nod_core::features::diff::model::{
    BlameLine, DiffDetail, DiffFileSummary, DiffScopeType, FileContentResponse, TreeEntry,
};
use nod_core::features::diff::service::DiffService;
use nod_core::features::editor::{model::ExternalEditor, port::EditorPort, service::EditorService};
use nod_core::features::github::model::{PullRequestCheckoutResult, PullRequestListResponse};
use nod_core::features::github::service::GithubService;
use nod_core::features::repo::model::{
    CommitInfo, ProjectContext, RepoContext, WorkspaceContext, WorktreeInfo,
};
use nod_core::features::repo::port::ProjectsStore;
use nod_core::features::repo::projects::{project_id_for, ProjectEntry, ProjectsState};
use nod_core::features::repo::service::RepoService;
use nod_core::features::search::model::{
    SearchMatch, SearchQuery, SearchTarget, ALL_WORKTREES, PROJECT_SCOPE_PREFIX,
};
use nod_core::features::search::service::SearchService;
use nod_core::features::settings::{model::AppSettings, service::SettingsService};
use nod_core::features::viewed::service::ViewedService;
use nod_core::shared::clock::Clock;
use nod_core::AppError;

use crate::infra::browser_opener::BrowserOpener;
use crate::infra::clock::SystemClock;
use crate::infra::editor_launcher::EditorLauncher;
use crate::infra::folder_picker::{FolderPicker, NativeFolderPicker};
use crate::infra::gh_runner::GhRunner;
use crate::infra::git_runner::{GitRunner, RepoLocation};
use crate::infra::path_guard::resolve_in_worktree;
use crate::infra::projects_repo::ProjectsRepo;
use crate::infra::searcher::Searcher;
use crate::infra::settings_repo::SettingsRepo;
use crate::infra::viewed_repo::{default_data_dir, ViewedRepo};
use crate::infra::worktree_fs::WorktreeFs;

struct Project {
    id: String,
    repo: RepoService,
    diff: Arc<DiffService>,
    viewed: Arc<ViewedService>,
}

impl Project {
    fn new(location: RepoLocation, state_dir: &Path, clock: Arc<dyn Clock>) -> Self {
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
        let id = project_id_for(&location.root_dir);
        let repo = RepoService::new(
            git,
            diff.clone(),
            clock,
            location.root_dir,
            location.git_dir,
        );
        Self {
            id,
            repo,
            diff,
            viewed,
        }
    }

    fn context(&self) -> Result<ProjectContext, AppError> {
        Ok(ProjectContext {
            id: self.id.clone(),
            name: self.repo.project_name(),
            repo: self.repo.get_repo_context()?,
        })
    }
}

struct Workspace {
    saved: ProjectsState,
    projects: Vec<Arc<Project>>,
    active_project_id: Option<String>,
}

impl Workspace {
    fn active_project(&self) -> Option<&Arc<Project>> {
        self.projects
            .iter()
            .find(|project| Some(&project.id) == self.active_project_id.as_ref())
    }
}

pub struct NodService {
    workspace: RwLock<Workspace>,
    projects_store: Arc<dyn ProjectsStore>,
    folder_picker: Arc<dyn FolderPicker>,
    state_dir: PathBuf,
    clock: Arc<dyn Clock>,
    search: SearchService,
    editor: EditorService,
    settings: SettingsService,
    github: GithubService,
}

fn detect_repo(path: &Path) -> Result<RepoLocation, AppError> {
    GitRunner::new(path).detect_repo(path)
}

fn workspace_lock_error<T>(_: std::sync::PoisonError<T>) -> AppError {
    AppError::Io("project registry lock poisoned".into())
}

impl NodService {
    pub fn new(paths: &[PathBuf]) -> Result<Self, AppError> {
        let base_dir = default_data_dir()?;
        let state_dir = base_dir.join("state");
        let mut service = Self::with_workspace_dependencies(
            paths,
            &state_dir,
            Arc::new(ProjectsRepo::with_base_dir(&base_dir)),
            Arc::new(SystemClock),
            Arc::new(EditorLauncher),
            Arc::new(NativeFolderPicker),
        )?;
        service.settings = SettingsService::new(Arc::new(SettingsRepo::with_base_dir(&base_dir)));
        Ok(service)
    }

    /// Allows existing single-repository callers to isolate all persistence.
    pub fn with_dependencies(
        start: &Path,
        state_dir: &Path,
        clock: Arc<dyn Clock>,
        editor: Arc<dyn EditorPort>,
    ) -> Result<Self, AppError> {
        Self::with_workspace_dependencies(
            &[start.to_path_buf()],
            state_dir,
            Arc::new(ProjectsRepo::with_base_dir(state_dir)),
            clock,
            editor,
            Arc::new(NativeFolderPicker),
        )
    }

    pub fn with_workspace_dependencies(
        paths: &[PathBuf],
        state_dir: &Path,
        projects_store: Arc<dyn ProjectsStore>,
        clock: Arc<dyn Clock>,
        editor: Arc<dyn EditorPort>,
        folder_picker: Arc<dyn FolderPicker>,
    ) -> Result<Self, AppError> {
        // Loading can move a corrupt file aside, so detect explicit paths first.
        let locations = paths
            .iter()
            .map(|path| detect_repo(path))
            .collect::<Result<Vec<_>, _>>()?;
        let preferred = locations.first().map(|location| location.root_dir.clone());
        let mut saved = projects_store.load()?;
        let original = saved.clone();
        saved.deduplicate();
        saved.prepend(locations.iter().map(|location| ProjectEntry {
            root_dir: location.root_dir.clone(),
        }));
        let window = saved.first_window_mut();
        window.prepend(locations.iter().map(|location| location.root_dir.clone()));
        let mut available: Vec<_> = window
            .projects
            .iter()
            .filter_map(|root| {
                locations
                    .iter()
                    .find(|location| location.root_dir == *root)
                    .cloned()
                    .or_else(|| match detect_repo(Path::new(root)) {
                        Ok(location) if location.root_dir == *root => Some(location),
                        _ => {
                            eprintln!("nod: skipping unavailable project {root}");
                            None
                        }
                    })
            })
            .collect();
        if available.is_empty() {
            let location = detect_repo(Path::new("."))?;
            let root = location.root_dir.clone();
            window.prepend([root.clone()]);
            saved.prepend([ProjectEntry { root_dir: root }]);
            available.push(location);
        }
        let window = saved.first_window_mut();
        let active = preferred.or_else(|| {
            window
                .active
                .clone()
                .filter(|root| available.iter().any(|location| location.root_dir == *root))
        });
        let active = active.or_else(|| available.first().map(|location| location.root_dir.clone()));
        let active_project_id = active.as_deref().map(project_id_for);
        if saved != original {
            saved.first_window_mut().active = active;
            projects_store.save(&saved)?;
        }
        let projects = available
            .into_iter()
            .map(|location| Arc::new(Project::new(location, state_dir, clock.clone())))
            .collect();
        Ok(Self {
            workspace: RwLock::new(Workspace {
                saved,
                projects,
                active_project_id,
            }),
            projects_store,
            folder_picker,
            state_dir: state_dir.to_path_buf(),
            clock,
            search: SearchService::new(Arc::new(Searcher)),
            editor: EditorService::new(editor),
            github: GithubService::new(
                Arc::new(GhRunner::default()),
                Arc::new(BrowserOpener::default()),
            ),
            settings: SettingsService::new(Arc::new(SettingsRepo::with_base_dir(state_dir))),
        })
    }

    fn active_project(&self) -> Result<Option<Arc<Project>>, AppError> {
        Ok(self
            .workspace
            .read()
            .map_err(workspace_lock_error)?
            .active_project()
            .cloned())
    }

    pub fn repository_root(&self) -> Option<String> {
        self.active_project()
            .ok()?
            .map(|project| project.repo.root_dir().to_owned())
    }

    pub fn save_window(&self) -> Result<(), AppError> {
        let workspace = self.workspace.read().map_err(workspace_lock_error)?;
        let mut saved = self.projects_store.load()?;
        // An independently launched process may have updated the saved window.
        if saved.windows.first() != workspace.saved.windows.first() {
            return Ok(());
        }
        saved.first_window_mut().active = workspace
            .active_project()
            .map(|project| project.repo.root_dir().to_owned());
        self.projects_store.save(&saved)
    }

    pub fn get_workspace_context(&self) -> Result<WorkspaceContext, AppError> {
        let (projects, active_project_id) = {
            let workspace = self.workspace.read().map_err(workspace_lock_error)?;
            (
                workspace.projects.clone(),
                workspace.active_project_id.clone(),
            )
        };
        let projects = std::thread::scope(|scope| {
            let workers: Vec<_> = projects
                .iter()
                .map(|project| scope.spawn(|| project.context()))
                .collect();
            // Join every worker even if one project returns an error.
            let results: Vec<_> = workers
                .into_iter()
                .map(|worker| {
                    worker
                        .join()
                        .map_err(|_| {
                            AppError::Io("project context operation did not complete".into())
                        })
                        .and_then(|result| result)
                })
                .collect();
            results.into_iter().collect::<Result<Vec<_>, _>>()
        })?;
        Ok(WorkspaceContext {
            projects,
            active_project_id,
        })
    }

    pub fn get_repo_context(&self) -> Result<RepoContext, AppError> {
        let project = self
            .active_project()?
            .ok_or_else(|| AppError::NotFound("active project".into()))?;
        project.repo.get_repo_context()
    }

    pub(crate) fn select_project(&self, project_id: String) -> Result<(), AppError> {
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        if !workspace
            .projects
            .iter()
            .any(|project| project.id == project_id)
        {
            return Err(AppError::NotFound(format!("project {project_id}")));
        }
        workspace.active_project_id = Some(project_id);
        Ok(())
    }

    pub fn add_project_via_dialog(&self) -> Result<Option<ProjectContext>, AppError> {
        self.pick_project_folder()
            .map(|path| self.register_project(&path))
            .transpose()
    }

    pub(crate) fn pick_project_folder(&self) -> Option<PathBuf> {
        self.folder_picker.pick_folder()
    }

    pub(crate) fn register_project(&self, path: &Path) -> Result<ProjectContext, AppError> {
        let location = detect_repo(path)?;
        let project = Arc::new(Project::new(location, &self.state_dir, self.clock.clone()));
        let id = project.id.clone();
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        let context = if let Some(existing) = workspace.projects.iter().find(|entry| entry.id == id)
        {
            existing.context()?
        } else {
            let context = project.context()?;
            let mut saved = workspace.saved.clone();
            saved.prepend([ProjectEntry {
                root_dir: context.repo.root_dir.clone(),
            }]);
            let window = saved.first_window_mut();
            window.prepend([context.repo.root_dir.clone()]);
            window.active = Some(context.repo.root_dir.clone());
            // A previously unavailable project keeps its position in the saved list.
            let index = window
                .projects
                .iter()
                .take_while(|root| **root != context.repo.root_dir)
                .filter(|root| {
                    workspace
                        .projects
                        .iter()
                        .any(|project| project.repo.root_dir() == root.as_str())
                })
                .count();
            self.projects_store.save(&saved)?;
            workspace.saved = saved;
            workspace.projects.insert(index, project);
            context
        };
        workspace.active_project_id = Some(id);
        Ok(context)
    }

    pub fn remove_project(&self, project_id: &str) -> Result<(), AppError> {
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        let mut saved = workspace.saved.clone();
        let window = saved.first_window_mut();
        let before = window.projects.len();
        window
            .projects
            .retain(|root| project_id_for(root) != project_id);
        if window.projects.len() == before {
            return Err(AppError::NotFound(format!("project {project_id}")));
        }
        let active = workspace
            .active_project()
            .filter(|project| project.id != project_id)
            .or_else(|| {
                workspace
                    .projects
                    .iter()
                    .find(|project| project.id != project_id)
            });
        window.active = active.map(|project| project.repo.root_dir().to_owned());
        let active_project_id = active.map(|project| project.id.clone());
        saved.remove(project_id);
        self.projects_store.save(&saved)?;
        workspace.saved = saved;
        workspace
            .projects
            .retain(|project| project.id != project_id);
        workspace.active_project_id = active_project_id;
        Ok(())
    }

    fn resolve_worktree(
        &self,
        worktree_id: &str,
    ) -> Result<(Arc<Project>, WorktreeInfo), AppError> {
        let projects = self
            .workspace
            .read()
            .map_err(workspace_lock_error)?
            .projects
            .clone();
        let mut error = AppError::NotFound(format!("worktree {worktree_id}"));
        for project in projects {
            match project.repo.resolve_worktree(worktree_id) {
                Ok(worktree) => return Ok((project, worktree)),
                Err(AppError::NotFound(_)) => {}
                Err(err) => error = err,
            }
        }
        Err(error)
    }

    fn resolve_project(&self, project_id: &str) -> Result<Arc<Project>, AppError> {
        self.workspace
            .read()
            .map_err(workspace_lock_error)?
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("project {project_id}")))
    }

    pub fn list_pull_requests(
        &self,
        project_id: &str,
    ) -> Result<PullRequestListResponse, AppError> {
        let project = self.resolve_project(project_id)?;
        self.github.list_pull_requests(project_id, &project.repo)
    }

    pub fn checkout_pull_request(
        &self,
        project_id: &str,
        number: u64,
    ) -> Result<PullRequestCheckoutResult, AppError> {
        let project = self.resolve_project(project_id)?;
        self.github
            .checkout_pull_request(project_id, &project.repo, number)
    }

    pub fn update_pull_request_worktree(&self, worktree_id: &str) -> Result<(), AppError> {
        let (_, worktree) = self.resolve_worktree(worktree_id)?;
        self.github.update_pull_request_worktree(&worktree)
    }

    pub fn open_github_url(&self, url: &str) -> Result<(), AppError> {
        self.github.open_github_url(url)
    }

    pub fn terminal_cwd(&self, worktree_id: &str) -> Result<PathBuf, AppError> {
        let (_, worktree) = self.resolve_worktree(worktree_id)?;
        resolve_in_worktree(&worktree.path, "")
    }

    pub fn list_worktree_commits(&self, worktree_id: &str) -> Result<Vec<CommitInfo>, AppError> {
        let (project, worktree) = self.resolve_worktree(worktree_id)?;
        project.repo.list_resolved_worktree_commits(&worktree)
    }

    pub fn list_worktree_diff(
        &self,
        worktree_id: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<Vec<DiffFileSummary>, AppError> {
        let (project, wt) = self.resolve_worktree(worktree_id)?;
        project
            .diff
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
        let (project, wt) = self.resolve_worktree(worktree_id)?;
        project
            .diff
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
        let (project, wt) = self.resolve_worktree(worktree_id)?;
        project
            .viewed
            .set_viewed(&wt.id, scope, target_ref, path, content_hash, viewed)
    }

    pub fn list_worktree_tree(
        &self,
        worktree_id: &str,
        dir: Option<&str>,
    ) -> Result<Vec<TreeEntry>, AppError> {
        let (project, wt) = self.resolve_worktree(worktree_id)?;
        project.diff.list_worktree_tree(&wt.path, dir)
    }

    pub fn read_worktree_file(
        &self,
        worktree_id: &str,
        path: &str,
    ) -> Result<FileContentResponse, AppError> {
        let (project, wt) = self.resolve_worktree(worktree_id)?;
        project.diff.read_worktree_file(&wt.id, &wt.path, path)
    }

    pub fn search_worktrees(&self, query: &SearchQuery) -> Result<Vec<SearchMatch>, AppError> {
        let scope = query.worktree_id.as_str();
        let project_id = scope.strip_prefix(PROJECT_SCOPE_PREFIX);
        let worktrees = if scope == ALL_WORKTREES || project_id.is_some() {
            let mut projects = self
                .workspace
                .read()
                .map_err(workspace_lock_error)?
                .projects
                .clone();
            if let Some(id) = project_id {
                projects.retain(|project| project.id == id);
                if projects.is_empty() {
                    return Err(AppError::NotFound(format!("project {id}")));
                }
            } else if projects.is_empty() {
                return Ok(Vec::new());
            }
            let mut worktrees = Vec::new();
            for project in projects {
                worktrees.extend(project.repo.list_worktrees()?);
            }
            worktrees
        } else {
            vec![self.resolve_worktree(scope)?.1]
        };
        let targets = worktrees
            .into_iter()
            .map(|wt| SearchTarget {
                project_id: wt.project_id,
                project_name: wt.project_name,
                id: wt.id,
                name: wt.name,
                path: wt.path,
            })
            .collect::<Vec<_>>();
        self.search.search(query, &targets)
    }

    pub fn get_file_blame(
        &self,
        worktree_id: &str,
        path: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
    ) -> Result<Vec<BlameLine>, AppError> {
        let (project, wt) = self.resolve_worktree(worktree_id)?;
        project
            .diff
            .get_file_blame(&wt.path, path, scope, target_ref)
    }

    pub fn get_app_settings(&self) -> Result<AppSettings, AppError> {
        self.settings.load()
    }

    pub fn save_app_settings(&self, settings: AppSettings) -> Result<AppSettings, AppError> {
        self.settings.save(settings)
    }

    pub fn open_settings_in_editor(&self, editor: ExternalEditor) -> Result<(), AppError> {
        self.editor
            .open_resolved_path(&self.settings.settings_path()?, editor)
    }

    pub fn open_in_external_editor(
        &self,
        worktree_id: &str,
        path: Option<&str>,
        editor: ExternalEditor,
    ) -> Result<(), AppError> {
        let (_, wt) = self.resolve_worktree(worktree_id)?;
        self.editor.open(&wt.path, path, editor)
    }
}
