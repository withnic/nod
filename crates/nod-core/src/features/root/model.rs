//! Repository Root domain model.

use serde::{Deserialize, Serialize};

use crate::features::editor::model::ExternalEditor;

/// Lightweight overview of the files directly below `root_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootWorkspaceSummary {
    /// Normalised `root_dir` (display only; never accepted as IPC input).
    pub root_dir: String,
    /// `RepoContext.is_bare`.
    pub is_bare_parent: bool,
    /// `BASE.md` exists, or the `.reifu.jsonc` `"mode"` is `"root"`.
    pub has_reifu_root: bool,
    pub has_status_md: bool,
    pub has_handoff_md: bool,
    /// Existing allow-listed file names in [`ROOT_MARKDOWN_FILES`] order.
    pub markdown_files: Vec<String>,
}

/// Markdown files readable directly below `root_dir`. Exact, case-sensitive match.
pub const ROOT_MARKDOWN_FILES: [&str; 4] = ["STATUS.md", "HANDOFF.md", "BASE.md", "AGENTS.md"];

/// `.reifu.jsonc` `"mode"` value that marks a reifu root workspace.
pub const REIFU_ROOT_MODE: &str = "root";

/// Target of `open_repository_root`. Externally tagged:
/// `{"editor": "code"}` / `"file_manager"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootOpenTarget {
    Editor(ExternalEditor),
    FileManager,
}
