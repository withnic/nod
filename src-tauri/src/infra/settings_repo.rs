use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use jsonc_parser::cst::{CstInputValue, CstObject, CstObjectProp, CstRootNode};
use jsonc_parser::{parse_to_serde_value, ParseOptions};
use nod_core::features::settings::{model::AppSettings, port::SettingsStore};
use nod_core::shared::clock::Clock;
use nod_core::AppError;
use serde_json::{Map, Value};

use super::{atomic_fs::write_atomic, clock::SystemClock, path_guard::normalize_path};

pub(super) const SETTINGS_FILE: &str = "settings.jsonc";

pub struct SettingsRepo {
    file: PathBuf,
    recovery: Mutex<Option<Recovery>>,
}

struct Recovery {
    backup: String,
    last_written: Vec<u8>,
}

impl SettingsRepo {
    pub fn with_base_dir(base: &Path) -> Self {
        Self {
            file: base.join(SETTINGS_FILE),
            recovery: Mutex::new(None),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, Option<Recovery>>, AppError> {
        self.recovery
            .lock()
            .map_err(|_| AppError::Io("settings lock poisoned".into()))
    }

    fn read(&self) -> Result<Option<Vec<u8>>, AppError> {
        match fs::read(&self.file) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(AppError::Io(format!(
                "could not read {SETTINGS_FILE}: {err}"
            ))),
        }
    }

    fn reset(
        &self,
        settings: &AppSettings,
        original: &[u8],
        recovery: &mut Option<Recovery>,
    ) -> Result<(), AppError> {
        let backup = back_up(&self.file, original, SystemClock.now_unix())
            .map_err(|err| AppError::Io(format!("could not back up {SETTINGS_FILE}: {err}")))?;
        let template = render_template(settings)?.into_bytes();
        write_atomic(&self.file, &template)?;
        *recovery = Some(Recovery {
            backup,
            last_written: template,
        });
        Ok(())
    }

    fn write(&self, bytes: Vec<u8>, recovery: &mut Option<Recovery>) -> Result<(), AppError> {
        write_atomic(&self.file, &bytes)?;
        if let Some(recovery) = recovery {
            recovery.last_written = bytes;
        }
        Ok(())
    }
}

impl SettingsStore for SettingsRepo {
    fn load(&self) -> Result<AppSettings, AppError> {
        let mut recovery = self.lock()?;
        let defaults = AppSettings::default();
        match self.read()? {
            Some(bytes) => match utf8_without_bom(&bytes)
                .and_then(parse)
                .and_then(|value| serde_json::from_value(value).ok())
            {
                Some(settings) => {
                    if recovery
                        .as_ref()
                        .is_some_and(|notice| notice.last_written != bytes)
                    {
                        *recovery = None;
                    }
                    return Ok(settings);
                }
                None => self.reset(&defaults, &bytes, &mut recovery)?,
            },
            None => self.write(render_template(&defaults)?.into_bytes(), &mut recovery)?,
        }
        Ok(defaults)
    }

    fn save(&self, settings: &AppSettings) -> Result<(), AppError> {
        let mut recovery = self.lock()?;
        let Some(bytes) = self.read()? else {
            return self.write(render_template(settings)?.into_bytes(), &mut recovery);
        };
        let Some(updated) = edit(&bytes, settings)? else {
            return self.reset(settings, &bytes, &mut recovery);
        };
        let updated = updated.replace("\r\n", "\n").replace('\r', "\n");
        if updated.as_bytes() != bytes {
            self.write(updated.into_bytes(), &mut recovery)?;
        }
        Ok(())
    }

    fn settings_path(&self) -> Result<String, AppError> {
        normalize_path(&self.file)
    }

    fn recovery_backup(&self) -> Result<Option<String>, AppError> {
        Ok(self.lock()?.as_ref().map(|notice| notice.backup.clone()))
    }
}

fn parse_options() -> ParseOptions {
    ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    }
}

