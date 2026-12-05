//! Path normalisation and worktree boundary enforcement.
//!
//! * [`normalize_path`] - `dunce::canonicalize` (no `\\?\`), `/` separators,
//!   upper-case drive letter, no trailing `/` (Core `normalize_abs_path`).
//!   Every absolute path handed to Core (launch path, `git worktree list`
//!   paths, `worktree_id` input) goes through it.
//! * [`resolve_in_worktree`] - syntactic checks are delegated to Core
//!   `shared::rel_path::validate_rel_path`; this module only adds the I/O
//!   based symlink escape check.

use std::fs::{self, FileType};
use std::io;
use std::path::{Component, Path, PathBuf};

use nod_core::features::repo::model::normalize_abs_path;
use nod_core::shared::rel_path::{is_reserved_component, validate_rel_path};
use nod_core::AppError;

/// Canonicalises an existing path and returns its normalised string form.
pub fn normalize_path(path: &Path) -> Result<String, AppError> {
    let canonical = dunce::canonicalize(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => AppError::NotFound("path does not exist".to_string()),
        _ => io_error("failed to resolve path", &e),
    })?;
    path_to_normalized_string(&canonical)
}

/// Normalises the string form of `path` without touching the file system.
pub fn path_to_normalized_string(path: &Path) -> Result<String, AppError> {
    let s = path
        .to_str()
        .ok_or_else(|| AppError::InvalidInput("path is not valid UTF-8".to_string()))?;
    Ok(normalize_abs_path(s))
}

/// Resolves `rel_path` (worktree relative, `/` separated, `""` = root) inside
/// `worktree_path` and returns the canonical absolute path.
///
/// Rejects with [`AppError::PathOutOfBounds`] everything `validate_rel_path`
/// rejects (NUL, `\`, absolute / UNC, `..` components, `.git` / `.bare` and
/// Windows aliases) plus symlinks that resolve outside the worktree or into
/// its Git metadata. A not yet existing path is resolved through its nearest
/// existing ancestor.
pub fn resolve_in_worktree(worktree_path: &str, rel_path: &str) -> Result<PathBuf, AppError> {
    validate_rel_path(rel_path)?;
    let root = canonical_worktree(worktree_path)?;
    if rel_path.is_empty() {
        return Ok(root);
    }
    let resolved = canonicalize_lenient(&root.join(rel_path))?;
    validate_resolved_path(&root, &resolved)?;
    Ok(resolved)
}

/// Project paths must retain their listed spelling and cannot traverse links.
pub(super) fn resolve_in_project(root_dir: &str, rel_path: &str) -> Result<PathBuf, AppError> {
    validate_rel_path(rel_path)?;
    let root = canonical_worktree(root_dir)?;
    if path_to_normalized_string(&root)? != root_dir {
        return Err(out_of_bounds("project root has changed"));
    }
    let mut path = root.clone();
    for component in rel_path.split('/').filter(|part| !part.is_empty()) {
        if cfg!(windows) && component.contains(':') {
            return Err(out_of_bounds("drive or stream component is not allowed"));
        }
        #[cfg(target_os = "macos")]
        if !fs::read_dir(&path)
            .map_err(|err| io_error("failed to inspect project directory", &err))?
            .any(|entry| entry.is_ok_and(|entry| entry.file_name() == component))
        {
            return Err(AppError::NotFound(rel_path.to_string()));
        }
        path.push(component);
        let meta = fs::symlink_metadata(&path).map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => AppError::NotFound(rel_path.to_string()),
            _ => io_error("failed to inspect project path", &err),
        })?;
        if is_link(&meta) {
            return Err(out_of_bounds("project path traverses a link"));
        }
    }
    let resolved = dunce::canonicalize(&path)
        .map_err(|err| io_error("failed to resolve project path", &err))?;
    validate_resolved_path(&root, &resolved)?;
    if resolved.as_os_str() != path.as_os_str() {
        return Err(out_of_bounds("project path must use its original spelling"));
    }
    Ok(resolved)
}

pub(super) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

fn validate_resolved_path(root: &Path, resolved: &Path) -> Result<(), AppError> {
    let inner = resolved
        .strip_prefix(root)
        .map_err(|_| out_of_bounds("path escapes the worktree"))?;
    for component in inner.components() {
        match component {
            Component::Normal(name) => {
                if name.to_str().map_or(true, is_reserved_component) {
                    return Err(out_of_bounds("git metadata directory is not allowed"));
                }
            }
            _ => return Err(out_of_bounds("path escapes the worktree")),
        }
    }
    Ok(())
}

