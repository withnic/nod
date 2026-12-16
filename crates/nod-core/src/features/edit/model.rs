//! Domain models for in-app editing, unsaved drafts, and `.nod/` edit history.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const DRAFT_STORE_VERSION: u32 = 1;
pub const MAX_EDIT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_NOTE_CHARS: usize = 500;
pub const DRAFT_GC_SECONDS: i64 = 30 * 86_400;
pub const MAX_HISTORY_RECORDS: usize = 50;
pub const MAX_LATEST_MD_RECORDS: usize = 30;
pub const NOD_DIR_NAME: &str = ".nod";
pub const NOD_EDITS_DIR: &str = ".nod/edits";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftDocument {
    pub version: u32,
    pub repo_root: String,
    pub entries: BTreeMap<String, DraftEntry>,
}

impl DraftDocument {
    pub fn empty(repo_root: String) -> Self {
        Self {
            version: DRAFT_STORE_VERSION,
            repo_root,
            entries: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftEntry {
    pub worktree_id: String,
    pub path: String,
    pub content: String,
    pub base_hash: String,
    pub updated_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditSaveResult {
    pub worktree_id: String,
    pub path: String,
    pub content_hash: String,
    pub size_bytes: u64,
    pub changed: bool,
    pub lines_added: usize,
    pub lines_removed: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_log_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualEditRecord {
    pub id: String,
    pub timestamp: String,
    pub branch: String,
    pub path: String,
    pub base_hash: String,
    pub new_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub lines_added: usize,
    pub lines_removed: usize,
    pub unified_diff: String,
}

pub fn draft_key(worktree_id: &str, path: &str) -> String {
    format!("{worktree_id}::{path}")
}

/// Returns true when `rel_path` targets `.nod` or a file inside `.nod/`.
pub fn is_nod_metadata_path(rel_path: &str) -> bool {
    rel_path == NOD_DIR_NAME || rel_path.starts_with(".nod/")
}
