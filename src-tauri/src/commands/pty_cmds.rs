use std::sync::Arc;

use nod_core::features::terminal::model::TerminalTargetKind;
use nod_core::features::terminal::service::clamp_close_timeout;
use nod_core::AppError;
use serde::Serialize;
use tauri::{ipc::Channel, State};

use crate::AppState;

#[derive(Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub(crate) enum PtyEvent {
    Output(Vec<u8>),
    Exit,
}

async fn call_pty<T: Send + 'static>(
    state: State<'_, Arc<AppState>>,
    operation: impl FnOnce(&AppState) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || operation(&state))
        .await
        .map_err(|_| AppError::Pty("terminal operation did not complete".into()))?
}

#[tauri::command]
pub(crate) async fn pty_spawn(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    events: Channel<PtyEvent>,
    target_kind: TerminalTargetKind,
    target_id: String,
    cols: u16,
    rows: u16,
) -> Result<String, AppError> {
    let label = window.label().to_owned();
    call_pty(state, move |state| {
        let cwd = state
            .service()
            .terminal_cwd(&label, target_kind, &target_id)?;
        let worktree_id =
            (target_kind == TerminalTargetKind::Worktree).then_some(target_id.as_str());
        let output = events.clone();
        state.pty().spawn_for_worktree(
            &label,
            worktree_id,
            &cwd,
            cols,
            rows,
            move |_, data| {
                let _ = output.send(PtyEvent::Output(data));
            },
            move |_| {
                let _ = events.send(PtyEvent::Exit);
            },
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn pty_write(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    session_id: String,
    data: Vec<u8>,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_pty(state, move |state| {
        state.pty().write(&label, &session_id, &data)
    })
    .await
}

#[tauri::command]
pub(crate) async fn pty_resize(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_pty(state, move |state| {
        state.pty().resize(&label, &session_id, cols, rows)
    })
    .await
}

#[tauri::command]
pub(crate) async fn pty_close(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<AppState>>,
    session_id: String,
    timeout_ms: Option<u64>,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    let timeout_ms = clamp_close_timeout(timeout_ms);
    call_pty(state, move |state| {
        state
            .pty()
            .close(&label, &session_id, timeout_ms)
            .map(|_| ())
    })
    .await
}
