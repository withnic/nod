use std::sync::Arc;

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
    state: State<'_, Arc<AppState>>,
    events: Channel<PtyEvent>,
    worktree_id: String,
    cols: u16,
    rows: u16,
) -> Result<String, AppError> {
    call_pty(state, move |state| {
        let cwd = state.service().terminal_cwd(&worktree_id)?;
        let output = events.clone();
        state.pty().spawn(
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
    state: State<'_, Arc<AppState>>,
    session_id: String,
    data: Vec<u8>,
) -> Result<(), AppError> {
    call_pty(state, move |state| state.pty().write(&session_id, &data)).await
}

#[tauri::command]
pub(crate) async fn pty_resize(
    state: State<'_, Arc<AppState>>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    call_pty(state, move |state| {
        state.pty().resize(&session_id, cols, rows)
    })
    .await
}

#[tauri::command]
pub(crate) async fn pty_close(
    state: State<'_, Arc<AppState>>,
    session_id: String,
) -> Result<(), AppError> {
    call_pty(state, move |state| state.pty().close(&session_id)).await
}
