//! Built-in LSP server detection, isolated installation, and uninstallation.

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use nod_core::features::lsp::model::{
    BuiltinLspSpec, LspInstallKind, LspInstallSource, LspServerStatus,
};
use nod_core::features::lsp::service::{
    builtin_lsp_servers, find_builtin_server, rust_analyzer_release_asset, GOPLS_ID, PYRIGHT_ID,
    RUST_ANALYZER_ID, TYPESCRIPT_LSP_ID,
};
use nod_core::features::settings::model::CustomLspServerConfig;
use nod_core::AppError;

use super::app_dirs;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn default_lsp_dir() -> Result<PathBuf, AppError> {
    app_dirs::data_dir().map(|dir| dir.join(app_dirs::LSP_DIR))
}

/// Resolves the command and arguments to run for `server_id`, if installed or configured.
pub fn resolve_server_command(
    server_id: &str,
    lsp_dir: &Path,
    custom_servers: &BTreeMap<String, CustomLspServerConfig>,
) -> Option<(PathBuf, Vec<String>, LspInstallSource)> {
    if let Some(custom) = custom_servers.get(server_id) {
        let path = resolve_custom_command(&custom.command)?;
        return Some((path, custom.args.clone(), LspInstallSource::Custom));
    }
    let spec = find_builtin_server(server_id)?;
    let (exe, source) = resolve_builtin_executable(&spec, lsp_dir)?;
    Some((exe, spec.args, source))
}

/// Lists installation and running status for every built-in and custom LSP server.
pub fn list_server_statuses(
    lsp_dir: &Path,
    custom_servers: &BTreeMap<String, CustomLspServerConfig>,
    running_by_server: &BTreeMap<String, Vec<String>>,
) -> Vec<LspServerStatus> {
    let mut statuses = Vec::new();
    let mut seen = HashSet::new();

    for spec in builtin_lsp_servers() {
        seen.insert(spec.id.clone());
        let running = running_by_server.get(&spec.id).cloned().unwrap_or_default();
        let custom = custom_servers.get(&spec.id);
        let managed_exists = managed_binary_path(&spec, lsp_dir).is_file();

        let (installed, source, executable) = if let Some(cfg) = custom {
            if let Some(path) = resolve_custom_command(&cfg.command) {
                (
                    true,
                    LspInstallSource::Custom,
                    Some(path.to_string_lossy().into_owned()),
                )
            } else {
                (false, LspInstallSource::Missing, None)
            }
        } else if let Some((path, src)) = resolve_builtin_executable(&spec, lsp_dir) {
            (true, src, Some(path.to_string_lossy().into_owned()))
        } else {
            (false, LspInstallSource::Missing, None)
        };

        statuses.push(LspServerStatus {
            id: spec.id,
            name: spec.name,
            languages: spec.languages,
            installed,
            source,
            executable,
            running_worktrees: running,
            install_hint: spec.install_hint,
            can_install: custom.is_none(),
            can_uninstall: managed_exists,
        });
    }

    for (id, cfg) in custom_servers {
        if seen.contains(id) {
            continue;
        }
        let running = running_by_server.get(id).cloned().unwrap_or_default();
        let resolved = resolve_custom_command(&cfg.command);
        statuses.push(LspServerStatus {
            id: id.clone(),
            name: format!("{id} (custom)"),
            languages: cfg.languages.clone(),
            installed: resolved.is_some(),
            source: if resolved.is_some() {
                LspInstallSource::Custom
            } else {
                LspInstallSource::Missing
            },
            executable: resolved.map(|p| p.to_string_lossy().into_owned()),
            running_worktrees: running,
            install_hint: "Configured in settings.jsonc (lsp.servers)".into(),
            can_install: false,
            can_uninstall: false,
        });
    }

    statuses
}

/// Downloads and installs a built-in LSP server into `<lsp_dir>/<server_id>/`.
pub fn install_builtin_server(server_id: &str, lsp_dir: &Path) -> Result<PathBuf, AppError> {
    let spec = find_builtin_server(server_id).ok_or_else(|| {
        AppError::InvalidInput(format!("unknown built-in LSP server: {server_id}"))
    })?;
    fs::create_dir_all(lsp_dir)
        .map_err(|e| AppError::Lsp(format!("could not create LSP directory: {}", e.kind())))?;

    match spec.install_kind {
        LspInstallKind::GithubRelease => install_rust_analyzer(&spec, lsp_dir),
        LspInstallKind::NpmPackage => install_npm_server(&spec, lsp_dir),
        LspInstallKind::GoInstall => install_gopls(&spec, lsp_dir),
    }
}

