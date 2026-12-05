//! nod desktop application crate (Presentation + Infra).
//!
//! * `commands` - Presentation: thin Tauri IPC handlers.
//! * `infra` - Infra: I/O implementations of the `nod-core` ports.
//! * `app` - Composition root wiring Infra into the Core services.

use std::cell::Cell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::Arc;

use app::NodService;
use commands::{git_cmds, github_cmds, pty_cmds};
use infra::pty_manager::PtyManager;
use tauri::{Manager, RunEvent, WindowEvent};

pub mod app;
pub mod commands;
pub mod infra;

pub struct AppState {
    service: NodService,
    pty: PtyManager,
}

impl AppState {
    pub fn new(service: NodService, pty: PtyManager) -> Self {
        Self { service, pty }
    }

    pub fn repository_root(&self) -> Option<String> {
        self.service.repository_root()
    }

    pub fn service(&self) -> &NodService {
        &self.service
    }

    pub fn pty(&self) -> &PtyManager {
        &self.pty
    }

    fn shutdown(&self) {
        if let Err(err) = self.pty.shutdown() {
            eprintln!("nod: {err}");
        }
    }
}

/// Builds and runs Tauri with the service for the launch repository.
pub fn run(service: NodService) -> Result<(), tauri::Error> {
    let state = Arc::new(AppState::new(service, PtyManager::default()));
    let ready = Rc::new(Cell::new(false));
    // The native event loop and Tauri's initial window setup can panic on
    // startup failures. Once Ready has fired, preserve normal panic handling.
    let result = catch_unwind(AssertUnwindSafe(|| {
        let runtime_ready = Rc::clone(&ready);
        tauri::Builder::default()
            .manage(Arc::clone(&state))
            .invoke_handler(tauri::generate_handler![
                git_cmds::get_repo_context,
                git_cmds::get_workspace_context,
                git_cmds::add_project_via_dialog,
                git_cmds::remove_project,
                git_cmds::list_worktree_commits,
                git_cmds::list_worktree_diff,
                git_cmds::get_diff_file_detail,
                git_cmds::set_file_viewed,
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
                pty_cmds::pty_spawn,
                pty_cmds::pty_write,
                pty_cmds::pty_resize,
                pty_cmds::pty_close,
            ])
            .build(tauri::generate_context!())?
            .run_return(move |app, event| match event {
                RunEvent::Ready => runtime_ready.set(true),
                RunEvent::Exit => {
                    let state = app.state::<Arc<AppState>>();
                    if let Err(err) = state.service().save_window() {
                        eprintln!("nod: could not save window: {err}");
                    }
                    state.shutdown();
                }
                RunEvent::WindowEvent {
                    label,
                    event: WindowEvent::Destroyed,
                    ..
                } if label == "main" => {
                    app.state::<Arc<AppState>>().shutdown();
                }
                _ => {}
            });
        Ok(())
    }));
    match result {
        Ok(result) => result,
        Err(panic) if ready.get() => resume_unwind(panic),
        Err(_) => {
            state.shutdown();
            Err(std::io::Error::other("Tauri runtime initialization failed").into())
        }
    }
}
