use std::sync::Arc;

use nod_core::features::diff::model::{
    BlameLine, DiffDetail, DiffFileSummary, DiffScopeType, FileContentResponse, ProjectTreeEntry,
    TreeEntry,
};
use nod_core::features::editor::model::ExternalEditor;
use nod_core::features::repo::model::{CommitInfo, ProjectContext, RepoContext, WorkspaceContext};
use nod_core::features::search::model::{SearchMatch, SearchQuery};
use nod_core::features::settings::model::{AppSettings, SettingsChanges};
use nod_core::AppError;
use tauri::{Manager, State};

use crate::{app::NodService, AppState};

pub(super) async fn call_service<T: Send + 'static>(
    service: State<'_, Arc<AppState>>,
    operation: impl FnOnce(&NodService) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    let state = Arc::clone(service.inner());
    tauri::async_runtime::spawn_blocking(move || operation(state.service()))
        .await
        .map_err(|_| AppError::Io("repository operation did not complete".into()))?
}

#[tauri::command]
pub(crate) async fn get_repo_context(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: Option<String>,
) -> Result<RepoContext, AppError> {
    let label = window.label().to_owned();
    if let Some(project_id) = project_id {
        service.service().select_project(&label, project_id)?;
    }
    call_service(service, move |nod| nod.get_repo_context(&label)).await
}

#[tauri::command]
pub(crate) async fn get_workspace_context(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
) -> Result<WorkspaceContext, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| nod.get_workspace_context(&label)).await
}

#[tauri::command]
pub(crate) async fn add_project_via_dialog(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    _app_handle: tauri::AppHandle,
) -> Result<Option<ProjectContext>, AppError> {
    let label = window.label().to_owned();
    #[cfg(target_os = "macos")]
    {
        let state = Arc::clone(service.inner());
        let (send, receive) = tokio::sync::oneshot::channel();
        _app_handle
            .run_on_main_thread(move || {
                let _ = send.send(state.service().pick_project_folder());
            })
            .map_err(|err| AppError::Io(format!("could not open folder dialog: {err}")))?;
        let path = receive
            .await
            .map_err(|_| AppError::Io("folder dialog did not complete".into()))?;
        call_service(service, move |nod| {
            path.map(|path| nod.register_project(&label, &path))
                .transpose()
        })
        .await
    }
    #[cfg(not(target_os = "macos"))]
    call_service(service, move |nod| nod.add_project_via_dialog(&label)).await
}

#[tauri::command]
pub(crate) async fn remove_project(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| nod.remove_project(&label, &project_id)).await
}

#[tauri::command]
pub(crate) async fn list_worktree_commits(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
) -> Result<Vec<CommitInfo>, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.list_worktree_commits(&label, &worktree_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_worktree_diff(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    scope: DiffScopeType,
    target_ref: Option<String>,
    base_ref: Option<String>,
) -> Result<Vec<DiffFileSummary>, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.list_worktree_diff(
            &label,
            &worktree_id,
            scope,
            target_ref.as_deref(),
            base_ref.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_diff_file_detail(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    scope: DiffScopeType,
    target_ref: Option<String>,
    base_ref: Option<String>,
) -> Result<DiffDetail, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.get_diff_file_detail(
            &label,
            &worktree_id,
            &path,
            scope,
            target_ref.as_deref(),
            base_ref.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_file_viewed(
    window: tauri::WebviewWindow,
    worktree_id: String,
    scope: DiffScopeType,
    target_ref: String,
    path: String,
    content_hash: String,
    viewed: bool,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_service(window.state::<Arc<AppState>>(), move |nod| {
        nod.set_file_viewed(
            &label,
            &worktree_id,
            scope,
            &target_ref,
            &path,
            &content_hash,
            viewed,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_project_tree(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    dir: Option<String>,
) -> Result<Vec<ProjectTreeEntry>, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.list_project_tree(&label, &project_id, dir.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn read_project_file(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    path: String,
) -> Result<FileContentResponse, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.read_project_file(&label, &project_id, &path)
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_worktree_tree(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    dir: Option<String>,
) -> Result<Vec<TreeEntry>, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.list_worktree_tree(&label, &worktree_id, dir.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn read_worktree_file(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
) -> Result<FileContentResponse, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.read_worktree_file(&label, &worktree_id, &path)
    })
    .await
}

#[tauri::command]
pub(crate) async fn search_worktrees(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    query: SearchQuery,
) -> Result<Vec<SearchMatch>, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| nod.search_worktrees(&label, &query)).await
}

#[tauri::command]
pub(crate) async fn open_in_external_editor(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: Option<String>,
    editor: ExternalEditor,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.open_in_external_editor(&label, &worktree_id, path.as_deref(), editor)
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_file_blame(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    scope: DiffScopeType,
    target_ref: Option<String>,
) -> Result<Vec<BlameLine>, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.get_file_blame(&label, &worktree_id, &path, scope, target_ref.as_deref())
    })
    .await
}

#[derive(serde::Serialize)]
pub(crate) struct SettingsResponse {
    #[serde(flatten)]
    settings: AppSettings,
    recovery_backup: Option<String>,
}

impl SettingsResponse {
    fn new(nod: &NodService, settings: AppSettings) -> Result<Self, AppError> {
        Ok(Self {
            settings,
            recovery_backup: nod.settings_recovery_backup()?,
        })
    }
}

#[tauri::command]
pub(crate) async fn get_app_settings(
    service: State<'_, Arc<AppState>>,
) -> Result<SettingsResponse, AppError> {
    call_service(service, |nod| {
        SettingsResponse::new(nod, nod.get_app_settings()?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_app_settings(
    service: State<'_, Arc<AppState>>,
    settings: Option<AppSettings>,
    changes: Option<SettingsChanges>,
) -> Result<SettingsResponse, AppError> {
    call_service(service, move |nod| {
        let saved = match (settings, changes) {
            (Some(settings), None) => nod.save_app_settings(settings)?,
            (None, Some(changes)) => nod.update_app_settings(changes)?,
            _ => return Err(AppError::InvalidInput("provide settings or changes".into())),
        };
        SettingsResponse::new(nod, saved)
    })
    .await
}

#[tauri::command]
pub(crate) async fn open_settings_in_editor(
    service: State<'_, Arc<AppState>>,
    editor: ExternalEditor,
) -> Result<Option<String>, AppError> {
    call_service(service, move |nod| {
        nod.open_settings_in_editor(editor)?;
        nod.settings_recovery_backup()
    })
    .await
}
