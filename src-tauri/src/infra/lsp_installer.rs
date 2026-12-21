//! Built-in LSP server detection, isolated installation, and uninstallation.

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use nod_core::features::lsp::model::{
    BuiltinLspSpec, LspInstallKind, LspInstallProgress, LspInstallSource, LspInstallStage,
    LspServerStatus,
};
use nod_core::features::lsp::service::{
    builtin_lsp_servers, find_builtin_server, is_curl_progress_noise, parse_curl_progress_chunk,
    rust_analyzer_release_asset, sanitize_install_progress_line, GOPLS_ID, PYRIGHT_ID,
    RUST_ANALYZER_ID, TYPESCRIPT_LSP_ID,
};
use nod_core::features::settings::model::CustomLspServerConfig;
use nod_core::AppError;

use super::app_dirs;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STREAM_CHUNK_BYTES: usize = 2048;
const MAX_LINE_BUFFER_BYTES: usize = 8192;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);
const SYSTEM_BINARY_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_POLL_INTERVAL: Duration = Duration::from_millis(20);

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
            worktree_errors: BTreeMap::new(),
            install_hint: spec.install_hint,
            can_install: custom.is_none(),
            can_uninstall: managed_exists,
            install_progress: None,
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
            worktree_errors: BTreeMap::new(),
            install_hint: "Configured in settings.jsonc (lsp.servers)".into(),
            can_install: false,
            can_uninstall: false,
            install_progress: None,
        });
    }

    statuses
}

/// Downloads and installs a built-in LSP server into `<lsp_dir>/<server_id>/`.
pub fn install_builtin_server(server_id: &str, lsp_dir: &Path) -> Result<PathBuf, AppError> {
    install_builtin_server_with_progress(server_id, lsp_dir, &mut |_| {})
}

/// Downloads and installs a built-in LSP server while streaming progress updates.
pub fn install_builtin_server_with_progress(
    server_id: &str,
    lsp_dir: &Path,
    on_progress: &mut dyn FnMut(LspInstallProgress),
) -> Result<PathBuf, AppError> {
    let spec = find_builtin_server(server_id).ok_or_else(|| {
        AppError::InvalidInput(format!("unknown built-in LSP server: {server_id}"))
    })?;
    fs::create_dir_all(lsp_dir)
        .map_err(|e| AppError::Lsp(format!("could not create LSP directory: {}", e.kind())))?;

    match spec.install_kind {
        LspInstallKind::GithubRelease => install_rust_analyzer(&spec, lsp_dir, on_progress),
        LspInstallKind::NpmPackage => install_npm_server(&spec, lsp_dir, on_progress),
        LspInstallKind::GoInstall => install_gopls(&spec, lsp_dir, on_progress),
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
    let system = find_usable_system_binary(spec)?;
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
    find_on_path_matching(binary, &path_var, &mut |_| true)
}

fn find_usable_system_binary(spec: &BuiltinLspSpec) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    find_on_path_matching(&spec.binary_name, &path_var, &mut |candidate| {
        is_usable_system_binary(spec, candidate)
    })
}

