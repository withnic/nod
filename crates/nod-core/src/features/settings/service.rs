use std::sync::Arc;

use super::{model::AppSettings, port::SettingsStore};
use crate::shared::error::AppError;

pub struct SettingsService {
    store: Arc<dyn SettingsStore>,
}

impl SettingsService {
    pub fn new(store: Arc<dyn SettingsStore>) -> Self {
        Self { store }
    }

    pub fn load(&self) -> Result<AppSettings, AppError> {
        Ok(self.store.load()?.sanitized())
    }

    pub fn save(&self, settings: AppSettings) -> Result<AppSettings, AppError> {
        let settings = settings.sanitized();
        self.store.save(&settings)?;
        Ok(settings)
    }

    pub fn settings_path(&self) -> Result<String, AppError> {
        self.store.load()?;
        self.store.settings_path()
    }
}
