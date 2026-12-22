//! Pure LSP protocol framing, built-in server registry, URI helpers, and diagnostic formatting.

use serde_json::Value;

use super::model::{
    BuiltinLspSpec, DebugLogLevel, DiagnosticContextLine, DiagnosticSeverity, LspDiagnostic,
    LspInstallKind, LspLocation, LspServerConfig, DIAGNOSTIC_CONTEXT_RADIUS,
    MAX_DIAGNOSTIC_LINE_CHARS,
};
use crate::shared::error::AppError;
use crate::shared::rel_path::validate_rel_path;

pub const RUST_ANALYZER_ID: &str = "rust-analyzer";
pub const TYPESCRIPT_LSP_ID: &str = "typescript-language-server";
pub const GOPLS_ID: &str = "gopls";
pub const PYRIGHT_ID: &str = "pyright";
const MAX_INSTALL_DETAIL_CHARS: usize = 160;
const MAX_REFERENCE_PREVIEW_CHARS: usize = 200;
const CURL_MIN_METER_COLUMNS: usize = 9;
const MAX_PROGRESS_PERCENT: u8 = 100;
const MAX_LEVEL_HEADER_TOKENS: usize = 3;

pub trait LspManager: Send + Sync {
    /// Server configuration used for `language_id`, if any.
    fn server_config(&self, language_id: &str) -> Option<LspServerConfig>;

    /// Definition locations of the symbol at `location`.
    fn goto_definition(&self, location: &LspLocation) -> Result<Vec<LspLocation>, AppError>;

    /// Stops every running server.
    fn shutdown_all(&self);
}

/// Built-in allowlisted LSP servers that nod can download/install and run.
pub fn builtin_lsp_servers() -> Vec<BuiltinLspSpec> {
    vec![
        BuiltinLspSpec {
            id: RUST_ANALYZER_ID.into(),
            name: "rust-analyzer (Rust)".into(),
            languages: vec!["rust".into()],
            binary_name: "rust-analyzer".into(),
            args: Vec::new(),
            install_kind: LspInstallKind::GithubRelease,
            install_hint: "Downloads official rust-analyzer binary from GitHub Releases".into(),
        },
        BuiltinLspSpec {
            id: TYPESCRIPT_LSP_ID.into(),
            name: "typescript-language-server (TS / JS)".into(),
            languages: vec![
                "typescript".into(),
                "typescriptreact".into(),
                "javascript".into(),
                "javascriptreact".into(),
            ],
            binary_name: "typescript-language-server".into(),
            args: vec!["--stdio".into()],
            install_kind: LspInstallKind::NpmPackage,
            install_hint: "Installs isolated via npm into nod's managed LSP folder".into(),
        },
        BuiltinLspSpec {
            id: GOPLS_ID.into(),
            name: "gopls (Go)".into(),
            languages: vec!["go".into()],
            binary_name: "gopls".into(),
            args: vec!["serve".into()],
            install_kind: LspInstallKind::GoInstall,
            install_hint: "Installs isolated via `go install` into nod's managed LSP folder".into(),
        },
        BuiltinLspSpec {
            id: PYRIGHT_ID.into(),
            name: "pyright (Python)".into(),
            languages: vec!["python".into()],
            binary_name: "pyright-langserver".into(),
            args: vec!["--stdio".into()],
            install_kind: LspInstallKind::NpmPackage,
            install_hint: "Installs isolated via npm into nod's managed LSP folder".into(),
        },
    ]
}

/// Finds a built-in LSP spec by its identifier.
pub fn find_builtin_server(id: &str) -> Option<BuiltinLspSpec> {
    builtin_lsp_servers().into_iter().find(|spec| spec.id == id)
}

