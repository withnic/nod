//! Presentation layer: Tauri IPC command handlers.
//!
//! Handlers validate / convert IPC input, call the Core services (via
//! `spawn_blocking`) and return the result. Direct file system access and
//! process spawning are forbidden here (checked by `tests/architecture.rs`).

pub(crate) mod edit_cmds;
pub(crate) mod git_cmds;
pub(crate) mod github_cmds;
pub(crate) mod lsp_cmds;
pub(crate) mod pty_cmds;
pub(crate) mod root_cmds;
