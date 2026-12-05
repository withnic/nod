// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::path::PathBuf;

use nod_core::AppError;
use nod_lib::app::NodService;
#[cfg(windows)]
use nod_lib::infra::folder_picker::{FolderPicker, NativeFolderPicker};

const USAGE: &str = "Usage: nod [path...]";

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Open(Vec<PathBuf>),
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
enum CliError {
    Arguments,
    Repository(AppError),
    Startup,
}

fn parse_args(args: impl Iterator<Item = OsString>) -> Result<Action, CliError> {
    let args: Vec<_> = args.collect();
    if let [arg] = args.as_slice() {
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(Action::Help),
            Some("--version" | "-V") => return Ok(Action::Version),
            _ => {}
        }
    }
    if args
        .iter()
        .any(|arg| arg.as_encoded_bytes().starts_with(b"-"))
    {
        return Err(CliError::Arguments);
    }
    Ok(Action::Open(args.into_iter().map(PathBuf::from).collect()))
}

fn exit_code(result: Result<(), CliError>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(
            CliError::Arguments
            | CliError::Repository(AppError::NotFound(_) | AppError::InvalidInput(_)),
        ) => 1,
        Err(CliError::Repository(_) | CliError::Startup) => 2,
    }
}

fn run_cli() -> Result<(), CliError> {
    match parse_args(std::env::args_os().skip(1))? {
        Action::Help => println!("{USAGE}"),
        Action::Version => println!("nod {}", env!("CARGO_PKG_VERSION")),
        Action::Open(paths) => {
            #[cfg(windows)]
            let no_arguments = paths.is_empty();
            let service = NodService::new(&paths);
            #[cfg(windows)]
            let service = match service {
                Err(AppError::NotFound(_)) if no_arguments => {
                    let Some(folder) = NativeFolderPicker.pick_folder() else {
                        return Ok(());
                    };
                    NodService::new(&[folder])
                }
                result => result,
            };
            #[cfg(windows)]
            if let Err(err) = &service {
                if no_arguments {
                    rfd::MessageDialog::new()
                        .set_title("Nod")
                        .set_level(rfd::MessageLevel::Error)
                        .set_description(format!("Could not open a Git repository: {err}"))
                        .show();
                }
            }
            let service = service.map_err(CliError::Repository)?;
            nod_lib::run(service).map_err(|err| {
                eprintln!("nod: failed to start: {err}");
                CliError::Startup
            })?;
        }
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    let result = run_cli();
    match &result {
        Err(CliError::Arguments) => eprintln!("{USAGE}"),
        Err(CliError::Repository(err)) => eprintln!("nod: failed to open repository: {err}"),
        _ => {}
    }
    std::process::ExitCode::from(exit_code(result) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_explicit_and_information_arguments() {
        let parse = |args: &[&str]| parse_args(args.iter().map(OsString::from));
        assert_eq!(parse(&[]), Ok(Action::Open(vec![])));
        assert_eq!(
            parse(&["dir with spaces"]),
            Ok(Action::Open(vec!["dir with spaces".into()]))
        );
        assert_eq!(
            parse(&["repo1", "repo2"]),
            Ok(Action::Open(vec!["repo1".into(), "repo2".into()]))
        );
        assert_eq!(parse(&["repo1", "--unknown"]), Err(CliError::Arguments));
        assert_eq!(parse(&["--help"]), Ok(Action::Help));
        assert_eq!(parse(&["--version"]), Ok(Action::Version));
        assert_eq!(parse(&["--unknown"]), Err(CliError::Arguments));
        assert_eq!(parse(&["--help", "."]), Err(CliError::Arguments));
    }

    #[test]
    fn maps_cli_outcomes_to_documented_exit_codes() {
        assert_eq!(exit_code(Ok(())), 0);
        assert_eq!(exit_code(Err(CliError::Arguments)), 1);
        for err in [
            AppError::NotFound("repository".into()),
            AppError::InvalidInput("file".into()),
        ] {
            assert_eq!(exit_code(Err(CliError::Repository(err))), 1);
        }
        assert_eq!(
            exit_code(Err(CliError::Repository(AppError::Io("git".into())))),
            2
        );
        assert_eq!(exit_code(Err(CliError::Startup)), 2);
    }
}
