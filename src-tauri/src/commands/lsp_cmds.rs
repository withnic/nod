//! Tauri IPC handlers for LSP server management, document sync, navigation, and diagnostics.

use std::sync::Arc;

use nod_core::features::lsp::model::{
    DebugLogEntry, LspDiagnostic, LspHoverResult, LspLocation, LspReference, LspServerStatus,
};
use nod_core::AppError;
use tauri::State;

use crate::AppState;

async fn call_state<T: Send + 'static>(
    state: State<'_, Arc<AppState>>,
    operation: impl FnOnce(&AppState) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || operation(&state))
        .await
        .map_err(|_| AppError::Lsp("LSP operation did not complete".into()))?
}

#[tauri::command]
pub(crate) async fn list_lsp_servers(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<LspServerStatus>, AppError> {
    call_state(state, |app| {
        let settings = app.service().get_app_settings()?;
        Ok(app.lsp().list_servers(&settings.lsp.servers))
    })
    .await
}

#[tauri::command]
pub(crate) async fn install_lsp_server(
    state: State<'_, Arc<AppState>>,
    server_id: String,
) -> Result<LspServerStatus, AppError> {
    call_state(state, move |app| {
        let settings = app.service().get_app_settings()?;
        app.lsp().install_server(&server_id, &settings.lsp.servers)
    })
    .await
}

#[tauri::command]
pub(crate) async fn uninstall_lsp_server(
    state: State<'_, Arc<AppState>>,
    server_id: String,
) -> Result<(), AppError> {
    call_state(state, move |app| app.lsp().uninstall_server(&server_id)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lsp_sync_document(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    language_id: Option<String>,
    content: String,
    version: i32,
    saved: bool,
) -> Result<bool, AppError> {
    let label = window.label().to_owned();
    call_state(state, move |app| {
        let wt = app.service().worktree_info(&label, &worktree_id)?;
        let settings = app.service().get_app_settings()?;
        app.lsp().sync_document(
            &wt.id,
            &wt.path,
            &path,
            language_id.as_deref(),
            &content,
            version,
            saved,
            settings.lsp.enabled,
            &settings.lsp.servers,
        )
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lsp_goto_definition(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    language_id: Option<String>,
    line: u32,
    character: u32,
) -> Result<Vec<LspLocation>, AppError> {
    let label = window.label().to_owned();
    call_state(state, move |app| {
        let wt = app.service().worktree_info(&label, &worktree_id)?;
        let settings = app.service().get_app_settings()?;
        app.lsp().goto_definition(
            &wt.id,
            &wt.path,
            &path,
            language_id.as_deref(),
            line,
            character,
            settings.lsp.enabled,
            &settings.lsp.servers,
        )
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lsp_references(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    language_id: Option<String>,
    line: u32,
    character: u32,
) -> Result<Vec<LspReference>, AppError> {
    let label = window.label().to_owned();
    call_state(state, move |app| {
        let wt = app.service().worktree_info(&label, &worktree_id)?;
        let settings = app.service().get_app_settings()?;
        app.lsp().references(
            &wt.id,
            &wt.path,
            &path,
            language_id.as_deref(),
            line,
            character,
            true,
            settings.lsp.enabled,
            &settings.lsp.servers,
        )
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lsp_hover(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    worktree_id: String,
    path: String,
    language_id: Option<String>,
    line: u32,
    character: u32,
) -> Result<Option<LspHoverResult>, AppError> {
    let label = window.label().to_owned();
    call_state(state, move |app| {
        let wt = app.service().worktree_info(&label, &worktree_id)?;
        let settings = app.service().get_app_settings()?;
        app.lsp().hover(
            &wt.id,
            &wt.path,
            &path,
            language_id.as_deref(),
            line,
            character,
            settings.lsp.enabled,
            &settings.lsp.servers,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn lsp_get_diagnostics(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    worktree_id: String,
) -> Result<Vec<LspDiagnostic>, AppError> {
    let label = window.label().to_owned();
    call_state(state, move |app| {
        let wt = app.service().worktree_info(&label, &worktree_id)?;
        Ok(app.lsp().diagnostics(&wt.id))
    })
    .await
}

#[tauri::command]
pub(crate) async fn lsp_get_debug_logs(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<DebugLogEntry>, AppError> {
    call_state(state, |app| Ok(app.lsp().debug_logs())).await
}

#[tauri::command]
pub(crate) async fn lsp_clear_debug_logs(state: State<'_, Arc<AppState>>) -> Result<(), AppError> {
    call_state(state, |app| {
        app.lsp().clear_debug_logs();
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn lsp_restart_server(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    worktree_id: String,
    server_id: String,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_state(state, move |app| {
        let wt = app.service().worktree_info(&label, &worktree_id)?;
        app.lsp().restart_server(&wt.id, &server_id);
        Ok(())
    })
    .await
}
