//! Reserved for post-MVP LSP integration (types only, no process start).

pub mod model;
pub mod service;

pub use model::{LspLocation, LspServerConfig};
pub use service::LspManager;
