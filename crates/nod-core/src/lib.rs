//! nod-core: pure domain layer of nod.
//!
//! This crate must not depend on UI / OS / process / network APIs. The ban is
//! enforced by `Cargo.toml` (no I/O crates) and `clippy.toml` (std I/O APIs).
//! All I/O is received through synchronous (`Send + Sync`) port traits that the
//! Infra layer (`src-tauri/src/infra`) implements.

pub mod features;
pub mod shared;

pub use shared::error::AppError;
