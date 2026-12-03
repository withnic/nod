//! Presentation layer: Tauri IPC command handlers.
//!
//! Handlers validate / convert IPC input, call the Core services (via
//! `spawn_blocking`) and return the result. Direct file system access and
//! process spawning are forbidden here (checked by `tests/architecture.rs`).
//! (Commands are added from Phase 3.)
