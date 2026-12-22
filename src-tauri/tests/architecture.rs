//! Architecture and configuration checks (docs/design/04_architecture_rules.md 5-B).
//!
//! * Presentation (`src/commands/**`, `src/main.rs`) must not use the file
//!   system or spawn processes directly. This is a text-based approximation;
//!   the Core crate is checked precisely by `crates/nod-core/clippy.toml`.
//! * Workspace / Tauri configuration invariants.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn tauri_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn workspace_root() -> PathBuf {
    tauri_dir()
        .parent()
        .expect("src-tauri has a parent directory")
        .to_path_buf()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&read(path))
        .unwrap_or_else(|e| panic!("{} is not valid JSON: {e}", path.display()))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display())) {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// Minimal TOML reader: `(section header, key) -> raw value` for `key = value` lines.
/// Array-of-tables headers such as `[[bin]]` get an index suffix (`[[bin]]#0`).
fn toml_keys(source: &str) -> Vec<(String, String, String)> {
    let mut section = String::new();
    let mut counters: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = Vec::new();
    for raw in source.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with("[[") {
            let n = counters.entry(line.to_string()).or_insert(0);
            section = format!("{line}#{n}");
            *n += 1;
        } else if line.starts_with('[') {
            section = line.to_string();
        } else if let Some((key, value)) = line.split_once('=') {
            out.push((
                section.clone(),
                key.trim().to_string(),
                value.trim().trim_matches('"').to_string(),
            ));
        }
    }
    out
}

