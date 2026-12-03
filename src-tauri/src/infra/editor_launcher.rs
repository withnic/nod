//! Launches an allow-listed editor with a single validated target argument.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use nod_core::features::editor::model::ExternalEditor;
use nod_core::features::editor::port::EditorPort;
use nod_core::features::editor::service::build_launch;
use nod_core::AppError;

use super::path_guard::resolve_in_worktree;

#[derive(Debug, Default)]
pub struct EditorLauncher;

impl EditorPort for EditorLauncher {
    fn resolve_target(
        &self,
        worktree_path: &str,
        rel_path: Option<&str>,
    ) -> Result<String, AppError> {
        let path = resolve_in_worktree(worktree_path, rel_path.unwrap_or_default())?;
        // path_guard already canonicalized the existing part and checked
        // containment. Keep that path rather than resolving its links again.
        path.metadata().map_err(target_error)?;
        path.into_os_string()
            .into_string()
            .map_err(|_| AppError::InvalidInput("editor target is not valid UTF-8".to_string()))
    }

    fn launch(&self, editor: ExternalEditor, abs_path: &str) -> Result<(), AppError> {
        let launch = build_launch(editor, abs_path)?;
        let target = Path::new(abs_path);
        if !target.is_absolute() || canonical_target(target)?.as_os_str() != target.as_os_str() {
            return Err(AppError::InvalidInput(
                "editor target must be canonical".to_string(),
            ));
        }

        let mut command = Command::new(find_program(launch.program)?);
        command
            .args(launch.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command.spawn().map_err(|err| {
            AppError::ExternalEditorFailed(format!(
                "could not start {}: {}",
                launch.program,
                err.kind()
            ))
        })?;
        // Reap the child without making the IPC request wait for the editor.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

fn canonical_target(path: &Path) -> Result<PathBuf, AppError> {
    dunce::canonicalize(path).map_err(target_error)
}

fn target_error(err: std::io::Error) -> AppError {
    match err.kind() {
        std::io::ErrorKind::NotFound => AppError::NotFound("editor target".to_string()),
        _ => AppError::Io(format!("could not resolve editor target: {}", err.kind())),
    }
}

fn find_program(name: &str) -> Result<PathBuf, AppError> {
    #[cfg(windows)]
    let candidates = [format!("{name}.exe"), format!("{name}.cmd")];
    #[cfg(not(windows))]
    let candidates = [name.to_owned()];

    let path = std::env::var_os("PATH").unwrap_or_default();
    for candidate in candidates {
        for directory in std::env::split_paths(&path).filter(|path| path.is_absolute()) {
            let program = directory.join(&candidate);
            if is_executable(&program) {
                return Ok(program);
            }
        }
    }
    Err(AppError::ExternalEditorFailed(format!(
        "{name} was not found on PATH"
    )))
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    metadata.is_file()
}
