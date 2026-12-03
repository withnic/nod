// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// Exit code for start-up / environment errors (docs/design/02_data_modeling.md 5.2).
const EXIT_STARTUP_ERROR: i32 = 2;

fn main() {
    if let Err(err) = nod_lib::run() {
        eprintln!("nod: failed to start: {err}");
        std::process::exit(EXIT_STARTUP_ERROR);
    }
}
