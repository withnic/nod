//! External editor use case: validate the relative path, resolve it through
//! the port, validate the absolute result, then launch.

use std::sync::Arc;

use super::model::{EditorLaunch, ExternalEditor, CMD_META_CHARS};
use super::port::{EditorPort, FolderOpenerPort};
use crate::shared::error::AppError;
use crate::shared::rel_path::validate_rel_path;

pub struct EditorService {
    port: Arc<dyn EditorPort>,
    folder: Arc<dyn FolderOpenerPort>,
}

impl EditorService {
    pub fn new(port: Arc<dyn EditorPort>, folder: Arc<dyn FolderOpenerPort>) -> Self {
        Self { port, folder }
    }

    /// Opens `rel_path` (or the worktree root when `None` / `""`) of the
    /// resolved worktree in `editor`.
    pub fn open(
        &self,
        worktree_path: &str,
        rel_path: Option<&str>,
        editor: ExternalEditor,
    ) -> Result<(), AppError> {
        let rel_path = rel_path.filter(|p| !p.is_empty());
        if let Some(path) = rel_path {
            validate_rel_path(path)?;
        }
        let abs_path = self.port.resolve_target(worktree_path, rel_path)?;
        self.open_resolved_path(&abs_path, editor)
    }

    pub fn open_resolved_path(
        &self,
        abs_path: &str,
        editor: ExternalEditor,
    ) -> Result<(), AppError> {
        let launch = build_launch(editor, abs_path)?;
        self.port.launch(launch.editor, &launch.args[0])
    }

    /// Opens the resolved folder `abs_path` in the OS file manager after the
    /// same validation as [`build_launch`].
    pub fn open_folder(&self, abs_path: &str) -> Result<(), AppError> {
        validate_launch_path(abs_path)?;
        self.folder.open_folder(abs_path)
    }
}

/// Builds the launch command from an allow-listed editor and a resolved path.
///
/// The path must be absolute (`/...` or `X:/...` / `X:\...`), must not carry
/// the `\\?\` verbatim prefix and must not contain NUL or `cmd.exe` meta
/// characters ([`CMD_META_CHARS`]) -> `AppError::InvalidInput`.
pub fn build_launch(editor: ExternalEditor, abs_path: &str) -> Result<EditorLaunch, AppError> {
    validate_launch_path(abs_path)?;
    Ok(EditorLaunch {
        editor,
        program: editor.program(),
        args: vec![abs_path.to_string()],
    })
}

/// Shared launch path rules of [`build_launch`] and [`EditorService::open_folder`].
fn validate_launch_path(abs_path: &str) -> Result<(), AppError> {
    if abs_path.starts_with(r"\\?\") || abs_path.starts_with("//?/") {
        return Err(AppError::InvalidInput(
            "verbatim path prefix is not allowed".to_string(),
        ));
    }
    if !is_absolute(abs_path) {
        return Err(AppError::InvalidInput(
            "editor target must be an absolute path".to_string(),
        ));
    }
    if abs_path.contains('\0') || abs_path.contains(CMD_META_CHARS) {
        return Err(AppError::InvalidInput(
            "editor target contains forbidden characters".to_string(),
        ));
    }
    Ok(())
}

