use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppSettings {
    pub version: u32,
    pub shortcuts: ShortcutSettings,
    pub terminal: TerminalSettings,
    pub layout: LayoutSettings,
    pub github: GithubSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: 1,
            shortcuts: ShortcutSettings::default(),
            terminal: TerminalSettings::default(),
            layout: LayoutSettings::default(),
            github: GithubSettings::default(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SettingsChanges {
    pub layout: Option<LayoutSettings>,
    pub github: Option<GithubSettings>,
    pub shortcuts: Option<ShortcutChanges>,
}

#[derive(Debug, Deserialize)]
pub struct ShortcutChanges {
    pub back: Option<String>,
    pub forward: Option<String>,
    pub send_to_terminal: Option<String>,
}

impl SettingsChanges {
    pub(super) fn apply(self, mut settings: AppSettings) -> AppSettings {
        settings.layout = self.layout.unwrap_or(settings.layout);
        settings.github = self.github.unwrap_or(settings.github);
        if let Some(shortcuts) = self.shortcuts {
            settings.shortcuts.back = shortcuts.back.unwrap_or(settings.shortcuts.back);
            settings.shortcuts.forward = shortcuts.forward.unwrap_or(settings.shortcuts.forward);
            settings.shortcuts.send_to_terminal = shortcuts
                .send_to_terminal
                .unwrap_or(settings.shortcuts.send_to_terminal);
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
            github: GithubSettings,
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
            github: doc.github,
            terminal: TerminalSettings {
                send_template: terminal
                    .get("send_template")
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_SEND_TEMPLATE)
                    .into(),
            },
            shortcuts: ShortcutSettings {
                back: binding("back", defaults.back),
                forward: binding("forward", defaults.forward),
                send_to_terminal: binding("send_to_terminal", defaults.send_to_terminal),
            },
        })
    }
}

const DEFAULT_SEND_TEMPLATE: &str = "{path}:{lines}{at} ";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TerminalSettings {
    pub send_template: String,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            send_template: DEFAULT_SEND_TEMPLATE.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShortcutSettings {
    pub back: String,
    pub forward: String,
    pub send_to_terminal: String,
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            back: "Alt+ArrowLeft".into(),
            forward: "Alt+ArrowRight".into(),
            send_to_terminal: "Mod+Shift+KeyL".into(),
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubSettings {
    pub enabled: bool,
}

impl Default for GithubSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutSettings {
    pub project_bar: ProjectBarLayout,
    pub docks: DocksSettings,
    pub panels: PanelsSettings,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelsSettings {
    pub projects: PanelLayout,
    pub diff_files: PanelLayout,
    pub worktree_files: PanelLayout,
    pub terminal: PanelLayout,
    pub pull_requests: PanelLayout,
    pub project_tree: PanelLayout,
}

impl Default for PanelsSettings {
    fn default() -> Self {
        use DockPosition::{Bottom, Left};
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
    Ok(i64::deserialize(deserializer)?.clamp(1, 2) as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    Left,
    Right,
    Top,
    Bottom,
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
        ] {
            if !valid_shortcut(binding) {
                *binding = default;
            }
        }

        let layout = &mut self.layout;
        for dock in [&mut layout.docks.left, &mut layout.docks.right] {
            dock.size = dock.size.clamp(180, 600);
        }
        for dock in [&mut layout.docks.top, &mut layout.docks.bottom] {
            dock.size = dock.size.clamp(120, 700);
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
        ] {
            panel.slot = panel.slot.clamp(1, 2);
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
        let settings: AppSettings = serde_json::from_str(
            r#"{"shortcuts":{"back":"Meta+Digit1","forward":null,"send_to_terminal":"KeyL"}}"#,
        )
        .unwrap();
        assert_eq!(
            settings.sanitized().shortcuts,
            ShortcutSettings {
                back: "Meta+Digit1".into(),
                forward: defaults.forward,
                send_to_terminal: "KeyL".into(),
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
                "docks":{"left":{"size":-9},"right":{"size":900},"top":{"size":0},"bottom":{"size":900}},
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
            [180, 600, 120, 700]
        );
        let p = &layout.panels;
        assert_eq!(
            [
                p.projects.slot,
                p.diff_files.slot,
                p.worktree_files.slot,
                p.terminal.slot
            ],
            [1, 1, 2, 2]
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
}
