//! Diff domain model and pure helpers (Git output parsers, binary detection,
//! UTF-8 safe truncation, language detection, pseudo diff for untracked files).

use serde::{Deserialize, Serialize};

use crate::shared::error::AppError;

pub use crate::features::viewed::model::{DiffScopeType, WORKTREE_TARGET_REF};

/// Git's well-known empty tree object; compared against when `HEAD` does not exist yet.
pub const EMPTY_TREE_SHA: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Untracked entries processed per worktree at most (the rest is dropped).
pub const MAX_UNTRACKED_FILES: usize = 1000;

/// Leading bytes inspected for a `0x00` byte by [`is_binary`].
pub const BINARY_SNIFF_BYTES: usize = 8 * 1024;

/// Maximum image preview size (5 MiB).
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

/// Text limit of `read_worktree_file` (2 MiB). Also caps `DiffDetail.unified_diff`.
pub const MAX_FILE_TEXT_BYTES: usize = 2 * 1024 * 1024;

/// Limit of `DiffDetail.old_content` / `new_content` each (1 MiB).
pub const MAX_SPLIT_CONTENT_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileStatus {
    /// Modified
    M,
    /// Added
    A,
    /// Deleted
    D,
    /// Renamed (`old_path` holds the source)
    R,
    /// Copied (`old_path` holds the source)
    C,
    /// Type change (e.g. file <-> symlink)
    T,
    /// Unmerged (conflict)
    U,
    #[serde(rename = "?")]
    Untracked,
}

