use std::sync::{Arc, Mutex, MutexGuard};

use super::{
    model::{AppSettings, SettingsChanges},
    port::SettingsStore,
};
use crate::shared::error::AppError;

pub struct SettingsService {
    store: Arc<dyn SettingsStore>,
    save_lock: Mutex<()>,
}

impl SettingsService {
    pub fn new(store: Arc<dyn SettingsStore>) -> Self {
        Self {
            store,
            save_lock: Mutex::new(()),
        }
    }

    pub fn load(&self) -> Result<AppSettings, AppError> {
        Ok(self.store.load()?.sanitized())
    }

    pub fn save(&self, settings: AppSettings) -> Result<AppSettings, AppError> {
        let _guard = self.lock_save()?;
        self.persist(settings)
    }

    pub fn update(&self, changes: SettingsChanges) -> Result<AppSettings, AppError> {
        let _guard = self.lock_save()?;
        self.persist(changes.apply(self.store.load()?))
    }

    fn lock_save(&self) -> Result<MutexGuard<'_, ()>, AppError> {
        self.save_lock
            .lock()
            .map_err(|_| AppError::Io("settings save lock poisoned".into()))
    }

    fn persist(&self, settings: AppSettings) -> Result<AppSettings, AppError> {
        let settings = settings.sanitized();
        self.store.save(&settings)?;
        Ok(settings)
    }

    pub fn settings_path(&self) -> Result<String, AppError> {
        self.store.load()?;
        self.store.settings_path()
    }

    pub fn recovery_backup(&self) -> Result<Option<String>, AppError> {
        self.store.recovery_backup()
    }
}