/// Removes a managed built-in LSP server from `<lsp_dir>/<server_id>/`.
pub fn uninstall_builtin_server(server_id: &str, lsp_dir: &Path) -> Result<(), AppError> {
    if find_builtin_server(server_id).is_none() {
        return Err(AppError::InvalidInput(format!(
            "unknown built-in LSP server: {server_id}"
        )));
    }
    let dir = lsp_dir.join(server_id);
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .map_err(|e| AppError::Lsp(format!("could not remove {server_id}: {}", e.kind())))?;
    }
    Ok(())
}

pub fn managed_binary_path(spec: &BuiltinLspSpec, lsp_dir: &Path) -> PathBuf {
    let base = lsp_dir.join(&spec.id);
    match spec.install_kind {
        LspInstallKind::GithubRelease | LspInstallKind::GoInstall => {
            if cfg!(windows) {
                base.join(format!("{}.exe", spec.binary_name))
            } else {
                base.join(&spec.binary_name)
            }
        }
        LspInstallKind::NpmPackage => {
            let bin = base.join("node_modules").join(".bin");
            if cfg!(windows) {
                bin.join(format!("{}.cmd", spec.binary_name))
            } else {
                bin.join(&spec.binary_name)
            }
        }
    }
}

fn resolve_builtin_executable(
    spec: &BuiltinLspSpec,
    lsp_dir: &Path,
) -> Option<(PathBuf, LspInstallSource)> {
    let managed = managed_binary_path(spec, lsp_dir);
    if managed.is_file() {
        return Some((managed, LspInstallSource::Managed));
    }
    let system = find_on_path(&spec.binary_name)?;
    Some((system, LspInstallSource::System))
}

fn resolve_custom_command(command: &str) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() || command.contains('/') || command.contains('\\') {
        return path.is_file().then(|| path.to_path_buf());
    }
    find_on_path(command)
}

