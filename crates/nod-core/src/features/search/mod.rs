//! File name / full text search across one or all worktrees.

pub mod model;
pub mod port;
pub mod service;

pub use model::{SearchHit, SearchMatch, SearchMode, SearchQuery, SearchRequest, SearchTarget};
pub use port::SearchPort;
pub use service::SearchService;