/// Maps a worktree-relative file path to an LSP `languageId`.
pub fn lsp_language_id_for_path(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some("rust"),
        "ts" | "mts" | "cts" => Some("typescript"),
        "tsx" => Some("typescriptreact"),
        "js" | "mjs" | "cjs" => Some("javascript"),
        "jsx" => Some("javascriptreact"),
        "go" => Some("go"),
        "py" | "pyi" => Some("python"),
        "json" | "jsonc" => Some("json"),
        "c" | "h" => Some("c"),
        "cc" | "cpp" | "cxx" | "hpp" => Some("cpp"),
        "lua" => Some("lua"),
        _ => None,
    }
}

/// Returns the built-in server ID handling `language_id`, if any.
pub fn builtin_server_id_for_language(language_id: &str) -> Option<&'static str> {
    match language_id {
        "rust" => Some(RUST_ANALYZER_ID),
        "typescript" | "typescriptreact" | "javascript" | "javascriptreact" => {
            Some(TYPESCRIPT_LSP_ID)
        }
        "go" => Some(GOPLS_ID),
        "python" => Some(PYRIGHT_ID),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCurlProgress {
    pub percent: Option<u8>,
    pub detail: Option<String>,
}

/// Parses a `curl` stderr progress meter or `--progress-bar` chunk.
pub fn parse_curl_progress_chunk(chunk: &str) -> Option<ParsedCurlProgress> {
    let trimmed = chunk.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(progress) = parse_curl_table_row(trimmed) {
        return Some(progress);
    }
    parse_curl_progress_bar(trimmed)
}

/// Returns true if a `curl` stderr line is progress meter chrome rather than an error message.
pub fn is_curl_progress_noise(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty()
        || trimmed.starts_with("% Total")
        || trimmed.starts_with("Dload ")
        || trimmed.starts_with("Dload\t")
        || parse_curl_progress_chunk(trimmed).is_some()
}

/// Cleans a tool stdout/stderr line for concise progress display.
pub fn sanitize_install_progress_line(line: &str) -> Option<String> {
    let mut cleaned = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for seq in chars.by_ref() {
                    if ('@'..='~').contains(&seq) {
                        break;
                    }
                }
            }
            continue;
        }
        if !ch.is_control() || ch == '\t' {
            cleaned.push(ch);
        }
    }
    let compact = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return None;
    }
    Some(compact.chars().take(MAX_INSTALL_DETAIL_CHARS).collect())
}

fn parse_curl_table_row(trimmed: &str) -> Option<ParsedCurlProgress> {
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() < CURL_MIN_METER_COLUMNS {
        return None;
    }
    let total_pct = parse_curl_pct(parts[0])?;
    let total_size = parts[1];
    let recv_pct = parse_curl_pct(parts[2])?;
    let recv_size = parts[3];
    parse_curl_pct(parts[4])?;

    let speed = parts
        .last()
        .copied()
        .filter(|s| *s != "0" && !s.contains(':'));
    let known_total = total_size != "0";
    let percent = if known_total {
        total_pct.or(recv_pct).map(|p| p.min(MAX_PROGRESS_PERCENT))
    } else {
        None
    };
    let detail = if known_total {
        match speed {
            Some(spd) => Some(format!("{recv_size} / {total_size} ({spd}/s)")),
            None => Some(format!("{recv_size} / {total_size}")),
        }
    } else if recv_size != "0" {
        match speed {
            Some(spd) => Some(format!("{recv_size} ({spd}/s)")),
            None => Some(recv_size.to_owned()),
        }
    } else {
        None
    };
    Some(ParsedCurlProgress { percent, detail })
}

fn parse_curl_pct(token: &str) -> Option<Option<u8>> {
    if token == "--" {
        return Some(None);
    }
    let value = token.parse::<u8>().ok()?;
    (value <= MAX_PROGRESS_PERCENT).then_some(Some(value))
}

