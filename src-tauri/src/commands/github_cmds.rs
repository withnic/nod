use std::sync::Arc;

use nod_core::features::github::model::{
    CiFailureLogResult, PullRequestCheckoutResult, PullRequestListResponse,
};
use nod_core::AppError;
use tauri::State;

use super::git_cmds::call_service;
use crate::AppState;

#[tauri::command]
pub(crate) async fn list_pull_requests(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
) -> Result<PullRequestListResponse, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |svc| {
        svc.list_pull_requests(&label, &project_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn checkout_pull_request(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    number: u64,
) -> Result<PullRequestCheckoutResult, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |svc| {
        svc.checkout_pull_request(&label, &project_id, number)
    })
    .await
}

#[tauri::command]
pub(crate) async fn update_pull_request_worktree(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_service(service, move |svc| {
        svc.update_pull_request_worktree(&label, &worktree_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn open_github_url(
    service: State<'_, Arc<AppState>>,
    url: String,
) -> Result<(), AppError> {
    call_service(service, move |svc| svc.open_github_url(&url)).await
}

#[tauri::command]
pub(crate) async fn get_ci_failure_log(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    run_id: u64,
    workflow_name: Option<String>,
    check_names: Vec<String>,
) -> Result<CiFailureLogResult, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |svc| {
        svc.get_ci_failure_log(&label, &project_id, run_id, workflow_name, check_names)
    })
    .await
}

#[tauri::command]
pub(crate) async fn rerun_failed_ci(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    run_id: u64,
) -> Result<(), AppError> {
    let label = window.label().to_owned();
    call_service(service, move |svc| {
        svc.rerun_failed_ci(&label, &project_id, run_id)
    })
    .await
}
