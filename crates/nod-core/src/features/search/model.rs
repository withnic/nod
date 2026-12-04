//! Search domain model.

use regex::Regex;
use serde::{Deserialize, Serialize};

/// `SearchQuery.worktree_id` value that searches every worktree.
pub const ALL_WORKTREES: &str = "all";

/// Maximum `SearchQuery.pattern` length in bytes.
pub const MAX_PATTERN_BYTES: usize = 512;

/// `max_results` used when the query passes `0`.
pub const DEFAULT_MAX_RESULTS: usize = 200;

/// Upper bound `max_results` is clamped to.
pub const MAX_RESULTS_LIMIT: usize = 1000;

/// Maximum `SearchMatch.line_text` length in characters.
pub const MAX_LINE_TEXT_CHARS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    /// File name / path search.
    File,
    /// Full text search.
    Grep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// Target `worktree_id`, or `"all"` for every worktree.
    pub worktree_id: String,
    pub pattern: String,
    pub mode: SearchMode,
    pub case_sensitive: bool,
    pub regex: bool,
    /// `0` -> 200, clamped to 1000.
    pub max_results: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    pub worktree_id: String,
    pub worktree_name: String,
    pub path: String,
    /// 1-based line (grep only).
    pub line: Option<usize>,
    /// 1-based column (grep only).
    pub column: Option<usize>,
    /// Matched line, at most 512 characters (grep only).
    pub line_text: Option<String>,
    /// Half-open UTF-16 ranges in the file path or grep snippet.
    pub match_ranges: Vec<[usize; 2]>,
}

/// A worktree to search, already resolved by the caller (`RepoService`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchTarget {
    pub id: String,
    pub name: String,
    /// Normalised absolute path.
    pub path: String,
}

/// A validated query handed to [`super::port::SearchPort`].
#[derive(Debug, Clone)]
pub struct SearchRequest {
    pub mode: SearchMode,
    /// Compiled matcher (literal patterns are escaped, case folding applied).
    /// `File` mode matches it against the worktree-relative path, `Grep` mode
    /// against each line.
    pub matcher: Regex,
    /// Clamped result limit.
    pub max_results: usize,
}

/// One hit reported by the port, before worktree attribution / truncation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// Worktree-relative path (`/` separated).
    pub path: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub line_text: Option<String>,
    pub match_ranges: Vec<[usize; 2]>,
}

impl SearchRequest {
    /// Match against the full subject and clip highlights to its visible prefix.
    pub fn match_ranges(&self, text: &str, visible_len: usize) -> Vec<[usize; 2]> {
        let mut previous_end = 0;
        let mut offset = 0;
        self.matcher
            .find_iter(text)
            .take_while(|matched| matched.start() < visible_len)
            .filter(|matched| !matched.is_empty())
            .map(|matched| {
                let start = offset + text[previous_end..matched.start()].encode_utf16().count();
                previous_end = matched.end().min(visible_len);
                offset = start + text[matched.start()..previous_end].encode_utf16().count();
                [start, offset]
            })
            .collect()
    }
}

/// Cuts `text` to at most [`MAX_LINE_TEXT_CHARS`] characters (always on a
/// UTF-8 character boundary).
pub fn truncate_line_text(text: &str) -> String {
    match text.char_indices().nth(MAX_LINE_TEXT_CHARS) {
        Some((byte_idx, _)) => text[..byte_idx].to_string(),
        None => text.to_string(),
    }
}
