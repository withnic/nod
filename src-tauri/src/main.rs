// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::path::PathBuf;

use nod_core::features::repo::windows::OpenMode;
use nod_core::AppError;
use nod_lib::app::NodService;
use nod_lib::infra::console::attach_parent_console;
#[cfg(windows)]
use nod_lib::infra::folder_picker::{FolderPicker, NativeFolderPicker};

const USAGE: &str = "nod [options] [path...]
  -e, --existing   path をすでに開いているウィンドウがあれば前に出す。なければ新しいウィンドウで開く（既定）
  -a, --add        最後にフォーカスしたウィンドウにプロジェクトとして足して選ぶ
  -r, --reuse      最後にフォーカスしたウィンドウの中身を path だけに入れ替える
  -n, --new        新しいウィンドウで開く
  -h, --help       使い方を表示する
  -V, --version    バージョンを表示する（例: \"nod 0.1.0\"）";

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Open {
        mode: OpenMode,
        mode_given: bool,
        paths: Vec<PathBuf>,
    },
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
    let mut mode = None;
    let mut paths = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let selected = match arg.to_str() {
            Some("-e" | "--existing") => OpenMode::Existing,
            Some("-a" | "--add") => OpenMode::Add,
            Some("-r" | "--reuse") => OpenMode::Reuse,
            Some("-n" | "--new") => OpenMode::New,
            Some("--") => {
                paths.extend(args.map(PathBuf::from));
                break;
            }
            _ if arg.as_encoded_bytes().starts_with(b"-") => return Err(CliError::Arguments),
            _ => {
                paths.push(arg.into());
                continue;
            }
        };
        if mode.replace(selected).is_some() {
            return Err(CliError::Arguments);
        }
    }
    Ok(Action::Open {
        mode: mode.unwrap_or(OpenMode::Existing),
        mode_given: mode.is_some(),
        paths,
    })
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
        Action::Help => {
            attach_parent_console();
            println!("{USAGE}");
        }
        Action::Version => {
            attach_parent_console();
            println!("nod {}", env!("CARGO_PKG_VERSION"));
        }
        Action::Open {
            mode_given,
            mut paths,
            ..
        } => {
            if mode_given && paths.is_empty() {
                paths.push(PathBuf::from("."));
            }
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
                attach_parent_console();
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
        Err(CliError::Arguments) => {
            attach_parent_console();
            eprintln!("{USAGE}");
        }
        Err(CliError::Repository(err)) => {
            attach_parent_console();
            eprintln!("nod: failed to open repository: {err}");
        }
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
        for args in [&[][..], &["dir with spaces"][..], &["repo1", "repo2"][..]] {
            assert_eq!(
                parse(args),
                Ok(Action::Open {
                    mode: OpenMode::Existing,
                    mode_given: false,
                    paths: args.iter().map(PathBuf::from).collect(),
                })
            );
        }
        for (flags, mode) in [
            (["-e", "--existing"], OpenMode::Existing),
            (["-a", "--add"], OpenMode::Add),
            (["-r", "--reuse"], OpenMode::Reuse),
            (["-n", "--new"], OpenMode::New),
        ] {
            for flag in flags {
                assert_eq!(
                    parse(&[flag]),
                    Ok(Action::Open {
                        mode,
                        mode_given: true,
                        paths: vec![],
                    })
                );
                assert_eq!(
                    parse(&["repo", flag, "--", "-repo", "--help", "--"]),
                    Ok(Action::Open {
                        mode,
                        mode_given: true,
                        paths: ["repo", "-repo", "--help", "--"].map(PathBuf::from).into(),
                    })
                );
            }
        }
        for arg in ["-h", "--help"] {
            assert_eq!(parse(&[arg]), Ok(Action::Help));
        }
        for arg in ["-V", "--version"] {
            assert_eq!(parse(&[arg]), Ok(Action::Version));
        }
    }

    #[test]
    fn rejects_invalid_options_with_exit_code_one() {
        for args in [
            &["-a", "--add"][..],
            &["-e", "-n"],
            &["repo1", "--unknown"],
            &["--unknown"],
            &["-an"],
            &["--help", "."],
            &["-h", "-V"],
            &["-V", "--"],
            &["--version", "."],
        ] {
            let result = parse_args(args.iter().map(OsString::from));
            assert_eq!(result, Err(CliError::Arguments));
            assert_eq!(exit_code(result.map(|_| ())), 1);
        }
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