fn is_absolute(path: &str) -> bool {
    let b = path.as_bytes();
    let unix = b.first() == Some(&b'/') && b.get(1) != Some(&b'/');
    let windows = b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'/' || b[2] == b'\\');
    unix || windows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MockEditor {
        resolved: Option<String>,
        resolve_calls: Mutex<Vec<(String, Option<String>)>>,
        launches: Mutex<Vec<(ExternalEditor, String)>>,
    }

    impl EditorPort for MockEditor {
        fn resolve_target(
            &self,
            worktree_path: &str,
            rel_path: Option<&str>,
        ) -> Result<String, AppError> {
            self.resolve_calls
                .lock()
                .unwrap()
                .push((worktree_path.to_string(), rel_path.map(str::to_string)));
            self.resolved
                .clone()
                .ok_or_else(|| AppError::PathOutOfBounds("escape".to_string()))
        }
        fn launch(&self, editor: ExternalEditor, abs_path: &str) -> Result<(), AppError> {
            self.launches
                .lock()
                .unwrap()
                .push((editor, abs_path.to_string()));
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockFolder {
        opened: Mutex<Vec<String>>,
    }

    impl FolderOpenerPort for MockFolder {
        fn open_folder(&self, abs_path: &str) -> Result<(), AppError> {
            self.opened.lock().unwrap().push(abs_path.to_string());
            Ok(())
        }
    }

    fn service_with_folder(
        resolved: Option<&str>,
    ) -> (EditorService, Arc<MockEditor>, Arc<MockFolder>) {
        let port = Arc::new(MockEditor {
            resolved: resolved.map(str::to_string),
            ..MockEditor::default()
        });
        let folder = Arc::new(MockFolder::default());
        let svc = EditorService::new(port.clone(), folder.clone());
        (svc, port, folder)
    }

    fn service(resolved: Option<&str>) -> (EditorService, Arc<MockEditor>) {
        let (svc, port, _) = service_with_folder(resolved);
        (svc, port)
    }

    #[test]
    fn open_folder_passes_only_validated_absolute_paths() {
        let (svc, port, folder) = service_with_folder(None);
        let good = ["/work/proj", "C:/work/proj", r"C:\work\a b"];
        for path in good {
            svc.open_folder(path).unwrap();
        }
        for bad in [
            "relative/dir",
            "",
            "//server/share",
            r"\\?\C:\w",
            "C:/w/a\"b",
            "C:/w/100%",
            "C:/w/a&b",
            "/w/a\nb",
            "/w/a\0b",
        ] {
            assert!(
                matches!(svc.open_folder(bad), Err(AppError::InvalidInput(_))),
                "{bad:?}"
            );
        }
        assert_eq!(folder.opened.lock().unwrap().as_slice(), good);
        assert!(port.launches.lock().unwrap().is_empty());
        assert!(port.resolve_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn editor_allow_list_deserialization() {
        for (json, editor) in [
            ("\"code\"", ExternalEditor::Code),
            ("\"cursor\"", ExternalEditor::Cursor),
            ("\"zed\"", ExternalEditor::Zed),
        ] {
            assert_eq!(
                serde_json::from_str::<ExternalEditor>(json).unwrap(),
                editor
            );
        }
        for bad in [
            "\"vim\"",
            "\"Code\"",
            "\"code \"",
            "\"/usr/bin/code\"",
            "\"code; rm -rf /\"",
            "\"\"",
            "0",
        ] {
            assert!(
                serde_json::from_str::<ExternalEditor>(bad).is_err(),
                "{bad}"
            );
        }
        assert_eq!(ExternalEditor::Cursor.program(), "cursor");
    }

    #[test]
    fn opens_validated_absolute_path() {
        let (svc, port) = service(Some("/repo/feat/src/main.rs"));
        svc.open("/repo/feat", Some("src/main.rs"), ExternalEditor::Zed)
            .unwrap();
        assert_eq!(
            port.resolve_calls.lock().unwrap().as_slice(),
            &[("/repo/feat".to_string(), Some("src/main.rs".to_string()))]
        );
        assert_eq!(
            port.launches.lock().unwrap().as_slice(),
            &[(ExternalEditor::Zed, "/repo/feat/src/main.rs".to_string())]
        );
    }

    #[test]
    fn empty_or_missing_path_opens_worktree_root() {
        let (svc, port) = service(Some("C:/work/repo"));
        svc.open("C:/work/repo", None, ExternalEditor::Code)
            .unwrap();
        svc.open("C:/work/repo", Some(""), ExternalEditor::Code)
            .unwrap();
        assert!(port
            .resolve_calls
            .lock()
            .unwrap()
            .iter()
            .all(|(_, rel)| rel.is_none()));
        assert_eq!(port.launches.lock().unwrap().len(), 2);
    }

    #[test]
    fn rejects_bad_relative_paths_before_resolving() {
        let (svc, port) = service(Some("/repo/x"));
        for bad in ["../x", "/etc/passwd", ".git/config", "a\\b", ".bare/x"] {
            assert!(
                matches!(
                    svc.open("/repo", Some(bad), ExternalEditor::Code),
                    Err(AppError::PathOutOfBounds(_))
                ),
                "{bad:?}"
            );
        }
        assert!(port.resolve_calls.lock().unwrap().is_empty());
        assert!(port.launches.lock().unwrap().is_empty());
    }

    #[test]
    fn resolver_escape_is_propagated_without_launch() {
        let (svc, port) = service(None);
        assert!(matches!(
            svc.open("/repo", Some("link"), ExternalEditor::Code),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(port.launches.lock().unwrap().is_empty());
    }

    #[test]
    fn rejects_cmd_meta_characters_and_non_absolute_targets() {
        for bad in [
            "C:/w/100%.txt",
            "C:/w/a&b",
            "C:/w/a|b",
            "C:/w/a^b",
            "C:/w/a\"b",
            "C:/w/a<b",
            "C:/w/a>b",
            "C:/w/a!b",
            "/w/a\nb",
            "/w/a\rb",
            "/w/a\0b",
            "relative/path",
            "//server/share/x",
            r"\\?\C:\w\x",
            "",
        ] {
            let (svc, port) = service(Some(bad));
            assert!(
                matches!(
                    svc.open("/repo", Some("x"), ExternalEditor::Code),
                    Err(AppError::InvalidInput(_))
                ),
                "{bad:?}"
            );
            assert!(port.launches.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn build_launch_uses_allow_listed_program_and_single_argument() {
        let launch = build_launch(ExternalEditor::Code, r"C:\work\a b.rs").unwrap();
        assert_eq!(launch.program, "code");
        assert_eq!(launch.args, vec![r"C:\work\a b.rs".to_string()]);
    }
}