pub(super) fn utf8_without_bom(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    Some(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// JSONC (comments and trailing commas) to a JSON value; `None` on syntax errors.
pub(super) fn parse(text: &str) -> Option<Value> {
    parse_to_serde_value(text, &parse_options()).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditScope {
    Root,
    Github,
    ProjectPollIntervals,
    Other,
}

fn edit(bytes: &[u8], settings: &AppSettings) -> Result<Option<String>, AppError> {
    let Some(text) = utf8_without_bom(bytes) else {
        return Ok(None);
    };
    let Some(Value::Object(old)) = parse(text) else {
        return Ok(None);
    };
    let Ok(root) = CstRootNode::parse(text, &parse_options()) else {
        return Ok(None);
    };
    let Value::Object(new) = serde_json::to_value(settings).map_err(encode_error)? else {
        unreachable!("AppSettings serializes as an object");
    };
    let object = root.object_value_or_set();
    edit_object(&object, &old, new, EditScope::Root);
    for layout in properties_named(&object, "layout").filter_map(|prop| prop.object_value()) {
        for panels in properties_named(&layout, "panels").filter_map(|prop| prop.object_value()) {
            for legacy in properties_named(&panels, "project_files") {
                legacy.remove();
            }
        }
    }
    Ok(Some(root.to_string()))
}

fn edit_object(
    object: &CstObject,
    old: &Map<String, Value>,
    new: Map<String, Value>,
    scope: EditScope,
) {
    if scope == EditScope::ProjectPollIntervals {
        for prop in object.properties() {
            let remove = prop
                .name()
                .and_then(|name| name.decoded_value().ok())
                .is_some_and(|key| !new.contains_key(&key));
            if remove {
                prop.remove();
            }
        }
    }

    for (key, value) in new {
        let previous = old.get(&key);
        if previous == Some(&value) {
            continue;
        }

        // serde_json uses the last occurrence when a document has duplicate keys.
        let prop = properties_named(object, &key).last();
        match (prop, previous, value) {
            (Some(prop), Some(Value::Object(old)), Value::Object(new)) => {
                if let Some(child) = prop.value().and_then(|node| node.as_object()) {
                    let next_scope = match (scope, key.as_str()) {
                        (EditScope::Root, "github") => EditScope::Github,
                        (EditScope::Github, "project_poll_intervals") => {
                            EditScope::ProjectPollIntervals
                        }
                        _ => EditScope::Other,
                    };
                    edit_object(&child, old, new, next_scope);
                }
            }
            (Some(prop), _, value) => prop.set_value(cst_value(value)),
            (None, _, value) => {
                object.append(&key, cst_value(value));
            }
        }
    }
}

fn properties_named<'a>(
    object: &CstObject,
    key: &'a str,
) -> impl Iterator<Item = CstObjectProp> + 'a {
    object.properties().into_iter().filter(move |prop| {
        prop.name()
            .and_then(|name| name.decoded_value().ok())
            .as_deref()
            == Some(key)
    })
}

fn cst_value(value: Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(value) => CstInputValue::Bool(value),
        Value::Number(value) => CstInputValue::Number(value.to_string()),
        Value::String(value) => CstInputValue::String(value),
        Value::Array(values) => CstInputValue::Array(values.into_iter().map(cst_value).collect()),
        Value::Object(values) => CstInputValue::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, cst_value(value)))
                .collect(),
        ),
    }
}

fn back_up(path: &Path, bytes: &[u8], mut timestamp: i64) -> std::io::Result<String> {
    let parent = path.parent().expect("settings directory");
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    // A second recovery in the same second also gets its own backup.
    loop {
        let date = DateTime::<Utc>::from_timestamp(timestamp, 0)
            .ok_or_else(|| std::io::Error::other("invalid timestamp for settings backup"))?;
        let name = format!("{SETTINGS_FILE}.bak-{}", date.format("%Y%m%dT%H%M%SZ"));
        match temp.persist_noclobber(parent.join(&name)) {
            Ok(_) => return Ok(name),
            Err(err) if err.error.kind() == ErrorKind::AlreadyExists => {
                temp = err.file;
                timestamp += 1;
            }
            Err(err) => return Err(err.error),
        }
    }
}

pub(super) fn write_template(path: &Path, settings: &AppSettings) -> Result<(), AppError> {
    write_atomic(path, render_template(settings)?.as_bytes())
}

