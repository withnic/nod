//! Terminal domain model.

use serde::{Deserialize, Serialize};

/// What a new PTY session's cwd is resolved from: a `worktree_id` or a
/// `project_id` (its Repository Root).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalTargetKind {
    Worktree,
    RepositoryRoot,
}

/// Maximum number of concurrent PTY sessions.
pub const MAX_PTY_SESSIONS: usize = 16;

/// Default grace period (ms) between the close request and a forced kill.
pub const DEFAULT_GRACEFUL_CLOSE_MS: u64 = 800;

/// Largest accepted grace period (ms).
pub const MAX_GRACEFUL_CLOSE_MS: u64 = 1000;

/// Smallest accepted `cols` / `rows`.
pub const MIN_PTY_DIMENSION: u16 = 1;

/// Largest accepted `cols` / `rows`.
pub const MAX_PTY_DIMENSION: u16 = 1000;

/// macOS default shell when `$SHELL` is unset or empty.
pub const MACOS_FALLBACK_SHELL: &str = "/bin/zsh";

/// Linux default shell when `$SHELL` is unset or empty.
pub const LINUX_FALLBACK_SHELL: &str = "/bin/sh";

/// Preferred Windows shell (when found on `PATH`).
pub const WINDOWS_PWSH: &str = "pwsh.exe";

/// Windows fallback shell.
pub const WINDOWS_POWERSHELL: &str = "powershell.exe";

/// Host operating system, determined by Infra (`cfg!(target_os)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsKind {
    MacOs,
    Linux,
    Windows,
}

/// Clamped PTY size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_kind_uses_snake_case_on_the_wire() {
        for (kind, wire) in [
            (TerminalTargetKind::Worktree, r#""worktree""#),
            (TerminalTargetKind::RepositoryRoot, r#""repository_root""#),
        ] {
            assert_eq!(serde_json::to_string(&kind).unwrap(), wire);
            assert_eq!(
                serde_json::from_str::<TerminalTargetKind>(wire).unwrap(),
                kind
            );
        }
        assert!(serde_json::from_str::<TerminalTargetKind>(r#""root""#).is_err());
    }
}
