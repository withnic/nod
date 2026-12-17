use std::sync::Arc;

use nod_core::features::cleanup::model::{
    BaseBranchUpdateResult, BaseBranchUpdateTarget, CleanupKind, CleanupPlan, CleanupResult,
    CleanupTarget, WorktreeUsage,
};
use nod_core::features::diff::model::{
    BlameLine, DiffDetail, DiffFileSummary, DiffScopeType, FileContentResponse, ProjectTreeEntry,
    TreeEntry,
};
use nod_core::features::editor::model::ExternalEditor;
use nod_core::features::repo::model::{
    CommitInfo, ProjectContext, RepoContext, WorkspaceContext, WorktreePushResult,
};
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
pub(crate) async fn list_cleanup_candidates(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    fetch: bool,
) -> Result<CleanupPlan, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.list_cleanup_candidates(&label, &project_id, fetch)
    })
    .await
}

#[tauri::command]
pub(crate) async fn inspect_worktree_usage(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_ids: Vec<String>,
) -> Result<Vec<WorktreeUsage>, AppError> {
    validate_worktree_ids(&worktree_ids)?;
    let label = window.label().to_owned();
    let state = Arc::clone(service.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let lsp = state.lsp().active_servers_for_worktrees(&worktree_ids);
        let pty = state.pty().worktree_session_counts(&worktree_ids, &label);
        Ok(worktree_ids
            .into_iter()
            .map(|worktree_id| {
                let lsp_servers = lsp.get(&worktree_id).cloned().unwrap_or_default();
                let (current, other) = pty.get(&worktree_id).copied().unwrap_or((0, 0));
                WorktreeUsage {
                    worktree_id,
                    lsp_servers,
                    terminal_sessions_current_window: current,
                    terminal_sessions_other_windows: other,
                }
            })
            .collect())
    })
    .await
    .map_err(|_| AppError::Io("worktree usage inspection did not complete".into()))?
}

#[tauri::command]
pub(crate) async fn delete_cleanup_items(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    targets: Vec<CleanupTarget>,
) -> Result<CleanupResult, AppError> {
    validate_cleanup_targets(&targets)?;
    let label = window.label().to_owned();
    let state = Arc::clone(service.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let worktree_ids: Vec<String> = targets
            .iter()
            .filter(|target| target.kind == CleanupKind::Worktree)
            .filter_map(|target| target.worktree_id.clone())
            .collect();
        if !worktree_ids.is_empty() {
            state.lsp().shutdown_worktrees(&worktree_ids);
            let _ = state.pty().close_worktrees(&worktree_ids);
        }
        state
            .service()
            .delete_cleanup_items(&label, &project_id, &targets)
    })
    .await
    .map_err(|_| AppError::Io("repository operation did not complete".into()))?
}

#[tauri::command]
pub(crate) async fn update_base_branches(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    project_id: String,
    targets: Vec<BaseBranchUpdateTarget>,
) -> Result<BaseBranchUpdateResult, AppError> {
    validate_base_branch_targets(&targets)?;
    let label = window.label().to_owned();
    call_service(service, move |nod| {
        nod.update_base_branches(&label, &project_id, &targets)
    })
    .await
}

fn validate_worktree_ids(worktree_ids: &[String]) -> Result<(), AppError> {
    if !(1..=200).contains(&worktree_ids.len()) {
        return Err(AppError::InvalidInput(
            "expected 1 to 200 worktree IDs".into(),
        ));
    }
    for id in worktree_ids {
        if !is_lower_hex(id, 16) {
            return Err(AppError::InvalidInput("invalid worktree ID".into()));
        }
    }
    Ok(())
}

fn validate_cleanup_targets(targets: &[CleanupTarget]) -> Result<(), AppError> {
    if !(1..=200).contains(&targets.len()) {
        return Err(AppError::InvalidInput(
            "expected 1 to 200 cleanup targets".into(),
        ));
    }
    for target in targets {
        let id = target.worktree_id.as_deref();
        let branch = target.branch.as_deref();
        match (target.kind, id, branch) {
            (CleanupKind::Worktree, Some(id), _) if is_lower_hex(id, 16) => {}
            (CleanupKind::Branch, None, Some(_)) | (CleanupKind::StaleWorktrees, None, None) => {}
            _ => {
                return Err(AppError::InvalidInput(
                    "invalid cleanup target fields".into(),
                ))
            }
        }
        if let Some(branch) = branch {
            validate_cleanup_branch(branch)?;
        }
    }
    Ok(())
}

fn validate_base_branch_targets(targets: &[BaseBranchUpdateTarget]) -> Result<(), AppError> {
    if !(1..=8).contains(&targets.len()) {
        return Err(AppError::InvalidInput(
            "expected 1 to 8 base branch targets".into(),
        ));
    }
    for target in targets {
        validate_cleanup_branch(&target.branch)?;
        if !is_lower_hex(&target.tip, 40) || !is_lower_hex(&target.upstream_tip, 40) {
            return Err(AppError::InvalidInput(
                "invalid base branch commit ID".into(),
            ));
        }
    }
    Ok(())
}