fn render_template(settings: &AppSettings) -> Result<String, AppError> {
    let json = serde_json::to_string_pretty(settings).map_err(encode_error)?;
    let mut text = String::from(
        "// nod settings. Comments and trailing commas are allowed.\n\
         // Changes made in the Settings and Shortcuts dialogs keep your comments.\n",
    );
    for line in json.lines() {
        let comment = line.trim_start().split_once(':').and_then(|(key, _)| match key {
            "\"protected_branches\"" => Some("Branch patterns protected from Clean up. * matches any text, including /. The default branch, main, master and develop are always protected."),
            "\"layout\"" => Some("Panel placement: position is left, right, top or bottom; slot is 1..4 for left/right and 1..2 for top/bottom."),
            "\"github\"" => Some("GitHub pull requests and CI status from the GitHub CLI (gh)."),
            "\"poll_interval_minutes\"" => Some("Auto-polling interval in minutes while CI is pending (default 3, 0 to disable, max 60)."),
            "\"project_poll_intervals\"" => Some("Per-project CI polling interval overrides in minutes (keyed by normalized root_dir)."),
            "\"shortcuts\"" => Some("Keyboard shortcuts: modifiers (Ctrl, Alt, Shift, Meta, Mod = Ctrl or Cmd) + KeyboardEvent.code."),
            "\"send_to_terminal\"" => Some("Shortcut for sending the selected line location to the terminal."),
            "\"save\"" => Some("Shortcut for saving the current edited file (default Mod+KeyS = Ctrl+S / Cmd+S)."),
            "\"send_template\"" => Some("Terminal paste format: {path} is required; {start}, {end}, {lines} and {at} are optional."),
            "\"auto_resume_ai\"" => Some("Automatically run the AI CLI resume command when restoring previous terminal tabs."),
            "\"remember_layout\"" => Some("Remember open panels, splits, dock sizes, and terminal tabs across restarts."),
            "\"lsp\"" => Some("Language Server Protocol support. Built-in servers can be installed from the LSP dialog; custom servers can be added under servers."),
            "\"edit_history\"" => Some("Records manual edits saved in nod into <worktree>/.nod/edits/ for AI coding context."),
            _ => None,
        });
        if let Some(comment) = comment {
            text.push_str(&line[..line.len() - line.trim_start().len()]);
            text.push_str("// ");
            text.push_str(comment);
            text.push('\n');
        }
        text.push_str(line);
        text.push('\n');
    }
    Ok(text)
}

