//! LSP types reserved for a post-MVP extension (no implementation yet).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspLocation {
    pub worktree_id: String,
    pub path: String,
    /// 0-based LSP line.
    pub line: u32,
    /// 0-based LSP character offset.
    pub character: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerConfig {
    /// e.g. `"go"`, `"rust"`, `"typescript"`.
    pub language_id: String,
    /// e.g. `"gopls"`, `"rust-analyzer"`.
    pub command: String,
    pub args: Vec<String>,
}
