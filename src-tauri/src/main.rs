// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use nod_core::features::repo::windows::OpenMode;
use nod_core::AppError;
use nod_lib::app::detect_repositories;
use nod_lib::infra::console::attach_parent_console;
use nod_lib::{OpenRequest, RunError};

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

fn validate_open(
    mode: OpenMode,
    mode_given: bool,
    mut paths: Vec<PathBuf>,
    cwd: &Path,
) -> Result<OpenRequest, CliError> {
    if mode_given && paths.is_empty() {
        paths.push(PathBuf::from("."));
    }
    let paths: Vec<_> = paths
        .into_iter()
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            }
        })
        .collect();
    if paths.iter().any(|path| !path.is_absolute()) {
        return Err(CliError::Arguments);
    }
    let repositories = detect_repositories(&paths).map_err(CliError::Repository)?;
    Ok(OpenRequest { mode, repositories })
}

fn forwarded_open(args: Vec<String>, cwd: String) -> Option<OpenRequest> {
    let Action::Open {
        mode,
        mode_given,
        paths,
    } = parse_args(args.into_iter().skip(1).map(OsString::from)).ok()?
    else {
        return None;
    };
    // A forwarded relative path must never fall back to the primary's cwd.
    let cwd = Path::new(&cwd);
    if !cwd.is_absolute() {
        return None;
    }
    validate_open(mode, mode_given, paths, cwd).ok()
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
            mode,
            mode_given,
            paths,
        } => {
            let cwd = std::env::current_dir().map_err(|err| {
                CliError::Repository(AppError::Io(format!("working directory: {err}")))
            })?;
            let request = validate_open(mode, mode_given, paths, &cwd)?;
            nod_lib::run(request, cwd, forwarded_open).map_err(|err| match err {
                RunError::Repository(err) => CliError::Repository(err),
                RunError::Tauri(err) => {
                    attach_parent_console();
                    eprintln!("nod: failed to start: {err}");
                    CliError::Startup
                }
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

    fn non_repository() -> tempfile::TempDir {
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        // Stop discovery at this fixture even when the test temp directory is inside Git.
        let mut marker = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        marker
            .write_all(
                b"gitdir: missing
",
            )
            .unwrap();
        marker.persist(dir.path().join(".git")).unwrap();
        dir
    }

    #[test]
    fn rejects_non_repository_before_forwarding() {
        let cwd = non_repository();
        let result = validate_open(OpenMode::New, true, Vec::new(), cwd.path());
        assert!(matches!(
            result,
            Err(CliError::Repository(AppError::NotFound(_)))
        ));
        assert_eq!(exit_code(result.map(|_| ())), 1);
    }

    #[test]
    fn forwarded_requests_only_allow_validated_opens() {
        let cwd = non_repository();
        let valid_cwd = cwd.path().to_string_lossy().into_owned();
        let forwarded = |args: &[&str], cwd: &str| {
            forwarded_open(
                std::iter::once("nod")
                    .chain(args.iter().copied())
                    .map(str::to_owned)
                    .collect(),
                cwd.to_owned(),
            )
        };
        assert!(forwarded(&[], &valid_cwd).unwrap().repositories.is_empty());
        for args in [
            &["--version"][..],
            &["--help"],
            &["--unknown"],
            &["-a"],
            &["missing"],
        ] {
            assert!(forwarded(args, &valid_cwd).is_none());
        }
        assert!(forwarded(&["."], "relative").is_none());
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
