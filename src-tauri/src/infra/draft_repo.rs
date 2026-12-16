//! `DraftStore` implementation: persists unsaved editor drafts per repository
//! under `<data_dir>/nod/drafts/<repo_root_sha256_16>.json`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use nod_core::features::edit::model::{DraftDocument, DRAFT_STORE_VERSION};
use nod_core::features::edit::port::DraftStore;
use nod_core::features::repo::model::normalize_abs_path;
use nod_core::shared::hash::short_hash16;
use nod_core::AppError;

use super::{app_dirs, atomic_fs::write_atomic};

pub fn default_drafts_dir() -> Result<PathBuf, AppError> {
    app_dirs::data_dir().map(|dir| dir.join(app_dirs::DRAFTS_DIR))
}

#[derive(Debug, Clone)]
pub struct DraftRepo {
    file: PathBuf,
    repo_root: String,
}

impl DraftRepo {
    pub fn with_drafts_dir(drafts_dir: impl Into<PathBuf>, repo_root: &str) -> Self {
        let repo_root = normalize_abs_path(repo_root);
        let file = drafts_dir
            .into()
            .join(format!("{}.json", short_hash16(repo_root.as_bytes())));
        Self { file, repo_root }
    }

    pub fn file_path(&self) -> &Path {
        &self.file
    }

    fn backup_path(&self) -> PathBuf {
        let mut name = self.file.file_name().unwrap_or_default().to_os_string();
        name.push(".bak");
        self.file.with_file_name(name)
    }
}

impl DraftStore for DraftRepo {
    fn load(&self) -> Result<Option<DraftDocument>, AppError> {
        let bytes = match fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(AppError::Io(format!("failed to read drafts: {}", e.kind()))),
        };
        match serde_json::from_slice::<DraftDocument>(&bytes) {
            Ok(doc) if doc.version == DRAFT_STORE_VERSION => Ok(Some(doc)),
            _ => {
                let _ = fs::rename(&self.file, self.backup_path());
                Ok(Some(DraftDocument::empty(self.repo_root.clone())))
            }
        }
    }

    fn save(&self, doc: &DraftDocument) -> Result<(), AppError> {
        let json = serde_json::to_vec_pretty(doc)
            .map_err(|e| AppError::Io(format!("failed to encode drafts: {e}")))?;
        write_atomic(&self.file, &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nod_core::features::edit::model::{draft_key, DraftEntry};

    #[test]
    fn round_trips_and_recovers_corrupt_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let repo = DraftRepo::with_drafts_dir(dir.path(), "/repos/nod");
        assert!(repo.load().unwrap().is_none());

        let mut doc = DraftDocument::empty("/repos/nod".into());
        doc.entries.insert(
            draft_key("0123456789abcdef", "src/main.rs"),
            DraftEntry {
                worktree_id: "0123456789abcdef".into(),
                path: "src/main.rs".into(),
                content: "fn main() {}\n".into(),
                base_hash: String::new(),
                updated_at_unix: 100,
            },
        );
        repo.save(&doc).unwrap();
        assert_eq!(repo.load().unwrap(), Some(doc));

        fs::write(repo.file_path(), b"{broken").unwrap();
        let recovered = repo.load().unwrap().unwrap();
        assert!(recovered.entries.is_empty());
        assert!(repo.backup_path().exists());
    }
}