fn parse_curl_progress_bar(trimmed: &str) -> Option<ParsedCurlProgress> {
    let without_pct = trimmed.strip_suffix('%')?;
    let (prefix, number) = without_pct
        .rsplit_once(char::is_whitespace)
        .unwrap_or(("", without_pct));
    if !prefix
        .chars()
        .all(|ch| matches!(ch, '#' | 'O' | '-' | '=' | ' '))
    {
        return None;
    }
    let parsed: f32 = number.parse().ok()?;
    if !(0.0..=100.0).contains(&parsed) {
        return None;
    }
    let percent = (parsed.round() as u8).min(MAX_PROGRESS_PERCENT);
    Some(ParsedCurlProgress {
        percent: Some(percent),
        detail: None,
    })
}

/// Classifies a language server stderr line by structured log level before keyword fallback.
pub fn classify_stderr_log_level(line: &str) -> DebugLogLevel {
    for token in line.split_whitespace().take(MAX_LEVEL_HEADER_TOKENS) {
        let stripped = token
            .trim_matches(|ch: char| matches!(ch, '[' | ']' | '(' | ')' | ':' | ',' | '|'))
            .to_ascii_lowercase();
        match stripped.as_str() {
            "error" | "err" | "fatal" | "panic" => return DebugLogLevel::Error,
            "warn" | "warning" => return DebugLogLevel::Warn,
            "info" | "debug" | "trace" => return DebugLogLevel::Info,
            _ => {}
        }
    }
    let lower = line.to_ascii_lowercase();
    if lower.contains("panic") || lower.contains("fatal:") || lower.starts_with("error:") {
        DebugLogLevel::Error
    } else if lower.starts_with("warning:") || lower.starts_with("warn:") {
        DebugLogLevel::Warn
    } else if has_word(&lower, "error") {
        DebugLogLevel::Error
    } else if has_word(&lower, "warn") || has_word(&lower, "warning") {
        DebugLogLevel::Warn
    } else {
        DebugLogLevel::Info
    }
}

fn has_word(haystack: &str, needle: &str) -> bool {
    haystack
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|word| word == needle)
}

/// Extracts a trimmed single-line code preview at `line_one_based` (1-based).
pub fn extract_line_preview(source: &str, line_one_based: usize) -> String {
    if source.is_empty() || line_one_based == 0 {
        return String::new();
    }
    source
        .split('\n')
        .nth(line_one_based - 1)
        .map(|raw| {
            raw.strip_suffix('\r')
                .unwrap_or(raw)
                .trim()
                .chars()
                .take(MAX_REFERENCE_PREVIEW_CHARS)
                .collect()
        })
        .unwrap_or_default()
}

/// Official GitHub Release asset URL and archive kind for `rust-analyzer`.
pub fn rust_analyzer_release_asset(
    os: &str,
    arch: &str,
) -> Result<(&'static str, &'static str), AppError> {
    match (os, arch) {
        ("windows", "x86_64") => Ok((
            "https://github.com/rust-lang/rust-analyzer/releases/latest/download/rust-analyzer-x86_64-pc-windows-msvc.zip",
            "zip",
        )),
        ("windows", "aarch64") => Ok((
            "https://github.com/rust-lang/rust-analyzer/releases/latest/download/rust-analyzer-aarch64-pc-windows-msvc.zip",
            "zip",
        )),
        ("macos", "aarch64") => Ok((
            "https://github.com/rust-lang/rust-analyzer/releases/latest/download/rust-analyzer-aarch64-apple-darwin.gz",
            "gz",
        )),
        ("macos", "x86_64") => Ok((
            "https://github.com/rust-lang/rust-analyzer/releases/latest/download/rust-analyzer-x86_64-apple-darwin.gz",
            "gz",
        )),
        ("linux", "x86_64") => Ok((
            "https://github.com/rust-lang/rust-analyzer/releases/latest/download/rust-analyzer-x86_64-unknown-linux-gnu.gz",
            "gz",
        )),
        ("linux", "aarch64") => Ok((
            "https://github.com/rust-lang/rust-analyzer/releases/latest/download/rust-analyzer-aarch64-unknown-linux-gnu.gz",
            "gz",
        )),
        _ => Err(AppError::Lsp(format!(
            "no prebuilt rust-analyzer archive for {os}/{arch}"
        ))),
    }
}