fn parse_version(v: &str) -> (u64, u64, u64) {
    let mut parts = v
        .split('.')
        .map(|p| p.parse::<u64>().expect("numeric version"));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

#[test]
fn presentation_layer_has_no_direct_fs_or_process_access() {
    let mut files = Vec::new();
    rust_files(&tauri_dir().join("src").join("commands"), &mut files);
    files.push(tauri_dir().join("src").join("main.rs"));
    let forbidden = [
        "std::fs",
        "std::process::Command",
        "tokio::process::Command",
        "process::Command",
    ];
    let mut violations = Vec::new();
    for file in &files {
        let source = read(file);
        for pattern in forbidden {
            if source.contains(pattern) {
                violations.push(format!("{} uses {pattern}", file.display()));
            }
        }
    }
    assert!(violations.is_empty(), "violations: {violations:#?}");
}

#[test]
fn workspace_rust_version_is_at_least_1_77_2() {
    let keys = toml_keys(&read(&workspace_root().join("Cargo.toml")));
    let version = keys
        .iter()
        .find(|(s, k, _)| s == "[workspace.package]" && k == "rust-version")
        .map(|(_, _, v)| v.clone())
        .expect("[workspace.package] rust-version is set");
    assert!(
        parse_version(&version) >= (1, 77, 2),
        "rust-version {version} < 1.77.2"
    );

    let members = keys
        .iter()
        .find(|(s, k, _)| s == "[workspace]" && k == "members")
        .map(|(_, _, v)| v.clone())
        .expect("workspace members");
    assert!(members.contains("crates/nod-core") && members.contains("src-tauri"));
}

#[test]
fn binary_is_named_nod_and_lib_is_rlib_nod_lib() {
    let keys = toml_keys(&read(&tauri_dir().join("Cargo.toml")));
    let get = |section: &str, key: &str| {
        keys.iter()
            .filter(|(s, k, _)| s.starts_with(section) && k == key)
            .map(|(_, _, v)| v.clone())
            .collect::<Vec<_>>()
    };
    let package_named_nod = get("[package]", "name").iter().any(|v| v == "nod");
    let bin_named_nod = get("[[bin]]", "name").iter().any(|v| v == "nod");
    assert!(
        package_named_nod || bin_named_nod,
        "binary must be named `nod`"
    );
    assert_eq!(get("[lib]", "name"), vec!["nod_lib".to_string()]);
    assert_eq!(get("[lib]", "crate-type"), vec!["[\"rlib\"]".to_string()]);
    assert!(
        keys.iter()
            .any(|(s, k, v)| s == "[package]" && k == "rust-version.workspace" && v == "true"),
        "src-tauri must inherit rust-version"
    );
}

#[test]
fn core_crate_has_no_io_dependencies() {
    let keys = toml_keys(&read(&workspace_root().join("crates/nod-core/Cargo.toml")));
    let forbidden = [
        "tauri",
        "tokio",
        "portable-pty",
        "ignore",
        "dirs",
        "dunce",
        "uuid",
        "rfd",
    ];
    for (section, key, _) in &keys {
        if section.contains("dependencies") {
            assert!(
                !forbidden.contains(&key.as_str()),
                "nod-core must not depend on {key}"
            );
        }
    }
}

#[test]
fn core_clippy_toml_bans_io_apis() {
    let clippy = read(&workspace_root().join("crates/nod-core/clippy.toml"));
    for section in [
        "disallowed-methods",
        "disallowed-types",
        "disallowed-macros",
    ] {
        assert!(clippy.contains(section), "missing {section}");
    }
    let required = [
        "std::fs::read",
        "std::fs::read_to_string",
        "std::fs::write",
        "std::fs::read_dir",
        "std::fs::metadata",
        "std::fs::symlink_metadata",
        "std::fs::read_link",
        "std::fs::canonicalize",
        "std::fs::create_dir_all",
        "std::fs::remove_file",
        "std::fs::rename",
        "std::fs::File",
        "std::fs::OpenOptions",
        "std::fs::ReadDir",
        "std::process::Command",
        "std::net::TcpStream",
        "std::net::TcpListener",
        "std::net::UdpSocket",
        "std::io::stdout",
        "std::io::stderr",
        "std::env::var",
        "std::env::var_os",
        "std::env::current_dir",
        "std::time::SystemTime::now",
        "std::println",
        "std::eprintln",
        "std::print",
        "std::eprint",
        "std::dbg",
    ];
    for path in required {
        assert!(
            clippy.contains(&format!("\"{path}\"")),
            "clippy.toml must ban {path}"
        );
    }
    assert!(
        !clippy.contains("::*\""),
        "clippy does not expand wildcards; list items individually"
    );
}

#[test]
fn tauri_conf_is_valid() {
    let conf = read_json(&tauri_dir().join("tauri.conf.json"));
    let identifier = conf["identifier"].as_str().unwrap_or("");
    assert!(!identifier.trim().is_empty(), "identifier must be set");
    assert_eq!(conf["build"]["frontendDist"], "../ui");
    assert_eq!(conf["app"]["withGlobalTauri"], true);

    let windows = conf["app"]["windows"].as_array().expect("app.windows");
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["label"], "main");
    assert_eq!(windows[0]["create"], false);

    let csp = conf["app"]["security"]["csp"].as_str().expect("csp string");
    let directives: BTreeMap<&str, Vec<&str>> = csp
        .split(';')
        .filter_map(|d| {
            let mut parts = d.split_whitespace();
            parts.next().map(|name| (name, parts.collect()))
        })
        .collect();
    let expect = |name: &str, sources: &[&str]| {
        let actual = directives
            .get(name)
            .unwrap_or_else(|| panic!("csp lacks {name}"));
        assert_eq!(actual, sources, "unexpected sources for {name}");
    };
    expect("default-src", &["'self'"]);
    expect("script-src", &["'self'"]);
    expect("style-src", &["'self'", "'unsafe-inline'"]);
    expect("connect-src", &["'self'", "ipc:", "http://ipc.localhost"]);
    expect("img-src", &["'self'", "data:"]);
    assert_eq!(directives.len(), 5);
}

