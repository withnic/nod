//! Atomic persistence of registered Git roots and window state.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use nod_core::features::repo::port::ProjectsStore;
use nod_core::features::repo::projects::ProjectsState;
use nod_core::AppError;

use super::{app_dirs::PROJECTS_FILE, atomic_fs::write_atomic};

pub struct ProjectsRepo {
    file: PathBuf,
}

impl ProjectsRepo {
    pub fn with_base_dir(base: &Path) -> Self {
        Self {
            file: base.join(PROJECTS_FILE),
        }
    }
}

impl ProjectsStore for ProjectsRepo {
    fn load(&self) -> Result<ProjectsState, AppError> {
        let bytes = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(ProjectsState::default()),
            Err(err) => return Err(AppError::Io(format!("could not read projects.json: {err}"))),
        };
        match serde_json::from_slice::<ProjectsState>(&bytes) {
            Ok(state) => Ok(state),
            Err(_) => {
                fs::rename(&self.file, self.file.with_extension("json.bak")).map_err(|err| {
                    AppError::Io(format!("could not back up projects.json: {err}"))
                })?;
                Ok(ProjectsState::default())
            }
        }
    }

    fn save(&self, state: &ProjectsState) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(state)
            .map_err(|err| AppError::Io(format!("could not encode projects.json: {err}")))?;
        write_atomic(&self.file, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nod_core::features::repo::projects::{ProjectEntry, WindowEntry};

    #[test]
    fn replaces_atomically_and_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ProjectsRepo::with_base_dir(dir.path());
        let mut state = repo.load().unwrap();
        repo.save(&state).unwrap();
        state.prepend([ProjectEntry {
            root_dir: "/sample".into(),
        }]);
        state.windows.push(WindowEntry {
            projects: vec!["/other".into(), "/sample".into()],
            active: Some("/sample".into()),
        });
        repo.save(&state).unwrap();
        assert_eq!(repo.load().unwrap(), state);
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(&repo.file).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "version": 2,
                "projects": [{ "root_dir": "/sample" }],
                "windows": [{ "projects": ["/other", "/sample"], "active": "/sample" }],
            })
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn loads_v1_without_rewriting_until_save() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ProjectsRepo::with_base_dir(dir.path());
        let legacy = br#"{"version":1,"projects":[{"root_dir":"/one"},{"root_dir":"/two"}]}"#;
        fs::write(&repo.file, legacy).unwrap();
        let state = repo.load().unwrap();
        assert_eq!(state.version, 2);
        assert_eq!(
            state.windows,
            [WindowEntry {
                projects: vec!["/one".into(), "/two".into()],
                active: Some("/one".into()),
            }]
        );
        assert_eq!(fs::read(&repo.file).unwrap(), legacy);
        assert!(!repo.file.with_extension("json.bak").exists());
        repo.save(&state).unwrap();
        assert_eq!(repo.load().unwrap(), state);
    }

    #[test]
    fn recovers_from_corrupt_json() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ProjectsRepo::with_base_dir(dir.path());
        fs::write(&repo.file, b"{invalid").unwrap();
        assert_eq!(repo.load().unwrap(), ProjectsState::default());
        assert!(!repo.file.exists());
        assert_eq!(
            fs::read(repo.file.with_extension("json.bak")).unwrap(),
            b"{invalid"
        );
        repo.save(&ProjectsState::default()).unwrap();
        assert_eq!(repo.load().unwrap(), ProjectsState::default());
    }
}
