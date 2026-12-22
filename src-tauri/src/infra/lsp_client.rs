//! Stdio JSON-RPC 2.0 LSP client runtime, diagnostics cache, and debug log buffer.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use nod_core::features::lsp::model::{
    DebugLogEntry, DebugLogLevel, DiagnosticsPayload, LspDiagnostic, LspHoverResult,
    LspInstallProgress, LspInstallStage, LspLocation, LspReference, LspServerStatus,
    LspServerStatusEvent, LspSessionState, MAX_DEBUG_LOGS, MAX_LSP_REFERENCES,
};
use nod_core::features::lsp::service::{
    builtin_server_id_for_language, classify_stderr_log_level, decode_jsonrpc_frame,
    encode_jsonrpc_message, extract_line_preview, lsp_language_id_for_path,
    parse_definition_locations, parse_hover_contents, parse_publish_diagnostics, path_to_file_uri,
};
use nod_core::features::settings::model::CustomLspServerConfig;
use nod_core::shared::clock::{unix_to_rfc3339, Clock};
use nod_core::shared::rel_path::validate_rel_path;
use nod_core::AppError;
use serde_json::{json, Value};

use super::clock::SystemClock;
use super::lsp_installer::{
    default_lsp_dir, hidden_command, install_builtin_server_with_progress, list_server_statuses,
    resolve_server_command, uninstall_builtin_server,
};
use super::path_guard::resolve_in_worktree;

const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(600);
const READ_CHUNK_BYTES: usize = 8192;
const MAX_SOURCE_READ_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum LspRuntimeEvent {
    Diagnostics(DiagnosticsPayload),
    DebugLog(DebugLogEntry),
    InstallProgress(LspInstallProgress),
    ServerStatus(LspServerStatusEvent),
}

pub type LspEventSink = Arc<dyn Fn(LspRuntimeEvent) + Send + Sync>;
type PendingRequests = Arc<Mutex<HashMap<i64, mpsc::Sender<Result<Value, AppError>>>>>;
type DiagnosticsMap = Arc<Mutex<HashMap<(String, String), Vec<LspDiagnostic>>>>;
type DocumentsMap = Arc<Mutex<HashMap<(String, String), String>>>;

struct LspSession {
    worktree_path: String,
    stdin: Arc<Mutex<ChildStdin>>,
    child: Mutex<Child>,
    pending: PendingRequests,
    opened_uris: Mutex<HashSet<String>>,
    next_id: AtomicI64,
}

impl LspSession {
    fn send_raw(stdin: &Arc<Mutex<ChildStdin>>, value: &Value) -> Result<(), AppError> {
        let body = serde_json::to_string(value)
            .map_err(|e| AppError::Lsp(format!("could not encode LSP message: {e}")))?;
        let frame = encode_jsonrpc_message(&body);
        let mut guard = stdin
            .lock()
            .map_err(|_| AppError::Lsp("LSP stdin lock poisoned".into()))?;
        guard
            .write_all(&frame)
            .and_then(|()| guard.flush())
            .map_err(|e| AppError::Lsp(format!("failed writing to LSP server: {}", e.kind())))
    }

