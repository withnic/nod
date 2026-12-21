//! Launches an allow-listed editor with a single validated target argument.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use nod_core::features::editor::model::ExternalEditor;
use nod_core::features::editor::port::EditorPort;
use nod_core::features::editor::service::build_launch;
use nod_core::AppError;

use super::path_guard::{path_to_normalized_string, resolve_in_worktree};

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
        let target_arg = resolve_canonical_launch_arg(editor, abs_path)?;
        let program = editor.program();
        let mut command = Command::new(find_program(program)?);
        command
            .arg(target_arg)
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
            AppError::ExternalEditorFailed(format!("could not start {}: {}", program, err.kind()))
        })?;
        // Reap the child without making the IPC request wait for the editor.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

/// Validates that `abs_path` is canonical (native or normalized `/` form) and
/// returns the OS-native canonical path argument.
fn resolve_canonical_launch_arg(
    editor: ExternalEditor,
    abs_path: &str,
) -> Result<String, AppError> {
    let _ = build_launch(editor, abs_path)?;
    let target = Path::new(abs_path);
    let canonical = canonical_target(target)?;
    let matches_native = canonical.as_os_str() == target.as_os_str();
    let matches_normalized =
        path_to_normalized_string(&canonical).ok().as_deref() == Some(abs_path);
    if !target.is_absolute() || (!matches_native && !matches_normalized) {
        return Err(AppError::InvalidInput(
            "editor target must be canonical".to_string(),
        ));
    }
    let canonical_str = canonical
        .into_os_string()
        .into_string()
        .map_err(|_| AppError::InvalidInput("editor target is not valid UTF-8".to_string()))?;
    let launch = build_launch(editor, &canonical_str)?;
    Ok(launch.args.into_iter().next().unwrap_or(canonical_str))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::path_guard::normalize_path;
    use crate::infra::settings_repo::SettingsRepo;
    use nod_core::features::settings::port::SettingsStore;

    #[test]
    fn accepts_native_and_normalized_settings_paths_and_rejects_non_canonical() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SettingsRepo::with_base_dir(dir.path());
        repo.load().unwrap();

        let normalized = repo.settings_path().unwrap();
        let expected_native = dunce::canonicalize(dir.path().join("settings.jsonc"))
            .unwrap()
            .into_os_string()
            .into_string()
            .unwrap();

        assert_eq!(
            resolve_canonical_launch_arg(ExternalEditor::Code, &normalized).unwrap(),
            expected_native
        );
        assert_eq!(
            resolve_canonical_launch_arg(ExternalEditor::Cursor, &expected_native).unwrap(),
            expected_native
        );

        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let with_dot = format!(
            "{}/sub/../settings.jsonc",
            normalize_path(dir.path()).unwrap()
        );
        assert!(matches!(
            resolve_canonical_launch_arg(ExternalEditor::Code, &with_dot),
            Err(AppError::InvalidInput(_))
        ));

        let with_trailing_slash = format!("{}/", normalize_path(dir.path()).unwrap());
        assert!(matches!(
            resolve_canonical_launch_arg(ExternalEditor::Code, &with_trailing_slash),
            Err(AppError::InvalidInput(_))
        ));

        #[cfg(windows)]
        {
            let lower_drive = format!(
                "{}{}",
                normalized[..1].to_ascii_lowercase(),
                &normalized[1..]
            );
            assert!(matches!(
                resolve_canonical_launch_arg(ExternalEditor::Code, &lower_drive),
                Err(AppError::InvalidInput(_))
            ));
        }

        let missing = format!("{}/missing.jsonc", normalize_path(dir.path()).unwrap());
        assert!(matches!(
            resolve_canonical_launch_arg(ExternalEditor::Code, &missing),
            Err(AppError::NotFound(_))
        ));
    }
}
