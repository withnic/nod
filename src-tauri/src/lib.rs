//! nod desktop application crate (Presentation + Infra).
//!
//! * `commands` - Presentation: thin Tauri IPC handlers.
//! * `infra` - Infra: I/O implementations of the `nod-core` ports.
//! * `app` - Composition root wiring Infra into the Core services.

use std::sync::Arc;

use app::NodService;
use commands::git_cmds;

pub mod app;
pub mod commands;
pub mod infra;

/// Builds and runs Tauri with the service for the launch repository.
pub fn run(service: NodService) -> Result<(), tauri::Error> {
    tauri::Builder::default()
        .manage(Arc::new(service))
        .invoke_handler(tauri::generate_handler![
            git_cmds::get_repo_context,
            git_cmds::list_worktree_commits,
            git_cmds::list_worktree_diff,
            git_cmds::get_diff_file_detail,
            git_cmds::set_file_viewed,
            git_cmds::list_worktree_tree,
            git_cmds::read_worktree_file,
            git_cmds::search_worktrees,
            git_cmds::open_in_external_editor,
        ])
        .run(tauri::generate_context!())
}