    fn send_notification(&self, method: &str, params: Value) -> Result<(), AppError> {
        Self::send_raw(
            &self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
            }),
        )
    }

    fn send_request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        {
            let mut pending = self
                .pending
                .lock()
                .map_err(|_| AppError::Lsp("LSP pending lock poisoned".into()))?;
            pending.insert(id, tx);
        }
        if let Err(err) = Self::send_raw(
            &self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            }),
        ) {
            if let Ok(mut pending) = self.pending.lock() {
                pending.remove(&id);
            }
            return Err(err);
        }
        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => {
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&id);
                }
                Err(AppError::Timeout(format!(
                    "LSP request `{method}` timed out"
                )))
            }
        }
    }

    fn sync_document(
        &self,
        rel_path: &str,
        language_id: &str,
        content: &str,
        version: i32,
        saved: bool,
    ) -> Result<(), AppError> {
        let abs = format!("{}/{}", self.worktree_path.trim_end_matches('/'), rel_path);
        let uri = path_to_file_uri(&abs);
        let mut opened = self
            .opened_uris
            .lock()
            .map_err(|_| AppError::Lsp("LSP opened lock poisoned".into()))?;
        if opened.insert(uri.clone()) {
            drop(opened);
            self.send_notification(
                "textDocument/didOpen",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": language_id,
                        "version": version,
                        "text": content,
                    }
                }),
            )?;
        } else {
            drop(opened);
            self.send_notification(
                "textDocument/didChange",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "version": version,
                    },
                    "contentChanges": [{ "text": content }],
                }),
            )?;
        }
        if saved {
            self.send_notification(
                "textDocument/didSave",
                json!({
                    "textDocument": { "uri": uri },
                    "text": content,
                }),
            )?;
        }
        Ok(())
    }

    fn shutdown(&self) {
        let _ = self.send_request("shutdown", Value::Null, SHUTDOWN_TIMEOUT);
        let _ = self.send_notification("exit", Value::Null);
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub struct LspRuntime {
    lsp_dir: PathBuf,
    sessions: Mutex<HashMap<(String, String), Arc<LspSession>>>,
    last_errors: Mutex<HashMap<(String, String), String>>,
    diagnostics: DiagnosticsMap,
    documents: DocumentsMap,
    logs: Arc<Mutex<VecDeque<DebugLogEntry>>>,
    install_progress: Mutex<HashMap<String, LspInstallProgress>>,
    sink: Mutex<Option<LspEventSink>>,
    clock: Arc<dyn Clock>,
}

impl Default for LspRuntime {
    fn default() -> Self {
        let lsp_dir = default_lsp_dir().unwrap_or_else(|_| PathBuf::from(".nod-lsp"));
        Self::with_dir(lsp_dir, Arc::new(SystemClock))
    }
}

impl LspRuntime {
    pub fn with_dir(lsp_dir: PathBuf, clock: Arc<dyn Clock>) -> Self {
        Self {
            lsp_dir,
            sessions: Mutex::new(HashMap::new()),
            last_errors: Mutex::new(HashMap::new()),
            diagnostics: Arc::new(Mutex::new(HashMap::new())),
            documents: Arc::new(Mutex::new(HashMap::new())),
            logs: Arc::new(Mutex::new(VecDeque::new())),
            install_progress: Mutex::new(HashMap::new()),
            sink: Mutex::new(None),
            clock,
        }
    }

    pub fn set_event_sink(&self, sink: LspEventSink) {
        if let Ok(mut guard) = self.sink.lock() {
            *guard = Some(sink);
        }
    }

    fn emit(&self, event: LspRuntimeEvent) {
        if let Ok(guard) = self.sink.lock() {
            if let Some(sink) = guard.as_ref() {
                sink(event);
            }
        }
    }

    pub fn push_log(
        &self,
        level: DebugLogLevel,
        source: &str,
        message: String,
        detail: Option<String>,
    ) {
        let entry = DebugLogEntry {
            timestamp: unix_to_rfc3339(self.clock.now_unix()),
            level,
            source: source.to_owned(),
            message,
            detail,
        };
        if let Ok(mut logs) = self.logs.lock() {
            if logs.len() >= MAX_DEBUG_LOGS {
                logs.pop_front();
            }
            logs.push_back(entry.clone());
        }
        self.emit(LspRuntimeEvent::DebugLog(entry));
    }

    fn report_install_progress(&self, progress: LspInstallProgress) {
        if let Ok(mut map) = self.install_progress.lock() {
            if matches!(
                progress.stage,
                LspInstallStage::Completed | LspInstallStage::Failed
            ) {
                map.remove(&progress.server_id);
            } else {
                map.insert(progress.server_id.clone(), progress.clone());
            }
        }
        self.emit(LspRuntimeEvent::InstallProgress(progress));
    }

    fn report_server_status(
        &self,
        worktree_id: &str,
        server_id: &str,
        state: LspSessionState,
        message: Option<String>,
    ) {
        if let Ok(mut errors) = self.last_errors.lock() {
            let key = (worktree_id.to_owned(), server_id.to_owned());
            if state == LspSessionState::Error {
                if let Some(msg) = &message {
                    errors.insert(key, msg.clone());
                }
            } else {
                errors.remove(&key);
            }
        }
        self.emit(LspRuntimeEvent::ServerStatus(LspServerStatusEvent {
            worktree_id: worktree_id.to_owned(),
            server_id: server_id.to_owned(),
            state,
            message,
        }));
    }

    pub fn list_servers(
        &self,
        custom_servers: &BTreeMap<String, CustomLspServerConfig>,
    ) -> Vec<LspServerStatus> {
        let mut running_by_server: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if let Ok(sessions) = self.sessions.lock() {
            for (wt_id, server_id) in sessions.keys() {
                running_by_server
                    .entry(server_id.clone())
                    .or_default()
                    .push(wt_id.clone());
            }
        }
        let mut statuses = list_server_statuses(&self.lsp_dir, custom_servers, &running_by_server);
        if let Ok(in_progress) = self.install_progress.lock() {
            for status in &mut statuses {
                status.install_progress = in_progress.get(&status.id).cloned();
            }
        }
        if let Ok(errors) = self.last_errors.lock() {
            for status in &mut statuses {
                for ((wt_id, sid), msg) in errors.iter() {
                    if sid == &status.id {
                        status.worktree_errors.insert(wt_id.clone(), msg.clone());
                    }
                }
            }
        }
        statuses
    }

    pub fn install_server(
        &self,
        server_id: &str,
        custom_servers: &BTreeMap<String, CustomLspServerConfig>,
    ) -> Result<LspServerStatus, AppError> {
        self.push_log(
            DebugLogLevel::Info,
            "lsp:installer",
            format!("Installing {server_id}…"),
            None,
        );
        self.report_install_progress(LspInstallProgress {
            server_id: server_id.to_owned(),
            stage: LspInstallStage::Preparing,
            percent: None,
            message: format!("Preparing {server_id}…"),
            detail: None,
        });
        let result =
            install_builtin_server_with_progress(server_id, &self.lsp_dir, &mut |progress| {
                self.report_install_progress(progress);
            });
        match result {
            Ok(path) => {
                let path_str = path.to_string_lossy().into_owned();
                self.report_install_progress(LspInstallProgress {
                    server_id: server_id.to_owned(),
                    stage: LspInstallStage::Completed,
                    percent: Some(100),
                    message: format!("Installed {server_id}."),
                    detail: Some(path_str.clone()),
                });
                self.push_log(
                    DebugLogLevel::Info,
                    "lsp:installer",
                    format!("Installed {server_id}"),
                    Some(path_str),
                );
                self.list_servers(custom_servers)
                    .into_iter()
                    .find(|s| s.id == server_id)
                    .ok_or_else(|| AppError::NotFound(format!("LSP server {server_id}")))
            }
            Err(err) => {
                let err_msg = err.to_string();
                self.report_install_progress(LspInstallProgress {
                    server_id: server_id.to_owned(),
                    stage: LspInstallStage::Failed,
                    percent: None,
                    message: format!("Failed to install {server_id}"),
                    detail: Some(err_msg),
                });
                self.push_log(
                    DebugLogLevel::Error,
                    "lsp:installer",
                    format!("Failed to install {server_id}: {err}"),
                    None,
                );
                Err(err)
            }
        }
    }

    pub fn uninstall_server(&self, server_id: &str) -> Result<(), AppError> {
        self.stop_server_everywhere(server_id);
        uninstall_builtin_server(server_id, &self.lsp_dir)?;
        self.push_log(
            DebugLogLevel::Info,
            "lsp:installer",
            format!("Uninstalled managed {server_id}"),
            None,
        );
        Ok(())
    }

    pub fn restart_server(&self, worktree_id: &str, server_id: &str) {
        let removed = self
            .sessions
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&(worktree_id.to_owned(), server_id.to_owned())));
        if let Some(session) = removed {
            session.shutdown();
            self.report_server_status(worktree_id, server_id, LspSessionState::Stopped, None);
            self.push_log(
                DebugLogLevel::Info,
                &format!("lsp:{server_id}"),
                format!(
                    "Stopped server for worktree {worktree_id}; it will restart on next file sync"
                ),
                None,
            );
        }
    }

    fn stop_server_everywhere(&self, server_id: &str) {
        let matching: Vec<(String, Arc<LspSession>)> = self
            .sessions
            .lock()
            .map(|mut map| {
                let keys: Vec<_> = map
                    .keys()
                    .filter(|(_, sid)| sid == server_id)
                    .cloned()
                    .collect();
                keys.into_iter()
                    .filter_map(|k| map.remove(&k).map(|s| (k.0, s)))
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(mut errors) = self.last_errors.lock() {
            errors.retain(|(_, sid), _| sid != server_id);
        }
        for (wt_id, session) in matching {
            session.shutdown();
            self.report_server_status(&wt_id, server_id, LspSessionState::Stopped, None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_document(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        rel_path: &str,
        language_id: Option<&str>,
        content: &str,
        version: i32,
        saved: bool,
        enabled: bool,
        custom_servers: &BTreeMap<String, CustomLspServerConfig>,
    ) -> Result<bool, AppError> {
        validate_rel_path(rel_path)?;
        if let Ok(mut docs) = self.documents.lock() {
            docs.insert(
                (worktree_id.to_owned(), rel_path.to_owned()),
                content.to_owned(),
            );
        }
        if !enabled {
            return Ok(false);
        }
        let Some(lang) = language_id.or_else(|| lsp_language_id_for_path(rel_path)) else {
            return Ok(false);
        };
        let Some(server_id) = select_server_id_for_language(lang, custom_servers) else {
            return Ok(false);
        };
        let Some(session) =
            self.get_or_start_session(worktree_id, worktree_path, &server_id, custom_servers)?
        else {
            return Ok(false);
        };
        if let Err(err) = session.sync_document(rel_path, lang, content, version, saved) {
            self.drop_broken_session(worktree_id, &server_id, &err);
            return Err(err);
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn goto_definition(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        rel_path: &str,
        language_id: Option<&str>,
        line: u32,
        character: u32,
        enabled: bool,
        custom_servers: &BTreeMap<String, CustomLspServerConfig>,
    ) -> Result<Vec<LspLocation>, AppError> {
        validate_rel_path(rel_path)?;
        if !enabled {
            return Ok(Vec::new());
        }
        let Some(lang) = language_id.or_else(|| lsp_language_id_for_path(rel_path)) else {
            return Ok(Vec::new());
        };
        let Some(server_id) = select_server_id_for_language(lang, custom_servers) else {
            return Ok(Vec::new());
        };
        let Some(session) =
            self.get_or_start_session(worktree_id, worktree_path, &server_id, custom_servers)?
        else {
            return Ok(Vec::new());
        };
        let abs = format!("{}/{}", worktree_path.trim_end_matches('/'), rel_path);
        let result = session.send_request(
            "textDocument/definition",
            json!({
                "textDocument": { "uri": path_to_file_uri(&abs) },
                "position": { "line": line, "character": character },
            }),
            REQUEST_TIMEOUT,
        )?;
        Ok(parse_definition_locations(
            &result,
            worktree_id,
            worktree_path,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn references(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        rel_path: &str,
        language_id: Option<&str>,
        line: u32,
        character: u32,
        include_declaration: bool,
        enabled: bool,
        custom_servers: &BTreeMap<String, CustomLspServerConfig>,
    ) -> Result<Vec<LspReference>, AppError> {
        validate_rel_path(rel_path)?;
        if !enabled {
            return Ok(Vec::new());
        }
        let Some(lang) = language_id.or_else(|| lsp_language_id_for_path(rel_path)) else {
            return Ok(Vec::new());
        };
        let Some(server_id) = select_server_id_for_language(lang, custom_servers) else {
            return Ok(Vec::new());
        };
        let Some(session) =
            self.get_or_start_session(worktree_id, worktree_path, &server_id, custom_servers)?
        else {
            return Ok(Vec::new());
        };
        let abs = format!("{}/{}", worktree_path.trim_end_matches('/'), rel_path);
        let result = session.send_request(
            "textDocument/references",
            json!({
                "textDocument": { "uri": path_to_file_uri(&abs) },
                "position": { "line": line, "character": character },
                "context": { "includeDeclaration": include_declaration },
            }),
            REQUEST_TIMEOUT,
        )?;
        let mut locations = parse_definition_locations(&result, worktree_id, worktree_path);
        locations.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.character.cmp(&b.character))
        });
        locations.dedup();
        locations.truncate(MAX_LSP_REFERENCES);

        let mut source_cache: HashMap<String, Option<String>> = HashMap::new();
        let mut out = Vec::with_capacity(locations.len());
        for loc in locations {
            let source = source_cache.entry(loc.path.clone()).or_insert_with(|| {
                if let Ok(docs) = self.documents.lock() {
                    if let Some(text) = docs.get(&(worktree_id.to_owned(), loc.path.clone())) {
                        return Some(text.clone());
                    }
                }
                read_worktree_source_fallback(worktree_path, &loc.path)
            });
            let line_no = loc.line as usize + 1;
            let preview = source
                .as_deref()
                .map(|text| extract_line_preview(text, line_no))
                .unwrap_or_default();
            out.push(LspReference {
                worktree_id: loc.worktree_id,
                path: loc.path,
                line: line_no,
                column: loc.character as usize + 1,
                preview,
            });
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn hover(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        rel_path: &str,
        language_id: Option<&str>,
        line: u32,
        character: u32,
        enabled: bool,
        custom_servers: &BTreeMap<String, CustomLspServerConfig>,
    ) -> Result<Option<LspHoverResult>, AppError> {
        validate_rel_path(rel_path)?;
        if !enabled {
            return Ok(None);
        }
        let Some(lang) = language_id.or_else(|| lsp_language_id_for_path(rel_path)) else {
            return Ok(None);
        };
        let Some(server_id) = select_server_id_for_language(lang, custom_servers) else {
            return Ok(None);
        };
        let Some(session) =
            self.get_or_start_session(worktree_id, worktree_path, &server_id, custom_servers)?
        else {
            return Ok(None);
        };
        let abs = format!("{}/{}", worktree_path.trim_end_matches('/'), rel_path);
        let result = session.send_request(
            "textDocument/hover",
            json!({
                "textDocument": { "uri": path_to_file_uri(&abs) },
                "position": { "line": line, "character": character },
            }),
            REQUEST_TIMEOUT,
        )?;
        Ok(
            parse_hover_contents(&result).map(|contents| LspHoverResult {
                contents,
                line: line as usize + 1,
                column: character as usize + 1,
            }),
        )
    }

    pub fn diagnostics(&self, worktree_id: &str) -> Vec<LspDiagnostic> {
        let mut all = Vec::new();
        if let Ok(map) = self.diagnostics.lock() {
            for ((wt, _), items) in map.iter() {
                if wt == worktree_id {
                    all.extend(items.iter().cloned());
                }
            }
        }
        all.sort_by(|a, b| {
            a.severity
                .cmp(&b.severity)
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.column.cmp(&b.column))
        });
        all
    }

    pub fn debug_logs(&self) -> Vec<DebugLogEntry> {
        self.logs
            .lock()
            .map(|logs| logs.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_debug_logs(&self) {
        if let Ok(mut logs) = self.logs.lock() {
            logs.clear();
        }
    }

    pub fn active_servers_for_worktrees(
        &self,
        worktree_ids: &[String],
    ) -> HashMap<String, Vec<String>> {
        let wanted: HashSet<&str> = worktree_ids.iter().map(String::as_str).collect();
        let mut by_worktree: HashMap<String, Vec<String>> = HashMap::new();
        if let Ok(sessions) = self.sessions.lock() {
            for (wt_id, server_id) in sessions.keys() {
                if wanted.contains(wt_id.as_str()) {
                    by_worktree
                        .entry(wt_id.clone())
                        .or_default()
                        .push(server_id.clone());
                }
            }
        }
        for servers in by_worktree.values_mut() {
            servers.sort();
            servers.dedup();
        }
        by_worktree
    }

    pub fn shutdown_worktrees(&self, worktree_ids: &[String]) {
        if worktree_ids.is_empty() {
            return;
        }
        let wanted: HashSet<&str> = worktree_ids.iter().map(String::as_str).collect();
        let to_stop: Vec<(String, String, Arc<LspSession>)> = self
            .sessions
            .lock()
            .map(|mut map| {
                let keys: Vec<(String, String)> = map
                    .keys()
                    .filter(|(wt_id, _)| wanted.contains(wt_id.as_str()))
                    .cloned()
                    .collect();
                keys.into_iter()
                    .filter_map(|k| map.remove(&k).map(|s| (k.0, k.1, s)))
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(mut errors) = self.last_errors.lock() {
            errors.retain(|(wt_id, _), _| !wanted.contains(wt_id.as_str()));
        }
        if let Ok(mut diags) = self.diagnostics.lock() {
            diags.retain(|(wt_id, _), _| !wanted.contains(wt_id.as_str()));
        }
        if let Ok(mut docs) = self.documents.lock() {
            docs.retain(|(wt_id, _), _| !wanted.contains(wt_id.as_str()));
        }
        for (wt_id, server_id, session) in to_stop {
            session.shutdown();
            self.report_server_status(&wt_id, &server_id, LspSessionState::Stopped, None);
        }
    }

    pub fn shutdown_all(&self) {
        let all: Vec<Arc<LspSession>> = self
            .sessions
            .lock()
            .map(|mut map| map.drain().map(|(_, s)| s).collect())
            .unwrap_or_default();
        for session in all {
            session.shutdown();
        }
    }

    fn drop_broken_session(&self, worktree_id: &str, server_id: &str, err: &AppError) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(session) = sessions.remove(&(worktree_id.to_owned(), server_id.to_owned()))
            {
                session.shutdown();
            }
        }
        self.report_server_status(
            worktree_id,
            server_id,
            LspSessionState::Error,
            Some(err.to_string()),
        );
        self.push_log(
            DebugLogLevel::Error,
            &format!("lsp:{server_id}"),
            format!("LSP session error: {err}"),
            None,
        );
    }

    fn get_or_start_session(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        server_id: &str,
        custom_servers: &BTreeMap<String, CustomLspServerConfig>,
    ) -> Result<Option<Arc<LspSession>>, AppError> {
        let key = (worktree_id.to_owned(), server_id.to_owned());
        if let Ok(sessions) = self.sessions.lock() {
            if let Some(existing) = sessions.get(&key) {
                return Ok(Some(Arc::clone(existing)));
            }
        }

        let Some((program, args, _source)) =
            resolve_server_command(server_id, &self.lsp_dir, custom_servers)
        else {
            return Ok(None);
        };

        let session = self.spawn_session(worktree_id, worktree_path, server_id, &program, &args)?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| AppError::Lsp("LSP sessions lock poisoned".into()))?;
        if let Some(existing) = sessions.get(&key) {
            session.shutdown();
            return Ok(Some(Arc::clone(existing)));
        }
        sessions.insert(key, Arc::clone(&session));
        Ok(Some(session))
    }

    fn spawn_session(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        server_id: &str,
        program: &Path,
        args: &[String],
    ) -> Result<Arc<LspSession>, AppError> {
        self.report_server_status(worktree_id, server_id, LspSessionState::Starting, None);
        let mut cmd = hidden_command(program);
        cmd.args(args)
            .current_dir(worktree_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| {
            let msg = format!("failed to start {server_id}: {}", e.kind());
            self.report_server_status(
                worktree_id,
                server_id,
                LspSessionState::Error,
                Some(msg.clone()),
            );
            self.push_log(
                DebugLogLevel::Error,
                &format!("lsp:{server_id}"),
                msg.clone(),
                None,
            );
            AppError::Lsp(msg)
        })?;

        let stdin = Arc::new(Mutex::new(
            child
                .stdin
                .take()
                .ok_or_else(|| AppError::Lsp("missing LSP stdin".into()))?,
        ));
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::Lsp("missing LSP stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| AppError::Lsp("missing LSP stderr".into()))?;

        let pending: PendingRequests = Arc::new(Mutex::new(HashMap::new()));
        let last_stderr: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let session = Arc::new(LspSession {
            worktree_path: worktree_path.to_owned(),
            stdin: Arc::clone(&stdin),
            child: Mutex::new(child),
            pending: Arc::clone(&pending),
            opened_uris: Mutex::new(HashSet::new()),
            next_id: AtomicI64::new(1),
        });

        let sink_snapshot = self.sink.lock().ok().and_then(|g| g.clone());
        spawn_stdout_reader(
            stdout,
            Arc::clone(&stdin),
            Arc::clone(&pending),
            Arc::clone(&self.diagnostics),
            Arc::clone(&self.documents),
            Arc::clone(&self.logs),
            Arc::clone(&self.clock),
            sink_snapshot.clone(),
            worktree_id.to_owned(),
            worktree_path.to_owned(),
            server_id.to_owned(),
        );
        spawn_stderr_reader(
            stderr,
            Arc::clone(&self.logs),
            Arc::clone(&self.clock),
            sink_snapshot,
            server_id.to_owned(),
            Arc::clone(&last_stderr),
        );

        let root_uri = path_to_file_uri(worktree_path);
        let init_result = session.send_request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": root_uri,
                "workspaceFolders": [{ "uri": root_uri, "name": worktree_id }],
                "capabilities": {
                    "textDocument": {
                        "synchronization": {
                            "dynamicRegistration": false,
                            "didSave": true,
                        },
                        "publishDiagnostics": {
                            "relatedInformation": true,
                        },
                        "definition": { "linkSupport": true },
                        "references": { "dynamicRegistration": false },
                        "hover": { "contentFormat": ["markdown", "plaintext"] },
                    }
                }
            }),
            INITIALIZE_TIMEOUT,
        );
        if let Err(err) = init_result {
            session.shutdown();
            let stderr_hint = last_stderr.lock().ok().and_then(|g| g.clone());
            let status_msg = match stderr_hint {
                Some(hint) => format!("{err} — {hint}"),
                None => err.to_string(),
            };
            self.report_server_status(
                worktree_id,
                server_id,
                LspSessionState::Error,
                Some(status_msg),
            );
            self.push_log(
                DebugLogLevel::Error,
                &format!("lsp:{server_id}"),
                format!("LSP initialize failed: {err}"),
                None,
            );
            return Err(err);
        }
        session.send_notification("initialized", json!({}))?;
        self.report_server_status(worktree_id, server_id, LspSessionState::Running, None);
        self.push_log(
            DebugLogLevel::Info,
            &format!("lsp:{server_id}"),
            format!("Started {server_id} for worktree {worktree_id}"),
            Some(program.to_string_lossy().into_owned()),
        );
        Ok(session)
    }
}

fn select_server_id_for_language(
    language_id: &str,
    custom_servers: &BTreeMap<String, CustomLspServerConfig>,
) -> Option<String> {
    for (id, cfg) in custom_servers {
        if cfg.languages.iter().any(|lang| lang == language_id) {
            return Some(id.clone());
        }
    }
    builtin_server_id_for_language(language_id).map(str::to_owned)
}

#[allow(clippy::too_many_arguments)]
fn spawn_stdout_reader(
    mut stdout: impl Read + Send + 'static,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: PendingRequests,
    diagnostics: DiagnosticsMap,
    documents: DocumentsMap,
    logs: Arc<Mutex<VecDeque<DebugLogEntry>>>,
    clock: Arc<dyn Clock>,
    sink: Option<LspEventSink>,
    worktree_id: String,
    worktree_path: String,
    server_id: String,
) {
    thread::spawn(move || {
        let mut buf = Vec::with_capacity(READ_CHUNK_BYTES);
        let mut chunk = [0u8; READ_CHUNK_BYTES];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    loop {
                        match decode_jsonrpc_frame(&buf) {
                            Ok(Some((body, consumed))) => {
                                buf.drain(..consumed);
                                if let Ok(msg) = serde_json::from_str::<Value>(&body) {
                                    handle_server_message(
                                        &msg,
                                        &stdin,
                                        &pending,
                                        &diagnostics,
                                        &documents,
                                        &logs,
                                        clock.as_ref(),
                                        sink.as_ref(),
                                        &worktree_id,
                                        &worktree_path,
                                        &server_id,
                                    );
                                }
                            }
                            Ok(None) => break,
                            Err(_) => {
                                buf.clear();
                                break;
                            }
                        }
                    }
                }
            }
        }
        if let Ok(mut map) = pending.lock() {
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(AppError::Lsp(format!("{server_id} exited"))));
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn handle_server_message(
    msg: &Value,
    stdin: &Arc<Mutex<ChildStdin>>,
    pending: &PendingRequests,
    diagnostics: &DiagnosticsMap,
    documents: &DocumentsMap,
    logs: &Arc<Mutex<VecDeque<DebugLogEntry>>>,
    clock: &dyn Clock,
    sink: Option<&LspEventSink>,
    worktree_id: &str,
    worktree_path: &str,
    server_id: &str,
) {
    let method = msg.get("method").and_then(Value::as_str);
    let id = msg.get("id");

    // Response to a client request
    if method.is_none() {
        if let Some(req_id) = id.and_then(Value::as_i64) {
            let sender = pending.lock().ok().and_then(|mut map| map.remove(&req_id));
            if let Some(tx) = sender {
                let outcome = if let Some(err) = msg.get("error") {
                    let message = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("LSP request error");
                    Err(AppError::Lsp(message.to_owned()))
                } else {
                    Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                };
                let _ = tx.send(outcome);
            }
        }
        return;
    }

    let method = method.unwrap_or_default();
    // Server-to-client request: reply politely so servers don't stall waiting for capabilities/config.
    if let Some(req_id) = id {
        let result = if method == "workspace/configuration" {
            let count = msg
                .get("params")
                .and_then(|p| p.get("items"))
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            Value::Array(vec![Value::Null; count])
        } else {
            Value::Null
        };
        let _ = LspSession::send_raw(
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": result,
            }),
        );
        return;
    }

    let params = msg.get("params").unwrap_or(&Value::Null);
    match method {
        "textDocument/publishDiagnostics" => {
            let uri_rel = params.get("uri").and_then(Value::as_str).and_then(|uri| {
                nod_core::features::lsp::service::file_uri_to_rel_path(uri, worktree_path)
            });
            let source_text = uri_rel.as_deref().and_then(|rel| {
                if let Ok(docs) = documents.lock() {
                    if let Some(text) = docs.get(&(worktree_id.to_owned(), rel.to_owned())) {
                        return Some(text.clone());
                    }
                }
                read_worktree_source_fallback(worktree_path, rel)
            });
            if let Some((rel_path, items)) = parse_publish_diagnostics(
                params,
                worktree_id,
                worktree_path,
                source_text.as_deref(),
            ) {
                if let Ok(mut map) = diagnostics.lock() {
                    if items.is_empty() {
                        map.remove(&(worktree_id.to_owned(), rel_path.clone()));
                    } else {
                        map.insert((worktree_id.to_owned(), rel_path.clone()), items.clone());
                    }
                }
                if let Some(sink) = sink {
                    sink(LspRuntimeEvent::Diagnostics(DiagnosticsPayload {
                        worktree_id: worktree_id.to_owned(),
                        path: rel_path,
                        diagnostics: items,
                    }));
                }
            }
        }
        "window/logMessage" | "window/showMessage" => {
            let text = params
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                return;
            }
            let level = match params.get("type").and_then(Value::as_u64) {
                Some(1) => DebugLogLevel::Error,
                Some(2) => DebugLogLevel::Warn,
                _ => DebugLogLevel::Info,
            };
            record_bg_log(
                logs,
                clock,
                sink,
                level,
                &format!("lsp:{server_id}"),
                text.to_owned(),
            );
        }
        _ => {}
    }
}

fn spawn_stderr_reader(
    stderr: impl Read + Send + 'static,
    logs: Arc<Mutex<VecDeque<DebugLogEntry>>>,
    clock: Arc<dyn Clock>,
    sink: Option<LspEventSink>,
    server_id: String,
    last_stderr: Arc<Mutex<Option<String>>>,
) {
    thread::spawn(move || {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(mut guard) = last_stderr.lock() {
                *guard = Some(trimmed.to_owned());
            }
            let level = classify_stderr_log_level(trimmed);
            record_bg_log(
                &logs,
                clock.as_ref(),
                sink.as_ref(),
                level,
                &format!("lsp:{server_id}:stderr"),
                trimmed.to_owned(),
            );
        }
    });
}

fn record_bg_log(
    logs: &Arc<Mutex<VecDeque<DebugLogEntry>>>,
    clock: &dyn Clock,
    sink: Option<&LspEventSink>,
    level: DebugLogLevel,
    source: &str,
    message: String,
) {
    let entry = DebugLogEntry {
        timestamp: unix_to_rfc3339(clock.now_unix()),
        level,
        source: source.to_owned(),
        message,
        detail: None,
    };
    if let Ok(mut guard) = logs.lock() {
        if guard.len() >= MAX_DEBUG_LOGS {
            guard.pop_front();
        }
        guard.push_back(entry.clone());
    }
    if let Some(sink) = sink {
        sink(LspRuntimeEvent::DebugLog(entry));
    }
}

fn read_worktree_source_fallback(worktree_path: &str, rel_path: &str) -> Option<String> {
    let resolved = resolve_in_worktree(worktree_path, rel_path).ok()?;
    let meta = std::fs::metadata(&resolved).ok()?;
    if !meta.is_file() || meta.len() as usize > MAX_SOURCE_READ_BYTES {
        return None;
    }
    std::fs::read_to_string(&resolved).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nod_core::shared::clock::FakeClock;

    #[test]
    fn debug_log_ring_buffer_caps_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = LspRuntime::with_dir(dir.path().to_path_buf(), Arc::new(FakeClock::new(100)));
        for i in 0..(MAX_DEBUG_LOGS + 10) {
            runtime.push_log(DebugLogLevel::Info, "test", format!("msg {i}"), None);
        }
        let logs = runtime.debug_logs();
        assert_eq!(logs.len(), MAX_DEBUG_LOGS);
        assert_eq!(logs[0].message, "msg 10");
        runtime.clear_debug_logs();
        assert!(runtime.debug_logs().is_empty());
    }

    #[test]
    fn shutdown_worktrees_clears_cached_diagnostics_and_documents_for_target_only() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = LspRuntime::with_dir(dir.path().to_path_buf(), Arc::new(FakeClock::new(100)));
        runtime
            .diagnostics
            .lock()
            .unwrap()
            .insert(("wt1".into(), "a.rs".into()), vec![]);
        runtime
            .diagnostics
            .lock()
            .unwrap()
            .insert(("wt2".into(), "b.rs".into()), vec![]);
        runtime
            .documents
            .lock()
            .unwrap()
            .insert(("wt1".into(), "a.rs".into()), "fn main() {}".into());
        runtime
            .documents
            .lock()
            .unwrap()
            .insert(("wt2".into(), "b.rs".into()), "fn keep() {}".into());

        assert!(runtime
            .active_servers_for_worktrees(&["wt1".into()])
            .is_empty());
        runtime.shutdown_worktrees(&["wt1".into()]);

        assert!(!runtime
            .diagnostics
            .lock()
            .unwrap()
            .contains_key(&("wt1".into(), "a.rs".into())));
        assert!(runtime
            .diagnostics
            .lock()
            .unwrap()
            .contains_key(&("wt2".into(), "b.rs".into())));
        assert!(!runtime
            .documents
            .lock()
            .unwrap()
            .contains_key(&("wt1".into(), "a.rs".into())));
        assert!(runtime
            .documents
            .lock()
            .unwrap()
            .contains_key(&("wt2".into(), "b.rs".into())));
    }

    #[test]
    fn install_server_emits_progress_events_and_exposes_active_progress() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = LspRuntime::with_dir(dir.path().to_path_buf(), Arc::new(FakeClock::new(100)));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = Arc::clone(&events);
        runtime.set_event_sink(Arc::new(move |event| {
            if let LspRuntimeEvent::InstallProgress(progress) = event {
                sink_events.lock().unwrap().push(progress);
            }
        }));

        runtime.report_install_progress(LspInstallProgress {
            server_id: "rust-analyzer".into(),
            stage: LspInstallStage::Downloading,
            percent: Some(42),
            message: "Downloading rust-analyzer… 42%".into(),
            detail: Some("13.6M / 32.5M".into()),
        });
        let listed = runtime.list_servers(&BTreeMap::new());
        let ra = listed.iter().find(|s| s.id == "rust-analyzer").unwrap();
        assert_eq!(
            ra.install_progress.as_ref().and_then(|p| p.percent),
            Some(42)
        );

        let err = runtime.install_server("unknown-lsp", &BTreeMap::new());
        assert!(matches!(err, Err(AppError::InvalidInput(_))));
        let recorded = events.lock().unwrap();
        assert!(recorded
            .iter()
            .any(|p| p.server_id == "unknown-lsp" && p.stage == LspInstallStage::Preparing));
        assert!(recorded
            .iter()
            .any(|p| p.server_id == "unknown-lsp" && p.stage == LspInstallStage::Failed));
        assert!(!runtime
            .install_progress
            .lock()
            .unwrap()
            .contains_key("unknown-lsp"));
    }

    #[test]
    fn server_status_events_track_and_clear_worktree_errors() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = LspRuntime::with_dir(dir.path().to_path_buf(), Arc::new(FakeClock::new(100)));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = Arc::clone(&events);
        runtime.set_event_sink(Arc::new(move |event| {
            if let LspRuntimeEvent::ServerStatus(status) = event {
                sink_events.lock().unwrap().push(status);
            }
        }));

        runtime.report_server_status(
            "wt1",
            "rust-analyzer",
            LspSessionState::Error,
            Some("Unknown binary".into()),
        );
        let listed = runtime.list_servers(&BTreeMap::new());
        let ra = listed.iter().find(|s| s.id == "rust-analyzer").unwrap();
        assert_eq!(
            ra.worktree_errors.get("wt1").map(String::as_str),
            Some("Unknown binary")
        );

        runtime.report_server_status("wt1", "rust-analyzer", LspSessionState::Running, None);
        let listed = runtime.list_servers(&BTreeMap::new());
        let ra = listed.iter().find(|s| s.id == "rust-analyzer").unwrap();
        assert!(!ra.worktree_errors.contains_key("wt1"));

        let recorded = events.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].state, LspSessionState::Error);
        assert_eq!(recorded[1].state, LspSessionState::Running);
    }
}