pub fn find_on_path(binary: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    let candidates: Vec<String> = if cfg!(windows) {
        if binary.ends_with(".exe") || binary.ends_with(".cmd") {
            vec![binary.to_owned()]
        } else {
            vec![format!("{binary}.exe"), format!("{binary}.cmd")]
        }
    } else {
        vec![binary.to_owned()]
    };
    for dir in env::split_paths(&path_var) {
        for name in &candidates {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn install_rust_analyzer(spec: &BuiltinLspSpec, lsp_dir: &Path) -> Result<PathBuf, AppError> {
    let (url, archive_kind) = rust_analyzer_release_asset(env::consts::OS, env::consts::ARCH)?;
    let curl = find_on_path("curl")
        .ok_or_else(|| AppError::Lsp("curl is required to download rust-analyzer".into()))?;
    let temp = tempfile::tempdir_in(lsp_dir)
        .map_err(|e| AppError::Lsp(format!("could not create temp directory: {}", e.kind())))?;
    let archive_path = temp.path().join(format!("rust-analyzer.{archive_kind}"));

    run_install_command(
        &curl,
        &[
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "15",
            "--max-time",
            "180",
            "--output",
            &archive_path.to_string_lossy(),
            url,
        ],
        None,
        &[],
        "curl download rust-analyzer",
    )?;

    let target_dir = lsp_dir.join(RUST_ANALYZER_ID);
    fs::create_dir_all(&target_dir)
        .map_err(|e| AppError::Lsp(format!("could not create target dir: {}", e.kind())))?;
    let target_bin = managed_binary_path(spec, lsp_dir);

    if archive_kind == "zip" {
        let tar = find_on_path("tar")
            .ok_or_else(|| AppError::Lsp("tar is required to extract rust-analyzer.zip".into()))?;
        let extract_dir = temp.path().join("extracted");
        fs::create_dir_all(&extract_dir)
            .map_err(|e| AppError::Lsp(format!("could not create extract dir: {}", e.kind())))?;
        run_install_command(
            &tar,
            &[
                "-xf",
                &archive_path.to_string_lossy(),
                "-C",
                &extract_dir.to_string_lossy(),
            ],
            None,
            &[],
            "extract rust-analyzer archive",
        )?;
        let extracted = extract_dir.join("rust-analyzer.exe");
        if !extracted.is_file() {
            return Err(AppError::Lsp(
                "downloaded archive did not contain rust-analyzer.exe".into(),
            ));
        }
        fs::copy(&extracted, &target_bin)
            .map_err(|e| AppError::Lsp(format!("could not install rust-analyzer: {}", e.kind())))?;
    } else {
        let gzip = find_on_path("gzip")
            .ok_or_else(|| AppError::Lsp("gzip is required to extract rust-analyzer.gz".into()))?;
        let mut cmd = hidden_command(&gzip);
        cmd.args(["-dc", &archive_path.to_string_lossy()])
            .stdin(Stdio::null())
            .stderr(Stdio::piped());
        let output = cmd
            .output()
            .map_err(|e| AppError::Lsp(format!("failed to run gzip: {}", e.kind())))?;
        if !output.status.success() {
            return Err(AppError::Lsp(format!(
                "gzip extraction failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        fs::write(&target_bin, &output.stdout)
            .map_err(|e| AppError::Lsp(format!("could not write rust-analyzer: {}", e.kind())))?;
        set_executable(&target_bin)?;
    }

    if !target_bin.is_file() {
        return Err(AppError::Lsp(
            "rust-analyzer binary was not found after installation".into(),
        ));
    }
    Ok(target_bin)
}

fn install_npm_server(spec: &BuiltinLspSpec, lsp_dir: &Path) -> Result<PathBuf, AppError> {
    let npm = find_on_path("npm").ok_or_else(|| {
        AppError::Lsp(format!(
            "npm was not found on PATH (required to install {})",
            spec.id
        ))
    })?;
    let target_dir = lsp_dir.join(&spec.id);
    fs::create_dir_all(&target_dir)
        .map_err(|e| AppError::Lsp(format!("could not create target dir: {}", e.kind())))?;
    let prefix = target_dir.to_string_lossy().into_owned();
    let mut args = vec![
        "install",
        "--prefix",
        &prefix,
        "--no-audit",
        "--no-fund",
        "--silent",
    ];
    match spec.id.as_str() {
        TYPESCRIPT_LSP_ID => {
            args.push("typescript");
            args.push("typescript-language-server");
        }
        PYRIGHT_ID => {
            args.push("pyright");
        }
        _ => {
            return Err(AppError::InvalidInput(format!(
                "unsupported npm LSP server: {}",
                spec.id
            )))
        }
    }
    run_install_command(&npm, &args, None, &[], &format!("npm install {}", spec.id))?;
    let bin = managed_binary_path(spec, lsp_dir);
    if !bin.is_file() {
        return Err(AppError::Lsp(format!(
            "{} executable was not found after npm install",
            spec.id
        )));
    }
    Ok(bin)
}

fn install_gopls(spec: &BuiltinLspSpec, lsp_dir: &Path) -> Result<PathBuf, AppError> {
    let go = find_on_path("go")
        .ok_or_else(|| AppError::Lsp("go toolchain was not found on PATH".into()))?;
    let target_dir = lsp_dir.join(GOPLS_ID);
    fs::create_dir_all(&target_dir)
        .map_err(|e| AppError::Lsp(format!("could not create target dir: {}", e.kind())))?;
    let gobin = target_dir.to_string_lossy().into_owned();
    run_install_command(
        &go,
        &["install", "golang.org/x/tools/gopls@latest"],
        None,
        &[("GOBIN", &gobin)],
        "go install gopls",
    )?;
    let bin = managed_binary_path(spec, lsp_dir);
    if !bin.is_file() {
        return Err(AppError::Lsp(
            "gopls executable was not found after go install".into(),
        ));
    }
    Ok(bin)
}

fn run_install_command(
    program: &Path,
    args: &[&str],
    cwd: Option<&Path>,
    envs: &[(&str, &str)],
    label: &str,
) -> Result<(), AppError> {
    let mut cmd = hidden_command(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let output = cmd
        .output()
        .map_err(|e| AppError::Lsp(format!("{label} failed to start: {}", e.kind())))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("unknown error")
            .trim();
        return Err(AppError::Lsp(format!("{label} failed: {detail}")));
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn hidden_command(program: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(not(windows))]
pub(crate) fn hidden_command(program: &Path) -> Command {
    Command::new(program)
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)
        .map_err(|e| AppError::Lsp(format!("could not read permissions: {}", e.kind())))?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms)
        .map_err(|e| AppError::Lsp(format!("could not set executable bit: {}", e.kind())))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<(), AppError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_builtin_servers_and_detects_managed_installation() {
        let dir = tempfile::tempdir().unwrap();
        let spec = find_builtin_server(RUST_ANALYZER_ID).unwrap();
        let bin = managed_binary_path(&spec, dir.path());
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, b"stub").unwrap();

        let statuses = list_server_statuses(dir.path(), &BTreeMap::new(), &BTreeMap::new());
        let ra = statuses.iter().find(|s| s.id == RUST_ANALYZER_ID).unwrap();
        assert!(ra.installed);
        assert_eq!(ra.source, LspInstallSource::Managed);
        assert!(ra.can_uninstall);

        uninstall_builtin_server(RUST_ANALYZER_ID, dir.path()).unwrap();
        assert!(!bin.exists());
    }

    #[test]
    fn rejects_unknown_server_ids_on_install_and_uninstall() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            install_builtin_server("../evil", dir.path()),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            uninstall_builtin_server("unknown-lsp", dir.path()),
            Err(AppError::InvalidInput(_))
        ));
    }
}
