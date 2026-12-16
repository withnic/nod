//! Structured error returned across the IPC boundary.

use serde::Serialize;

/// Application error. Serialized as `{"kind": "<Variant>", "message": "..."}`.
///
/// Messages must not contain internal absolute paths or secrets.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(tag = "kind", content = "message")]
pub enum AppError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("path out of bounds: {0}")]
    PathOutOfBounds(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("git command failed: {0}")]
    GitCommandFailed(String),
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("pty error: {0}")]
    Pty(String),
    #[error("external editor failed: {0}")]
    ExternalEditorFailed(String),
    #[error("lsp error: {0}")]
    Lsp(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_with_kind_and_message() {
        let json = serde_json::to_string(&AppError::NotFound("worktree".into())).unwrap();
        assert_eq!(json, r#"{"kind":"NotFound","message":"worktree"}"#);
    }

    #[test]
    fn display_includes_variant_context() {
        let err = AppError::PathOutOfBounds("..".into());
        assert_eq!(err.to_string(), "path out of bounds: ..");
    }
}