fn validate_cleanup_branch(branch: &str) -> Result<(), AppError> {
    if branch.is_empty()
        || branch.len() > 256
        || branch.starts_with('-')
        || branch.chars().any(char::is_control)
    {
        return Err(AppError::InvalidInput("invalid cleanup branch name".into()));
    }
    Ok(())
}

fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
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
pub(crate) async fn push_worktree(
    window: tauri::WebviewWindow,
    service: State<'_, Arc<AppState>>,
    worktree_id: String,
) -> Result<WorktreePushResult, AppError> {
    let label = window.label().to_owned();
    call_service(service, move |nod| nod.push_worktree(&label, &worktree_id)).await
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_targets_validate_counts_and_fields() {
        let id = "0123456789abcdef";
        let worktree = CleanupTarget {
            kind: CleanupKind::Worktree,
            worktree_id: Some(id.into()),
            branch: None,
        };
        let branch = CleanupTarget {
            kind: CleanupKind::Branch,
            worktree_id: None,
            branch: Some("topic/cleanup".into()),
        };
        let stale = CleanupTarget {
            kind: CleanupKind::StaleWorktrees,
            worktree_id: None,
            branch: None,
        };
        assert!(
            validate_cleanup_targets(&[worktree.clone(), branch.clone(), stale.clone()]).is_ok()
        );
        assert!(validate_cleanup_targets(&vec![stale.clone(); 200]).is_ok());
        for count in [0, 201] {
            assert!(matches!(
                validate_cleanup_targets(&vec![stale.clone(); count]),
                Err(AppError::InvalidInput(_))
            ));
        }

        for target in [
            CleanupTarget {
                worktree_id: None,
                ..worktree.clone()
            },
            CleanupTarget {
                branch: None,
                ..branch.clone()
            },
            CleanupTarget {
                worktree_id: Some(id.into()),
                ..branch.clone()
            },
            CleanupTarget {
                worktree_id: Some(id.into()),
                ..stale.clone()
            },
            CleanupTarget {
                branch: branch.branch.clone(),
                ..stale
            },
        ] {
            assert!(matches!(
                validate_cleanup_targets(&[target]),
                Err(AppError::InvalidInput(_))
            ));
        }
        for bad_id in ["abc", "0123456789abcdeg", "0123456789ABCDEF"] {
            let target = CleanupTarget {
                worktree_id: Some(bad_id.into()),
                ..worktree.clone()
            };
            assert!(matches!(
                validate_cleanup_targets(&[target]),
                Err(AppError::InvalidInput(_))
            ));
        }
        for bad_branch in ["", "-d", "topic\nname", &"é".repeat(129)] {
            for target in [&branch, &worktree] {
                let mut target = target.clone();
                target.branch = Some(bad_branch.into());
                assert!(matches!(
                    validate_cleanup_targets(&[target]),
                    Err(AppError::InvalidInput(_))
                ));
            }
        }
    }

    #[test]
    fn base_branch_targets_validate_counts_branch_names_and_commit_ids() {
        let target = BaseBranchUpdateTarget {
            branch: "main".into(),
            tip: "a".repeat(40),
            upstream_tip: "0".repeat(40),
        };
        assert!(validate_base_branch_targets(&vec![target.clone(); 8]).is_ok());
        for count in [0, 9] {
            assert!(matches!(
                validate_base_branch_targets(&vec![target.clone(); count]),
                Err(AppError::InvalidInput(_))
            ));
        }
        for bad_sha in ["a".repeat(39), "G".repeat(40), "A".repeat(40)] {
            for target in [
                BaseBranchUpdateTarget {
                    tip: bad_sha.clone(),
                    ..target.clone()
                },
                BaseBranchUpdateTarget {
                    upstream_tip: bad_sha,
                    ..target.clone()
                },
            ] {
                assert!(matches!(
                    validate_base_branch_targets(&[target]),
                    Err(AppError::InvalidInput(_))
                ));
            }
        }
        for bad_branch in ["", "-main", "ma\u{0085}in", &"a".repeat(257)] {
            let target = BaseBranchUpdateTarget {
                branch: bad_branch.into(),
                ..target.clone()
            };
            assert!(matches!(
                validate_base_branch_targets(&[target]),
                Err(AppError::InvalidInput(_))
            ));
        }
    }

    #[test]
    fn worktree_ids_validate_count_and_hex_format() {
        let valid = "0123456789abcdef".to_string();
        assert!(validate_worktree_ids(std::slice::from_ref(&valid)).is_ok());
        assert!(validate_worktree_ids(&vec![valid.clone(); 200]).is_ok());
        assert!(matches!(
            validate_worktree_ids(&[]),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            validate_worktree_ids(&vec![valid; 201]),
            Err(AppError::InvalidInput(_))
        ));
        for bad in ["", "abc", "0123456789ABCDEF", "0123456789abcdeg"] {
            assert!(matches!(
                validate_worktree_ids(&[bad.to_string()]),
                Err(AppError::InvalidInput(_))
            ));
        }
    }
}
