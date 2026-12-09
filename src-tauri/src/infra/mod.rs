//! Infra layer: passive I/O implementations of the `nod-core` port traits
//! (Git, file system, persistence, search, PTY, editor launch). No business
//! decisions belong here.

pub mod app_dirs;
pub mod atomic_fs;
pub mod browser_opener;
pub mod clock;
pub mod console;
pub mod editor_launcher;
pub mod folder_opener;
pub mod folder_picker;
pub mod gh_runner;
pub mod git_runner;
pub mod path_guard;
#[cfg(test)]
mod process_test;
pub mod projects_repo;
pub mod pty_manager;
pub mod root_config;
pub mod searcher;
pub mod settings_repo;
pub mod viewed_repo;
pub mod worktree_fs;
