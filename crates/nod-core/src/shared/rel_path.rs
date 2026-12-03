//! Syntactic (I/O free) validation of worktree-relative paths.
//!
//! Shared by `viewed` (`set_viewed` path), `diff` and the Infra `path_guard`.
//! Symlink escape checks need I/O and therefore live in Infra.

use crate::shared::error::AppError;

/// Validates a worktree-relative path (`/` separated).
///
/// * `""` means the worktree root and is accepted.
/// * Rejected with [`AppError::PathOutOfBounds`]: NUL, `\`, absolute / UNC
///   paths, drive prefixes (`C:`), empty / `.` / `..` components (also Windows
///   aliases such as `.. ` that collapse to dots), and `.git` / `.bare`
///   components including Windows aliases (`.git.`, `.git `, `GIT~1`,
///   `.git::$INDEX_ALLOCATION`), case-insensitively.
/// * File names merely containing dots such as `foo..bar` or `.github` are accepted.
pub fn validate_rel_path(path: &str) -> Result<(), AppError> {
    if path.is_empty() {
        return Ok(());
    }
    if path.contains('\0') {
        return Err(out_of_bounds("NUL character is not allowed"));
    }
    if path.contains('\\') {
        return Err(out_of_bounds("backslash separator is not allowed"));
    }
    if path.starts_with('/') {
        return Err(out_of_bounds("absolute path is not allowed"));
    }
    if has_drive_prefix(path) {
        return Err(out_of_bounds("drive-qualified path is not allowed"));
    }
    for component in path.split('/') {
        validate_component(component)?;
    }
    Ok(())
}

/// True when a single path component names the Git metadata directories
/// (`.git` / `.bare`) or one of their Windows aliases. Infra uses this to skip
/// such entries while walking directories.
pub fn is_reserved_component(component: &str) -> bool {
    // NTFS alternate data streams: `.git::$INDEX_ALLOCATION` opens `.git`.
    let base = component.split(':').next().unwrap_or(component);
    // Windows strips trailing dots and spaces: `.git.` / `.git ` open `.git`.
    let trimmed = base.trim_end_matches(['.', ' ']).to_ascii_lowercase();
    if trimmed == ".git" || trimmed == ".bare" {
        return true;
    }
    // 8.3 short names (`GIT~1`, `BARE~1`, ...).
    for prefix in ["git~", "bare~"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

fn validate_component(component: &str) -> Result<(), AppError> {
    if component.is_empty() {
        return Err(out_of_bounds("empty path component is not allowed"));
    }
    // `.`, `..`, `...`, `.. ` ... collapse to current/parent dir on Windows.
    if component.trim_end_matches(['.', ' ']).is_empty() {
        return Err(out_of_bounds("relative directory component is not allowed"));
    }
    if is_reserved_component(component) {
        return Err(out_of_bounds("git metadata directory is not allowed"));
    }
    Ok(())
}

fn has_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn out_of_bounds(reason: &str) -> AppError {
    AppError::PathOutOfBounds(reason.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_absolute_and_metadata_paths() {
        let rejected = [
            "../x",
            "a/../b",
            "a/..",
            "..",
            "./a",
            "a//b",
            "a/",
            ".. /x",
            "/abs",
            "C:/x",
            "c:x",
            "\\\\server\\x",
            "//server/x",
            "a\\b",
            "a\0b",
            ".git/config",
            ".GIT/x",
            ".git",
            "sub/.git/HEAD",
            ".git./x",
            ".git /x",
            ".git. . /x",
            "GIT~1/x",
            "git~12/x",
            ".git::$INDEX_ALLOCATION/config",
            ".bare/x",
            ".BARE/x",
            ".bare./x",
            "BARE~1/x",
        ];
        for path in rejected {
            assert!(
                matches!(validate_rel_path(path), Err(AppError::PathOutOfBounds(_))),
                "expected rejection for {path:?}"
            );
        }
    }

    #[test]
    fn accepts_regular_paths() {
        let accepted = [
            "",
            "foo..bar",
            "a/foo..bar/b..",
            ".github/workflows/ci.yml",
            ".gitignore",
            ".gitmodules",
            "src/main.rs",
            ".hidden/file",
            "git~/x",
            "bare/x",
            "日本語/ファイル.txt",
        ];
        for path in accepted {
            assert!(
                validate_rel_path(path).is_ok(),
                "expected acceptance for {path:?}"
            );
        }
    }

    #[test]
    fn reserved_component_detection() {
        assert!(is_reserved_component(".git"));
        assert!(is_reserved_component(".Git"));
        assert!(is_reserved_component("GIT~1"));
        assert!(is_reserved_component(".bare "));
        assert!(!is_reserved_component(".github"));
        assert!(!is_reserved_component("git"));
        assert!(!is_reserved_component("GIT~"));
        assert!(!is_reserved_component("GIT~1a"));
    }
}
