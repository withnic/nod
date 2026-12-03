//! External editor domain model.

use serde::{Deserialize, Serialize};

/// Characters `cmd.exe` interprets; a launch path containing any of them is
/// rejected (CVE-2024-24576 / BatBadBut hardening for `.cmd` shims).
pub const CMD_META_CHARS: [char; 10] = ['%', '^', '&', '|', '"', '<', '>', '!', '\r', '\n'];

/// Allow-listed external editors. Anything else fails deserialisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalEditor {
    Code,
    Cursor,
    Zed,
}

impl ExternalEditor {
    /// Executable base name looked up on `PATH` by Infra (`.exe` preferred,
    /// then `.cmd` on Windows).
    pub fn program(self) -> &'static str {
        match self {
            ExternalEditor::Code => "code",
            ExternalEditor::Cursor => "cursor",
            ExternalEditor::Zed => "zed",
        }
    }
}

/// Program and arguments for one editor launch, built from validated input only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorLaunch {
    pub editor: ExternalEditor,
    pub program: &'static str,
    /// The validated absolute target path as the single argument.
    pub args: Vec<String>,
}
