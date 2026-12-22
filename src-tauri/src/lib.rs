//! nod desktop application crate (Presentation + Infra).
//!
//! * `commands` - Presentation: thin Tauri IPC handlers.
//! * `infra` - Infra: I/O implementations of the `nod-core` ports.
//! * `app` - Composition root wiring Infra into the Core services.

use std::cell::Cell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use app::{detect_repositories, NodService};
use commands::{edit_cmds, git_cmds, github_cmds, lsp_cmds, pty_cmds, root_cmds};
use infra::git_runner::RepoLocation;
use infra::lsp_client::{LspRuntime, LspRuntimeEvent};
use infra::pty_manager::PtyManager;
use nod_core::features::repo::windows::OpenMode;
use nod_core::AppError;
use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

pub mod app;
pub mod commands;
pub mod infra;

pub struct AppState {
    service: NodService,
    pty: PtyManager,
    lsp: LspRuntime,
    exiting: AtomicBool,
    open_requests: Mutex<()>,
}

impl AppState {
    pub fn new(service: NodService, pty: PtyManager) -> Self {
        Self {
            service,
            pty,
            lsp: LspRuntime::default(),
            exiting: AtomicBool::new(false),
            open_requests: Mutex::new(()),
        }
    }

    pub fn repository_root(&self) -> Option<String> {
        self.service.repository_root("main")
    }

    pub fn service(&self) -> &NodService {
        &self.service
    }

    pub fn pty(&self) -> &PtyManager {
        &self.pty
    }

    pub fn lsp(&self) -> &LspRuntime {
        &self.lsp
    }

    fn shutdown(&self) {
        self.lsp.shutdown_all();
        if let Err(err) = self.pty.shutdown() {
            eprintln!("nod: {err}");
        }
    }
}

pub struct OpenRequest {
    pub mode: OpenMode,
    pub repositories: Vec<RepoLocation>,
}

pub enum RunError {
    Repository(AppError),
    Tauri(tauri::Error),
}

#[derive(Clone, Serialize)]
struct WorkspaceChanged {
    select_project_id: String,
}

fn build_window(app: &AppHandle, label: &str) -> tauri::Result<WebviewWindow> {
    let mut config = app.config().app.windows[0].clone();
    config.label = label.to_owned();
    WebviewWindowBuilder::from_config(app, &config)?.build()
}

fn open_request(
    app: &AppHandle,
    service: &NodService,
    request: OpenRequest,
) -> Result<(), RunError> {
    let opened = service
        .open_repositories(request.mode, request.repositories)
        .map_err(RunError::Repository)?;
    let window = if opened.created {
        match build_window(app, &opened.label) {
            Ok(window) => window,
            Err(err) => {
                if let Err(save_err) = service.discard_window(&opened.label) {
                    eprintln!("nod: could not discard failed window: {save_err}");
                }
                return Err(RunError::Tauri(err));
            }
        }
    } else {
        let window = app
            .get_webview_window(&opened.label)
            .ok_or_else(|| RunError::Tauri(tauri::Error::WindowNotFound))?;
        if let Some(select_project_id) = opened.select_project_id {
            app.emit_to(
                window.label(),
                "nod:workspace-changed",
                WorkspaceChanged { select_project_id },
            )
            .map_err(RunError::Tauri)?;
        }
        window
    };
    window.unminimize().map_err(RunError::Tauri)?;
    window.set_focus().map_err(RunError::Tauri)
}

