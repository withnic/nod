// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;

use nod_core::AppError;
use nod_lib::app::NodService;

const EXIT_INPUT_ERROR: i32 = 1;
const EXIT_STARTUP_ERROR: i32 = 2;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let start = args.next();
    if args.next().is_some() {
        eprintln!("Usage: nod [path]");
        std::process::exit(EXIT_INPUT_ERROR);
    }
    match start.as_deref().and_then(|arg| arg.to_str()) {
        Some("--help" | "-h") => {
            println!("Usage: nod [path]");
            return;
        }
        Some("--version" | "-V") => {
            println!("nod {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some(arg) if arg.starts_with('-') => {
            eprintln!("Usage: nod [path]");
            std::process::exit(EXIT_INPUT_ERROR);
        }
        _ => {}
    }
    let start = start.as_deref().map_or_else(|| Path::new("."), Path::new);
    let service = NodService::new(start).unwrap_or_else(|err| {
        eprintln!("nod: failed to open repository: {err}");
        let code = match err {
            AppError::NotFound(_) | AppError::InvalidInput(_) => EXIT_INPUT_ERROR,
            _ => EXIT_STARTUP_ERROR,
        };
        std::process::exit(code);
    });
    if let Err(err) = nod_lib::run(service) {
        eprintln!("nod: failed to start: {err}");
        std::process::exit(EXIT_STARTUP_ERROR);
    }
}
