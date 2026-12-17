use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppSettings {
    pub version: u32,
    pub shortcuts: ShortcutSettings,
    pub terminal: TerminalSettings,
    pub layout: LayoutSettings,
    pub github: GithubSettings,
    pub worktree_cleanup: WorktreeCleanupSettings,
    pub lsp: LspSettings,
    pub edit_history: EditHistorySettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: 1,
            shortcuts: ShortcutSettings::default(),
            terminal: TerminalSettings::default(),
            layout: LayoutSettings::default(),
            github: GithubSettings::default(),
            worktree_cleanup: WorktreeCleanupSettings::default(),
            lsp: LspSettings::default(),
            edit_history: EditHistorySettings::default(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SettingsChanges {
    pub layout: Option<LayoutSettings>,
    pub github: Option<GithubChanges>,
    pub shortcuts: Option<ShortcutChanges>,
    pub terminal: Option<TerminalChanges>,
    pub lsp: Option<LspChanges>,
    pub edit_history: Option<EditHistoryChanges>,
}

#[derive(Debug, Deserialize)]
pub struct TerminalChanges {
    pub auto_resume_ai: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct LspChanges {
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct EditHistoryChanges {
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct GithubChanges {
    pub enabled: Option<bool>,
    pub poll_interval_minutes: Option<u32>,
    pub project_poll_intervals: Option<BTreeMap<String, Option<u32>>>,
}

#[derive(Debug, Deserialize)]
pub struct ShortcutChanges {
    pub back: Option<String>,
    pub forward: Option<String>,
    pub send_to_terminal: Option<String>,
    pub save: Option<String>,
}

impl SettingsChanges {
    pub(super) fn apply(self, mut settings: AppSettings) -> AppSettings {
        settings.layout = self.layout.unwrap_or(settings.layout);
        if let Some(github) = self.github {
            if let Some(enabled) = github.enabled {
                settings.github.enabled = enabled;
            }
            if let Some(minutes) = github.poll_interval_minutes {
                settings.github.poll_interval_minutes = minutes.min(MAX_POLL_INTERVAL_MINUTES);
            }
            if let Some(overrides) = github.project_poll_intervals {
                let mut intervals = BTreeMap::new();
                for (raw_key, minutes) in
                    std::mem::take(&mut settings.github.project_poll_intervals)
                {
                    if let Some(key) = normalize_project_key(&raw_key) {
                        intervals.insert(key, minutes.min(MAX_POLL_INTERVAL_MINUTES));
                    }
                }
                for (raw_key, change) in overrides {
                    if let Some(key) = normalize_project_key(&raw_key) {
                        match change {
                            Some(minutes) => {
                                intervals.insert(key, minutes.min(MAX_POLL_INTERVAL_MINUTES));
                            }
                            None => {
                                intervals.remove(&key);
                            }
                        }
                    }
                }
                settings.github.project_poll_intervals = intervals;
            }
        }
        if let Some(shortcuts) = self.shortcuts {
            settings.shortcuts.back = shortcuts.back.unwrap_or(settings.shortcuts.back);
            settings.shortcuts.forward = shortcuts.forward.unwrap_or(settings.shortcuts.forward);
            settings.shortcuts.send_to_terminal = shortcuts
                .send_to_terminal
                .unwrap_or(settings.shortcuts.send_to_terminal);
            settings.shortcuts.save = shortcuts.save.unwrap_or(settings.shortcuts.save);
        }
        if let Some(terminal) = self.terminal {
            if let Some(auto_resume_ai) = terminal.auto_resume_ai {
                settings.terminal.auto_resume_ai = auto_resume_ai;
            }
        }
        if let Some(lsp) = self.lsp {
            if let Some(enabled) = lsp.enabled {
                settings.lsp.enabled = enabled;
            }
        }
        if let Some(edit_history) = self.edit_history {
            if let Some(enabled) = edit_history.enabled {
                settings.edit_history.enabled = enabled;
            }
        }
        settings
    }
}

impl<'de> Deserialize<'de> for AppSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Document {
            version: u32,
            layout: LayoutSettings,
        }

        // Fill missing nested fields with the defaults for their specific dock or panel.
        fn fill_defaults(input: &mut Map<String, Value>, defaults: Map<String, Value>) {
            for (key, default) in defaults {
                match input.entry(key) {
                    serde_json::map::Entry::Vacant(entry) => {
                        entry.insert(default);
                    }
                    serde_json::map::Entry::Occupied(mut entry) => {
                        if let (Some(object), Value::Object(defaults)) =
                            (entry.get_mut().as_object_mut(), default)
                        {
                            fill_defaults(object, defaults);
                        }
                    }
                }
            }
        }

        let mut input = Map::deserialize(deserializer)?;
        if let Some(panels) = input
            .get_mut("layout")
            .and_then(|layout| layout.get_mut("panels"))
            .and_then(Value::as_object_mut)
        {
            if let Some(legacy) = panels.remove("project_files") {
                panels.entry("worktree_files").or_insert(legacy);
            }
        }
        let defaults = serde_json::to_value(Self::default()).map_err(serde::de::Error::custom)?;
        if let Value::Object(defaults) = defaults {
            fill_defaults(&mut input, defaults);
        }
        let shortcuts = input.remove("shortcuts").unwrap_or_default();
        let terminal = input.remove("terminal").unwrap_or_default();
        let github = input.remove("github").unwrap_or_default();
        let worktree_cleanup = input.remove("worktree_cleanup").unwrap_or_default();
        let lsp = input.remove("lsp").unwrap_or_default();
        let edit_history = input.remove("edit_history").unwrap_or_default();
        let protected_branches = worktree_cleanup
            .get("protected_branches")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let defaults = ShortcutSettings::default();
        let binding = |name, default| match shortcuts.get(name) {
            Some(Value::String(value)) => value.clone(),
            _ => default,
        };
        let doc: Document =
            serde_json::from_value(Value::Object(input)).map_err(serde::de::Error::custom)?;
        Ok(Self {
            version: doc.version,
            layout: doc.layout,
            github: parse_github_settings(github),
            worktree_cleanup: WorktreeCleanupSettings { protected_branches },
            lsp: parse_lsp_settings(lsp),
            edit_history: parse_edit_history_settings(edit_history),
            terminal: TerminalSettings {
                send_template: terminal
                    .get("send_template")
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_SEND_TEMPLATE)
                    .into(),
                auto_resume_ai: terminal
                    .get("auto_resume_ai")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
            shortcuts: ShortcutSettings {
                back: binding("back", defaults.back),
                forward: binding("forward", defaults.forward),
                send_to_terminal: binding("send_to_terminal", defaults.send_to_terminal),
                save: binding("save", defaults.save),
            },
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WorktreeCleanupSettings {
    pub protected_branches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomLspServerConfig {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LspSettings {
    pub enabled: bool,
    pub servers: BTreeMap<String, CustomLspServerConfig>,
}

impl Default for LspSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            servers: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EditHistorySettings {
    pub enabled: bool,
}

impl Default for EditHistorySettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

fn parse_lsp_settings(value: Value) -> LspSettings {
    let defaults = LspSettings::default();
    let Value::Object(obj) = value else {
        return defaults;
    };
    let enabled = obj
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(defaults.enabled);
    let mut servers = BTreeMap::new();
    if let Some(Value::Object(entries)) = obj.get("servers") {
        for (id, raw) in entries {
            if let Ok(cfg) = serde_json::from_value::<CustomLspServerConfig>(raw.clone()) {
                let command = cfg.command.trim();
                if !id.trim().is_empty()
                    && !command.is_empty()
                    && !command.chars().any(char::is_control)
                {
                    servers.insert(
                        id.trim().to_owned(),
                        CustomLspServerConfig {
                            command: command.to_owned(),
                            args: cfg
                                .args
                                .into_iter()
                                .filter(|a| !a.chars().any(char::is_control))
                                .collect(),
                            languages: cfg
                                .languages
                                .into_iter()
                                .map(|l| l.trim().to_ascii_lowercase())
                                .filter(|l| !l.is_empty())
                                .collect(),
                        },
                    );
                }
            }
        }
    }
    LspSettings { enabled, servers }
}

fn parse_edit_history_settings(value: Value) -> EditHistorySettings {
    let defaults = EditHistorySettings::default();
    let Value::Object(obj) = value else {
        return defaults;
    };
    EditHistorySettings {
        enabled: obj
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.enabled),
    }
}

const DEFAULT_SEND_TEMPLATE: &str = "{path}:{lines}{at} ";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TerminalSettings {
    pub send_template: String,
    pub auto_resume_ai: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            send_template: DEFAULT_SEND_TEMPLATE.into(),
            auto_resume_ai: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShortcutSettings {
    pub back: String,
    pub forward: String,
    pub send_to_terminal: String,
    pub save: String,
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            back: "Alt+ArrowLeft".into(),
            forward: "Alt+ArrowRight".into(),
            send_to_terminal: "Mod+Shift+KeyL".into(),
            save: "Mod+KeyS".into(),
        }
    }
}

fn valid_shortcut(value: &str) -> bool {
    fn modifier(value: &str) -> Option<usize> {
        ["Ctrl", "Alt", "Shift", "Meta", "Mod"]
            .iter()
            .position(|&name| name == value)
    }

    if value.len() > 64 {
        return false;
    }
    let mut parts = value.rsplit('+');
    let key = parts.next().unwrap_or_default();
    if !(1..=32).contains(&key.len())
        || !key.bytes().all(|byte| byte.is_ascii_alphanumeric())
        || modifier(key).is_some()
    {
        return false;
    }
    let mut seen = [false; 5];
    parts.all(|part| modifier(part).is_some_and(|index| !std::mem::replace(&mut seen[index], true)))
}

const DEFAULT_POLL_INTERVAL_MINUTES: u32 = 3;
const MAX_POLL_INTERVAL_MINUTES: u32 = 60;
const MAX_PROJECT_KEY_BYTES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GithubSettings {
    pub enabled: bool,
    pub poll_interval_minutes: u32,
    pub project_poll_intervals: BTreeMap<String, u32>,
}

impl Default for GithubSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            poll_interval_minutes: DEFAULT_POLL_INTERVAL_MINUTES,
            project_poll_intervals: BTreeMap::new(),
        }
    }
}

impl GithubSettings {
    pub fn effective_poll_interval_minutes(&self, root_dir: &str) -> u32 {
        let default_minutes = self.poll_interval_minutes.min(MAX_POLL_INTERVAL_MINUTES);
        let Some(normalized) = normalize_project_key(root_dir) else {
            return default_minutes;
        };
        if let Some(&minutes) = self.project_poll_intervals.get(&normalized) {
            return minutes.min(MAX_POLL_INTERVAL_MINUTES);
        }
        self.project_poll_intervals
            .iter()
            .find(|(key, _)| normalize_project_key(key).as_deref() == Some(normalized.as_str()))
            .map_or(default_minutes, |(_, &minutes)| {
                minutes.min(MAX_POLL_INTERVAL_MINUTES)
            })
    }
}

impl<'de> Deserialize<'de> for GithubSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(parse_github_settings(value))
    }
}

fn parse_poll_interval(value: &Value) -> Option<u32> {
    let Value::Number(number) = value else {
        return None;
    };
    if let Some(v) = number.as_i64() {
        Some(v.clamp(0, MAX_POLL_INTERVAL_MINUTES as i64) as u32)
    } else {
        number
            .as_u64()
            .map(|v| v.min(MAX_POLL_INTERVAL_MINUTES as u64) as u32)
    }
}

fn parse_github_settings(value: Value) -> GithubSettings {
    let defaults = GithubSettings::default();
    let Value::Object(obj) = value else {
        return defaults;
    };
    let enabled = obj
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(defaults.enabled);
    let poll_interval_minutes = obj
        .get("poll_interval_minutes")
        .and_then(parse_poll_interval)
        .unwrap_or(defaults.poll_interval_minutes);
    let mut project_poll_intervals = BTreeMap::new();
    if let Some(Value::Object(entries)) = obj.get("project_poll_intervals") {
        for (raw_key, raw_value) in entries {
            if let (Some(key), Some(minutes)) = (
                normalize_project_key(raw_key),
                parse_poll_interval(raw_value),
            ) {
                project_poll_intervals.insert(key, minutes);
            }
        }
    }
    GithubSettings {
        enabled,
        poll_interval_minutes,
        project_poll_intervals,
    }
}

fn normalize_project_key(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > MAX_PROJECT_KEY_BYTES || raw.chars().any(char::is_control) {
        return None;
    }
    let mut s = raw.replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_lowercase() && bytes[1] == b':' {
        let mut upper = s[..1].to_ascii_uppercase();
        upper.push_str(&s[1..]);
        s = upper;
    }
    while s.len() > 1 && s.ends_with('/') && !is_drive_root(&s) {
        s.pop();
    }
    if s.is_empty() || s.len() > MAX_PROJECT_KEY_BYTES {
        return None;
    }
    Some(s)
}

fn is_drive_root(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/'
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutSettings {
    pub project_bar: ProjectBarLayout,
    pub docks: DocksSettings,
    pub panels: PanelsSettings,
    #[serde(default = "default_true")]
    pub viewer_visible: bool,
    #[serde(default = "default_true")]
    pub remember_layout: bool,
}

impl Default for LayoutSettings {
    fn default() -> Self {
        Self {
            project_bar: ProjectBarLayout::default(),
            docks: DocksSettings::default(),
            panels: PanelsSettings::default(),
            viewer_visible: true,
            remember_layout: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocksSettings {
    pub left: DockSize,
    pub right: DockSize,
    pub top: DockSize,
    pub bottom: DockSize,
}

impl Default for DocksSettings {
    fn default() -> Self {
        Self {
            left: DockSize { size: 300 },
            right: DockSize { size: 300 },
            top: DockSize { size: 240 },
            bottom: DockSize { size: 260 },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockSize {
    pub size: i64,
}

const MIN_HORIZONTAL_DOCK_SIZE: i64 = 120;
const MIN_VERTICAL_DOCK_SIZE: i64 = 80;
const MAX_DOCK_SIZE: i64 = 10_000;
const MAX_SIDE_SLOTS: u8 = 4;
const MAX_EDGE_SLOTS: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelsSettings {
    pub projects: PanelLayout,
    pub diff_files: PanelLayout,
    pub worktree_files: PanelLayout,
    pub terminal: PanelLayout,
    pub pull_requests: PanelLayout,
    pub project_tree: PanelLayout,
    pub debug_console: PanelLayout,
    pub panel_manager: PanelLayout,
}

impl Default for PanelsSettings {
    fn default() -> Self {
        use DockPosition::{Bottom, Left, Right};
        Self {
            projects: PanelLayout {
                position: Left,
                slot: 1,
                visible: true,
            },
            diff_files: PanelLayout {
                position: Left,
                slot: 2,
                visible: true,
            },
            worktree_files: PanelLayout {
                position: Left,
                slot: 2,
                visible: false,
            },
            project_tree: PanelLayout {
                position: Left,
                slot: 2,
                visible: false,
            },
            terminal: PanelLayout {
                position: Bottom,
                slot: 1,
                visible: false,
            },
            pull_requests: PanelLayout {
                position: Left,
                slot: 1,
                visible: false,
            },
            debug_console: PanelLayout {
                position: Bottom,
                slot: 2,
                visible: false,
            },
            panel_manager: PanelLayout {
                position: Right,
                slot: 1,
                visible: false,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelLayout {
    pub position: DockPosition,
    #[serde(deserialize_with = "deserialize_slot")]
    pub slot: u8,
    pub visible: bool,
}

fn deserialize_slot<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    Ok(i64::deserialize(deserializer)?.clamp(1, i64::from(MAX_SIDE_SLOTS)) as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    Left,
    Right,
    Top,
    Bottom,
}

impl DockPosition {
    pub fn max_slot(self) -> u8 {
        match self {
            Self::Left | Self::Right => MAX_SIDE_SLOTS,
            Self::Top | Self::Bottom => MAX_EDGE_SLOTS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectBarPosition {
    Top,
    Bottom,
    Left,
    Right,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectBarLayout {
    pub position: ProjectBarPosition,
    pub size: i64,
}

impl Default for ProjectBarLayout {
    fn default() -> Self {
        Self {
            position: ProjectBarPosition::Top,
            size: 44,
        }
    }
}

impl AppSettings {
    pub fn sanitized(mut self) -> Self {
        let template = &mut self.terminal.send_template;
        if !template.contains("{path}")
            || template.chars().count() > 200
            || template.chars().any(char::is_control)
        {
            *template = DEFAULT_SEND_TEMPLATE.into();
        }

        let defaults = ShortcutSettings::default();
        for (binding, default) in [
            (&mut self.shortcuts.back, defaults.back),
            (&mut self.shortcuts.forward, defaults.forward),
            (
                &mut self.shortcuts.send_to_terminal,
                defaults.send_to_terminal,
            ),
            (&mut self.shortcuts.save, defaults.save),
        ] {
            if !valid_shortcut(binding) {
                *binding = default;
            }
        }

        self.github.poll_interval_minutes = self
            .github
            .poll_interval_minutes
            .min(MAX_POLL_INTERVAL_MINUTES);
        let mut normalized_intervals = BTreeMap::new();
        for (raw_key, minutes) in std::mem::take(&mut self.github.project_poll_intervals) {
            if let Some(key) = normalize_project_key(&raw_key) {
                normalized_intervals.insert(key, minutes.min(MAX_POLL_INTERVAL_MINUTES));
            }
        }
        self.github.project_poll_intervals = normalized_intervals;

        let patterns = &mut self.worktree_cleanup.protected_branches;
        let mut seen = std::collections::HashSet::new();
        patterns.retain(|pattern| {
            seen.len() < 64
                && !pattern.is_empty()
                && pattern.len() <= 256
                && !pattern.chars().any(char::is_control)
                && seen.insert(pattern.clone())
        });

        let layout = &mut self.layout;
        for dock in [&mut layout.docks.left, &mut layout.docks.right] {
            dock.size = dock.size.clamp(MIN_HORIZONTAL_DOCK_SIZE, MAX_DOCK_SIZE);
        }
        for dock in [&mut layout.docks.top, &mut layout.docks.bottom] {
            dock.size = dock.size.clamp(MIN_VERTICAL_DOCK_SIZE, MAX_DOCK_SIZE);
        }
        layout.project_bar.size = layout.project_bar.size.clamp(28, 320);

        let panels = &mut layout.panels;
        let mut occupied = std::collections::HashSet::new();
        for panel in [
            &mut panels.projects,
            &mut panels.diff_files,
            &mut panels.worktree_files,
            &mut panels.terminal,
            &mut panels.pull_requests,
            &mut panels.project_tree,
            &mut panels.debug_console,
            &mut panels.panel_manager,
        ] {
            panel.slot = panel.slot.clamp(1, panel.position.max_slot());
            panel.visible = panel.visible && occupied.insert((panel.position, panel.slot));
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_panel_uses_legacy_values_only_when_the_new_key_is_absent() {
        let legacy = serde_json::json!({"position": "right", "slot": 1, "visible": true});
        let settings: AppSettings = serde_json::from_value(serde_json::json!({
            "layout": {"panels": {"project_files": legacy, "project_tree": {"position": "top"}}}
        }))
        .unwrap();
        let panels = &settings.layout.panels;
        assert_eq!(
            panels.worktree_files,
            PanelLayout {
                position: DockPosition::Right,
                slot: 1,
                visible: true,
            }
        );
        assert_eq!(
            panels.project_tree,
            PanelLayout {
                position: DockPosition::Top,
                slot: 2,
                visible: false,
            }
        );

        let settings: AppSettings = serde_json::from_value(serde_json::json!({
            "layout": {"panels": {"project_files": legacy, "worktree_files": {"slot": 1}}}
        }))
        .unwrap();
        let panels = settings.layout.panels;
        assert_eq!(
            panels.worktree_files,
            PanelLayout {
                position: DockPosition::Left,
                slot: 1,
                visible: false,
            }
        );
        assert_eq!(
            panels.project_tree,
            PanelLayout {
                position: DockPosition::Left,
                slot: 2,
                visible: false,
            }
        );
    }

    #[test]
    fn project_tree_yields_to_every_earlier_panel_in_a_shared_slot() {
        let names = [
            "projects",
            "diff_files",
            "worktree_files",
            "terminal",
            "pull_requests",
            "project_tree",
        ];
        for first_visible in 0..names.len() {
            let panels: Map<String, Value> = names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    (
                        (*name).to_string(),
                        serde_json::json!({
                            "position": "right", "slot": 2, "visible": index >= first_visible,
                        }),
                    )
                })
                .collect();
            let settings: AppSettings = serde_json::from_value(serde_json::json!({
                "layout": {"panels": panels}
            }))
            .unwrap();
            let normalized = serde_json::to_value(settings.sanitized().layout.panels).unwrap();
            for (index, name) in names.iter().enumerate() {
                assert_eq!(
                    normalized[name]["visible"],
                    index == first_visible,
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn terminal_template_defaults_for_missing_and_invalid_values() {
        let default = "{path}:{lines}{at} ";
        assert_eq!(AppSettings::default().terminal.send_template, default);
        for value in [
            serde_json::json!({}),
            serde_json::json!({"terminal": {}}),
            serde_json::json!({"terminal": {"send_template": false}}),
            serde_json::json!({"terminal": {"send_template": "{lines}"}}),
            serde_json::json!({"terminal": {"send_template": format!("{{path}}{}", "あ".repeat(195))}}),
            serde_json::json!({"terminal": {"send_template": "{path}\n"}}),
            serde_json::json!({"terminal": {"send_template": "{path}\u{009f}"}}),
        ] {
            let settings: AppSettings = serde_json::from_value(value).unwrap();
            assert_eq!(settings.sanitized().terminal.send_template, default);
        }
        for template in [
            "@{path}#L{start}-{end} ".into(),
            format!("{{path}}{}", "あ".repeat(194)),
        ] {
            let settings: AppSettings = serde_json::from_value(serde_json::json!({
                "terminal": {"send_template": template}
            }))
            .unwrap();
            assert_eq!(settings.sanitized().terminal.send_template, template);
        }
    }

    #[test]
    fn shortcut_defaults_and_invalid_bindings_are_independent() {
        let defaults = AppSettings::default().shortcuts;
        assert_eq!(defaults.back, "Alt+ArrowLeft");
        assert_eq!(defaults.forward, "Alt+ArrowRight");
        assert_eq!(defaults.send_to_terminal, "Mod+Shift+KeyL");
        for invalid in [
            "Super+KeyA",
            "Ctrl+Ctrl+KeyA",
            "Ctrl+Alt",
            "Ctrl+/",
            "Ctrl+;",
            "Ctrl+Key A",
            "Ctrl+",
            "Ctrl++KeyA",
            "é",
            &"A".repeat(33),
            &"A".repeat(65),
        ] {
            let settings: AppSettings = serde_json::from_value(serde_json::json!({
                "shortcuts": {"back": invalid, "send_to_terminal": "Shift+Minus"}
            }))
            .unwrap();
            let shortcuts = settings.sanitized().shortcuts;
            assert_eq!(shortcuts.back, defaults.back, "{invalid:?}");
            assert_eq!(shortcuts.forward, defaults.forward);
            assert_eq!(shortcuts.send_to_terminal, "Shift+Minus");
        }
        let settings = serde_json::from_str::<AppSettings>(
            r#"{"shortcuts":{"back":"Meta+Digit1","forward":null,"send_to_terminal":"KeyL"}}"#,
        )
        .unwrap();
        assert_eq!(
            settings.sanitized().shortcuts,
            ShortcutSettings {
                back: "Meta+Digit1".into(),
                forward: defaults.forward,
                send_to_terminal: "KeyL".into(),
                save: defaults.save,
            }
        );
    }

    #[test]
    fn defaults_and_nested_missing_fields() {
        let defaults = AppSettings::default();
        assert_eq!(serde_json::from_str::<AppSettings>("{}").unwrap(), defaults);
        assert_eq!(defaults.version, 1);
        assert_eq!(defaults.layout.docks.top.size, 240);
        assert_eq!(defaults.layout.docks.bottom.size, 260);
        assert_eq!(defaults.layout.project_bar.size, 44);
        let partial: AppSettings = serde_json::from_str(
            r#"{
            "layout": {
                "docks":{"top":{},"bottom":{"size":410}},
                "panels":{"terminal":{"visible":true},"diff_files":{}},
                "unknown":"ignored"
            }
        }"#,
        )
        .unwrap();
        let mut expected = defaults;
        expected.layout.docks.bottom.size = 410;
        expected.layout.panels.terminal.visible = true;
        assert_eq!(partial, expected);
        assert_eq!(
            partial.layout.panels.terminal.position,
            DockPosition::Bottom
        );
        assert_eq!(partial.layout.panels.diff_files.slot, 2);
    }

    #[test]
    fn github_defaults_are_filled_for_old_and_partial_settings() {
        let old: AppSettings = serde_json::from_str(
            r#"{"version":1,"layout":{"panels":{"projects":{"visible":false}}}}"#,
        )
        .unwrap();
        assert!(old.github.enabled);
        assert_eq!(
            old.layout.panels.pull_requests,
            PanelLayout {
                position: DockPosition::Left,
                slot: 1,
                visible: false,
            }
        );
        let partial: AppSettings = serde_json::from_str(
            r#"{"github":{},"layout":{"panels":{"pull_requests":{"visible":true}}}}"#,
        )
        .unwrap();
        assert!(partial.github.enabled);
        assert!(partial.layout.panels.pull_requests.visible);
        assert!(!partial.sanitized().layout.panels.pull_requests.visible);
        let terminal_wins: AppSettings = serde_json::from_str(r#"{"github":{"enabled":false},"layout":{"panels":{"terminal":{"visible":true},"pull_requests":{"position":"bottom","visible":true}}}}"#).unwrap();
        let normalized = terminal_wins.sanitized();
        assert!(!normalized.github.enabled);
        assert!(normalized.layout.panels.terminal.visible);
        assert!(!normalized.layout.panels.pull_requests.visible);
        let round_trip = serde_json::to_string(&normalized).unwrap();
        assert_eq!(
            serde_json::from_str::<AppSettings>(&round_trip).unwrap(),
            normalized
        );
    }

    #[test]
    fn clamps_all_dimensions_and_resolves_visible_collisions_in_priority_order() {
        let raw: AppSettings = serde_json::from_str(r#"{
            "layout":{
                "project_bar":{"size":999},
                "docks":{"left":{"size":-9},"right":{"size":20000},"top":{"size":0},"bottom":{"size":20000}},
                "panels":{
                    "projects":{"slot":0},
                    "diff_files":{"slot":-10},
                    "worktree_files":{"slot":300,"visible":true},
                    "terminal":{"position":"left","slot":2,"visible":true}
                }
            }
        }"#).unwrap();
        let mut raw = raw;
        raw.layout.panels.projects.slot = 0;
        raw.layout.panels.terminal.slot = 255;
        let normalized = raw.sanitized();
        let layout = &normalized.layout;
        assert_eq!(layout.project_bar.size, 320);
        assert_eq!(
            [
                layout.docks.left.size,
                layout.docks.right.size,
                layout.docks.top.size,
                layout.docks.bottom.size
            ],
            [
                MIN_HORIZONTAL_DOCK_SIZE,
                MAX_DOCK_SIZE,
                MIN_VERTICAL_DOCK_SIZE,
                MAX_DOCK_SIZE
            ]
        );
        let p = &layout.panels;
        assert_eq!(
            [
                p.projects.slot,
                p.diff_files.slot,
                p.worktree_files.slot,
                p.terminal.slot
            ],
            [1, 1, 4, 4]
        );
        assert_eq!(
            [
                p.projects.visible,
                p.diff_files.visible,
                p.worktree_files.visible,
                p.terminal.visible
            ],
            [true, false, true, false]
        );
        assert_eq!(normalized.clone().sanitized(), normalized);
    }

    #[test]
    fn github_polling_defaults_and_lenient_deserialize() {
        let defaults = GithubSettings::default();
        assert!(defaults.enabled);
        assert_eq!(defaults.poll_interval_minutes, 3);
        assert!(defaults.project_poll_intervals.is_empty());

        let old: AppSettings = serde_json::from_str(r#"{"github":{"enabled":false}}"#).unwrap();
        assert!(!old.github.enabled);
        assert_eq!(old.github.poll_interval_minutes, 3);
        assert!(old.github.project_poll_intervals.is_empty());

        let lenient: AppSettings = serde_json::from_str(
            r#"{
                "github": {
                    "enabled": "yes",
                    "poll_interval_minutes": -5,
                    "project_poll_intervals": {
                        "c:\\work\\nod\\": 12,
                        "\\\\?\\d:\\repo\\": 999,
                        "/tmp/neg": -3,
                        "/tmp/bad": "fast",
                        "/tmp/float": 2.5,
                        "": 5,
                        "bad\nkey": 5
                    }
                }
            }"#,
        )
        .unwrap();
        assert!(lenient.github.enabled);
        assert_eq!(lenient.github.poll_interval_minutes, 0);
        assert_eq!(
            lenient.github.project_poll_intervals,
            BTreeMap::from([
                ("C:/work/nod".into(), 12),
                ("D:/repo".into(), 60),
                ("/tmp/neg".into(), 0),
            ])
        );

        let fallback_default: AppSettings = serde_json::from_str(
            r#"{"github":{"poll_interval_minutes":"bad","project_poll_intervals":[]}}"#,
        )
        .unwrap();
        assert_eq!(fallback_default.github.poll_interval_minutes, 3);
        assert!(fallback_default.github.project_poll_intervals.is_empty());

        let huge_or_float: AppSettings =
            serde_json::from_str(r#"{"github":{"poll_interval_minutes":1.5}}"#).unwrap();
        assert_eq!(huge_or_float.github.poll_interval_minutes, 3);

        let huge: AppSettings =
            serde_json::from_str(r#"{"github":{"poll_interval_minutes":9999999999999999999}}"#)
                .unwrap();
        assert_eq!(huge.github.poll_interval_minutes, 60);

        let non_object: AppSettings = serde_json::from_str(r#"{"github":null}"#).unwrap();
        assert_eq!(non_object.github, GithubSettings::default());
    }

    #[test]
    fn github_key_normalization_sanitization_and_effective_interval() {
        let mut settings = AppSettings::default();
        settings.github.poll_interval_minutes = 120;
        settings
            .github
            .project_poll_intervals
            .insert(r"c:\work\nod\".into(), 90);
        settings
            .github
            .project_poll_intervals
            .insert(r"\\?\e:\root\".into(), 0);
        settings
            .github
            .project_poll_intervals
            .insert("/".into(), 10);
        settings
            .github
            .project_poll_intervals
            .insert(r"c:\".into(), 15);
        settings
            .github
            .project_poll_intervals
            .insert(String::new(), 5);
        settings
            .github
            .project_poll_intervals
            .insert("a".repeat(1025), 5);
        settings
            .github
            .project_poll_intervals
            .insert("bad\0key".into(), 5);

        let sanitized = settings.sanitized();
        assert_eq!(sanitized.github.poll_interval_minutes, 60);
        assert_eq!(
            sanitized.github.project_poll_intervals,
            BTreeMap::from([
                ("/".into(), 10),
                ("C:/".into(), 15),
                ("C:/work/nod".into(), 60),
                ("E:/root".into(), 0),
            ])
        );
        assert_eq!(
            sanitized
                .github
                .effective_poll_interval_minutes(r"\\?\c:\work\nod\"),
            60
        );
        assert_eq!(
            sanitized
                .github
                .effective_poll_interval_minutes(r"\\?\e:\root"),
            0
        );
        assert_eq!(sanitized.github.effective_poll_interval_minutes("C:/"), 15);
        assert_eq!(
            sanitized
                .github
                .effective_poll_interval_minutes("/other/repo"),
            60
        );
    }

    #[test]
    fn github_changes_apply_partial_updates_without_clobbering_other_projects() {
        let mut initial = AppSettings::default();
        initial
            .github
            .project_poll_intervals
            .insert("C:/work/alpha".into(), 5);
        initial
            .github
            .project_poll_intervals
            .insert("/srv/beta".into(), 10);

        let toggle_only: SettingsChanges =
            serde_json::from_str(r#"{"github":{"enabled":false}}"#).unwrap();
        let after_toggle = toggle_only.apply(initial.clone()).sanitized();
        assert!(!after_toggle.github.enabled);
        assert_eq!(after_toggle.github.poll_interval_minutes, 3);
        assert_eq!(
            after_toggle.github.project_poll_intervals,
            initial.github.project_poll_intervals
        );

        let poll_only: SettingsChanges =
            serde_json::from_str(r#"{"github":{"poll_interval_minutes":7}}"#).unwrap();
        let after_poll = poll_only.apply(after_toggle).sanitized();
        assert!(!after_poll.github.enabled);
        assert_eq!(after_poll.github.poll_interval_minutes, 7);
        assert_eq!(
            after_poll.github.project_poll_intervals,
            initial.github.project_poll_intervals
        );

        let project_update: SettingsChanges = serde_json::from_str(
            r#"{"github":{"project_poll_intervals":{"\\\\?\\c:\\work\\alpha\\":null,"/srv/gamma/":15,"":9}}}"#,
        )
        .unwrap();
        let after_project = project_update.apply(after_poll).sanitized();
        assert_eq!(
            after_project.github.project_poll_intervals,
            BTreeMap::from([("/srv/beta".into(), 10), ("/srv/gamma".into(), 15)])
        );
    }

    #[test]
    fn panel_manager_defaults_and_custom_placement() {
        let old: AppSettings =
            serde_json::from_str(r#"{"version":1,"layout":{"panels":{}}}"#).unwrap();
        assert_eq!(
            old.layout.panels.panel_manager,
            PanelLayout {
                position: DockPosition::Right,
                slot: 1,
                visible: false,
            }
        );

        let custom: AppSettings = serde_json::from_str(
            r#"{"layout":{"panels":{"panel_manager":{"position":"top","slot":2,"visible":true}}}}"#,
        )
        .unwrap();
        let sanitized = custom.sanitized();
        assert_eq!(
            sanitized.layout.panels.panel_manager,
            PanelLayout {
                position: DockPosition::Top,
                slot: 2,
                visible: true,
            }
        );

        let colliding: AppSettings = serde_json::from_str(
            r#"{"layout":{"panels":{"panel_manager":{"position":"left","slot":1,"visible":true}}}}"#,
        )
        .unwrap();
        assert!(!colliding.sanitized().layout.panels.panel_manager.visible);
    }

    #[test]
    fn side_docks_support_four_slots_and_viewer_visibility_defaults_true() {
        let settings = serde_json::from_str::<AppSettings>(
            r#"{
                "layout": {
                    "viewer_visible": false,
                    "panels": {
                        "projects": {"position": "left", "slot": 1, "visible": true},
                        "diff_files": {"position": "left", "slot": 2, "visible": true},
                        "worktree_files": {"position": "left", "slot": 3, "visible": true},
                        "project_tree": {"position": "left", "slot": 4, "visible": true},
                        "panel_manager": {"position": "right", "slot": 4, "visible": true},
                        "terminal": {"position": "bottom", "slot": 4, "visible": true},
                        "debug_console": {"position": "top", "slot": 3, "visible": true}
                    }
                }
            }"#,
        )
        .unwrap()
        .sanitized();
        assert!(!settings.layout.viewer_visible);
        let p = &settings.layout.panels;
        assert_eq!(
            [
                p.projects.slot,
                p.diff_files.slot,
                p.worktree_files.slot,
                p.project_tree.slot,
                p.panel_manager.slot,
                p.terminal.slot,
                p.debug_console.slot,
            ],
            [1, 2, 3, 4, 4, 2, 2]
        );
        assert!([
            p.projects.visible,
            p.diff_files.visible,
            p.worktree_files.visible,
            p.project_tree.visible,
            p.panel_manager.visible,
            p.terminal.visible,
            p.debug_console.visible,
        ]
        .into_iter()
        .all(|v| v));

        let legacy: AppSettings = serde_json::from_str(r#"{"layout":{}}"#).unwrap();
        assert!(legacy.layout.viewer_visible);
        assert!(legacy.layout.remember_layout);
        assert!(!legacy.terminal.auto_resume_ai);

        let changes: SettingsChanges =
            serde_json::from_str(r#"{"terminal":{"auto_resume_ai":true}}"#).unwrap();
        let updated = changes.apply(legacy).sanitized();
        assert!(updated.terminal.auto_resume_ai);
    }
}
