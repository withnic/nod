//! Infra layer: passive I/O implementations of the `nod-core` port traits
//! (Git, file system, persistence, search, PTY, editor launch). No business
//! decisions belong here.

pub mod atomic_fs;
pub mod clock;
pub mod git_runner;
pub mod path_guard;
pub mod viewed_repo;
