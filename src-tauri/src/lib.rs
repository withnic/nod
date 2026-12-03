//! nod desktop application crate (Presentation + Infra).
//!
//! * `commands` - Presentation: thin Tauri IPC handlers.
//! * `infra` - Infra: I/O implementations of the `nod-core` ports.
//! * `app` - Composition root wiring Infra into the Core services.

pub mod app;
pub mod commands;
pub mod infra;

/// Builds and runs the Tauri application.
pub fn run() -> Result<(), tauri::Error> {
    tauri::Builder::default().run(tauri::generate_context!())
}
