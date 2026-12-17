//! Composition root for the registered repositories.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, Weak};

use nod_core::features::cleanup::model::{
    BaseBranchUpdateResult, BaseBranchUpdateTarget, CleanupPlan, CleanupResult, CleanupTarget,
};
use nod_core::features::cleanup::service::CleanupService;
use nod_core::features::diff::model::{
    BlameLine, DiffDetail, DiffFileSummary, DiffScopeType, FileContentResponse, ProjectTreeEntry,
    TreeEntry,
};
use nod_core::features::diff::service::DiffService;
use nod_core::features::edit::model::{DraftEntry, EditSaveResult, ManualEditRecord};
use nod_core::features::edit::service::EditService;
use nod_core::features::editor::{model::ExternalEditor, port::EditorPort, service::EditorService};
use nod_core::features::github::model::{
    CiFailureLogResult, PullRequestCheckoutResult, PullRequestListResponse,
};
use nod_core::features::github::service::GithubService;
use nod_core::features::repo::model::{
    project_tree_worktrees, CommitInfo, ProjectContext, RepoContext, WorkspaceContext,
    WorktreeInfo, WorktreePushResult,
};
use nod_core::features::repo::port::ProjectsStore;
use nod_core::features::repo::projects::{
    project_id_for, ProjectEntry, ProjectsState, WindowEntry,
};
use nod_core::features::repo::service::RepoService;
use nod_core::features::repo::windows::{plan_open, OpenMode, OpenPlan, OpenWindow};
use nod_core::features::root::model::{RootOpenTarget, RootWorkspaceSummary};
use nod_core::features::root::service::RootService;
use nod_core::features::search::model::{
    SearchMatch, SearchQuery, SearchTarget, ALL_WORKTREES, PROJECT_SCOPE_PREFIX,
};
use nod_core::features::search::service::SearchService;
use nod_core::features::settings::{
    model::{AppSettings, SettingsChanges},
    service::SettingsService,
};
use nod_core::features::terminal::model::TerminalTargetKind;
use nod_core::features::viewed::service::ViewedService;
use nod_core::shared::clock::Clock;
use nod_core::AppError;

use crate::infra::app_dirs;
use crate::infra::browser_opener::BrowserOpener;
use crate::infra::clock::SystemClock;
use crate::infra::draft_repo::DraftRepo;
use crate::infra::editor_launcher::EditorLauncher;
use crate::infra::file_editor::WorktreeFileEditor;
use crate::infra::folder_opener::FolderOpener;
use crate::infra::folder_picker::{FolderPicker, NativeFolderPicker};
use crate::infra::gh_runner::GhRunner;
use crate::infra::git_runner::{GitRunner, RepoLocation};
use crate::infra::path_guard::resolve_in_worktree;
use crate::infra::projects_repo::ProjectsRepo;
use crate::infra::root_config::RootConfig;
use crate::infra::searcher::Searcher;
use crate::infra::settings_repo::SettingsRepo;
use crate::infra::viewed_repo::ViewedRepo;
use crate::infra::worktree_fs::WorktreeFs;

struct Project {
    id: String,
    repo: RepoService,
    cleanup: CleanupService,
    diff: Arc<DiffService>,
    viewed: Arc<ViewedService>,
    edit: EditService,
    root: RootService,
}

