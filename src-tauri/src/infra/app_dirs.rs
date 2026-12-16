use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use nod_core::features::settings::model::AppSettings;
use nod_core::AppError;

use super::settings_repo::{utf8_without_bom, write_template, SETTINGS_FILE};

pub(super) const PROJECTS_FILE: &str = "projects.json";
pub(crate) const STATE_DIR: &str = "state";
pub(crate) const DRAFTS_DIR: &str = "drafts";
pub(crate) const LSP_DIR: &str = "lsp";
const LEGACY_SETTINGS: &str = "settings.json";

pub fn config_dir() -> Result<PathBuf, AppError> {
    dirs::config_dir()
        .map(|dir| dir.join("nod"))
        .ok_or_else(|| AppError::Io("user config directory is not available".into()))
}

pub fn data_dir() -> Result<PathBuf, AppError> {
    dirs::data_dir()
        .map(|dir| dir.join("nod"))
        .ok_or_else(|| AppError::Io("user data directory is not available".into()))
}

pub(crate) fn legacy_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join("nod"))
}

/// Moves only nod's legacy data. Each item is independent so a failure in
/// one store does not prevent startup or migration of another store.
pub fn migrate_legacy(old_base: &Path, new_config: &Path, new_data: &Path) {
    if old_base != new_data {
        for (name, copy) in [
            (
                PROJECTS_FILE,
                copy_file as fn(&Path, &Path) -> io::Result<()>,
            ),
            (STATE_DIR, copy_state),
        ] {
            if let Err(err) = migrate_item(old_base, new_data, name, copy) {
                eprintln!("nod: could not migrate {name}: {err}");
            }
        }
    }
    if let Err(err) = migrate_settings(old_base, new_config) {
        eprintln!("nod: could not migrate {LEGACY_SETTINGS}: {err}");
    }
}

fn migrate_item(
    old_base: &Path,
    new_data: &Path,
    name: &str,
    copy: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let source = old_base.join(name);
    let target = new_data.join(name);
    if exists(&target)? {
        return Ok(());
    }
    let pending = new_data.join(format!("{name}.migrating"));
    remove_entry(&pending)?;
    if !exists(&source)? {
        return Ok(());
    }
    fs::create_dir_all(new_data)?;
    let publish = copy(&source, &pending).and_then(|()| {
        if exists(&target)? {
            return Err(io::Error::from(ErrorKind::AlreadyExists));
        }
        fs::rename(&pending, &target)
    });
    if let Err(err) = publish {
        if let Err(cleanup) = remove_entry(&pending) {
            eprintln!("nod: could not clean up {name}.migrating: {cleanup}");
        }
        return Err(err);
    }
    remove_entry(&source)
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn remove_entry(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn copy_file(source: &Path, target: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(source)?.is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "expected a regular file",
        ));
    }
    let mut output = File::create_new(target)?;
    io::copy(&mut File::open(source)?, &mut output)?;
    output.sync_all()
}

fn copy_state(source: &Path, target: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(source)?.is_dir() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "expected a state directory",
        ));
    }
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = target.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_state(&entry.path(), &target)?;
        } else {
            copy_file(&entry.path(), &target)?;
        }
    }
    Ok(())
}

