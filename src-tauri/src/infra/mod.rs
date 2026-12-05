//! Infra layer: passive I/O implementations of the `nod-core` port traits
//! (Git, file system, persistence, search, PTY, editor launch). No business
//! decisions belong here.

pub mod atomic_fs;
pub mod clock;
pub mod editor_launcher;
pub mod folder_picker;
pub mod git_runner;
pub mod path_guard;
pub mod projects_repo;
pub mod pty_manager;
pub mod searcher;
pub mod settings_repo;
pub mod viewed_repo;
pub mod worktree_fs;