fn encode_error(err: serde_json::Error) -> AppError {
    AppError::Io(format!("could not encode {SETTINGS_FILE}: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    use nod_core::features::settings::service::SettingsService;
    use serde_json::json;

    #[test]
    fn cleanup_patterns_are_read_leniently_and_sanitized_without_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(SettingsRepo::with_base_dir(dir.path()));
        let service = SettingsService::new(repo.clone());
        for document in [
            "{}",
            r#"{"worktree_cleanup":{"protected_branches":"release/*"}}"#,
            r#"{"worktree_cleanup":false}"#,
        ] {
            fs::write(&repo.file, document).unwrap();
            assert!(service
                .load()
                .unwrap()
                .worktree_cleanup
                .protected_branches
                .is_empty());
            assert_eq!(fs::read_to_string(&repo.file).unwrap(), document);
            assert_eq!(service.recovery_backup().unwrap(), None);
        }

        let max_bytes = "é".repeat(128);
        let mut patterns = vec![
            json!(""),
            json!("é".repeat(129)),
            json!("invalid\npattern"),
            json!(false),
            json!(null),
            json!({"not": "a string"}),
            json!(max_bytes),
            json!("release/*"),
            json!("release/*"),
        ];
        patterns.extend((0..70).map(|i| json!(format!("topic/{i}"))));
        let document = json!({"worktree_cleanup": {"protected_branches": patterns}}).to_string();
        fs::write(&repo.file, &document).unwrap();
        let mut expected = vec![max_bytes, "release/*".into()];
        expected.extend((0..62).map(|i| format!("topic/{i}")));
        assert_eq!(
            service.load().unwrap().worktree_cleanup.protected_branches,
            expected
        );
        assert_eq!(fs::read_to_string(&repo.file).unwrap(), document);
        assert_eq!(service.recovery_backup().unwrap(), None);
    }

    #[test]
    fn default_template_documents_cleanup_patterns() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SettingsRepo::with_base_dir(dir.path());
        repo.load().unwrap();
        let template = fs::read_to_string(&repo.file).unwrap();
        assert!(template
            .contains("\"worktree_cleanup\": {\n    // Branch patterns protected from Clean up."));
        assert!(template.contains("* matches any text, including /."));
        assert!(
            template.contains("The default branch, main, master and develop are always protected.")
        );
        assert_eq!(
            parse(&template).unwrap()["worktree_cleanup"]["protected_branches"],
            json!([])
        );
    }

    #[test]
    fn saving_layout_preserves_cleanup_patterns_and_their_comment() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(SettingsRepo::with_base_dir(dir.path()));
        let service = SettingsService::new(repo.clone());
        fs::write(
            &repo.file,
            r#"{
  "worktree_cleanup": {
    // Keep release branches.
    "protected_branches": ["release/*", "hotfix-*"],
  },
}
"#,
        )
        .unwrap();
        let mut layout = AppSettings::default().layout;
        layout.docks.left.size = 271;
        let changes = serde_json::from_value(json!({"layout": layout})).unwrap();
        let saved = service.update(changes).unwrap();
        assert_eq!(saved.layout.docks.left.size, 271);
        assert_eq!(
            saved.worktree_cleanup.protected_branches,
            ["release/*", "hotfix-*"]
        );

        let mut full = service.load().unwrap();
        full.layout.docks.left.size = 278;
        let full = serde_json::from_value(serde_json::to_value(full).unwrap()).unwrap();
        service.save(full).unwrap();
        let loaded = service.load().unwrap();
        assert_eq!(loaded.layout.docks.left.size, 278);
        assert_eq!(loaded.worktree_cleanup, saved.worktree_cleanup);
        assert!(fs::read_to_string(&repo.file)
            .unwrap()
            .contains("// Keep release branches."));
    }

    const SETTINGS: &str = r#"// Keep the header
{
  "shortcuts": {
    /* Keep both binding comments */
    "back" : "Alt+ArrowLeft", // back
    "forward": "Alt+ArrowRight",
    "send_to_terminal": "Mod+Shift+KeyL",
    "save": "Mod+KeyS",
    "custom": [1, 2,],
  },
  "unknown": {"answer": 42},
  "version": 1,
  "github": {"enabled": true},
}
"#;

    #[test]
    fn saving_removes_the_legacy_worktree_panel_key_and_keeps_other_comments() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SettingsRepo::with_base_dir(dir.path());
        fs::write(
            &repo.file,
            r#"// Keep the header
{
  "layout": {"panels": {
    "project_files": {"position":"left"},
    "project_files": {"position":"right","slot":1,"visible":true},
    // Keep this panel comment
    "project_tree": {"extra": 42},
  }},
  "project_files": {"unknown_top_level_key": true},
}
"#,
        )
        .unwrap();

        let settings = repo.load().unwrap();
        assert_eq!(
            settings.layout.panels.worktree_files.position,
            nod_core::features::settings::model::DockPosition::Right
        );
        repo.save(&settings).unwrap();
        let saved = fs::read_to_string(&repo.file).unwrap();
        assert!(saved.contains("// Keep the header"));
        assert!(saved.contains("// Keep this panel comment"));
        let document = parse(&saved).unwrap();
        let panels = &document["layout"]["panels"];
        assert!(panels.get("project_files").is_none());
        assert_eq!(
            panels["worktree_files"],
            json!({"position":"right","slot":1,"visible":true})
        );
        assert_eq!(
            panels["project_tree"],
            json!({"position":"left","slot":2,"visible":false,"extra":42})
        );
        assert_eq!(document["project_files"]["unknown_top_level_key"], true);
        assert_eq!(repo.load().unwrap(), settings);
    }

    #[test]
    fn creates_a_commented_default_template_at_a_normalized_path() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SettingsRepo::with_base_dir(&dir.path().join("nod"));
        assert!(!repo.file.exists());
        assert_eq!(repo.load().unwrap(), AppSettings::default());
        let text = fs::read_to_string(&repo.file).unwrap();
        for comment in [
            "// nod settings.",
            "// Keyboard shortcuts:",
            "// Panel placement:",
            "// GitHub pull requests",
            "// Auto-polling interval",
            "// Per-project CI polling",
            "// Shortcut for sending",
            "// Terminal paste format:",
        ] {
            assert!(text.contains(comment), "missing {comment:?}");
        }
        let path = repo.settings_path().unwrap();
        assert!(Path::new(&path).is_absolute());
        assert!(!path.starts_with("//?/"));
        assert!(path.ends_with("/settings.jsonc"));
        assert_eq!(repo.load().unwrap(), AppSettings::default());
        assert_eq!(
            fs::read_dir(repo.file.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn changes_only_the_edited_value_and_appends_missing_properties() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SettingsRepo::with_base_dir(dir.path());
        // Start with all settings present, but use custom formatting, comments and extra keys.
        let defaults = serde_json::to_value(AppSettings::default()).unwrap();
        let github = serde_json::to_string(&defaults["github"]).unwrap();
        let layout = serde_json::to_string(&defaults["layout"]).unwrap();
        let terminal = serde_json::to_string(&defaults["terminal"]).unwrap();
        let cleanup = serde_json::to_string(&defaults["worktree_cleanup"]).unwrap();
        let lsp = serde_json::to_string(&defaults["lsp"]).unwrap();
        let edit_history = serde_json::to_string(&defaults["edit_history"]).unwrap();
        let original = SETTINGS
            .replace(
                "  \"github\": {\"enabled\": true},",
                &format!("  \"worktree_cleanup\": {cleanup},\n  \"lsp\": {lsp},\n  \"edit_history\": {edit_history},\n  \"github\": {github},"),
            )
            .replace(
                "  \"version\": 1,",
                &format!("  \"version\": 1,\n  \"layout\": {layout},\n  \"terminal\": {terminal},"),
            );
        fs::write(&repo.file, &original).unwrap();
        let mut settings = repo.load().unwrap();
        assert_eq!(settings, AppSettings::default());
        settings.shortcuts.back = "Ctrl+Shift+KeyA".into();
        repo.save(&settings).unwrap();
        let edited = original.replace("Alt+ArrowLeft", "Ctrl+Shift+KeyA");
        assert_eq!(fs::read_to_string(&repo.file).unwrap(), edited);

        let partial = edited.replace("    \"forward\": \"Alt+ArrowRight\",\n", "");
        let partial = partial.replace(&format!("  \"layout\": {layout},\n"), "");
        let partial = partial.replace(&format!("  \"terminal\": {terminal},\n"), "");
        fs::write(&repo.file, &partial).unwrap();
        repo.save(&settings).unwrap();
        let updated = fs::read_to_string(&repo.file).unwrap();
        assert!(updated.contains("    \"custom\": [1, 2,],\n    \"forward\": \"Alt+ArrowRight\","));
        assert!(updated.contains(&format!("  \"github\": {github},\n  \"layout\": {{")));
        assert!(updated.contains(
            "  \"terminal\": {\n    \"auto_resume_ai\": false,\n    \"send_template\": \"{path}:{lines}{at} \","
        ));
        assert_eq!(repo.load().unwrap(), settings);
    }

    #[test]
    fn reads_and_edits_utf8_with_bom_without_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SettingsRepo::with_base_dir(dir.path());
        let original = SETTINGS.replace("Alt+ArrowLeft", "Ctrl+KeyJ");
        fs::write(&repo.file, format!("\u{feff}{original}")).unwrap();

        let mut settings = repo.load().unwrap();
        assert_eq!(settings.shortcuts.back, "Ctrl+KeyJ");
        assert!(repo.recovery_backup().unwrap().is_none());

        settings.shortcuts.back = "Alt+KeyK".into();
        repo.save(&settings).unwrap();
        let updated = fs::read_to_string(&repo.file).unwrap();
        assert!(updated.starts_with("// Keep the header\n"));
        assert!(updated.contains("\"back\" : \"Alt+KeyK\", // back"));
        assert_eq!(repo.load().unwrap(), settings);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn backs_up_corruption_byte_for_byte_and_reports_the_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SettingsRepo::with_base_dir(dir.path());
        let mut backups = Vec::new();
        for corrupt in [
            b"// keep\n{invalid".as_slice(),
            b"{\"version\":1 \"github\":{}}",
        ] {
            fs::write(&repo.file, corrupt).unwrap();
            assert_eq!(repo.load().unwrap(), AppSettings::default());
            let backup = repo.recovery_backup().unwrap().unwrap();
            let timestamp = backup.strip_prefix("settings.jsonc.bak-").unwrap();
            assert!(chrono::NaiveDateTime::parse_from_str(timestamp, "%Y%m%dT%H%M%SZ").is_ok());
            assert_eq!(repo.load().unwrap(), AppSettings::default());
            assert_eq!(
                repo.recovery_backup().unwrap().as_deref(),
                Some(backup.as_str())
            );
            backups.push((backup, corrupt));
        }
        for (name, original) in backups {
            assert_eq!(fs::read(dir.path().join(name)).unwrap(), original);
        }
    }

    #[test]
    fn keeps_the_recovery_notice_until_an_external_valid_edit_is_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SettingsRepo::with_base_dir(dir.path()));
        let service = SettingsService::new(store.clone());
        fs::write(&store.file, "{invalid").unwrap();

        assert_eq!(service.load().unwrap(), AppSettings::default());
        let backup = service.recovery_backup().unwrap().unwrap();
        let changes = serde_json::from_value(json!({
            "shortcuts": { "back": "Ctrl+KeyJ" }
        }))
        .unwrap();
        let updated = service.update(changes).unwrap();
        assert_eq!(updated.shortcuts.back, "Ctrl+KeyJ");
        assert_eq!(service.recovery_backup().unwrap().as_ref(), Some(&backup));
        assert_eq!(
            service.settings_path().unwrap(),
            store.settings_path().unwrap()
        );
        assert_eq!(service.recovery_backup().unwrap().as_ref(), Some(&backup));
        assert_eq!(service.load().unwrap(), updated);
        assert_eq!(service.recovery_backup().unwrap().as_ref(), Some(&backup));

        let saved = fs::read_to_string(&store.file).unwrap();
        fs::write(&store.file, format!("// Edited externally\n{saved}")).unwrap();
        assert_eq!(service.load().unwrap(), updated);
        assert!(service.recovery_backup().unwrap().is_none());
        assert_eq!(fs::read(dir.path().join(backup)).unwrap(), b"{invalid");
    }

    #[test]
    fn never_overwrites_a_backup_for_the_same_timestamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        let first = back_up(&path, b"first", 1_700_000_000).unwrap();
        let second = back_up(&path, b"second", 1_700_000_000).unwrap();
        assert_eq!(first, "settings.jsonc.bak-20231114T221320Z");
        assert_ne!(first, second);
        assert_eq!(fs::read(dir.path().join(first)).unwrap(), b"first");
        assert_eq!(fs::read(dir.path().join(second)).unwrap(), b"second");
    }

    #[test]
    fn concurrent_settings_and_shortcuts_saves_keep_both_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SettingsRepo::with_base_dir(dir.path()));
        let service = SettingsService::new(store.clone());
        let ready = Barrier::new(3);
        std::thread::scope(|scope| {
            for changes in [
                json!({ "github": { "enabled": false } }),
                json!({ "shortcuts": { "back": "Mod+ArrowLeft" } }),
            ] {
                let changes = serde_json::from_value(changes).unwrap();
                let ready = &ready;
                let service = &service;
                scope.spawn(move || {
                    ready.wait();
                    service.update(changes).unwrap();
                });
            }
            ready.wait();
        });
        let settings = service.load().unwrap();
        assert!(!settings.github.enabled);
        assert_eq!(settings.shortcuts.back, "Mod+ArrowLeft");
        assert!(fs::read_to_string(&store.file)
            .unwrap()
            .starts_with("// nod settings."));
    }

    #[test]
    fn deleting_project_poll_interval_removes_duplicate_keys_and_preserves_comments() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SettingsRepo::with_base_dir(dir.path()));
        let service = SettingsService::new(store.clone());
        fs::write(
            &store.file,
            r#"// Keep top comment
{
  "version": 1,
  "github": {
    // Keep github comment
    "enabled": true,
    "poll_interval_minutes": 4,
    "unknown_github_key": "keep",
    "project_poll_intervals": {
      "/srv/alpha": 1,
      // Keep interval comment
      "/srv/beta": 10,
      "/srv/alpha": 5
    }
  },
  "unknown_top": 99
}
"#,
        )
        .unwrap();

        let changes: nod_core::features::settings::model::SettingsChanges =
            serde_json::from_value(json!({
                "github": {
                    "project_poll_intervals": {
                        "/srv/alpha": null
                    }
                }
            }))
            .unwrap();
        let updated = service.update(changes).unwrap();
        assert_eq!(
            updated.github.project_poll_intervals,
            std::collections::BTreeMap::from([("/srv/beta".into(), 10)])
        );

        let saved = fs::read_to_string(&store.file).unwrap();
        assert!(saved.contains("// Keep top comment"));
        assert!(saved.contains("// Keep github comment"));
        assert!(saved.contains("// Keep interval comment"));
        assert!(!saved.contains("/srv/alpha"));
        let doc = parse(&saved).unwrap();
        assert_eq!(doc["github"]["unknown_github_key"], "keep");
        assert_eq!(doc["unknown_top"], 99);
        assert_eq!(
            doc["github"]["project_poll_intervals"],
            json!({"/srv/beta": 10})
        );
        assert_eq!(service.load().unwrap(), updated);
    }
}