impl FileStatus {
    /// Maps a single Git status letter (`M`, `A`, `D`, `R`, `C`, `T`, `U`).
    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            b'M' => Some(FileStatus::M),
            b'A' => Some(FileStatus::A),
            b'D' => Some(FileStatus::D),
            b'R' => Some(FileStatus::R),
            b'C' => Some(FileStatus::C),
            b'T' => Some(FileStatus::T),
            b'U' => Some(FileStatus::U),
            _ => None,
        }
    }

    fn has_old_path(self) -> bool {
        matches!(self, FileStatus::R | FileStatus::C)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFileSummary {
    /// Worktree-relative path, always `/` separated.
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub additions: usize,
    pub deletions: usize,
    pub is_binary: bool,
    pub content_hash: String,
    pub viewed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffDetail {
    pub worktree_id: String,
    pub scope: DiffScopeType,
    /// `WORKTREE`, a 40 hex commit, or `<from_sha>..<to_sha>`.
    pub target_ref: String,
    /// Commit underlying the before side, absent when diffing against an empty tree.
    pub base_commit_sha: Option<String>,
    /// Commit underlying the after side, absent when showing the working tree.
    pub target_commit_sha: Option<String>,
    pub summary: DiffFileSummary,
    pub unified_diff: String,
    /// Split view / highlighting source (at most [`MAX_SPLIT_CONTENT_BYTES`]).
    pub old_content: Option<String>,
    /// Split view / highlighting source (at most [`MAX_SPLIT_CONTENT_BYTES`]).
    pub new_content: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    pub name: String,
    /// Worktree-relative path (`/` separated).
    pub path: String,
    pub is_dir: bool,
    #[serde(default)]
    pub is_ignored: bool,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContentResponse {
    pub worktree_id: String,
    pub path: String,
    pub size_bytes: u64,
    pub is_binary: bool,
    /// True when text was cut or an image exceeded the preview limit.
    pub truncated: bool,
    /// Highlight language id guessed from the file name.
    pub language: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_data_url: Option<String>,
}

/// A worktree entry read for diffing / hashing without following symlinks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffEntryContent {
    /// Regular file bytes.
    File(Vec<u8>),
    /// Symlink target path string (`read_link`), never the target's contents.
    Symlink(String),
}

impl DiffEntryContent {
    /// Bytes Git would store for this entry (symlink -> link target string).
    pub fn bytes(&self) -> &[u8] {
        match self {
            DiffEntryContent::File(bytes) => bytes,
            DiffEntryContent::Symlink(target) => target.as_bytes(),
        }
    }

    pub fn is_symlink(&self) -> bool {
        matches!(self, DiffEntryContent::Symlink(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTreeEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size_bytes: Option<u64>,
    pub worktree: Option<ProjectTreeWorktree>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTreeWorktree {
    pub worktree_id: String,
    pub branch: String,
}

/// Result of a bounded regular file read (`read_worktree_file`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRead {
    /// Full file size on disk.
    pub size_bytes: u64,
    /// Leading bytes, at most the requested limit.
    pub bytes: Vec<u8>,
}

/// Output requested from [`super::port::DiffGitPort::diff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffOutput {
    /// `--name-status -z`
    NameStatus,
    /// `--numstat -z`
    Numstat,
    /// Unified patch (raw bytes, no LF normalisation).
    Patch,
}

/// Arguments of one `git diff --no-ext-diff --no-textconv --no-color -M` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffSpec {
    /// Left side: a 40 hex commit or [`EMPTY_TREE_SHA`].
    pub from: String,
    /// Right side: a 40 hex commit, or `None` for the working tree.
    pub to: Option<String>,
    pub output: DiffOutput,
    /// Pathspecs passed after `--` (empty = whole tree).
    pub paths: Vec<String>,
}

/// One parsed entry of `status -z` / `diff --name-status -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeEntry {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
}

/// One parsed entry of `diff --numstat -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumstatEntry {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub is_binary: bool,
}

/// Parses `git status --porcelain=v1 -z --untracked-files=all`.
///
/// `R` / `C` entries are `XY path\0orig_path\0` (new path first). Unmerged
/// combinations (`UU`, `AA`, `DD`, `AU`, `UA`, `DU`, `UD`) map to
/// [`FileStatus::U`], `??` to [`FileStatus::Untracked`] (at most
/// [`MAX_UNTRACKED_FILES`]), `!!` is skipped.
pub fn parse_status_z(output: &str) -> Vec<ChangeEntry> {
    let mut entries = Vec::new();
    let mut untracked = 0usize;
    let mut tokens = output.split('\0');
    while let Some(token) = tokens.next() {
        let token = token.trim_start_matches('\n');
        if token.len() < 4 || token.as_bytes()[2] != b' ' {
            continue;
        }
        let (x, y) = (token.as_bytes()[0], token.as_bytes()[1]);
        let path = token[3..].to_string();
        let status = match (x, y) {
            (b'?', b'?') => {
                untracked += 1;
                if untracked > MAX_UNTRACKED_FILES {
                    continue;
                }
                FileStatus::Untracked
            }
            (b'!', b'!') => continue,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => FileStatus::U,
            _ => {
                let code = if x == b'R' || x == b'C' || y == b'R' || y == b'C' {
                    if x == b'R' || y == b'R' {
                        b'R'
                    } else {
                        b'C'
                    }
                } else if x != b' ' {
                    x
                } else {
                    y
                };
                match FileStatus::from_code(code) {
                    Some(s) => s,
                    None => continue,
                }
            }
        };
        let old_path = if status.has_old_path() {
            tokens.next().map(str::to_string)
        } else {
            None
        };
        entries.push(ChangeEntry {
            path,
            old_path,
            status,
        });
    }
    entries
}

/// Parses `git diff --name-status -z`.
///
/// `R<score>` / `C<score>` entries are `R100\0old_path\0new_path\0`; others
/// are `<code>\0path\0`. Unknown codes are skipped.
pub fn parse_name_status_z(output: &str) -> Vec<ChangeEntry> {
    let mut entries = Vec::new();
    let mut tokens = output.split('\0');
    while let Some(code) = tokens.next() {
        let code = code.trim_matches('\n');
        let Some(&first) = code.as_bytes().first() else {
            continue;
        };
        let Some(status) = FileStatus::from_code(first) else {
            // Unknown (`X`) / broken (`B`) entries still consume their path.
            tokens.next();
            continue;
        };
        if status.has_old_path() {
            let (Some(old), Some(new)) = (tokens.next(), tokens.next()) else {
                break;
            };
            entries.push(ChangeEntry {
                path: new.to_string(),
                old_path: Some(old.to_string()),
                status,
            });
        } else {
            let Some(path) = tokens.next() else {
                break;
            };
            entries.push(ChangeEntry {
                path: path.to_string(),
                old_path: None,
                status,
            });
        }
    }
    entries
}

/// Parses `git diff --numstat -z`. Renames are `a\td\t\0old\0new\0` (keyed by
/// the new path); binary files report `-\t-`.
pub fn parse_numstat_z(output: &str) -> Vec<NumstatEntry> {
    let mut entries = Vec::new();
    let mut tokens = output.split('\0');
    while let Some(token) = tokens.next() {
        let token = token.trim_start_matches('\n');
        let mut fields = token.splitn(3, '\t');
        let (Some(add), Some(del), Some(path)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let path = if path.is_empty() {
            tokens.next();
            match tokens.next() {
                Some(new) => new.to_string(),
                None => break,
            }
        } else {
            path.to_string()
        };
        let is_binary = add == "-" || del == "-";
        entries.push(NumstatEntry {
            path,
            additions: add.parse().unwrap_or(0),
            deletions: del.parse().unwrap_or(0),
            is_binary,
        });
    }
    entries
}

/// True when the first [`BINARY_SNIFF_BYTES`] bytes contain `0x00`.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(BINARY_SNIFF_BYTES)].contains(&0)
}

/// Decodes `bytes` as UTF-8 (invalid sequences replaced) keeping at most
/// `max_bytes` input bytes, cut on a character boundary. Returns the text and
/// whether it was truncated.
pub fn truncate_utf8(bytes: &[u8], max_bytes: usize) -> (String, bool) {
    if bytes.len() <= max_bytes {
        return (String::from_utf8_lossy(bytes).into_owned(), false);
    }
    let mut end = max_bytes;
    // `bytes[end]` is the first excluded byte; a continuation byte there means
    // the character started before the cut. UTF-8 characters are <= 4 bytes.
    let mut steps = 0;
    while end > 0 && steps < 3 && is_utf8_continuation(bytes[end]) {
        end -= 1;
        steps += 1;
    }
    (String::from_utf8_lossy(&bytes[..end]).into_owned(), true)
}

fn is_utf8_continuation(b: u8) -> bool {
    b & 0b1100_0000 == 0b1000_0000
}

/// Highlight language id guessed from the file name / extension.
pub fn detect_language(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    let by_name = match lower.as_str() {
        "dockerfile" => Some("dockerfile"),
        "makefile" | "gnumakefile" => Some("makefile"),
        "cmakelists.txt" => Some("cmake"),
        _ => None,
    };
    if let Some(lang) = by_name {
        return lang.to_string();
    }
    let ext = match lower.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => return "plaintext".to_string(),
    };
    let lang = match ext {
        "rs" => "rust",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "jsx",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "py" | "pyi" => "python",
        "go" => "go",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "scala" => "scala",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => "cpp",
        "cs" => "csharp",
        "rb" => "ruby",
        "php" => "php",
        "swift" => "swift",
        "dart" => "dart",
        "lua" => "lua",
        "sh" | "bash" | "zsh" => "shell",
        "ps1" | "psm1" => "powershell",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "xml" | "svg" => "xml",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" => "scss",
        "md" | "markdown" => "markdown",
        "sql" => "sql",
        "vue" => "vue",
        "svelte" => "svelte",
        _ => "plaintext",
    };
    lang.to_string()
}

