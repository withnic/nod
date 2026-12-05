use std::sync::Arc;

use nod_core::features::diff::model::{
    BlameLine, DiffDetail, DiffFileSummary, DiffScopeType, FileContentResponse, TreeEntry,
};
use nod_core::features::editor::model::ExternalEditor;
use nod_core::features::repo::model::{CommitInfo, ProjectContext, RepoContext, WorkspaceContext};
use nod_core::features::search::model::{SearchMatch, SearchQuery};
use nod_core::features::settings::model::AppSettings;
use nod_core::AppError;
use tauri::State;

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
    service: State<'_, Arc<AppState>>,
    project_id: Option<String>,
) -> Result<RepoContext, AppError> {
    if let Some(project_id) = project_id {
        service.service().select_project(project_id)?;
    }
    call_service(service, NodService::get_repo_context).await
}

#[tauri::command]
pub(crate) async fn get_workspace_context(
    service: State<'_, Arc<AppState>>,
) -> Result<WorkspaceContext, AppError> {
    call_service(service, NodService::get_workspace_context).await
}

#[tauri::command]
pub(crate) async fn add_project_via_dialog(
    service: State<'_, Arc<AppState>>,
    _app_handle: tauri::AppHandle,
) -> Result<Option<ProjectContext>, AppError> {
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
            path.map(|path| nod.register_project(&path)).transpose()
        })
        .await
    }
    #[cfg(not(target_os = "macos"))]
    call_service(service, NodService::add_project_via_dialog).await
}

#[tauri::command]
pub(crate) async fn remove_project(
    service: State<'_, Arc<AppState>>,
    project_id: String,
) -> Result<(), AppError> {
    call_service(service, move |nod| nod.remove_project(&project_id)).await
}

#[tauri::command]
pub(crate) async fn list_worktree_commits(
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
) -> Result<Vec<CommitInfo>, AppError> {
    call_service(service, move |nod| nod.list_worktree_commits(&worktree_id)).await
}

#[tauri::command]
pub(crate) async fn list_worktree_diff(
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    scope: DiffScopeType,
    target_ref: Option<String>,
    base_ref: Option<String>,
) -> Result<Vec<DiffFileSummary>, AppError> {
    call_service(service, move |nod| {
        nod.list_worktree_diff(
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
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    scope: DiffScopeType,
    target_ref: Option<String>,
    base_ref: Option<String>,
) -> Result<DiffDetail, AppError> {
    call_service(service, move |nod| {
        nod.get_diff_file_detail(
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
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    scope: DiffScopeType,
    target_ref: String,
    path: String,
    content_hash: String,
    viewed: bool,
) -> Result<(), AppError> {
    call_service(service, move |nod| {
        nod.set_file_viewed(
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
pub(crate) async fn list_worktree_tree(
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    dir: Option<String>,
) -> Result<Vec<TreeEntry>, AppError> {
    call_service(service, move |nod| {
        nod.list_worktree_tree(&worktree_id, dir.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn read_worktree_file(
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
) -> Result<FileContentResponse, AppError> {
    call_service(service, move |nod| {
        nod.read_worktree_file(&worktree_id, &path)
    })
    .await
}

#[tauri::command]
pub(crate) async fn search_worktrees(
    service: State<'_, Arc<AppState>>,
    query: SearchQuery,
) -> Result<Vec<SearchMatch>, AppError> {
    call_service(service, move |nod| nod.search_worktrees(&query)).await
}

#[tauri::command]
pub(crate) async fn open_in_external_editor(
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: Option<String>,
    editor: ExternalEditor,
) -> Result<(), AppError> {
    call_service(service, move |nod| {
        nod.open_in_external_editor(&worktree_id, path.as_deref(), editor)
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_file_blame(
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    scope: DiffScopeType,
    target_ref: Option<String>,
) -> Result<Vec<BlameLine>, AppError> {
    call_service(service, move |nod| {
        nod.get_file_blame(&worktree_id, &path, scope, target_ref.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_app_settings(
    service: State<'_, Arc<AppState>>,
) -> Result<AppSettings, AppError> {
    call_service(service, NodService::get_app_settings).await
}

#[tauri::command]
pub(crate) async fn save_app_settings(
    service: State<'_, Arc<AppState>>,
    settings: AppSettings,
) -> Result<AppSettings, AppError> {
    call_service(service, move |nod| nod.save_app_settings(settings)).await
}

#[tauri::command]
pub(crate) async fn open_settings_in_editor(
    service: State<'_, Arc<AppState>>,
    editor: ExternalEditor,
) -> Result<(), AppError> {
    call_service(service, move |nod| nod.open_settings_in_editor(editor)).await
}
