//! LSP domain models, built-in server catalog metadata, diagnostics, and debug logs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const DIAGNOSTIC_CONTEXT_RADIUS: usize = 3;
pub const MAX_DEBUG_LOGS: usize = 500;
pub const MAX_DIAGNOSTIC_LINE_CHARS: usize = 400;
pub const MAX_LSP_REFERENCES: usize = 200;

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
pub struct LspReference {
    pub worktree_id: String,
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number.
    pub column: usize,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerConfig {
    /// e.g. `"go"`, `"rust"`, `"typescript"`.
    pub language_id: String,
    /// e.g. `"gopls"`, `"rust-analyzer"`.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspInstallKind {
    /// Direct download of an official GitHub Release binary archive.
    GithubRelease,
    /// Isolated `npm install --prefix <managed_dir>` package install.
    NpmPackage,
    /// Isolated `GOBIN=<managed_dir> go install <pkg>` install.
    GoInstall,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltinLspSpec {
    pub id: String,
    pub name: String,
    pub languages: Vec<String>,
    pub binary_name: String,
    pub args: Vec<String>,
    pub install_kind: LspInstallKind,
    pub install_hint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspInstallSource {
    Managed,
    System,
    Custom,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspInstallStage {
    Preparing,
    Downloading,
    Extracting,
    Installing,
    Verifying,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspInstallProgress {
    pub server_id: String,
    pub stage: LspInstallStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspSessionState {
    Starting,
    Running,
    Error,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerStatusEvent {
    pub worktree_id: String,
    pub server_id: String,
    pub state: LspSessionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerStatus {
    pub id: String,
    pub name: String,
    pub languages: Vec<String>,
    pub installed: bool,
    pub source: LspInstallSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    pub running_worktrees: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub worktree_errors: BTreeMap<String, String>,
    pub install_hint: String,
    pub can_install: bool,
    pub can_uninstall: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_progress: Option<LspInstallProgress>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

impl DiagnosticSeverity {
    pub fn from_lsp(code: Option<u64>) -> Self {
        match code {
            Some(1) => Self::Error,
            Some(2) => Self::Warning,
            Some(3) => Self::Information,
            Some(4) => Self::Hint,
            _ => Self::Error,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticContextLine {
    /// 1-based line number.
    pub line: usize,
    pub text: String,
    pub is_target: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnostic {
    pub worktree_id: String,
    pub path: String,
    pub severity: DiagnosticSeverity,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number.
    pub column: usize,
    /// 1-based end line number.
    pub end_line: usize,
    /// 1-based end column number.
    pub end_column: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub message: String,
    pub context_lines: Vec<DiagnosticContextLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspHoverResult {
    pub contents: String,
    /// 1-based line.
    pub line: usize,
    /// 1-based column.
    pub column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugLogLevel {
    Error,
    Warn,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugLogEntry {
    pub timestamp: String,
    pub level: DebugLogLevel,
    pub source: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsPayload {
    pub worktree_id: String,
    pub path: String,
    pub diagnostics: Vec<LspDiagnostic>,
}