impl Project {
    fn new(
        location: RepoLocation,
        state_dir: &Path,
        drafts_dir: &Path,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let git = Arc::new(GitRunner::new(&location.git_dir));
        let viewed = Arc::new(ViewedService::new(
            Arc::new(ViewedRepo::with_state_dir(state_dir, &location.root_dir)),
            clock.clone(),
            &location.root_dir,
        ));
        let edit = EditService::new(
            Arc::new(DraftRepo::with_drafts_dir(drafts_dir, &location.root_dir)),
            Arc::new(WorktreeFileEditor::new()),
            clock.clone(),
            &location.root_dir,
        );
        let fs = Arc::new(WorktreeFs::new());
        let diff = Arc::new(DiffService::new(git.clone(), fs.clone(), viewed.clone()));
        let root = RootService::new(fs, Arc::new(RootConfig));
        let id = project_id_for(&location.root_dir);
        let cleanup = CleanupService::new(git.clone());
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
            cleanup,
            diff,
            viewed,
            edit,
            root,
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

#[derive(Clone)]
struct WindowWorkspace {
    label: Option<String>,
    saved: WindowEntry,
    projects: Vec<Arc<Project>>,
}

impl WindowWorkspace {
    fn select(&mut self, root: &str) {
        self.saved.active = Some(root.to_owned());
    }

    fn active_project(&self) -> Option<&Arc<Project>> {
        self.projects
            .iter()
            .find(|project| Some(project.repo.root_dir()) == self.saved.active.as_deref())
    }
}

#[derive(Default)]
struct Workspace {
    projects: Vec<ProjectEntry>,
    windows: Vec<WindowWorkspace>,
    last_focused: Option<String>,
    next_window: u64,
}

impl Workspace {
    fn index(&self, label: &str) -> Result<usize, AppError> {
        self.windows
            .iter()
            .position(|window| window.label.as_deref() == Some(label))
            .ok_or_else(|| AppError::NotFound(format!("window {label}")))
    }

    fn labels(&self) -> impl Iterator<Item = &String> {
        self.windows
            .iter()
            .filter_map(|window| window.label.as_ref())
    }

    fn allocate_label(&mut self) -> String {
        let number = self.next_window;
        self.next_window += 1;
        if number == 0 {
            "main".into()
        } else {
            format!("win-{number}")
        }
    }

    fn snapshot(&self) -> ProjectsState {
        ProjectsState {
            projects: self.projects.clone(),
            windows: self
                .windows
                .iter()
                .map(|window| window.saved.clone())
                .collect(),
            ..ProjectsState::default()
        }
    }
}

pub struct WindowOpen {
    pub label: String,
    pub created: bool,
    pub select_project_id: Option<String>,
}

pub struct NodService {
    workspace: RwLock<Workspace>,
    projects: Mutex<HashMap<String, Weak<Project>>>,
    projects_store: Arc<dyn ProjectsStore>,
    folder_picker: Arc<dyn FolderPicker>,
    state_dir: PathBuf,
    drafts_dir: PathBuf,
    clock: Arc<dyn Clock>,
    search: SearchService,
    editor: EditorService,
    settings: SettingsService,
    github: GithubService,
}

pub fn detect_repositories(paths: &[PathBuf]) -> Result<Vec<RepoLocation>, AppError> {
    paths.iter().map(|path| detect_repo(path)).collect()
}

fn detect_repo(path: &Path) -> Result<RepoLocation, AppError> {
    GitRunner::new(path).detect_repo(path)
}

fn workspace_lock_error<T>(_: std::sync::PoisonError<T>) -> AppError {
    AppError::Io("project registry lock poisoned".into())
}

impl NodService {
    /// Loads saved windows after this process has become the primary instance.
    pub fn restore() -> Result<Self, AppError> {
        let config_dir = app_dirs::config_dir()?;
        let data_dir = app_dirs::data_dir()?;
        let old_dir = app_dirs::legacy_dir().unwrap_or_else(|| data_dir.clone());
        app_dirs::migrate_legacy(&old_dir, &config_dir, &data_dir);
        let store = Arc::new(ProjectsRepo::with_base_dir(&data_dir));
        Self::load_workspace(
            &[],
            (
                &data_dir.join(app_dirs::STATE_DIR),
                &data_dir.join(app_dirs::DRAFTS_DIR),
                &config_dir,
            ),
            store,
            Arc::new(SystemClock),
            Arc::new(EditorLauncher),
            Arc::new(NativeFolderPicker),
            false,
        )
    }

    /// Allows single-repository callers to isolate all persistence.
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
        let locations = detect_repositories(paths)?;
        let drafts_dir = state_dir.join(app_dirs::DRAFTS_DIR);
        Self::load_workspace(
            &locations,
            (state_dir, &drafts_dir, state_dir),
            projects_store,
            clock,
            editor,
            folder_picker,
            true,
        )
    }

    fn load_workspace(
        initial: &[RepoLocation],
        (state_dir, drafts_dir, config_dir): (&Path, &Path, &Path),
        projects_store: Arc<dyn ProjectsStore>,
        clock: Arc<dyn Clock>,
        editor: Arc<dyn EditorPort>,
        folder_picker: Arc<dyn FolderPicker>,
        fallback_to_cwd: bool,
    ) -> Result<Self, AppError> {
        let mut saved = projects_store.load()?;
        let original = saved.clone();
        saved.deduplicate();
        if let Some(first) = initial.first() {
            saved.prepend(initial.iter().map(|location| ProjectEntry {
                root_dir: location.root_dir.clone(),
            }));
            let window = saved.first_window_mut();
            window.prepend(initial.iter().map(|location| location.root_dir.clone()));
            // Selection alone does not require rewriting the file on startup.
            if saved != original {
                saved.first_window_mut().active = Some(first.root_dir.clone());
            }
        }
        if saved != original {
            projects_store.save(&saved)?;
        }
        let mut service = Self {
            workspace: RwLock::new(Workspace::default()),
            projects: Mutex::new(HashMap::new()),
            projects_store,
            folder_picker,
            state_dir: state_dir.to_path_buf(),
            drafts_dir: drafts_dir.to_path_buf(),
            clock,
            search: SearchService::new(Arc::new(Searcher)),
            editor: EditorService::new(editor, Arc::new(FolderOpener)),
            github: GithubService::new(
                Arc::new(GhRunner::default()),
                Arc::new(BrowserOpener::default()),
            ),
            settings: SettingsService::new(Arc::new(SettingsRepo::with_base_dir(config_dir))),
        };
        let mut workspace = Workspace {
            projects: saved.projects,
            ..Workspace::default()
        };
        for mut entry in saved.windows {
            if entry.projects.is_empty() {
                continue;
            }
            entry.prepend([]);
            let projects: Vec<_> = entry
                .projects
                .iter()
                .filter_map(|root| {
                    let location = initial
                        .iter()
                        .find(|location| location.root_dir == *root)
                        .cloned()
                        .or_else(|| {
                            detect_repo(Path::new(root))
                                .ok()
                                .filter(|location| location.root_dir == *root)
                        });
                    if location.is_none() {
                        eprintln!("nod: skipping unavailable project {root}");
                    }
                    location.map(|location| service.project(location))
                })
                .collect();
            let label = (!projects.is_empty()).then(|| workspace.allocate_label());
            if label.is_some()
                && !projects
                    .iter()
                    .any(|project| Some(project.repo.root_dir()) == entry.active.as_deref())
            {
                entry.active = projects
                    .first()
                    .map(|project| project.repo.root_dir().to_owned());
            }
            workspace.windows.push(WindowWorkspace {
                label,
                saved: entry,
                projects,
            });
        }
        service.workspace = RwLock::new(workspace);
        if let Some(first) = initial.first() {
            service.select_project("main", project_id_for(&first.root_dir))?;
        }
        if fallback_to_cwd && service.window_labels()?.is_empty() {
            service.open_repositories(OpenMode::Existing, vec![detect_repo(Path::new("."))?])?;
        }
        Ok(service)
    }

    fn project(&self, location: RepoLocation) -> Arc<Project> {
        let mut projects = self.projects.lock().unwrap();
        if let Some(project) = projects.get(&location.root_dir).and_then(Weak::upgrade) {
            return project;
        }
        let root = location.root_dir.clone();
        let project = Arc::new(Project::new(
            location,
            &self.state_dir,
            &self.drafts_dir,
            self.clock.clone(),
        ));
        projects.insert(root, Arc::downgrade(&project));
        project
    }

    pub fn window_labels(&self) -> Result<Vec<String>, AppError> {
        let workspace = self.workspace.read().map_err(workspace_lock_error)?;
        Ok(workspace.labels().cloned().collect())
    }

    pub fn focus_window(&self, label: &str) -> Result<(), AppError> {
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        workspace.index(label)?;
        workspace.last_focused = Some(label.to_owned());
        Ok(())
    }

    pub fn save_windows(&self) -> Result<(), AppError> {
        let workspace = self.workspace.read().map_err(workspace_lock_error)?;
        self.projects_store.save(&workspace.snapshot())
    }

    pub fn close_window(&self, label: &str) -> Result<(), AppError> {
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        let index = workspace.index(label)?;
        if workspace.labels().count() == 1 {
            // The final window stays in the snapshot but is no longer available to IPC.
            workspace.windows[index].label = None;
            workspace.windows[index].projects.clear();
        } else {
            workspace.windows.remove(index);
        }
        if workspace.last_focused.as_deref() == Some(label) {
            workspace.last_focused = None;
        }
        self.projects_store.save(&workspace.snapshot())
    }

    pub(crate) fn discard_window(&self, label: &str) -> Result<(), AppError> {
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        let index = workspace.index(label)?;
        workspace.windows.remove(index);
        self.projects_store.save(&workspace.snapshot())
    }

    pub fn open_repositories(
        &self,
        mode: OpenMode,
        locations: Vec<RepoLocation>,
    ) -> Result<WindowOpen, AppError> {
        let roots: Vec<_> = locations
            .iter()
            .map(|location| location.root_dir.clone())
            .collect();
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        let windows: Vec<_> = workspace
            .windows
            .iter()
            .filter_map(|window| {
                Some(OpenWindow {
                    label: window.label.clone()?,
                    roots: window
                        .projects
                        .iter()
                        .map(|project| project.repo.root_dir().to_owned())
                        .collect(),
                })
            })
            .collect();
        let plan = plan_open(mode, &roots, &windows, workspace.last_focused.as_deref());
        let (label, additions, replace, created, selected) = match plan {
            OpenPlan::Focus {
                window,
                select_project: None,
            } => {
                return Ok(WindowOpen {
                    label: window,
                    created: false,
                    select_project_id: None,
                });
            }
            OpenPlan::Focus {
                window,
                select_project,
            } => (window, Vec::new(), false, false, select_project),
            OpenPlan::AddTo {
                window,
                roots: additions,
            } => (window, additions, false, false, roots.first().cloned()),
            OpenPlan::ReplaceIn {
                window,
                roots: additions,
            } => (window, additions, true, false, roots.first().cloned()),
            OpenPlan::NewWindow { roots: additions } => {
                let label = workspace.allocate_label();
                (label, additions, true, true, roots.first().cloned())
            }
        };
        if selected.is_none() {
            return Err(AppError::NotFound("repository to open".into()));
        }
        let index = if created {
            workspace.windows.len()
        } else {
            workspace.index(&label)?
        };
        let mut window = if replace {
            WindowWorkspace {
                label: Some(label.clone()),
                saved: WindowEntry {
                    projects: Vec::new(),
                    active: None,
                },
                projects: Vec::new(),
            }
        } else {
            workspace.windows[index].clone()
        };
        for root in additions {
            if !window.saved.projects.contains(&root) {
                window.saved.projects.push(root.clone());
            }
            let location = locations
                .iter()
                .find(|location| location.root_dir == root)
                .expect("planned root is a validated input");
            window.projects.push(self.project(location.clone()));
        }
        window.projects.sort_by_key(|project| {
            window
                .saved
                .projects
                .iter()
                .position(|root| root == project.repo.root_dir())
                .unwrap()
        });
        if let Some(root) = &selected {
            window.select(root);
        }
        let mut saved = workspace.snapshot();
        saved.prepend(roots.into_iter().map(|root_dir| ProjectEntry { root_dir }));
        if created {
            saved.windows.push(window.saved.clone());
        } else {
            saved.windows[index] = window.saved.clone();
        }
        self.projects_store.save(&saved)?;
        workspace.projects = saved.projects;
        if created {
            workspace.windows.push(window);
        } else {
            workspace.windows[index] = window;
        }
        Ok(WindowOpen {
            label,
            created,
            select_project_id: selected.as_deref().map(project_id_for),
        })
    }

    fn projects_for(&self, label: &str) -> Result<Vec<Arc<Project>>, AppError> {
        let workspace = self.workspace.read().map_err(workspace_lock_error)?;
        Ok(workspace.windows[workspace.index(label)?].projects.clone())
    }

    fn active_project(&self, label: &str) -> Result<Option<Arc<Project>>, AppError> {
        let workspace = self.workspace.read().map_err(workspace_lock_error)?;
        Ok(workspace.windows[workspace.index(label)?]
            .active_project()
            .cloned())
    }

    pub fn repository_root(&self, label: &str) -> Option<String> {
        self.active_project(label)
            .ok()?
            .map(|project| project.repo.root_dir().to_owned())
    }

    pub fn get_workspace_context(&self, label: &str) -> Result<WorkspaceContext, AppError> {
        let (projects, active_project_id) = {
            let workspace = self.workspace.read().map_err(workspace_lock_error)?;
            let window = &workspace.windows[workspace.index(label)?];
            (
                window.projects.clone(),
                window.saved.active.as_deref().map(project_id_for),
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

    pub fn get_repo_context(&self, label: &str) -> Result<RepoContext, AppError> {
        let project = self
            .active_project(label)?
            .ok_or_else(|| AppError::NotFound("active project".into()))?;
        project.repo.get_repo_context()
    }

    pub(crate) fn select_project(&self, label: &str, project_id: String) -> Result<(), AppError> {
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        let index = workspace.index(label)?;
        let window = &mut workspace.windows[index];
        let project = window
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .ok_or_else(|| AppError::NotFound(format!("project {project_id}")))?;
        window.saved.active = Some(project.repo.root_dir().to_owned());
        Ok(())
    }

    pub fn add_project_via_dialog(&self, label: &str) -> Result<Option<ProjectContext>, AppError> {
        self.pick_project_folder()
            .map(|path| self.register_project(label, &path))
            .transpose()
    }

    pub(crate) fn pick_project_folder(&self) -> Option<PathBuf> {
        self.folder_picker.pick_folder()
    }

    pub(crate) fn register_project(
        &self,
        label: &str,
        path: &Path,
    ) -> Result<ProjectContext, AppError> {
        let project = self.project(detect_repo(path)?);
        let context = project.context()?;
        let root = &context.repo.root_dir;
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        let index = workspace.index(label)?;
        let mut window = workspace.windows[index].clone();
        if window.projects.iter().any(|entry| entry.id == project.id) {
            workspace.windows[index].select(root);
            return Ok(context);
        }
        window.saved.prepend([root.clone()]);
        let position = window
            .saved
            .projects
            .iter()
            .take_while(|entry| *entry != root)
            .filter(|root| {
                window
                    .projects
                    .iter()
                    .any(|project| project.repo.root_dir() == root.as_str())
            })
            .count();
        window.projects.insert(position, project);
        window.select(root);
        let mut saved = workspace.snapshot();
        saved.prepend([ProjectEntry {
            root_dir: root.clone(),
        }]);
        saved.windows[index] = window.saved.clone();
        self.projects_store.save(&saved)?;
        workspace.projects = saved.projects;
        workspace.windows[index] = window;
        Ok(context)
    }

    pub fn remove_project(&self, label: &str, project_id: &str) -> Result<(), AppError> {
        let mut workspace = self.workspace.write().map_err(workspace_lock_error)?;
        let index = workspace.index(label)?;
        let mut window = workspace.windows[index].clone();
        let before = window.saved.projects.len();
        window
            .saved
            .projects
            .retain(|root| project_id_for(root) != project_id);
        if window.saved.projects.len() == before {
            return Err(AppError::NotFound(format!("project {project_id}")));
        }
        window.projects.retain(|project| project.id != project_id);
        window.saved.active = window
            .active_project()
            .or_else(|| window.projects.first())
            .map(|project| project.repo.root_dir().to_owned());
        let mut saved = workspace.snapshot();
        saved.windows[index] = window.saved.clone();
        if !saved.windows.iter().any(|window| {
            window
                .projects
                .iter()
                .any(|root| project_id_for(root) == project_id)
        }) {
            saved.remove(project_id);
        }
        self.projects_store.save(&saved)?;
        workspace.projects = saved.projects;
        workspace.windows[index] = window;
        Ok(())
    }

    fn resolve_worktree(
        &self,
        label: &str,
        worktree_id: &str,
    ) -> Result<(Arc<Project>, WorktreeInfo), AppError> {
        let projects = self.projects_for(label)?;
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

    fn resolve_project(&self, label: &str, project_id: &str) -> Result<Arc<Project>, AppError> {
        self.projects_for(label)?
            .into_iter()
            .find(|project| project.id == project_id)
            .ok_or_else(|| AppError::NotFound(format!("project {project_id}")))
    }

    pub fn list_cleanup_candidates(
        &self,
        label: &str,
        project_id: &str,
        fetch: bool,
    ) -> Result<CleanupPlan, AppError> {
        let project = self.resolve_project(label, project_id)?;
        let settings = self.get_app_settings()?;
        project.cleanup.plan(
            project_id,
            &project.repo,
            settings.github.enabled.then_some(&self.github),
            &settings.worktree_cleanup.protected_branches,
            fetch,
        )
    }

    pub fn delete_cleanup_items(
        &self,
        label: &str,
        project_id: &str,
        targets: &[CleanupTarget],
    ) -> Result<CleanupResult, AppError> {
        let project = self.resolve_project(label, project_id)?;
        let settings = self.get_app_settings()?;
        project.cleanup.delete(
            project_id,
            &project.repo,
            settings.github.enabled.then_some(&self.github),
            &settings.worktree_cleanup.protected_branches,
            targets,
        )
    }

    pub fn update_base_branches(
        &self,
        label: &str,
        project_id: &str,
        targets: &[BaseBranchUpdateTarget],
    ) -> Result<BaseBranchUpdateResult, AppError> {
        let project = self.resolve_project(label, project_id)?;
        project
            .cleanup
            .update_base_branches(project_id, &project.repo, targets)
    }

    pub fn list_pull_requests(
        &self,
        label: &str,
        project_id: &str,
    ) -> Result<PullRequestListResponse, AppError> {
        let project = self.resolve_project(label, project_id)?;
        self.github.list_pull_requests(project_id, &project.repo)
    }

    pub fn checkout_pull_request(
        &self,
        label: &str,
        project_id: &str,
        number: u64,
    ) -> Result<PullRequestCheckoutResult, AppError> {
        let project = self.resolve_project(label, project_id)?;
        self.github
            .checkout_pull_request(project_id, &project.repo, number)
    }

    pub fn update_pull_request_worktree(
        &self,
        label: &str,
        worktree_id: &str,
    ) -> Result<(), AppError> {
        let (_, worktree) = self.resolve_worktree(label, worktree_id)?;
        self.github.update_pull_request_worktree(&worktree)
    }

    pub fn open_github_url(&self, url: &str) -> Result<(), AppError> {
        self.github.open_github_url(url)
    }

    pub fn get_ci_failure_log(
        &self,
        label: &str,
        project_id: &str,
        run_id: u64,
        workflow_name: Option<String>,
        check_names: Vec<String>,
    ) -> Result<CiFailureLogResult, AppError> {
        let project = self.resolve_project(label, project_id)?;
        self.github
            .get_ci_failure_log(&project.repo, run_id, workflow_name, check_names)
    }

    pub fn rerun_failed_ci(
        &self,
        label: &str,
        project_id: &str,
        run_id: u64,
    ) -> Result<(), AppError> {
        let project = self.resolve_project(label, project_id)?;
        self.github.rerun_failed_ci(&project.repo, run_id)
    }

    pub fn push_worktree(
        &self,
        label: &str,
        worktree_id: &str,
    ) -> Result<WorktreePushResult, AppError> {
        let (project, _) = self.resolve_worktree(label, worktree_id)?;
        project.repo.push_worktree(worktree_id)
    }

    /// `target_id` is a `worktree_id` (`Worktree`) or a `project_id`
    /// (`RepositoryRoot`); both resolve to an existing, canonical directory.
    pub fn terminal_cwd(
        &self,
        label: &str,
        kind: TerminalTargetKind,
        target_id: &str,
    ) -> Result<PathBuf, AppError> {
        match kind {
            TerminalTargetKind::Worktree => {
                let (_, worktree) = self.resolve_worktree(label, target_id)?;
                resolve_in_worktree(&worktree.path, "")
            }
            TerminalTargetKind::RepositoryRoot => {
                let project = self.resolve_project(label, target_id)?;
                resolve_in_worktree(project.repo.root_dir(), "")
            }
        }
    }

    pub fn root_workspace_summary(
        &self,
        label: &str,
        project_id: &str,
    ) -> Result<RootWorkspaceSummary, AppError> {
        let project = self.resolve_project(label, project_id)?;
        project
            .root
            .summary(project.repo.root_dir(), project.repo.is_bare()?)
    }

    pub fn read_root_markdown(
        &self,
        label: &str,
        project_id: &str,
        name: &str,
    ) -> Result<FileContentResponse, AppError> {
        let project = self.resolve_project(label, project_id)?;
        project
            .root
            .read_markdown(&project.diff, project.repo.root_dir(), name)
    }

    /// Opens the canonical `root_dir` (an existing directory, native
    /// separators, as the editor launcher requires) in an editor or the OS
    /// file manager.
    pub fn open_repository_root(
        &self,
        label: &str,
        project_id: &str,
        target: RootOpenTarget,
    ) -> Result<(), AppError> {
        let project = self.resolve_project(label, project_id)?;
        let root = resolve_in_worktree(project.repo.root_dir(), "")?
            .into_os_string()
            .into_string()
            .map_err(|_| AppError::InvalidInput("root directory is not valid UTF-8".into()))?;
        match target {
            RootOpenTarget::Editor(editor) => self.editor.open_resolved_path(&root, editor),
            RootOpenTarget::FileManager => self.editor.open_folder(&root),
        }
    }

    pub fn list_worktree_commits(
        &self,
        label: &str,
        worktree_id: &str,
    ) -> Result<Vec<CommitInfo>, AppError> {
        let (project, worktree) = self.resolve_worktree(label, worktree_id)?;
        project.repo.list_resolved_worktree_commits(&worktree)
    }

    pub fn list_worktree_diff(
        &self,
        label: &str,
        worktree_id: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<Vec<DiffFileSummary>, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project
            .diff
            .list_worktree_diff(&wt.id, &wt.path, scope, target_ref, base_ref)
    }

    pub fn get_diff_file_detail(
        &self,
        label: &str,
        worktree_id: &str,
        path: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<DiffDetail, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project
            .diff
            .get_diff_file_detail(&wt.id, &wt.path, path, scope, target_ref, base_ref)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_file_viewed(
        &self,
        label: &str,
        worktree_id: &str,
        scope: DiffScopeType,
        target_ref: &str,
        path: &str,
        content_hash: &str,
        viewed: bool,
    ) -> Result<(), AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project
            .viewed
            .set_viewed(&wt.id, scope, target_ref, path, content_hash, viewed)
    }

    pub fn list_project_tree(
        &self,
        label: &str,
        project_id: &str,
        dir: Option<&str>,
    ) -> Result<Vec<ProjectTreeEntry>, AppError> {
        let project = self.resolve_project(label, project_id)?;
        let root = project.repo.root_dir();
        let worktrees = project_tree_worktrees(root, &project.repo.list_worktrees()?);
        project.diff.list_project_tree(root, &worktrees, dir)
    }

    pub fn read_project_file(
        &self,
        label: &str,
        project_id: &str,
        path: &str,
    ) -> Result<FileContentResponse, AppError> {
        let project = self.resolve_project(label, project_id)?;
        let root = project.repo.root_dir();
        let worktrees = project_tree_worktrees(root, &project.repo.list_worktrees()?);
        project.diff.read_project_file(root, &worktrees, path)
    }

    pub fn list_worktree_tree(
        &self,
        label: &str,
        worktree_id: &str,
        dir: Option<&str>,
    ) -> Result<Vec<TreeEntry>, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project.diff.list_worktree_tree(&wt.path, dir)
    }

    pub fn read_worktree_file(
        &self,
        label: &str,
        worktree_id: &str,
        path: &str,
    ) -> Result<FileContentResponse, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project.diff.read_worktree_file(&wt.id, &wt.path, path)
    }

    pub fn search_worktrees(
        &self,
        label: &str,
        query: &SearchQuery,
    ) -> Result<Vec<SearchMatch>, AppError> {
        let scope = query.worktree_id.as_str();
        let project_id = scope.strip_prefix(PROJECT_SCOPE_PREFIX);
        let worktrees = if scope == ALL_WORKTREES || project_id.is_some() {
            let mut projects = self.projects_for(label)?;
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
            vec![self.resolve_worktree(label, scope)?.1]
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
        label: &str,
        worktree_id: &str,
        path: &str,
        scope: DiffScopeType,
        target_ref: Option<&str>,
    ) -> Result<Vec<BlameLine>, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project
            .diff
            .get_file_blame(&wt.path, path, scope, target_ref)
    }

    pub fn get_app_settings(&self) -> Result<AppSettings, AppError> {
        self.settings.load()
    }

    pub(crate) fn settings_recovery_backup(&self) -> Result<Option<String>, AppError> {
        self.settings.recovery_backup()
    }

    pub fn save_app_settings(&self, settings: AppSettings) -> Result<AppSettings, AppError> {
        self.settings.save(settings)
    }

    pub(crate) fn update_app_settings(
        &self,
        changes: SettingsChanges,
    ) -> Result<AppSettings, AppError> {
        self.settings.update(changes)
    }

    pub fn open_settings_in_editor(&self, editor: ExternalEditor) -> Result<(), AppError> {
        self.editor
            .open_resolved_path(&self.settings.settings_path()?, editor)
    }

    pub fn open_in_external_editor(
        &self,
        label: &str,
        worktree_id: &str,
        path: Option<&str>,
        editor: ExternalEditor,
    ) -> Result<(), AppError> {
        let (_, wt) = self.resolve_worktree(label, worktree_id)?;
        self.editor.open(&wt.path, path, editor)
    }

    pub fn worktree_info(&self, label: &str, worktree_id: &str) -> Result<WorktreeInfo, AppError> {
        Ok(self.resolve_worktree(label, worktree_id)?.1)
    }

    pub fn save_worktree_file(
        &self,
        label: &str,
        worktree_id: &str,
        path: &str,
        content: &str,
        note: Option<&str>,
    ) -> Result<EditSaveResult, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        let record_history = self
            .settings
            .load()
            .map(|s| s.edit_history.enabled)
            .unwrap_or(true);
        project.edit.save_file(
            &wt.id,
            &wt.path,
            &wt.branch,
            path,
            content,
            note,
            record_history,
        )
    }

    pub fn list_worktree_drafts(
        &self,
        label: &str,
        worktree_id: &str,
    ) -> Result<Vec<DraftEntry>, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project.edit.list_drafts(&wt.id)
    }

    pub fn save_worktree_draft(
        &self,
        label: &str,
        worktree_id: &str,
        path: &str,
        content: String,
        base_hash: String,
    ) -> Result<DraftEntry, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project.edit.save_draft(&wt.id, path, content, base_hash)
    }

    pub fn discard_worktree_draft(
        &self,
        label: &str,
        worktree_id: &str,
        path: &str,
    ) -> Result<(), AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project.edit.discard_draft(&wt.id, path)
    }

    pub fn list_manual_edits(
        &self,
        label: &str,
        worktree_id: &str,
    ) -> Result<Vec<ManualEditRecord>, AppError> {
        let (project, wt) = self.resolve_worktree(label, worktree_id)?;
        project.edit.list_manual_edits(&wt.path)
    }
}
