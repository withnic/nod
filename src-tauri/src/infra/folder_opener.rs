//! Opens an existing folder in the OS file manager (Core `FolderOpenerPort`).

use std::path::Path;
use std::process::{Command, Stdio};

use nod_core::features::editor::port::FolderOpenerPort;
use nod_core::AppError;

#[cfg(target_os = "windows")]
const PROGRAM: &str = "explorer.exe";
#[cfg(target_os = "macos")]
const PROGRAM: &str = "/usr/bin/open";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const PROGRAM: &str = "xdg-open";

#[derive(Debug, Default)]
pub struct FolderOpener;

impl FolderOpenerPort for FolderOpener {
    fn open_folder(&self, abs_path: &str) -> Result<(), AppError> {
        let path = Path::new(abs_path);
        let canonical = dunce::canonicalize(path).map_err(folder_error)?;
        if !canonical.is_dir() {
            return Err(AppError::InvalidInput(
                "file manager target must be a folder".to_string(),
            ));
        }

        let mut command = Command::new(PROGRAM);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // explorer.exe treats `,` as a separator and ignores `/` paths.
            command.raw_arg(windows_explorer_arg(abs_path));
        }
        #[cfg(not(windows))]
        command.arg(abs_path);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = command.spawn().map_err(|err| {
            AppError::Io(format!("could not start the file manager: {}", err.kind()))
        })?;
        // explorer.exe may exit with 1 on success; only the launch matters.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

fn folder_error(err: std::io::Error) -> AppError {
    match err.kind() {
        std::io::ErrorKind::NotFound => AppError::NotFound("folder".to_string()),
        _ => AppError::Io(format!("could not resolve folder: {}", err.kind())),
    }
}

/// The single raw `explorer.exe` argument: `\` separators wrapped in `"`.
/// Core has already rejected `"` and the other `cmd.exe` meta characters.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_explorer_arg(abs_path: &str) -> String {
    format!("\"{}\"", abs_path.replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_argument_uses_backslashes_inside_quotes() {
        assert_eq!(
            windows_explorer_arg("C:/work/my repo,v2"),
            r#""C:\work\my repo,v2""#
        );
        assert_eq!(windows_explorer_arg(r"C:\work\a"), r#""C:\work\a""#);
    }

    #[test]
    fn missing_paths_and_files_are_rejected_before_launch() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        assert!(matches!(
            FolderOpener.open_folder(missing.to_str().unwrap()),
            Err(AppError::NotFound(_))
        ));
        let file = dir.path().join("file.txt");
        std::fs::write(&file, b"x").unwrap();
        assert!(matches!(
            FolderOpener.open_folder(file.to_str().unwrap()),
            Err(AppError::InvalidInput(_))
        ));
    }
}
