//! Opening a worktree / file in an allow-listed external editor.

pub mod model;
pub mod port;
pub mod service;

pub use model::{EditorLaunch, ExternalEditor};
pub use port::{EditorPort, FolderOpenerPort};
pub use service::EditorService;