/// Encodes a JSON-RPC payload with the LSP `Content-Length` header.
pub fn encode_jsonrpc_message(body: &str) -> Vec<u8> {
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(body.as_bytes());
    out
}

/// Attempts to parse one complete LSP JSON-RPC frame from `buffer`.
///
/// Returns `Ok(Some((json_body, consumed_bytes)))` when a full frame is present,
/// or `Ok(None)` when more bytes are needed.
pub fn decode_jsonrpc_frame(buffer: &[u8]) -> Result<Option<(String, usize)>, AppError> {
    let Some(header_end) = find_header_end(buffer) else {
        return Ok(None);
    };
    let header_bytes = &buffer[..header_end];
    let header_str = std::str::from_utf8(header_bytes)
        .map_err(|_| AppError::Lsp("non-UTF-8 LSP header".into()))?;
    let mut content_length: Option<usize> = None;
    for line in header_str.split("\r\n") {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = Some(
                    value
                        .trim()
                        .parse::<usize>()
                        .map_err(|_| AppError::Lsp("invalid Content-Length header".into()))?,
                );
            }
        }
    }
    let length =
        content_length.ok_or_else(|| AppError::Lsp("missing Content-Length header".into()))?;
    let body_start = header_end + 4;
    let body_end = body_start
        .checked_add(length)
        .ok_or_else(|| AppError::Lsp("Content-Length overflow".into()))?;
    if buffer.len() < body_end {
        return Ok(None);
    }
    let body = String::from_utf8(buffer[body_start..body_end].to_vec())
        .map_err(|_| AppError::Lsp("non-UTF-8 LSP payload".into()))?;
    Ok(Some((body, body_end)))
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

/// Converts a normalized absolute path (`C:/foo/bar` or `/foo/bar`) to a `file://` URI.
pub fn path_to_file_uri(abs_path: &str) -> String {
    let normalized = abs_path.replace('\\', "/");
    let mut encoded = String::with_capacity(normalized.len() + 16);
    if normalized.starts_with('/') {
        encoded.push_str("file://");
    } else {
        encoded.push_str("file:///");
    }
    for (idx, byte) in normalized.bytes().enumerate() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~')
            || (idx == 1 && byte == b':');
        if keep {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(hex_upper(byte >> 4));
            encoded.push(hex_upper(byte & 0x0f));
        }
    }
    encoded
}

/// Converts a `file://` URI into a validated worktree-relative path, or `None` if outside.
pub fn file_uri_to_rel_path(uri: &str, worktree_root: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode(rest)?;
    let mut path = decoded.replace('\\', "/");
    // On Windows, `file:///C:/...` decodes to `/C:/...`.
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        path.remove(0);
    }
    let norm_path = normalize_drive_upper(&path);
    let norm_root = normalize_drive_upper(&worktree_root.replace('\\', "/"))
        .trim_end_matches('/')
        .to_owned();

    let rel = if is_windows_drive_path(&norm_root) {
        let lower_path = norm_path.to_ascii_lowercase();
        let lower_root = norm_root.to_ascii_lowercase();
        if !lower_path.starts_with(&lower_root) {
            return None;
        }
        norm_path[norm_root.len()..].strip_prefix('/')?
    } else {
        norm_path.strip_prefix(&norm_root)?.strip_prefix('/')?
    };

    if rel.is_empty() || validate_rel_path(rel).is_err() {
        return None;
    }
    Some(rel.to_owned())
}

fn normalize_drive_upper(path: &str) -> String {
    let b = path.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_lowercase() && b[1] == b':' {
        let mut out = path[..1].to_ascii_uppercase();
        out.push_str(&path[1..]);
        out
    } else {
        path.to_owned()
    }
}