fn find_on_path_matching(
    binary: &str,
    path_var: &OsStr,
    accept: &mut dyn FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    let candidates: Vec<String> = if cfg!(windows) {
        if binary.ends_with(".exe") || binary.ends_with(".cmd") {
            vec![binary.to_owned()]
        } else {
            vec![format!("{binary}.exe"), format!("{binary}.cmd")]
        }
    } else {
        vec![binary.to_owned()]
    };
    for dir in env::split_paths(path_var) {
        for name in &candidates {
            let candidate = dir.join(name);
            if candidate.is_file() && accept(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn is_usable_system_binary(spec: &BuiltinLspSpec, candidate: &Path) -> bool {
    if spec.id == RUST_ANALYZER_ID {
        // rustup places a rust-analyzer proxy shim on PATH even when the component is absent.
        return probe_command_succeeds(candidate, &["--version"], SYSTEM_BINARY_PROBE_TIMEOUT);
    }
    true
}

fn probe_command_succeeds(program: &Path, args: &[&str], timeout: Duration) -> bool {
    let mut cmd = hidden_command(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                thread::sleep(PROBE_POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn emit_progress(
    on_progress: &mut dyn FnMut(LspInstallProgress),
    server_id: &str,
    stage: LspInstallStage,
    percent: Option<u8>,
    message: impl Into<String>,
    detail: Option<String>,
) {
    on_progress(LspInstallProgress {
        server_id: server_id.to_owned(),
        stage,
        percent,
        message: message.into(),
        detail,
    });
}

fn install_rust_analyzer(
    spec: &BuiltinLspSpec,
    lsp_dir: &Path,
    on_progress: &mut dyn FnMut(LspInstallProgress),
) -> Result<PathBuf, AppError> {
    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Preparing,
        None,
        "Preparing rust-analyzer download…",
        None,
    );
    let (url, archive_kind) = rust_analyzer_release_asset(env::consts::OS, env::consts::ARCH)?;
    let curl = find_on_path("curl")
        .ok_or_else(|| AppError::Lsp("curl is required to download rust-analyzer".into()))?;
    let temp = tempfile::tempdir_in(lsp_dir)
        .map_err(|e| AppError::Lsp(format!("could not create temp directory: {}", e.kind())))?;
    let archive_path = temp.path().join(format!("rust-analyzer.{archive_kind}"));

    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Downloading,
        None,
        "Downloading rust-analyzer…",
        None,
    );
    let mut last_emit = Instant::now() - PROGRESS_EMIT_INTERVAL;
    let mut last_percent: Option<u8> = None;
    let archive_str = archive_path.to_string_lossy().into_owned();
    run_install_command_streaming(
        &curl,
        &[
            "--fail",
            "--location",
            "--show-error",
            "--connect-timeout",
            "15",
            "--max-time",
            "180",
            "--output",
            &archive_str,
            url,
        ],
        None,
        &[],
        "curl download rust-analyzer",
        |line| !is_curl_progress_noise(line),
        &mut |is_stderr, line| {
            if !is_stderr {
                return;
            }
            let Some(parsed) = parse_curl_progress_chunk(line) else {
                return;
            };
            let percent_changed = parsed.percent.is_some() && parsed.percent != last_percent;
            if !percent_changed && last_emit.elapsed() < PROGRESS_EMIT_INTERVAL {
                return;
            }
            last_emit = Instant::now();
            if parsed.percent.is_some() {
                last_percent = parsed.percent;
            }
            let message = match parsed.percent {
                Some(pct) => format!("Downloading rust-analyzer… {pct}%"),
                None => "Downloading rust-analyzer…".to_owned(),
            };
            emit_progress(
                on_progress,
                &spec.id,
                LspInstallStage::Downloading,
                parsed.percent,
                message,
                parsed.detail,
            );
        },
    )?;

    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Extracting,
        None,
        "Extracting rust-analyzer archive…",
        None,
    );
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
        let extract_str = extract_dir.to_string_lossy().into_owned();
        run_install_command_streaming(
            &tar,
            &["-xf", &archive_str, "-C", &extract_str],
            None,
            &[],
            "extract rust-analyzer archive",
            |line| !line.trim().is_empty(),
            &mut |_, _| {},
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
        cmd.args(["-dc", &archive_str])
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

    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Verifying,
        None,
        "Verifying rust-analyzer binary…",
        None,
    );
    if !target_bin.is_file() {
        return Err(AppError::Lsp(
            "rust-analyzer binary was not found after installation".into(),
        ));
    }
    Ok(target_bin)
}

fn install_npm_server(
    spec: &BuiltinLspSpec,
    lsp_dir: &Path,
    on_progress: &mut dyn FnMut(LspInstallProgress),
) -> Result<PathBuf, AppError> {
    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Preparing,
        None,
        format!("Preparing npm install for {}…", spec.id),
        None,
    );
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
        "--loglevel=http",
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
    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Installing,
        None,
        format!("Installing {} via npm…", spec.id),
        None,
    );
    let mut last_emit = Instant::now() - PROGRESS_EMIT_INTERVAL;
    let label = format!("npm install {}", spec.id);
    run_install_command_streaming(
        &npm,
        &args,
        None,
        &[],
        &label,
        |line| !line.trim().is_empty(),
        &mut |_, line| {
            if last_emit.elapsed() < PROGRESS_EMIT_INTERVAL {
                return;
            }
            let Some(detail) = sanitize_install_progress_line(line) else {
                return;
            };
            last_emit = Instant::now();
            emit_progress(
                on_progress,
                &spec.id,
                LspInstallStage::Installing,
                None,
                format!("Installing {} via npm…", spec.id),
                Some(detail),
            );
        },
    )?;
    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Verifying,
        None,
        format!("Verifying {} executable…", spec.id),
        None,
    );
    let bin = managed_binary_path(spec, lsp_dir);
    if !bin.is_file() {
        return Err(AppError::Lsp(format!(
            "{} executable was not found after npm install",
            spec.id
        )));
    }
    Ok(bin)
}

fn install_gopls(
    spec: &BuiltinLspSpec,
    lsp_dir: &Path,
    on_progress: &mut dyn FnMut(LspInstallProgress),
) -> Result<PathBuf, AppError> {
    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Preparing,
        None,
        "Preparing go install gopls…",
        None,
    );
    let go = find_on_path("go")
        .ok_or_else(|| AppError::Lsp("go toolchain was not found on PATH".into()))?;
    let target_dir = lsp_dir.join(GOPLS_ID);
    fs::create_dir_all(&target_dir)
        .map_err(|e| AppError::Lsp(format!("could not create target dir: {}", e.kind())))?;
    let gobin = target_dir.to_string_lossy().into_owned();
    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Installing,
        None,
        "Downloading & building gopls…",
        None,
    );
    let mut last_emit = Instant::now() - PROGRESS_EMIT_INTERVAL;
    run_install_command_streaming(
        &go,
        &["install", "-v", "golang.org/x/tools/gopls@latest"],
        None,
        &[("GOBIN", &gobin)],
        "go install gopls",
        |line| !line.trim().is_empty(),
        &mut |_, line| {
            if last_emit.elapsed() < PROGRESS_EMIT_INTERVAL {
                return;
            }
            let Some(detail) = sanitize_install_progress_line(line) else {
                return;
            };
            last_emit = Instant::now();
            emit_progress(
                on_progress,
                &spec.id,
                LspInstallStage::Installing,
                None,
                "Downloading & building gopls…",
                Some(detail),
            );
        },
    )?;
    emit_progress(
        on_progress,
        &spec.id,
        LspInstallStage::Verifying,
        None,
        "Verifying gopls executable…",
        None,
    );
    let bin = managed_binary_path(spec, lsp_dir);
    if !bin.is_file() {
        return Err(AppError::Lsp(
            "gopls executable was not found after go install".into(),
        ));
    }
    Ok(bin)
}

