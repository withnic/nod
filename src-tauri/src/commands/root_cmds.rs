//! Repository Root IPC: read-only summary / Markdown of `root_dir` and
//! opening it in an editor or the file manager. Every command targets only a
//! project of the calling window (`NodService::resolve_project`) and never
//! receives a path from the WebView.

use std::sync::Arc;

use nod_core::features::diff::model::FileContentResponse;
use nod_core::features::root::model::{RootOpenTarget, RootWorkspaceSummary};
use nod_core::AppError;
use tauri::State;

use super::git_cmds::call_service;
use crate::AppState;

#[tauri::command]
pub(crate) async fn get_root_workspace_summary(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
) -> Result<RootWorkspaceSummary, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |svc| {
        svc.root_workspace_summary(&label, &project_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn read_root_markdown_file(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    file_name: String,
) -> Result<FileContentResponse, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |svc| {
        svc.read_root_markdown(&label, &project_id, &file_name)
    })
    .await
}

#[tauri::command]
pub(crate) async fn open_repository_root(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    target: RootOpenTarget,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_service(service, move |svc| {
        svc.open_repository_root(&label, &project_id, target)
    })
    .await
}