fn migrate_settings(old_base: &Path, new_config: &Path) -> io::Result<()> {
    let target = new_config.join(SETTINGS_FILE);
    if exists(&target)? {
        return Ok(());
    }
    let mut source = new_config.join(LEGACY_SETTINGS);
    if !exists(&source)? {
        source = old_base.join(LEGACY_SETTINGS);
        if !exists(&source)? {
            return Ok(());
        }
    }

    let bytes = fs::read(&source)?;
    let settings = utf8_without_bom(&bytes)
        .and_then(|text| serde_json::from_str::<AppSettings>(text).ok())
        .unwrap_or_default()
        .sanitized();
    write_template(&target, &settings).map_err(io::Error::other)?;

    let mut backup = source.with_extension("json.bak");
    let mut suffix = 1;
    while exists(&backup)? {
        backup = source.with_extension(format!("json.bak-{suffix}"));
        suffix += 1;
    }
    fs::rename(source, backup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nod_core::features::settings::port::SettingsStore;

    use crate::infra::settings_repo::SettingsRepo;

    struct Dirs {
        _root: tempfile::TempDir,
        old: PathBuf,
        config: PathBuf,
        data: PathBuf,
    }

    impl Dirs {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let old = root.path().join("old");
            fs::create_dir(&old).unwrap();
            Self {
                old,
                config: root.path().join("config"),
                data: root.path().join("data"),
                _root: root,
            }
        }

        fn migrate(&self) {
            migrate_legacy(&self.old, &self.config, &self.data);
        }
    }

    #[test]
    fn migrates_projects_and_state_and_leaves_installation_files() {
        let dirs = Dirs::new();
        fs::write(dirs.old.join(PROJECTS_FILE), b"projects").unwrap();
        let state_file = Path::new(STATE_DIR).join("nested/viewed.json");
        fs::create_dir_all(dirs.old.join(state_file.parent().unwrap())).unwrap();
        fs::write(dirs.old.join(&state_file), b"viewed").unwrap();
        for name in ["nod.exe", "uninstall.exe"] {
            fs::write(dirs.old.join(name), b"installer file").unwrap();
        }

        dirs.migrate();
        assert_eq!(
            fs::read(dirs.data.join(PROJECTS_FILE)).unwrap(),
            b"projects"
        );
        assert_eq!(fs::read(dirs.data.join(state_file)).unwrap(), b"viewed");
        assert!(!dirs.old.join(PROJECTS_FILE).exists());
        assert!(!dirs.old.join(STATE_DIR).exists());
        for name in ["nod.exe", "uninstall.exe"] {
            assert_eq!(fs::read(dirs.old.join(name)).unwrap(), b"installer file");
        }
    }

    #[test]
    fn leaves_both_copies_untouched_when_destinations_exist() {
        let dirs = Dirs::new();
        let state_file = Path::new(STATE_DIR).join("viewed.json");
        for (base, bytes) in [(&dirs.old, b"old"), (&dirs.data, b"new")] {
            fs::create_dir_all(base.join(STATE_DIR)).unwrap();
            fs::write(base.join(&state_file), bytes).unwrap();
            fs::write(base.join(PROJECTS_FILE), bytes).unwrap();
        }
        fs::create_dir_all(&dirs.config).unwrap();
        fs::write(dirs.config.join(SETTINGS_FILE), b"new settings").unwrap();
        fs::write(dirs.old.join(LEGACY_SETTINGS), b"old settings").unwrap();

        dirs.migrate();
        for (base, bytes) in [(&dirs.old, b"old"), (&dirs.data, b"new")] {
            assert_eq!(fs::read(base.join(&state_file)).unwrap(), bytes);
            assert_eq!(fs::read(base.join(PROJECTS_FILE)).unwrap(), bytes);
        }
        assert_eq!(
            fs::read(dirs.config.join(SETTINGS_FILE)).unwrap(),
            b"new settings"
        );
        assert_eq!(
            fs::read(dirs.old.join(LEGACY_SETTINGS)).unwrap(),
            b"old settings"
        );
        assert!(!dirs.old.join("settings.json.bak").exists());
    }

    #[test]
    fn cleans_failed_and_interrupted_copies_and_retries_on_next_startup() {
        let dirs = Dirs::new();
        let old_state = dirs.old.join(STATE_DIR);
        let new_state = dirs.data.join(STATE_DIR);
        let pending_state = dirs.data.join("state.migrating");
        fs::create_dir(&old_state).unwrap();
        fs::write(old_state.join("viewed.json"), b"viewed").unwrap();

        let err = migrate_item(&dirs.old, &dirs.data, STATE_DIR, |source, pending| {
            // Interrupt after writing some data with a file that blocks a directory creation.
            fs::create_dir(pending)?;
            copy_file(&source.join("viewed.json"), &pending.join("viewed.json"))?;
            fs::create_dir(pending.join("viewed.json"))
        })
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert!(!new_state.exists());
        assert!(!pending_state.exists());
        assert_eq!(fs::read(old_state.join("viewed.json")).unwrap(), b"viewed");

        fs::write(&pending_state, b"interrupted copy placeholder").unwrap();
        fs::write(dirs.old.join(PROJECTS_FILE), b"projects").unwrap();
        fs::write(dirs.data.join("projects.json.migrating"), b"partial").unwrap();
        dirs.migrate();
        assert_eq!(fs::read(new_state.join("viewed.json")).unwrap(), b"viewed");
        assert_eq!(
            fs::read(dirs.data.join(PROJECTS_FILE)).unwrap(),
            b"projects"
        );
        assert!(!old_state.exists());
        assert!(!pending_state.exists());
        assert!(!dirs.data.join("projects.json.migrating").exists());
    }

    #[test]
    fn converts_valid_and_corrupt_legacy_settings_and_keeps_original_bytes() {
        for (original, expected_size) in [
            (
                br#"{"layout":{"docks":{"left":{"size":325}}}}"#.as_slice(),
                325,
            ),
            (
                "\u{feff}{\"layout\":{\"docks\":{\"left\":{\"size\":350}}}}".as_bytes(),
                350,
            ),
            (b"{invalid", 300),
        ] {
            let dirs = Dirs::new();
            let path = dirs.old.join(LEGACY_SETTINGS);
            fs::write(&path, original).unwrap();
            dirs.migrate();
            assert_eq!(
                SettingsRepo::with_base_dir(&dirs.config)
                    .load()
                    .unwrap()
                    .layout
                    .docks
                    .left
                    .size,
                expected_size
            );
            assert!(fs::read_to_string(dirs.config.join(SETTINGS_FILE))
                .unwrap()
                .starts_with("// nod settings."));
            assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), original);
            assert!(!path.exists());
        }
    }

    #[test]
    fn converts_settings_in_place_when_the_data_directory_is_already_current() {
        let dirs = Dirs::new();
        let original = br#"{"github":{"enabled":false}}"#;
        fs::write(dirs.old.join(LEGACY_SETTINGS), original).unwrap();
        fs::write(dirs.old.join(PROJECTS_FILE), b"projects").unwrap();
        migrate_legacy(&dirs.old, &dirs.old, &dirs.old);
        assert!(
            !SettingsRepo::with_base_dir(&dirs.old)
                .load()
                .unwrap()
                .github
                .enabled
        );
        assert_eq!(
            fs::read(dirs.old.join("settings.json.bak")).unwrap(),
            original
        );
        assert_eq!(fs::read(dirs.old.join(PROJECTS_FILE)).unwrap(), b"projects");
    }
}
