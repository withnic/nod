//! Reserved LSP manager interface (post-MVP). Nothing implements it yet and
//! no language server process is ever started in the MVP.

use super::model::{LspLocation, LspServerConfig};
use crate::shared::error::AppError;

pub trait LspManager: Send + Sync {
    /// Server configuration used for `language_id`, if any.
    fn server_config(&self, language_id: &str) -> Option<LspServerConfig>;

    /// Definition locations of the symbol at `location`.
    fn goto_definition(&self, location: &LspLocation) -> Result<Vec<LspLocation>, AppError>;

    /// Stops every running server.
    fn shutdown_all(&self);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct NoLsp;

    impl LspManager for NoLsp {
        fn server_config(&self, _language_id: &str) -> Option<LspServerConfig> {
            None
        }
        fn goto_definition(&self, _location: &LspLocation) -> Result<Vec<LspLocation>, AppError> {
            Ok(Vec::new())
        }
        fn shutdown_all(&self) {}
    }

    #[test]
    fn manager_is_object_safe_and_types_round_trip() {
        let manager: Arc<dyn LspManager> = Arc::new(NoLsp);
        let location = LspLocation {
            worktree_id: "a1b2c3d4e5f60708".into(),
            path: "src/main.rs".into(),
            line: 0,
            character: 4,
        };
        assert!(manager.goto_definition(&location).unwrap().is_empty());
        assert!(manager.server_config("rust").is_none());
        manager.shutdown_all();

        let json = serde_json::to_string(&location).unwrap();
        assert_eq!(
            serde_json::from_str::<LspLocation>(&json).unwrap(),
            location
        );
        let config = LspServerConfig {
            language_id: "go".into(),
            command: "gopls".into(),
            args: vec!["serve".into()],
        };
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(
            serde_json::from_str::<LspServerConfig>(&json).unwrap(),
            config
        );
    }
}