#[test]
fn bundle_icons_exist_and_pngs_are_rgba() {
    let conf = read_json(&tauri_dir().join("tauri.conf.json"));
    let icons = conf["bundle"]["icon"].as_array().expect("bundle.icon");
    assert!(!icons.is_empty());
    let mut has_ico = false;
    for icon in icons {
        let rel = icon.as_str().expect("icon path string");
        let path = tauri_dir().join(rel);
        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("icon {rel} missing: {e}"));
        if rel.ends_with(".png") {
            assert!(bytes.len() > 26, "{rel} too short");
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{rel} not a PNG");
            assert_eq!(&bytes[12..16], b"IHDR", "{rel} lacks IHDR");
            assert_eq!(bytes[24], 8, "{rel} must be 8-bit");
            assert_eq!(bytes[25], 6, "{rel} must be RGBA (color type 6)");
        } else if rel.ends_with(".ico") {
            has_ico = true;
            assert!(bytes.len() > 6, "{rel} too short");
            assert_eq!(&bytes[..4], [0, 0, 1, 0], "{rel} not an ICO");
            assert!(u16::from_le_bytes([bytes[4], bytes[5]]) > 0, "{rel} empty");
        }
    }
    assert!(has_ico, "bundle.icon must include a Windows .ico");
}

#[test]
fn capabilities_grant_only_minimal_permissions() {
    let cap = read_json(&tauri_dir().join("capabilities").join("default.json"));
    assert_eq!(cap["windows"], serde_json::json!(["main", "win-*"]));
    let perms = cap["permissions"].as_array().expect("permissions array");
    let actual: BTreeSet<String> = perms
        .iter()
        .map(|p| {
            p.as_str()
                .unwrap_or_else(|| panic!("permission must be a plain identifier: {p}"))
                .to_string()
        })
        .collect();
    assert_eq!(actual.len(), perms.len(), "duplicate permissions");
    let expected: BTreeSet<String> = [
        "core:window:default",
        "core:event:allow-listen",
        "core:event:allow-unlisten",
        "core:app:allow-version",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(actual, expected);
}

fn registered_ipc_commands() -> Vec<String> {
    let source = read(&tauri_dir().join("src/lib.rs"));
    let (_, handler) = source
        .split_once("tauri::generate_handler![")
        .expect("IPC handler");
    let (handler, _) = handler.split_once(']').expect("end of IPC handler");
    handler
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn all_ipc_commands_are_registered() {
    let commands = registered_ipc_commands();
    let expected = [
        "git_cmds::get_repo_context",
        "git_cmds::get_workspace_context",
        "git_cmds::add_project_via_dialog",
        "git_cmds::remove_project",
        "git_cmds::list_cleanup_candidates",
        "git_cmds::inspect_worktree_usage",
        "git_cmds::delete_cleanup_items",
        "git_cmds::update_base_branches",
        "git_cmds::list_worktree_commits",
        "git_cmds::push_worktree",
        "git_cmds::list_worktree_diff",
        "git_cmds::get_diff_file_detail",
        "git_cmds::set_file_viewed",
        "git_cmds::list_project_tree",
        "git_cmds::read_project_file",
        "git_cmds::list_worktree_tree",
        "git_cmds::read_worktree_file",
        "git_cmds::search_worktrees",
        "git_cmds::open_in_external_editor",
        "git_cmds::get_file_blame",
        "git_cmds::get_app_settings",
        "git_cmds::save_app_settings",
        "git_cmds::open_settings_in_editor",
        "github_cmds::list_pull_requests",
        "github_cmds::checkout_pull_request",
        "github_cmds::update_pull_request_worktree",
        "github_cmds::open_github_url",
        "github_cmds::get_ci_failure_log",
        "github_cmds::rerun_failed_ci",
        "pty_cmds::pty_spawn",
        "pty_cmds::pty_write",
        "pty_cmds::pty_resize",
        "pty_cmds::pty_close",
        "root_cmds::get_root_workspace_summary",
        "root_cmds::read_root_markdown_file",
        "root_cmds::open_repository_root",
        "edit_cmds::save_worktree_file",
        "edit_cmds::list_worktree_drafts",
        "edit_cmds::save_worktree_draft",
        "edit_cmds::discard_worktree_draft",
        "edit_cmds::list_manual_edits",
        "lsp_cmds::list_lsp_servers",
        "lsp_cmds::install_lsp_server",
        "lsp_cmds::uninstall_lsp_server",
        "lsp_cmds::lsp_sync_document",
        "lsp_cmds::lsp_goto_definition",
        "lsp_cmds::lsp_references",
        "lsp_cmds::lsp_hover",
        "lsp_cmds::lsp_get_diagnostics",
        "lsp_cmds::lsp_get_debug_logs",
        "lsp_cmds::lsp_clear_debug_logs",
        "lsp_cmds::lsp_restart_server",
    ];
    assert_eq!(commands.len(), expected.len());
    assert_eq!(
        commands.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        expected.into_iter().collect()
    );
}

#[test]
fn frontend_invokes_only_registered_commands() {
    let source = read(&workspace_root().join("ui/app.js"));
    let commands = registered_ipc_commands();
    assert_eq!(commands.len(), 52);
    let registered: BTreeSet<_> = commands
        .iter()
        .map(|name| name.rsplit("::").next().expect("command name"))
        .collect();

    let mut calls = 0;
    for (index, _) in source.match_indices("invoke") {
        if source[..index].ends_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$')) {
            continue;
        }
        let rest = source[index + "invoke".len()..].trim_start();
        let Some(args) = rest.strip_prefix('(') else {
            continue;
        };
        let literal = args.trim_start();
        let quote = literal
            .chars()
            .next()
            .filter(|ch| matches!(ch, '\'' | '"'))
            .expect("invoke command must be a quoted literal");
        let (name, _) = literal[1..]
            .split_once(quote)
            .expect("end of IPC command literal");
        assert!(registered.contains(name), "unknown IPC command: {name}");
        calls += 1;
    }
    assert!(calls > 0, "no frontend IPC calls found");
}

#[test]
fn frontend_uses_no_raw_html_sinks() {
    for entry in fs::read_dir(workspace_root().join("ui")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "js") {
            let source = read(&path);
            for sink in [
                "innerHTML",
                "outerHTML",
                "insertAdjacentHTML",
                "document.write",
            ] {
                assert!(!source.contains(sink), "{} uses {sink}", path.display());
            }
        }
    }
}

