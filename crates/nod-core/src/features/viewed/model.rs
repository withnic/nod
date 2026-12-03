//! Persisted `viewed` document (JSON schema `version: 1`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Current persisted document version.
pub const VIEWED_DOC_VERSION: u32 = 1;

/// Entries whose `updated_at_unix` is at least this old are dropped on save.
pub const VIEWED_GC_SECS: i64 = 7 * 86_400;

/// `target_ref` of the uncommitted scope.
pub const WORKTREE_TARGET_REF: &str = "WORKTREE";

/// Diff scope. Defined here (not in `diff`) because the allowed feature
/// dependency direction is `diff` -> `viewed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffScopeType {
    Uncommitted,
    Commit,
    Range,
}

impl DiffScopeType {
    pub fn as_str(self) -> &'static str {
        match self {
            DiffScopeType::Uncommitted => "uncommitted",
            DiffScopeType::Commit => "commit",
            DiffScopeType::Range => "range",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewedDocument {
    pub version: u32,
    pub repo_root: String,
    /// Keyed by `<worktree_id>::<scope>::<target_ref>::<relative_path>`.
    pub entries: BTreeMap<String, ViewedEntry>,
}

impl ViewedDocument {
    pub fn empty(repo_root: impl Into<String>) -> Self {
        Self {
            version: VIEWED_DOC_VERSION,
            repo_root: repo_root.into(),
            entries: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewedEntry {
    pub worktree_id: String,
    pub scope: DiffScopeType,
    pub target_ref: String,
    pub path: String,
    pub content_hash: String,
    pub viewed: bool,
    pub updated_at_unix: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_round_trips_with_documented_schema() {
        let json = r#"{
          "version": 1,
          "repo_root": "/path/to/repo",
          "entries": {
            "a1b2c3d4e5f60708::uncommitted::WORKTREE::src/main.rs": {
              "worktree_id": "a1b2c3d4e5f60708",
              "scope": "uncommitted",
              "target_ref": "WORKTREE",
              "path": "src/main.rs",
              "content_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
              "viewed": true,
              "updated_at_unix": 1735689600
            }
          }
        }"#;
        let doc: ViewedDocument = serde_json::from_str(json).unwrap();
        assert_eq!(doc.version, VIEWED_DOC_VERSION);
        let entry = doc.entries.values().next().unwrap();
        assert_eq!(entry.scope, DiffScopeType::Uncommitted);
        assert_eq!(entry.updated_at_unix, 1_735_689_600);
        let again: ViewedDocument =
            serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(again, doc);
    }

    #[test]
    fn scope_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&DiffScopeType::Range).unwrap(),
            "\"range\""
        );
        assert_eq!(DiffScopeType::Commit.as_str(), "commit");
    }
}