fn is_windows_drive_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn hex_upper(nibble: u8) -> char {
    char::from(b"0123456789ABCDEF"[usize::from(nibble)])
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = from_hex(bytes[i + 1])?;
            let lo = from_hex(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Extracts surrounding source lines around `target_line` (1-based) with `radius` context lines.
pub fn extract_context_lines(
    source: &str,
    target_line: usize,
    radius: usize,
) -> Vec<DiagnosticContextLine> {
    if source.is_empty() || target_line == 0 {
        return Vec::new();
    }
    let lines: Vec<&str> = source
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let clamped = target_line.min(lines.len());
    let start = clamped.saturating_sub(radius).max(1);
    let end = (clamped + radius).min(lines.len());
    (start..=end)
        .map(|line_no| {
            let raw = lines[line_no - 1];
            let text: String = raw.chars().take(MAX_DIAGNOSTIC_LINE_CHARS).collect();
            DiagnosticContextLine {
                line: line_no,
                text,
                is_target: line_no == target_line,
            }
        })
        .collect()
}

/// Parses an LSP `textDocument/publishDiagnostics` params object into `LspDiagnostic` records.
pub fn parse_publish_diagnostics(
    params: &Value,
    worktree_id: &str,
    worktree_root: &str,
    source_text: Option<&str>,
) -> Option<(String, Vec<LspDiagnostic>)> {
    let uri = params.get("uri")?.as_str()?;
    let rel_path = file_uri_to_rel_path(uri, worktree_root)?;
    let items = params.get("diagnostics")?.as_array()?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let range = item.get("range")?;
        let start = range.get("start")?;
        let end = range.get("end").unwrap_or(start);
        let line = start.get("line")?.as_u64()? as usize + 1;
        let column = start.get("character")?.as_u64()? as usize + 1;
        let end_line = end.get("line").and_then(Value::as_u64).unwrap_or(0) as usize + 1;
        let end_column = end.get("character").and_then(Value::as_u64).unwrap_or(0) as usize + 1;
        let severity = DiagnosticSeverity::from_lsp(item.get("severity").and_then(Value::as_u64));
        let message = item
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let code = item.get("code").and_then(|c| match c {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });
        let source = item
            .get("source")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let context_lines = source_text
            .map(|text| extract_context_lines(text, line, DIAGNOSTIC_CONTEXT_RADIUS))
            .unwrap_or_default();
        out.push(LspDiagnostic {
            worktree_id: worktree_id.to_owned(),
            path: rel_path.clone(),
            severity,
            line,
            column,
            end_line: end_line.max(line),
            end_column,
            code,
            source,
            message,
            context_lines,
        });
    }
    Some((rel_path, out))
}

/// Parses an LSP `textDocument/definition` response result into `LspLocation` items.
pub fn parse_definition_locations(
    result: &Value,
    worktree_id: &str,
    worktree_root: &str,
) -> Vec<LspLocation> {
    let mut out = Vec::new();
    match result {
        Value::Object(_) => {
            if let Some(loc) = parse_one_location(result, worktree_id, worktree_root) {
                out.push(loc);
            }
        }
        Value::Array(items) => {
            for item in items {
                if let Some(loc) = parse_one_location(item, worktree_id, worktree_root) {
                    out.push(loc);
                }
            }
        }
        _ => {}
    }
    out
}

fn parse_one_location(item: &Value, worktree_id: &str, worktree_root: &str) -> Option<LspLocation> {
    let (uri, range) = if let Some(uri) = item.get("uri").and_then(Value::as_str) {
        (uri, item.get("range")?)
    } else {
        // LocationLink format
        (
            item.get("targetUri")?.as_str()?,
            item.get("targetSelectionRange")
                .or_else(|| item.get("targetRange"))?,
        )
    };
    let path = file_uri_to_rel_path(uri, worktree_root)?;
    let start = range.get("start")?;
    Some(LspLocation {
        worktree_id: worktree_id.to_owned(),
        path,
        line: start.get("line")?.as_u64()? as u32,
        character: start.get("character")?.as_u64()? as u32,
    })
}

/// Extracts plain/markdown text from an LSP `textDocument/hover` response.
pub fn parse_hover_contents(result: &Value) -> Option<String> {
    let contents = result.get("contents")?;
    match contents {
        Value::String(s) => Some(s.clone()),
        Value::Object(obj) => obj.get("value").and_then(Value::as_str).map(str::to_owned),
        Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .filter_map(|item| match item {
                    Value::String(s) => Some(s.clone()),
                    Value::Object(obj) => {
                        obj.get("value").and_then(Value::as_str).map(str::to_owned)
                    }
                    _ => None,
                })
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n\n"))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct NoLsp;

    impl LspManager for NoLsp {
        fn server_config(&self, _language_id: &str) -> Option<LspServerConfig> {
            None
        }
        fn goto_definition(&self, _location: &LspLocation) -> Result<Vec<LspLocation>, AppError> {
            Ok(Vec::new())
        }
        fn shutdown_all(&self) {}
    }

    #[test]
    fn manager_is_object_safe_and_types_round_trip() {
        let manager: Arc<dyn LspManager> = Arc::new(NoLsp);
        let location = LspLocation {
            worktree_id: "a1b2c3d4e5f60708".into(),
            path: "src/main.rs".into(),
            line: 0,
            character: 4,
        };
        assert!(manager.goto_definition(&location).unwrap().is_empty());
        assert!(manager.server_config("rust").is_none());
        manager.shutdown_all();

        let json = serde_json::to_string(&location).unwrap();
        assert_eq!(
            serde_json::from_str::<LspLocation>(&json).unwrap(),
            location
        );
        let config = LspServerConfig {
            language_id: "go".into(),
            command: "gopls".into(),
            args: vec!["serve".into()],
        };
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(
            serde_json::from_str::<LspServerConfig>(&json).unwrap(),
            config
        );
    }

    #[test]
    fn jsonrpc_framing_round_trips_and_handles_partial_reads() {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        let encoded = encode_jsonrpc_message(body);
        assert!(decode_jsonrpc_frame(&encoded[..10]).unwrap().is_none());
        assert!(decode_jsonrpc_frame(&encoded[..encoded.len() - 1])
            .unwrap()
            .is_none());
        let (decoded, consumed) = decode_jsonrpc_frame(&encoded).unwrap().unwrap();
        assert_eq!(decoded, body);
        assert_eq!(consumed, encoded.len());
    }

    #[test]
    fn file_uri_converts_windows_and_unix_paths_with_spaces() {
        assert_eq!(
            path_to_file_uri("C:/Users/me/my app/src/main.rs"),
            "file:///C:/Users/me/my%20app/src/main.rs"
        );
        assert_eq!(
            file_uri_to_rel_path(
                "file:///c%3A/Users/me/my%20app/src/main.rs",
                "C:/Users/me/my app"
            )
            .as_deref(),
            Some("src/main.rs")
        );
        assert_eq!(
            file_uri_to_rel_path("file:///repo/src/lib.rs", "/repo").as_deref(),
            Some("src/lib.rs")
        );
        assert!(file_uri_to_rel_path("file:///other/lib.rs", "/repo").is_none());
    }

    #[test]
    fn parses_publish_diagnostics_with_surrounding_code_context() {
        let source = "fn a() {}\nfn b() {\n    let x: i32 = \"bad\";\n    println!(\"{x}\");\n}\n";
        let params = serde_json::json!({
            "uri": "file:///C:/repo/src/main.rs",
            "diagnostics": [{
                "range": {
                    "start": { "line": 2, "character": 19 },
                    "end": { "line": 2, "character": 24 }
                },
                "severity": 1,
                "code": "E0308",
                "source": "rustc",
                "message": "mismatched types"
            }]
        });
        let (path, diags) =
            parse_publish_diagnostics(&params, "a1b2c3d4e5f60708", "C:/repo", Some(source))
                .unwrap();
        assert_eq!(path, "src/main.rs");
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].line, 3);
        assert_eq!(diags[0].column, 20);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diags[0].code.as_deref(), Some("E0308"));
        assert!(diags[0]
            .context_lines
            .iter()
            .any(|l| l.line == 3 && l.is_target && l.text.contains("let x")));
    }

    #[test]
    fn builtin_catalog_covers_four_major_languages() {
        assert_eq!(builtin_lsp_servers().len(), 4);
        assert_eq!(lsp_language_id_for_path("src/main.rs"), Some("rust"));
        assert_eq!(
            lsp_language_id_for_path("web/app.tsx"),
            Some("typescriptreact")
        );
        assert_eq!(lsp_language_id_for_path("cmd/main.go"), Some("go"));
        assert_eq!(lsp_language_id_for_path("script.py"), Some("python"));
    }

    #[test]
    fn parses_curl_progress_meter_and_ignores_redirect_zero_total() {
        let mid = " 42 32.5M   42 13.6M    0     0  12.3M      0  0:00:02  0:00:01  0:00:01 12.4M";
        assert_eq!(
            parse_curl_progress_chunk(mid),
            Some(ParsedCurlProgress {
                percent: Some(42),
                detail: Some("13.6M / 32.5M (12.4M/s)".into()),
            })
        );

        let redirect_zero =
            "100      0  100      0    0      0      0      0                              0";
        assert_eq!(
            parse_curl_progress_chunk(redirect_zero),
            Some(ParsedCurlProgress {
                percent: None,
                detail: None,
            })
        );

        let chunked =
            "  0      0    0  5120k    0      0  2048k      0 --:--:--  0:00:02 --:--:-- 2560k";
        assert_eq!(
            parse_curl_progress_chunk(chunked),
            Some(ParsedCurlProgress {
                percent: None,
                detail: Some("5120k (2560k/s)".into()),
            })
        );

        assert_eq!(
            parse_curl_progress_chunk("############ 63.6%"),
            Some(ParsedCurlProgress {
                percent: Some(64),
                detail: None,
            })
        );
        assert!(is_curl_progress_noise("  % Total    % Received % Xferd"));
        assert!(is_curl_progress_noise("Dload  Upload  Total"));
        assert!(!is_curl_progress_noise(
            "curl: (22) The requested URL returned error: 404"
        ));
        assert_eq!(
            sanitize_install_progress_line("  go: downloading   golang.org/x/tools\x1b[0m \n"),
            Some("go: downloading golang.org/x/tools".into())
        );
    }

    #[test]
    fn classifies_structured_stderr_log_levels_without_false_error_on_warn() {
        assert_eq!(
            classify_stderr_log_level(
                r#"2026-12-21T22:40:19.9002385+09:00 WARN notify error: Input watch path is neither a file nor a directory."#
            ),
            DebugLogLevel::Warn
        );
        assert_eq!(
            classify_stderr_log_level("2026-12-21T22:40:19Z INFO loaded workspace without errors"),
            DebugLogLevel::Info
        );
        assert_eq!(
            classify_stderr_log_level(
                "error: Unknown binary 'rust-analyzer.exe' in official toolchain"
            ),
            DebugLogLevel::Error
        );
        assert_eq!(
            classify_stderr_log_level("2026-12-21T22:40:19Z ERROR failed to read Cargo.toml"),
            DebugLogLevel::Error
        );
        assert_eq!(
            classify_stderr_log_level("[WARN] retrying connection after error"),
            DebugLogLevel::Warn
        );
        assert_eq!(
            extract_line_preview("fn a() {}\n    let x = foo();\n", 2),
            "let x = foo();"
        );
    }
}
