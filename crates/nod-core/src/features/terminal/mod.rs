//! Integrated terminal: shell selection and PTY size rules (the PTY itself
//! lives in Infra `pty_manager`).

pub mod model;
pub mod service;

pub use model::{OsKind, PtySize, TerminalTargetKind, MAX_PTY_SESSIONS};
pub use service::{clamp_dimension, clamp_size, select_shell};
