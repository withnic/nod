//! Repository Root ports. Listing and reading reuse the `diff`
//! [`WorktreeFsPort`](crate::features::diff::port::WorktreeFsPort) with
//! `FileTreeRoot::Project`; only the reifu configuration needs its own port.

use crate::shared::error::AppError;

pub trait RootConfigPort: Send + Sync {
    /// Top-level `"mode"` string of `<root_dir>/.reifu.jsonc`. `None` when
    /// the file is missing, a link, unreadable, malformed, larger than
    /// 64 KiB or `mode` is not a string (implemented by Infra `root_config`).
    fn read_reifu_mode(&self, root_dir: &str) -> Result<Option<String>, AppError>;
}