fn start_windows(
    app: &AppHandle,
    mut request: OpenRequest,
    cwd: PathBuf,
) -> Result<bool, RunError> {
    let service = NodService::restore().map_err(RunError::Repository)?;
    let restored = service.window_labels().map_err(RunError::Repository)?;
    if restored.is_empty() && request.repositories.is_empty() {
        let repositories = detect_repositories(&[cwd]);
        #[cfg(windows)]
        let repositories = match repositories {
            Err(AppError::NotFound(_)) => {
                let Some(folder) = service.pick_project_folder() else {
                    return Ok(false);
                };
                detect_repositories(&[folder])
            }
            result => result,
        };
        #[cfg(windows)]
        if let Err(err) = &repositories {
            rfd::MessageDialog::new()
                .set_title("Nod")
                .set_level(rfd::MessageLevel::Error)
                .set_description(format!("Could not open a Git repository: {err}"))
                .show();
        }
        request.repositories = repositories.map_err(RunError::Repository)?;
    }

    let state = Arc::new(AppState::new(service, PtyManager::default()));
    let emit_app = app.clone();
    state
        .lsp()
        .set_event_sink(Arc::new(move |event| match event {
            LspRuntimeEvent::Diagnostics(payload) => {
                let _ = emit_app.emit("nod:lsp-diagnostics", payload);
            }
            LspRuntimeEvent::DebugLog(entry) => {
                let _ = emit_app.emit("nod:debug-log", entry);
            }
            LspRuntimeEvent::InstallProgress(progress) => {
                let _ = emit_app.emit("nod:lsp-install-progress", progress);
            }
            LspRuntimeEvent::ServerStatus(status) => {
                let _ = emit_app.emit("nod:lsp-server-status", status);
            }
        }));
    app.manage(Arc::clone(&state));
    for label in restored {
        build_window(app, &label).map_err(RunError::Tauri)?;
    }
    open_request(app, state.service(), request)?;
    Ok(true)
}

fn forward_request(
    app: &AppHandle,
    args: Vec<String>,
    cwd: String,
    validate: fn(Vec<String>, String) -> Option<OpenRequest>,
) {
    // Return promptly to the plugin's transport before running Git or creating a webview.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(request) = validate(args, cwd) else {
            return;
        };
        let handle = app.clone();
        if let Err(err) = app.run_on_main_thread(move || {
            let Some(state) = handle.try_state::<Arc<AppState>>() else {
                return;
            };
            let state = Arc::clone(state.inner());
            // On Windows, WebView2 creation must be initiated outside the event callback.
            tauri::async_runtime::spawn_blocking(move || {
                let _request = state.open_requests.lock().unwrap();
                if state.exiting.load(Ordering::Acquire) {
                    return;
                }
                match open_request(&handle, state.service(), request) {
                    Err(RunError::Repository(err)) => {
                        eprintln!("nod: could not open repository: {err}")
                    }
                    Err(RunError::Tauri(err)) => eprintln!("nod: could not open window: {err}"),
                    Ok(()) => {}
                }
            });
        }) {
            eprintln!("nod: could not schedule window open: {err}");
        }
    });
}

