//! Per-file "viewed" review state with Stale Reset and 7-day GC.

pub mod model;
pub mod port;
pub mod service;

pub use model::{DiffScopeType, ViewedDocument, ViewedEntry};
pub use port::ViewedStore;
pub use service::ViewedService;
