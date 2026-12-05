use super::model::AppSettings;
use crate::shared::error::AppError;

pub trait SettingsStore: Send + Sync {
    fn load(&self) -> Result<AppSettings, AppError>;
    fn save(&self, settings: &AppSettings) -> Result<(), AppError>;
    fn settings_path(&self) -> Result<String, AppError>;
    fn recovery_backup(&self) -> Result<Option<String>, AppError> {
        Ok(None)
    }
}