/// Registers single-instance forwarding before restoring or opening any window.
pub fn run(
    request: OpenRequest,
    cwd: PathBuf,
    validate_forwarded: fn(Vec<String>, String) -> Option<OpenRequest>,
) -> Result<(), RunError> {
    let startup = Arc::new(Mutex::new(None));
    let ready = Rc::new(Cell::new(false));
    let result = catch_unwind(AssertUnwindSafe(|| {
        let runtime_ready = Rc::clone(&ready);
        let setup_result = Arc::clone(&startup);
        let ready_result = Arc::clone(&startup);
        let builder = tauri::Builder::default();
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        let builder = builder.plugin(tauri_plugin_single_instance::init(move |app, args, cwd| {
            forward_request(app, args, cwd, validate_forwarded);
        }));
        builder
            .setup(move |app| {
                *setup_result.lock().unwrap() = Some(start_windows(app.handle(), request, cwd));
                Ok(())
            })
            .invoke_handler(tauri::generate_handler![
                git_cmds::get_repo_context,
                git_cmds::get_workspace_context,
                git_cmds::add_project_via_dialog,
                git_cmds::remove_project,
                git_cmds::list_cleanup_candidates,
                git_cmds::inspect_worktree_usage,
                git_cmds::delete_cleanup_items,
                git_cmds::update_base_branches,
                git_cmds::list_worktree_commits,
                git_cmds::push_worktree,
                git_cmds::list_worktree_diff,
                git_cmds::get_diff_file_detail,
                git_cmds::set_file_viewed,
                git_cmds::list_project_tree,
                git_cmds::read_project_file,
                git_cmds::list_worktree_tree,
                git_cmds::read_worktree_file,
                git_cmds::search_worktrees,
                git_cmds::open_in_external_editor,
                git_cmds::get_file_blame,
                git_cmds::get_app_settings,
                git_cmds::save_app_settings,
                git_cmds::open_settings_in_editor,
                github_cmds::list_pull_requests,
                github_cmds::checkout_pull_request,
                github_cmds::update_pull_request_worktree,
                github_cmds::open_github_url,
                github_cmds::get_ci_failure_log,
                github_cmds::rerun_failed_ci,
                pty_cmds::pty_spawn,
                pty_cmds::pty_write,
                pty_cmds::pty_resize,
                pty_cmds::pty_close,
                root_cmds::get_root_workspace_summary,
                root_cmds::read_root_markdown_file,
                root_cmds::open_repository_root,
                edit_cmds::save_worktree_file,
                edit_cmds::list_worktree_drafts,
                edit_cmds::save_worktree_draft,
                edit_cmds::discard_worktree_draft,
                edit_cmds::list_manual_edits,
                lsp_cmds::list_lsp_servers,
                lsp_cmds::install_lsp_server,
                lsp_cmds::uninstall_lsp_server,
                lsp_cmds::lsp_sync_document,
                lsp_cmds::lsp_goto_definition,
                lsp_cmds::lsp_references,
                lsp_cmds::lsp_hover,
                lsp_cmds::lsp_get_diagnostics,
                lsp_cmds::lsp_get_debug_logs,
                lsp_cmds::lsp_clear_debug_logs,
                lsp_cmds::lsp_restart_server,
            ])
            .build(tauri::generate_context!())?
            .run_return(move |app, event| {
                if let RunEvent::Ready = event {
                    if matches!(ready_result.lock().unwrap().as_ref(), Some(Ok(true))) {
                        runtime_ready.set(true);
                    } else {
                        if let Some(state) = app.try_state::<Arc<AppState>>() {
                            state.exiting.store(true, Ordering::Release);
                        }
                        app.exit(0);
                    }
                }
                let Some(state) = app.try_state::<Arc<AppState>>() else {
                    return;
                };
                match event {
                    RunEvent::ExitRequested { .. } => {
                        state.exiting.store(true, Ordering::Release);
                    }
                    RunEvent::Exit => {
                        if runtime_ready.get() {
                            log_window_error(state.service().save_windows());
                        }
                        state.shutdown();
                    }
                    RunEvent::WindowEvent {
                        label,
                        event: WindowEvent::Focused(true),
                        ..
                    } => {
                        log_window_error(state.service().focus_window(&label));
                    }
                    RunEvent::WindowEvent {
                        label,
                        event: WindowEvent::Destroyed,
                        ..
                    } => {
                        if !state.exiting.load(Ordering::Acquire) {
                            log_window_error(state.service().close_window(&label));
                        }
                        // Stop new sessions now; the grace period runs off the
                        // event loop so other windows keep painting.
                        state.pty().mark_window_closed(&label);
                        let state = Arc::clone(state.inner());
                        std::thread::spawn(move || {
                            log_window_error(state.pty().close_window(&label).map(|_| ()));
                        });
                    }
                    _ => {}
                }
            });
        Ok(())
    }));
    match result {
        Ok(Ok(())) => startup
            .lock()
            .unwrap()
            .take()
            .expect("setup ran")
            .map(|_| ()),
        Ok(Err(err)) => Err(RunError::Tauri(err)),
        Err(panic) if ready.get() => resume_unwind(panic),
        Err(_) => Err(RunError::Tauri(
            std::io::Error::other("Tauri runtime initialization failed").into(),
        )),
    }
}

fn log_window_error(result: Result<(), AppError>) {
    if let Err(err) = result {
        eprintln!("nod: {err}");
    }
}
