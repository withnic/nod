//! Reads the top-level `"mode"` of `<root_dir>/.reifu.jsonc` (Core `RootConfigPort`).

use std::fs::File;
use std::io::Read;

use nod_core::features::root::port::RootConfigPort;
use nod_core::AppError;

use super::path_guard::resolve_in_project;
use super::settings_repo::{parse, utf8_without_bom};

pub const REIFU_CONFIG_FILE: &str = ".reifu.jsonc";

/// Larger configuration files are ignored.
pub const MAX_REIFU_CONFIG_BYTES: u64 = 64 * 1024;

#[derive(Debug, Default)]
pub struct RootConfig;

impl RootConfigPort for RootConfig {
    /// Every resolution, read and parse failure is `Ok(None)` so that the
    /// summary never fails because of the configuration file.
    fn read_reifu_mode(&self, root_dir: &str) -> Result<Option<String>, AppError> {
        Ok(read_mode(root_dir))
    }
}

fn read_mode(root_dir: &str) -> Option<String> {
    // Rejects links, alternate spellings and a changed root.
    let path = resolve_in_project(root_dir, REIFU_CONFIG_FILE).ok()?;
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .ok()?
        .take(MAX_REIFU_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_REIFU_CONFIG_BYTES {
        return None;
    }
    let value = parse(utf8_without_bom(&bytes)?)?;
    value.get("mode")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::path_guard::normalize_path;

    fn mode_of(content: &[u8]) -> Option<String> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(REIFU_CONFIG_FILE), content).unwrap();
        let root = normalize_path(dir.path()).unwrap();
        RootConfig.read_reifu_mode(&root).unwrap()
    }

    #[test]
    fn reads_mode_from_jsonc_with_comments_trailing_commas_and_bom() {
        let jsonc = "// reifu\n{\n  /* c */ \"preset\": \"x\",\n  \"mode\": \"root\",\n}\n";
        assert_eq!(mode_of(jsonc.as_bytes()).as_deref(), Some("root"));
        let with_bom = format!("\u{feff}{jsonc}");
        assert_eq!(mode_of(with_bom.as_bytes()).as_deref(), Some("root"));
        assert_eq!(
            mode_of(br#"{"mode": "worktree"}"#).as_deref(),
            Some("worktree")
        );
    }

    #[test]
    fn invalid_oversized_or_non_string_mode_is_none() {
        let cases: [&[u8]; 7] = [
            br#"{"mode": "root""#,
            br#"{"mode": 1}"#,
            br#"{"mode": null}"#,
            br#"{"nested": {"mode": "root"}}"#,
            br#"["root"]"#,
            b"",
            b"\xff\xfe{}",
        ];
        for content in cases {
            assert_eq!(mode_of(content), None, "{content:?}");
        }
        let padding = " ".repeat(MAX_REIFU_CONFIG_BYTES as usize);
        let oversized = format!(r#"{{"mode": "root"}}{padding}"#);
        assert_eq!(mode_of(oversized.as_bytes()), None);
        // Exactly at the limit is still read.
        let body = r#"{"mode": "root"}"#;
        let fill = " ".repeat(MAX_REIFU_CONFIG_BYTES as usize - body.len());
        assert_eq!(
            mode_of(format!("{body}{fill}").as_bytes()).as_deref(),
            Some("root")
        );
    }

    #[test]
    fn missing_file_directory_and_missing_root_are_none() {
        let dir = tempfile::tempdir().unwrap();
        let root = normalize_path(dir.path()).unwrap();
        assert_eq!(RootConfig.read_reifu_mode(&root).unwrap(), None);
        std::fs::create_dir(dir.path().join(REIFU_CONFIG_FILE)).unwrap();
        assert_eq!(RootConfig.read_reifu_mode(&root).unwrap(), None);
        assert_eq!(
            RootConfig
                .read_reifu_mode(&format!("{root}/missing"))
                .unwrap(),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_config_is_none() {
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("config.jsonc");
        std::fs::write(&target, br#"{"mode": "root"}"#).unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join(REIFU_CONFIG_FILE)).unwrap();
        let root = normalize_path(dir.path()).unwrap();
        assert_eq!(RootConfig.read_reifu_mode(&root).unwrap(), None);
    }
}
