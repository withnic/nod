//! `ViewedStore` implementation: one JSON file per repository under the OS
//! data directory (`<data_local_dir>/nod/state/<repo_root_sha256_16>.json`).
//!
//! Load / save only. GC and update serialisation belong to Core `ViewedService`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use nod_core::features::repo::model::normalize_abs_path;
use nod_core::features::viewed::model::{ViewedDocument, VIEWED_DOC_VERSION};
use nod_core::features::viewed::port::ViewedStore;
use nod_core::shared::hash::short_hash16;
use nod_core::AppError;

use super::atomic_fs::write_atomic;

/// OS standard state directory:
/// macOS `~/Library/Application Support/nod/state`, Windows
/// `%LOCALAPPDATA%\nod\state`, Linux `$XDG_DATA_HOME/nod/state`
/// (fallback `~/.local/share/nod/state`).
pub fn default_state_dir() -> Result<PathBuf, AppError> {
    default_data_dir().map(|dir| dir.join("state"))
}

pub(crate) fn default_data_dir() -> Result<PathBuf, AppError> {
    dirs::data_local_dir()
        .map(|d| d.join("nod"))
        .ok_or_else(|| AppError::Io("user data directory is not available".to_string()))
}

#[derive(Debug, Clone)]
pub struct ViewedRepo {
    file: PathBuf,
    repo_root: String,
}

impl ViewedRepo {
    /// Store for `repo_root` (normalised absolute path) in [`default_state_dir`].
    pub fn new(repo_root: &str) -> Result<Self, AppError> {
        Ok(Self::with_state_dir(default_state_dir()?, repo_root))
    }

    /// Store for `repo_root` in an explicit directory (tests inject a temp dir).
    pub fn with_state_dir(state_dir: impl Into<PathBuf>, repo_root: &str) -> Self {
        let repo_root = normalize_abs_path(repo_root);
        let file = state_dir
            .into()
            .join(format!("{}.json", short_hash16(repo_root.as_bytes())));
        Self { file, repo_root }
    }

    /// Path of the JSON file backing this store.
    pub fn file_path(&self) -> &Path {
        &self.file
    }

    fn backup_path(&self) -> PathBuf {
        let mut name = self.file.file_name().unwrap_or_default().to_os_string();
        name.push(".bak");
        self.file.with_file_name(name)
    }
}

impl ViewedStore for ViewedRepo {
    fn load(&self) -> Result<ViewedDocument, AppError> {
        let bytes = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(ViewedDocument::empty(self.repo_root.clone()));
            }
            Err(e) => return Err(io_error("failed to read viewed state", &e)),
        };
        match serde_json::from_slice::<ViewedDocument>(&bytes) {
            Ok(doc) if doc.version == VIEWED_DOC_VERSION => Ok(doc),
            _ => {
                // Broken or incompatible: move aside (best effort) and start empty.
                let _ = fs::rename(&self.file, self.backup_path());
                Ok(ViewedDocument::empty(self.repo_root.clone()))
            }
        }
    }

    fn save(&self, doc: &ViewedDocument) -> Result<(), AppError> {
        let json = serde_json::to_vec_pretty(doc)
            .map_err(|e| AppError::Io(format!("failed to encode viewed state: {e}")))?;
        write_atomic(&self.file, &json)
    }
}

fn io_error(context: &str, e: &io::Error) -> AppError {
    AppError::Io(format!("{context}: {}", e.kind()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nod_core::features::viewed::model::{DiffScopeType, ViewedEntry, VIEWED_GC_SECS};
    use nod_core::features::viewed::service::ViewedService;
    use nod_core::shared::clock::FakeClock;
    use nod_core::shared::hash::sha256_hex;

    use super::*;

    const ROOT: &str = "/repos/sample";
    const WT: &str = "a1b2c3d4e5f60708";
    const T0: i64 = 1_735_689_600;

    fn sample_doc() -> ViewedDocument {
        let mut doc = ViewedDocument::empty(ROOT);
        doc.entries.insert(
            format!("{WT}::uncommitted::WORKTREE::src/main.rs"),
            ViewedEntry {
                worktree_id: WT.to_string(),
                scope: DiffScopeType::Uncommitted,
                target_ref: "WORKTREE".to_string(),
                path: "src/main.rs".to_string(),
                content_hash: sha256_hex(b"x"),
                viewed: true,
                updated_at_unix: T0,
            },
        );
        doc
    }

    #[test]
    fn file_name_is_the_short_hash_of_the_normalised_root() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ViewedRepo::with_state_dir(dir.path(), "/repos/sample/");
        assert_eq!(
            repo.file_path(),
            dir.path()
                .join(format!("{}.json", short_hash16(ROOT.as_bytes())))
        );
    }

    #[test]
    fn missing_file_loads_an_empty_document() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ViewedRepo::with_state_dir(dir.path().join("nested"), ROOT);
        let doc = repo.load().unwrap();
        assert_eq!(doc, ViewedDocument::empty(ROOT));
        assert_eq!(doc.version, 1);
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ViewedRepo::with_state_dir(dir.path().join("nod").join("state"), ROOT);
        let doc = sample_doc();
        repo.save(&doc).unwrap();
        assert_eq!(repo.load().unwrap(), doc);
        assert!(!repo.backup_path().exists());
    }

    fn assert_recovers_from(contents: &[u8]) {
        let dir = tempfile::tempdir().unwrap();
        let repo = ViewedRepo::with_state_dir(dir.path(), ROOT);
        fs::write(repo.file_path(), contents).unwrap();
        assert_eq!(repo.load().unwrap(), ViewedDocument::empty(ROOT));
        assert!(!repo.file_path().exists());
        assert_eq!(fs::read(repo.backup_path()).unwrap(), contents);
        // The store keeps working after recovery.
        repo.save(&sample_doc()).unwrap();
        assert_eq!(repo.load().unwrap(), sample_doc());
    }

    #[test]
    fn broken_json_is_backed_up_and_recovered() {
        assert_recovers_from(b"{\"version\": 1, \"entries\": {");
    }

    #[test]
    fn incompatible_version_is_backed_up_and_recovered() {
        let mut doc = sample_doc();
        doc.version = 2;
        assert_recovers_from(&serde_json::to_vec(&doc).unwrap());
    }

    #[test]
    fn viewed_service_gc_is_persisted_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(ViewedRepo::with_state_dir(dir.path(), ROOT));
        let clock = Arc::new(FakeClock::new(T0));
        let service = ViewedService::new(repo.clone(), clock.clone(), ROOT);
        let hash = sha256_hex(b"content");
        let set = |path: &str| {
            service
                .set_viewed(
                    WT,
                    DiffScopeType::Uncommitted,
                    "WORKTREE",
                    path,
                    &hash,
                    true,
                )
                .unwrap();
        };
        let persisted_paths = || -> Vec<String> {
            repo.load()
                .unwrap()
                .entries
                .values()
                .map(|e| e.path.clone())
                .collect()
        };

        set("old.rs");
        clock.advance(VIEWED_GC_SECS - 1); // 604_799 s: kept
        set("mid.rs");
        assert_eq!(persisted_paths(), ["mid.rs", "old.rs"]);

        clock.advance(1); // 604_800 s: collected on the next save
        set("new.rs");
        assert_eq!(persisted_paths(), ["mid.rs", "new.rs"]);
    }
}
