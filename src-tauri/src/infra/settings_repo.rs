use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use nod_core::features::settings::{model::AppSettings, port::SettingsStore};
use nod_core::AppError;

use super::{atomic_fs::write_atomic, path_guard::normalize_path};

pub struct SettingsRepo {
    file: PathBuf,
    access: Mutex<()>,
}

impl SettingsRepo {
    pub fn with_base_dir(base: &Path) -> Self {
        Self {
            file: base.join("settings.json"),
            access: Mutex::new(()),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, ()>, AppError> {
        self.access
            .lock()
            .map_err(|_| AppError::Io("settings lock poisoned".into()))
    }

    fn write_settings(&self, settings: &AppSettings) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(settings)
            .map_err(|err| AppError::Io(format!("could not encode settings.json: {err}")))?;
        write_atomic(&self.file, &bytes)
    }
}

impl SettingsStore for SettingsRepo {
    fn load(&self) -> Result<AppSettings, AppError> {
        let _guard = self.lock()?;
        match fs::read(&self.file) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(settings) => return Ok(settings),
                Err(_) => write_atomic(&self.file.with_extension("json.bak"), &bytes)?,
            },
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(AppError::Io(format!("could not read settings.json: {err}"))),
        }
        let defaults = AppSettings::default();
        self.write_settings(&defaults)?;
        Ok(defaults)
    }

    fn save(&self, settings: &AppSettings) -> Result<(), AppError> {
        let _guard = self.lock()?;
        self.write_settings(settings)
    }

    fn settings_path(&self) -> Result<String, AppError> {
        normalize_path(&self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_defaults_saves_and_reloads_at_a_normalized_path() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("nod");
        let repo = SettingsRepo::with_base_dir(&base);
        assert!(!repo.file.exists());
        let mut settings = repo.load().unwrap();
        assert_eq!(settings, AppSettings::default());
        assert!(repo.file.is_file());
        let path = repo.settings_path().unwrap();
        assert!(Path::new(&path).is_absolute());
        assert!(!path.starts_with("//?/"));
        settings.layout.docks.bottom.size = 325;
        repo.save(&settings).unwrap();
        assert_eq!(SettingsRepo::with_base_dir(&base).load().unwrap(), settings);
        assert_eq!(fs::read_dir(base).unwrap().count(), 1);
    }

    #[test]
    fn backs_up_corrupt_bytes_and_restores_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SettingsRepo::with_base_dir(dir.path());
        fs::write(&repo.file, b"{invalid").unwrap();
        assert_eq!(repo.load().unwrap(), AppSettings::default());
        assert_eq!(
            fs::read(repo.file.with_extension("json.bak")).unwrap(),
            b"{invalid"
        );
        let restored =
            serde_json::from_slice::<AppSettings>(&fs::read(&repo.file).unwrap()).unwrap();
        assert_eq!(restored, AppSettings::default());
    }
}