/// Validates a Git diff path without resolving a symlink at its leaf.
pub(crate) fn resolve_diff_entry(
    worktree_path: &str,
    rel_path: &str,
) -> Result<(PathBuf, FileType), AppError> {
    validate_rel_path(rel_path)?;
    if rel_path.is_empty() {
        return Err(AppError::InvalidInput("path must not be empty".to_string()));
    }
    let root = canonical_worktree(worktree_path)?;
    let mut path = root.clone();
    let mut components = rel_path.split('/').peekable();
    while let Some(component) = components.next() {
        // A colon inside a Windows relative path can address a drive or stream.
        if cfg!(windows) && component.contains(':') {
            return Err(out_of_bounds("drive or stream component is not allowed"));
        }
        path.push(component);
        let kind = fs::symlink_metadata(&path)
            .map_err(|err| match err.kind() {
                io::ErrorKind::NotFound => AppError::NotFound(rel_path.to_string()),
                _ => io_error("failed to inspect diff path", &err),
            })?
            .file_type();
        // Check the resolved name for additional Windows short-name aliases.
        // Inspect a symlink's parent only, since its target must not be followed.
        #[cfg(windows)]
        if !kind.is_symlink() {
            let canonical = dunce::canonicalize(&path)
                .map_err(|err| io_error("failed to resolve diff path", &err))?;
            validate_resolved_path(&root, &canonical)?;
        }
        if components.peek().is_none() {
            return Ok((path, kind));
        }
        if !kind.is_dir() || kind.is_symlink() {
            break;
        }
    }
    // Git has no tracked entries below a symlinked directory.
    Err(AppError::NotFound(rel_path.to_string()))
}

fn canonical_worktree(path: &str) -> Result<PathBuf, AppError> {
    dunce::canonicalize(path).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => AppError::NotFound("worktree directory".to_string()),
        _ => io_error("failed to resolve worktree", &err),
    })
}

/// `dunce::canonicalize` that tolerates a missing tail: the nearest existing
/// ancestor is canonicalised and the missing components are appended.
/// An existing entry that cannot be canonicalised (dangling or looping
/// symlink) is rejected because its target cannot be checked.
fn canonicalize_lenient(path: &Path) -> Result<PathBuf, AppError> {
    let mut existing = path.to_path_buf();
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match std::fs::symlink_metadata(&existing) {
            Ok(_) => {
                let canonical = dunce::canonicalize(&existing)
                    .map_err(|_| out_of_bounds("unresolvable symlink"))?;
                return Ok(missing
                    .iter()
                    .rev()
                    .fold(canonical, |acc, name| acc.join(name)));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let name = existing
                    .file_name()
                    .ok_or_else(|| out_of_bounds("path escapes the worktree"))?
                    .to_os_string();
                missing.push(name);
                if !existing.pop() {
                    return Err(out_of_bounds("path escapes the worktree"));
                }
            }
            Err(e) => return Err(io_error("failed to inspect path", &e)),
        }
    }
}

fn out_of_bounds(reason: &str) -> AppError {
    AppError::PathOutOfBounds(reason.to_string())
}

fn io_error(context: &str, e: &io::Error) -> AppError {
    AppError::Io(format!("{context}: {}", e.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_path_canonicalises_existing_directories() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let via_dot = dir.path().join("sub").join("..").join("sub");
        let normalized = normalize_path(&via_dot).unwrap();
        assert!(normalized.ends_with("/sub"), "{normalized}");
        assert!(!normalized.contains('\\'));
        assert!(!normalized.starts_with("//?/"));
        assert_eq!(normalized, normalize_path(&dir.path().join("sub")).unwrap());
    }

    #[test]
    fn normalize_path_reports_missing_paths() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            normalize_path(&dir.path().join("missing")),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn resolves_existing_and_missing_paths_inside_the_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let wt = normalize_path(dir.path()).unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/main.rs"), b"fn main() {}").unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        assert_eq!(resolve_in_worktree(&wt, "").unwrap(), root);
        assert_eq!(
            resolve_in_worktree(&wt, "src/main.rs").unwrap(),
            root.join("src").join("main.rs")
        );
        assert_eq!(
            resolve_in_worktree(&wt, "new/dir/file.txt").unwrap(),
            root.join("new").join("dir").join("file.txt")
        );
    }

    #[test]
    fn missing_worktree_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone");
        assert!(matches!(
            resolve_in_worktree(missing.to_str().unwrap(), "a"),
            Err(AppError::NotFound(_))
        ));
    }
}
