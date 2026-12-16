//! Tauri IPC handlers for in-app file editing, unsaved drafts, and `.nod/` edit history.

use std::sync::Arc;

use nod_core::features::edit::model::{DraftEntry, EditSaveResult, ManualEditRecord};
use nod_core::AppError;
use tauri::State;

use super::git_cmds::call_service;
use crate::AppState;

#[tauri::command]
pub(crate) async fn save_worktree_file(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    content: String,
    note: Option<String>,
) -> Result<EditSaveResult, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.save_worktree_file(&label, &worktree_id, &path, &content, note.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_worktree_drafts(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
) -> Result<Vec<DraftEntry>, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.list_worktree_drafts(&label, &worktree_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_worktree_draft(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    content: String,
    base_hash: String,
) -> Result<DraftEntry, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.save_worktree_draft(&label, &worktree_id, &path, content, base_hash)
    })
    .await
}

#[tauri::command]
pub(crate) async fn discard_worktree_draft(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.discard_worktree_draft(&label, &worktree_id, &path)
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_manual_edits(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
) -> Result<Vec<ManualEditRecord>, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.list_manual_edits(&label, &worktree_id)
    })
    .await
}
