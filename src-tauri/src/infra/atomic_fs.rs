//! Atomic file replacement: temp file in the same directory -> `sync_all()`
//! -> `rename()`. On Windows a rename can transiently fail with a sharing
//! violation (antivirus, indexer, another nod instance); it is retried with a
//! short backoff.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use nod_core::AppError;

/// Retry policy for the final `rename()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Retries after the first failed attempt.
    pub retries: u32,
    /// Sleep between attempts.
    pub backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            retries: 3,
            backoff: Duration::from_millis(25),
        }
    }
}

/// Atomically replaces `path` with `bytes` using [`RetryPolicy::default`].
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    write_atomic_with(path, bytes, RetryPolicy::default())
}

/// Atomically replaces `path` with `bytes`, creating missing parent directories.
pub fn write_atomic_with(path: &Path, bytes: &[u8], policy: RetryPolicy) -> Result<(), AppError> {
    write_atomic_inner(path, bytes, policy, |from, to| fs::rename(from, to))
}

fn write_atomic_inner(
    path: &Path,
    bytes: &[u8],
    policy: RetryPolicy,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), AppError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| AppError::Io("target file has no parent directory".to_string()))?;
    fs::create_dir_all(parent).map_err(|e| io_error("failed to create directory", &e))?;

    let tmp = write_temp(parent, path, bytes)?;
    let mut attempt = 0;
    loop {
        match rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if attempt < policy.retries && is_transient(&e) => {
                attempt += 1;
                std::thread::sleep(policy.backoff);
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(io_error("failed to replace file", &e));
            }
        }
    }
}

/// Creates a unique temp file next to the target, writes and fsyncs it.
fn write_temp(dir: &Path, target: &Path, bytes: &[u8]) -> Result<PathBuf, AppError> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let base = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(
        ".{base}.{}.{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    match result {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(io_error("failed to write temporary file", &e))
        }
    }
}

/// Sharing violation / lock violation / access denied (Windows reports a
/// destination held open by another process this way).
fn is_transient(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(32 | 33))
}

fn io_error(context: &str, e: &io::Error) -> AppError {
    AppError::Io(format!("{context}: {}", e.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: RetryPolicy = RetryPolicy {
        retries: 3,
        backoff: Duration::from_millis(1),
    };

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn creates_parent_directories_and_writes() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a").join("b").join("state.json");
        write_atomic_with(&target, b"{\"v\":1}", FAST).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"{\"v\":1}");
        assert_eq!(entries(&dir.path().join("a").join("b")), ["state.json"]);
    }

    #[test]
    fn replaces_existing_content_without_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("state.json");
        write_atomic(&target, b"old content that is longer").unwrap();
        write_atomic(&target, b"new").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(entries(dir.path()), ["state.json"]);
    }

    #[test]
    fn retries_transient_rename_failures() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("state.json");
        let mut calls = 0;
        write_atomic_inner(&target, b"data", FAST, |from, to| {
            calls += 1;
            if calls <= 3 {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            } else {
                fs::rename(from, to)
            }
        })
        .unwrap();
        assert_eq!(calls, 4);
        assert_eq!(fs::read(&target).unwrap(), b"data");
        assert_eq!(entries(dir.path()), ["state.json"]);
    }

    #[test]
    fn gives_up_after_three_retries_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("state.json");
        let mut calls = 0;
        let err = write_atomic_inner(&target, b"data", FAST, |_, _| {
            calls += 1;
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        })
        .unwrap_err();
        assert!(matches!(err, AppError::Io(_)));
        assert_eq!(calls, 4);
        assert!(entries(dir.path()).is_empty());
    }

    #[test]
    fn does_not_retry_non_transient_errors() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("state.json");
        let mut calls = 0;
        let err = write_atomic_inner(&target, b"data", FAST, |_, _| {
            calls += 1;
            Err(io::Error::from(io::ErrorKind::InvalidInput))
        })
        .unwrap_err();
        assert!(matches!(err, AppError::Io(_)));
        assert_eq!(calls, 1);
    }
}
