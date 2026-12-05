//! Atomic persistence of the registered Git roots.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use nod_core::features::repo::port::ProjectsStore;
use nod_core::features::repo::projects::{ProjectsState, PROJECTS_VERSION};
use nod_core::AppError;

use super::atomic_fs::write_atomic;

pub struct ProjectsRepo {
    file: PathBuf,
}

impl ProjectsRepo {
    pub fn with_base_dir(base: &Path) -> Self {
        Self {
            file: base.join("projects.json"),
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
            Ok(state) if state.version == PROJECTS_VERSION => Ok(state),
            _ => {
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
    use nod_core::features::repo::projects::ProjectEntry;

    #[test]
    fn replaces_atomically_and_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ProjectsRepo::with_base_dir(dir.path());
        let mut state = repo.load().unwrap();
        repo.save(&state).unwrap();
        state.prepend([ProjectEntry {
            root_dir: "/sample".into(),
        }]);
        repo.save(&state).unwrap();
        assert_eq!(repo.load().unwrap(), state);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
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