#[test]
fn windows_nsis_hooks_safely_manage_user_path() {
    let conf = read_json(&tauri_dir().join("tauri.conf.json"));
    let hooks_rel = conf["bundle"]["windows"]["nsis"]["installerHooks"]
        .as_str()
        .expect("bundle.windows.nsis.installerHooks must be configured");
    assert_eq!(hooks_rel, "nsis/hooks.nsh");

    let hooks_path = tauri_dir().join(hooks_rel);
    let hooks = read(&hooks_path);
    for required in [
        "!macro NSIS_HOOK_POSTINSTALL",
        "!macro NSIS_HOOK_POSTUNINSTALL",
        r#""$SYSDIR\WindowsPowerShell\v1.0\powershell.exe""#,
        "DoNotExpandEnvironmentNames",
        "ExpandString",
        "WM_SETTINGCHANGE",
        "SetEnvironmentVariableW",
        "NOD_INSTALL_DIR",
    ] {
        assert!(
            hooks.contains(required),
            "{} must contain {required}",
            hooks_path.display()
        );
    }
    assert!(
        !hooks.contains("ReadRegStr"),
        "{} must not use ReadRegStr (1024-byte truncation risk)",
        hooks_path.display()
    );
    for line in hooks.lines() {
        if line.contains("powershell.exe") || line.contains("nsExec") {
            assert!(
                !line.contains("$INSTDIR"),
                "NSIS command invocation must pass $INSTDIR via environment variable, not inline: {line}"
            );
            let expanded = line
                .trim()
                .replace("$$", "$")
                .replace("$SYSDIR", r"C:\Windows\System32");
            assert!(
                expanded.len() < 900,
                "NSIS command line must stay well under NSIS_MAX_STRLEN (1024), got {} bytes: {line}",
                expanded.len()
            );
        }
    }
}
