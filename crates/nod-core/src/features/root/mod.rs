//! Repository Root (the `.bare` parent or the regular repository root):
//! a lightweight summary and read-only access to allow-listed Markdown files.
//! Depends on `diff` and `editor` only (never on `repo`).

pub mod model;
pub mod port;
pub mod service;

pub use model::{RootOpenTarget, RootWorkspaceSummary, ROOT_MARKDOWN_FILES};
pub use port::RootConfigPort;
pub use service::RootService;