/// Unified diff of an untracked entry against `/dev/null`. Symlinks use mode
/// `120000` and their link target string as the content. Returns the patch
/// text and the number of added lines.
pub fn untracked_pseudo_diff(path: &str, content: &DiffEntryContent) -> (String, usize) {
    let mode = if content.is_symlink() {
        "120000"
    } else {
        "100644"
    };
    let mut out = format!("diff --git a/{path} b/{path}\nnew file mode {mode}\n");
    let bytes = content.bytes();
    if is_binary(bytes) {
        out.push_str(&format!("Binary files /dev/null and b/{path} differ\n"));
        return (out, 0);
    }
    if bytes.is_empty() {
        return (out, 0);
    }
    let text = String::from_utf8_lossy(bytes);
    let ends_with_newline = text.ends_with('\n');
    let body = text.strip_suffix('\n').unwrap_or(&text);
    let lines: Vec<&str> = body.split('\n').collect();
    out.push_str(&format!("--- /dev/null\n+++ b/{path}\n"));
    out.push_str(&format!("@@ -0,0 +1,{} @@\n", lines.len()));
    for line in &lines {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    if !ends_with_newline {
        out.push_str("\\ No newline at end of file\n");
    }
    (out, lines.len())
}

/// Validates a single user supplied Git ref (`target_ref` / `base_ref`):
/// rejects empty refs, a leading `-`, `..`, whitespace and control
/// characters (including NUL) with [`AppError::InvalidInput`].
///
pub fn validate_single_ref(name: &str, value: &str) -> Result<(), AppError> {
    let reason = if value.is_empty() {
        Some("must not be empty")
    } else if value.starts_with('-') {
        Some("must not start with '-'")
    } else if value.contains("..") {
        Some("must be a single ref (no '..')")
    } else if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Some("must not contain whitespace or control characters")
    } else {
        None
    };
    match reason {
        Some(reason) => Err(AppError::InvalidInput(format!("{name} {reason}"))),
        None => Ok(()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlameLine {
    pub line: usize,
    pub sha: String,
    pub short_sha: String,
    pub author: String,
    pub authored_at: String,
    pub summary: String,
}

/// Parses the header and metadata preceding each tab-prefixed source line.
pub fn parse_blame_porcelain(output: &str) -> Vec<BlameLine> {
    let mut commits = std::collections::HashMap::<&str, BlameLine>::new();
    let mut records = Vec::new();
    let mut lines = output.lines();
    while let Some(header) = lines.next() {
        let mut fields = header.split_ascii_whitespace();
        let (Some(sha), Some(_original), Some(line)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(line) = line.parse() else { continue };
        if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let metadata = commits.entry(sha).or_insert_with(|| BlameLine {
            line: 0,
            sha: sha.to_ascii_lowercase(),
            short_sha: if sha.bytes().all(|b| b == b'0') {
                "uncomm.".into()
            } else {
                sha[..7].to_ascii_lowercase()
            },
            author: String::new(),
            authored_at: String::new(),
            summary: String::new(),
        });
        for field in lines.by_ref() {
            if field.starts_with('\t') {
                let mut record = metadata.clone();
                record.line = line;
                records.push(record);
                break;
            }
            if let Some(author) = field.strip_prefix("author ") {
                metadata.author = author.into();
            } else if let Some(time) = field.strip_prefix("author-time ") {
                if let Ok(seconds) = time.parse() {
                    metadata.authored_at = crate::shared::clock::unix_to_rfc3339(seconds);
                }
            } else if let Some(summary) = field.strip_prefix("summary ") {
                metadata.summary = summary.into();
            }
        }
    }
    records
}

#[derive(Clone, Copy)]
pub(super) enum ImageFormat {
    Jpeg,
    Png,
    Gif,
    Webp,
}

impl ImageFormat {
    pub(super) fn from_path(path: &str) -> Option<Self> {
        let (_, ext) = path.rsplit('/').next()?.rsplit_once('.')?;
        match ext.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "gif" => Some(Self::Gif),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }

    pub(super) fn mime(self, bytes: &[u8]) -> Option<&'static str> {
        Some(match self {
            Self::Jpeg if bytes.starts_with(b"\xff\xd8\xff") => "image/jpeg",
            Self::Png if bytes.starts_with(b"\x89PNG") => "image/png",
            Self::Gif if bytes.starts_with(b"GIF8") => "image/gif",
            Self::Webp if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => {
                "image/webp"
            }
            _ => return None,
        })
    }

    pub(super) fn data_url(self, bytes: &[u8]) -> Option<String> {
        let mime = self.mime(bytes)?;
        let mut url = format!("data:{mime};base64,");
        encode_base64(bytes, &mut url);
        Some(url)
    }
}

fn encode_base64(bytes: &[u8], output: &mut String) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    output.reserve(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        output.push(ALPHABET[(a >> 2) as usize] as char);
        output.push(ALPHABET[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        output.push(if chunk.len() >= 2 {
            ALPHABET[(((b & 15) << 2) | (c >> 6)) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() == 3 {
            ALPHABET[(c & 63) as usize] as char
        } else {
            '='
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blame_and_reuses_commit_metadata() {
        let first = "a".repeat(40);
        let second = "b".repeat(40);
        let uncommitted = "0".repeat(40);
        let output = format!(
            "{first} 10 1 2\nauthor A B\nauthor-time 0\nsummary Initial\nfilename a\n\tone\n\
             {first} 11 2\n\ttwo\n\
             {second} 5 3 1\nauthor C\nauthor-time 86400\nsummary Edit\n\tthree\n\
             {first} 12 4 1\nfilename a\n\tfour\n\
             {uncommitted} 5 5 1\nauthor Not Committed Yet\nauthor-time 0\nsummary On disk\n\tfive\n"
        );
        let records = parse_blame_porcelain(&output);
        assert_eq!(
            records.iter().map(|r| r.line).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        for index in [0, 1, 3] {
            assert_eq!(records[index].sha, first);
            assert_eq!(records[index].short_sha, "aaaaaaa");
            assert_eq!(records[index].author, "A B");
            assert_eq!(records[index].authored_at, "1970-01-01T00:00:00Z");
            assert_eq!(records[index].summary, "Initial");
        }
        assert_eq!(records[2].sha, second);
        assert_eq!(records[2].authored_at, "1970-01-02T00:00:00Z");
        assert_eq!(records[4].sha, uncommitted);
        assert_eq!(records[4].short_sha, "uncomm.");
        assert_eq!(records[4].author, "Not Committed Yet");
    }

    #[test]
    fn base64_encodes_all_padding_lengths() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            let mut output = String::new();
            encode_base64(plain.as_bytes(), &mut output);
            assert_eq!(output, encoded);
        }
    }

    #[test]
    fn recognizes_images_by_extension_and_signature() {
        for (path, bytes, expected) in [
            (
                "photo.JPG",
                &b"\xff\xd8\xff"[..],
                "data:image/jpeg;base64,/9j/",
            ),
            (
                "photo.jpeg",
                &b"\xff\xd8\xff"[..],
                "data:image/jpeg;base64,/9j/",
            ),
            (
                "photo.png",
                &b"\x89PNG"[..],
                "data:image/png;base64,iVBORw==",
            ),
            ("photo.gif", &b"GIF8"[..], "data:image/gif;base64,R0lGOA=="),
            (
                "photo.webp",
                &b"RIFF1234WEBP"[..],
                "data:image/webp;base64,UklGRjEyMzRXRUJQ",
            ),
        ] {
            let format = ImageFormat::from_path(path).unwrap();
            assert_eq!(format.data_url(bytes).as_deref(), Some(expected));
            assert_eq!(format.data_url(b"plain text"), None);
        }
        assert!(ImageFormat::from_path("photo.svg").is_none());
        assert!(ImageFormat::Webp.data_url(b"RIFF1234WAVE").is_none());
    }

    #[test]
    fn file_status_serializes_letters_and_question_mark() {
        assert_eq!(serde_json::to_string(&FileStatus::M).unwrap(), "\"M\"");
        assert_eq!(
            serde_json::to_string(&FileStatus::Untracked).unwrap(),
            "\"?\""
        );
        let parsed: FileStatus = serde_json::from_str("\"?\"").unwrap();
        assert_eq!(parsed, FileStatus::Untracked);
    }

    #[test]
    fn detects_languages() {
        assert_eq!(detect_language("src/main.rs"), "rust");
        assert_eq!(detect_language("ui/app.JS"), "javascript");
        assert_eq!(detect_language("a/Dockerfile"), "dockerfile");
        assert_eq!(detect_language(".gitignore"), "plaintext");
        assert_eq!(detect_language("README"), "plaintext");
        assert_eq!(detect_language("x.unknown"), "plaintext");
        assert_eq!(detect_language(".github/ci.yml"), "yaml");
    }

    #[test]
    fn validate_single_ref_rejects_option_range_space_and_control() {
        for bad in [
            "",
            "-x",
            "--exec=rm",
            "a..b",
            "..",
            "main..",
            "a b",
            "a\tb",
            "a\nb",
            "a\0b",
            "a\u{7f}b",
        ] {
            assert!(
                matches!(
                    validate_single_ref("target_ref", bad),
                    Err(AppError::InvalidInput(_))
                ),
                "{bad:?}"
            );
        }
        for ok in ["main", "HEAD~1", "feat/auth", "v1.0", "HEAD^", "a.b"] {
            assert!(validate_single_ref("target_ref", ok).is_ok(), "{ok:?}");
        }
    }
}
