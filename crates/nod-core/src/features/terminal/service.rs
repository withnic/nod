//! Pure terminal decisions: shell selection and PTY size clamping.
//!
//! Environment access (`$SHELL`), OS detection and the `pwsh.exe` lookup are
//! done by Infra (`pty_manager`) and passed in, so every OS branch is testable
//! on any host.

use super::model::{
    OsKind, PtySize, DEFAULT_GRACEFUL_CLOSE_MS, LINUX_FALLBACK_SHELL, MACOS_FALLBACK_SHELL,
    MAX_GRACEFUL_CLOSE_MS, MAX_PTY_DIMENSION, MIN_PTY_DIMENSION, WINDOWS_POWERSHELL, WINDOWS_PWSH,
};

/// Grace period for `pty_close`: `None -> 800`, values above 1000 become
/// 1000, and `0` means "kill without waiting".
pub fn clamp_close_timeout(timeout_ms: Option<u64>) -> u64 {
    timeout_ms
        .unwrap_or(DEFAULT_GRACEFUL_CLOSE_MS)
        .min(MAX_GRACEFUL_CLOSE_MS)
}

/// Shell program to spawn.
///
/// * macOS: `$SHELL`, else `/bin/zsh`
/// * Linux: `$SHELL`, else `/bin/sh`
/// * Windows: `pwsh.exe` when available, else `powershell.exe` (`$SHELL` ignored)
///
/// An empty or whitespace-only `$SHELL` counts as unset.
pub fn select_shell(os: OsKind, shell_env: Option<&str>, has_pwsh: bool) -> String {
    let from_env = shell_env.map(str::trim).filter(|s| !s.is_empty());
    match os {
        OsKind::MacOs => from_env.unwrap_or(MACOS_FALLBACK_SHELL).to_string(),
        OsKind::Linux => from_env.unwrap_or(LINUX_FALLBACK_SHELL).to_string(),
        OsKind::Windows => if has_pwsh {
            WINDOWS_PWSH
        } else {
            WINDOWS_POWERSHELL
        }
        .to_string(),
    }
}

/// Clamps one dimension into `1..=1000` (`0 -> 1`, `1001.. -> 1000`).
pub fn clamp_dimension(value: u16) -> u16 {
    value.clamp(MIN_PTY_DIMENSION, MAX_PTY_DIMENSION)
}

/// Clamps `cols` / `rows` for `pty_spawn` / `pty_resize`.
pub fn clamp_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: clamp_dimension(cols),
        rows: clamp_dimension(rows),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_dimensions_to_1_through_1000() {
        assert_eq!(clamp_dimension(0), 1);
        assert_eq!(clamp_dimension(1), 1);
        assert_eq!(clamp_dimension(80), 80);
        assert_eq!(clamp_dimension(1000), 1000);
        assert_eq!(clamp_dimension(1001), 1000);
        assert_eq!(clamp_dimension(u16::MAX), 1000);
        assert_eq!(
            clamp_size(0, 1001),
            PtySize {
                cols: 1,
                rows: 1000
            }
        );
        assert_eq!(
            clamp_size(120, 40),
            PtySize {
                cols: 120,
                rows: 40
            }
        );
    }

    #[test]
    fn selects_shell_for_every_os_env_and_pwsh_combination() {
        let envs: [(Option<&str>, bool); 4] = [
            (Some("/usr/bin/fish"), true),
            (None, false),
            (Some(""), false),
            (Some("   "), false),
        ];
        for has_pwsh in [true, false] {
            for (env, is_set) in envs {
                let mac = select_shell(OsKind::MacOs, env, has_pwsh);
                let linux = select_shell(OsKind::Linux, env, has_pwsh);
                let windows = select_shell(OsKind::Windows, env, has_pwsh);
                if is_set {
                    assert_eq!(mac, "/usr/bin/fish");
                    assert_eq!(linux, "/usr/bin/fish");
                } else {
                    assert_eq!(mac, "/bin/zsh", "{env:?}");
                    assert_eq!(linux, "/bin/sh", "{env:?}");
                }
                let expected = if has_pwsh {
                    "pwsh.exe"
                } else {
                    "powershell.exe"
                };
                assert_eq!(windows, expected, "{env:?} {has_pwsh}");
            }
        }
    }

    #[test]
    fn clamps_close_timeout_to_default_and_maximum() {
        assert_eq!(clamp_close_timeout(None), 800);
        assert_eq!(clamp_close_timeout(Some(0)), 0);
        assert_eq!(clamp_close_timeout(Some(1000)), 1000);
        assert_eq!(clamp_close_timeout(Some(1001)), 1000);
        assert_eq!(clamp_close_timeout(Some(u64::MAX)), 1000);
    }

    #[test]
    fn shell_env_is_trimmed() {
        assert_eq!(
            select_shell(OsKind::Linux, Some(" /bin/bash\n"), false),
            "/bin/bash"
        );
    }
}
