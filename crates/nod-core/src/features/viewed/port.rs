//! Persistence port of the `viewed` feature. Implemented by Infra `viewed_repo`.
//!
//! The store only loads and saves; locking and GC belong to
//! [`super::service::ViewedService`].

use super::model::ViewedDocument;
use crate::shared::error::AppError;

pub trait ViewedStore: Send + Sync {
    /// Loads the document. A missing file yields an empty document; a broken
    /// or incompatible one is moved aside (`.bak`) and an empty document is returned.
    fn load(&self) -> Result<ViewedDocument, AppError>;

    /// Atomically persists the document.
    fn save(&self, doc: &ViewedDocument) -> Result<(), AppError>;
}