fn spawn_line_reader<R: Read + Send + 'static>(
    mut reader: R,
    is_stderr: bool,
    tx: mpsc::Sender<(bool, String)>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buf = [0u8; STREAM_CHUNK_BYTES];
        let mut pending = Vec::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    for &byte in &buf[..n] {
                        if byte == b'\n' || byte == b'\r' {
                            if !pending.is_empty() {
                                let line = String::from_utf8_lossy(&pending).into_owned();
                                pending.clear();
                                if tx.send((is_stderr, line)).is_err() {
                                    return;
                                }
                            }
                        } else if pending.len() < MAX_LINE_BUFFER_BYTES {
                            pending.push(byte);
                        }
                    }
                }
                Err(_) => break,
            }
        }
        if !pending.is_empty() {
            let line = String::from_utf8_lossy(&pending).into_owned();
            let _ = tx.send((is_stderr, line));
        }
    })
}

fn run_install_command_streaming(
    program: &Path,
    args: &[&str],
    cwd: Option<&Path>,
    envs: &[(&str, &str)],
    label: &str,
    is_error_line: fn(&str) -> bool,
    on_line: &mut dyn FnMut(bool, &str),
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
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Lsp(format!("{label} failed to start: {}", e.kind())))?;

    let (tx, rx) = mpsc::channel();
    let stdout_handle = child
        .stdout
        .take()
        .map(|out| spawn_line_reader(out, false, tx.clone()));
    let stderr_handle = child
        .stderr
        .take()
        .map(|err| spawn_line_reader(err, true, tx.clone()));
    drop(tx);

    let mut last_error: Option<String> = None;
    for (is_stderr, line) in rx {
        if is_stderr && is_error_line(&line) {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                last_error = Some(trimmed.to_owned());
            }
        }
        on_line(is_stderr, &line);
    }

    if let Some(handle) = stdout_handle {
        let _ = handle.join();
    }
    if let Some(handle) = stderr_handle {
        let _ = handle.join();
    }

    let status = child
        .wait()
        .map_err(|e| AppError::Lsp(format!("{label} did not finish: {}", e.kind())))?;
    if !status.success() {
        let detail = last_error.as_deref().unwrap_or("unknown error");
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

    #[test]
    fn line_reader_splits_carriage_returns_and_newlines() {
        let input = std::io::Cursor::new(
            b" 10 30.0M   10 3.0M    0     0  5.0M      0  0:00:06  0:00:01  0:00:05 5.0M\r 50 30.0M   50 15.0M    0     0  6.0M      0  0:00:05  0:00:02  0:00:03 6.0M\ncurl: (22) error"
                .to_vec(),
        );
        let (tx, rx) = mpsc::channel();
        let handle = spawn_line_reader(input, true, tx);
        let lines: Vec<(bool, String)> = rx.into_iter().collect();
        handle.join().unwrap();

        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|(is_stderr, _)| *is_stderr));
        assert_eq!(
            parse_curl_progress_chunk(&lines[0].1).unwrap().percent,
            Some(10)
        );
        assert_eq!(
            parse_curl_progress_chunk(&lines[1].1).unwrap().percent,
            Some(50)
        );
        assert!(!is_curl_progress_noise(&lines[2].1));
    }

    #[test]
    fn path_matching_skips_rejected_shims_and_falls_back_to_usable_binary() {
        let dir = tempfile::tempdir().unwrap();
        let shim_dir = dir.path().join("shim");
        let real_dir = dir.path().join("real");
        fs::create_dir_all(&shim_dir).unwrap();
        fs::create_dir_all(&real_dir).unwrap();

        let bin_name = if cfg!(windows) {
            "rust-analyzer.exe"
        } else {
            "rust-analyzer"
        };
        let shim = shim_dir.join(bin_name);
        let real = real_dir.join(bin_name);
        fs::write(&shim, b"shim").unwrap();
        fs::write(&real, b"real").unwrap();

        let joined = env::join_paths([&shim_dir, &real_dir]).unwrap();
        let found = find_on_path_matching("rust-analyzer", &joined, &mut |p| p == real);
        assert_eq!(found.as_deref(), Some(real.as_path()));

        let none = find_on_path_matching("rust-analyzer", &joined, &mut |_| false);
        assert!(none.is_none());
    }

    #[test]
    fn medium_probe_command_distinguishes_success_and_failure() {
        #[cfg(windows)]
        let (prog, ok_args, fail_args) = (
            Path::new("cmd.exe"),
            ["/C", "exit", "0"].as_slice(),
            ["/C", "exit", "1"].as_slice(),
        );
        #[cfg(not(windows))]
        let (prog, ok_args, fail_args) = (
            Path::new("/bin/sh"),
            ["-c", "exit 0"].as_slice(),
            ["-c", "exit 1"].as_slice(),
        );

        assert!(probe_command_succeeds(
            prog,
            ok_args,
            SYSTEM_BINARY_PROBE_TIMEOUT
        ));
        assert!(!probe_command_succeeds(
            prog,
            fail_args,
            SYSTEM_BINARY_PROBE_TIMEOUT
        ));
    }
}
