//! Search domain model.

use regex::Regex;
use serde::{Deserialize, Serialize};

/// `SearchQuery.worktree_id` value that searches every worktree.
pub const ALL_WORKTREES: &str = "all";

/// Scope prefix for all worktrees of a single project.
pub const PROJECT_SCOPE_PREFIX: &str = "project:";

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
    /// A worktree ID, `project:<id>`, or `all`.
    pub worktree_id: String,
    pub pattern: String,
    pub mode: SearchMode,
    pub case_sensitive: bool,
    pub regex: bool,
    /// `0` -> 200, clamped to 1000.
    pub max_results: usize,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default = "default_true")]
    pub include_tests: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub project_name: String,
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
    pub project_id: String,
    pub project_name: String,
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
    pub(crate) extensions: Vec<String>,
    pub(crate) include_tests: bool,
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
    pub fn matches_path_filters(&self, rel_path: &str) -> bool {
        matches_extension(rel_path, &self.extensions)
            && (self.include_tests || !is_test_file(rel_path))
    }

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

fn default_true() -> bool {
    true
}

pub fn normalize_extensions(extensions: &[String]) -> Vec<String> {
    let mut normalized: Vec<_> = extensions
        .iter()
        .map(|ext| ext.trim().trim_start_matches('.'))
        .filter(|ext| !ext.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    normalized.sort_unstable();
    normalized.dedup();
    normalized
}

fn file_extension(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
}

pub fn matches_extension(rel_path: &str, extensions: &[String]) -> bool {
    let name = rel_path.rsplit('/').next().unwrap_or_default();
    extensions.is_empty()
        || file_extension(name).is_some_and(|(_, ext)| {
            extensions
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

pub fn is_test_file(rel_path: &str) -> bool {
    let mut parts = rel_path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    let Some((stem, ext)) = file_extension(name) else {
        return false;
    };
    let stem = stem.to_ascii_lowercase();
    match ext.to_ascii_lowercase().as_str() {
        "go" => stem.ends_with("_test"),
        "py" => stem.starts_with("test_") || stem.ends_with("_test"),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => {
            stem.ends_with(".test")
                || stem.ends_with(".spec")
                || parts.any(|part| part.eq_ignore_ascii_case("__tests__"))
        }
        "rs" => stem.ends_with("_test") || parts.any(|part| part.eq_ignore_ascii_case("tests")),
        "java" | "kt" | "cs" => stem.ends_with("test") || stem.ends_with("tests"),
        "rb" => stem.ends_with("_spec") || stem.ends_with("_test"),
        "php" => stem.ends_with("test"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_matches_file_extensions() {
        let input = [".GO", "py", " .md ", "", "  ", "go", "."].map(String::from);
        let extensions = normalize_extensions(&input);
        assert_eq!(extensions, ["go", "md", "py"]);
        for path in ["src/main.GO", "docs/file.md", "x.py"] {
            assert!(matches_extension(path, &extensions), "{path}");
        }
        for path in ["src.go/README", "src/config.toml", "src/.go", "a.py."] {
            assert!(!matches_extension(path, &extensions), "{path}");
        }
        assert!(matches_extension("README", &[]));
    }

    #[test]
    fn identifies_language_specific_test_files() {
        for path in [
            "foo_test.go",
            "test_foo.py",
            "foo_test.py",
            "a.test.ts",
            "a.spec.jsx",
            "src/__tests__/a.js",
            "src/__TESTS__/nested/a.CJS",
            "tests/it.rs",
            "src/tests/nested/it.rs",
            "a_test.rs",
            "FooTest.java",
            "FooTests.java",
            "FooTest.kt",
            "FooTests.kt",
            "foo_spec.rb",
            "foo_test.rb",
            "FooTest.cs",
            "FooTests.cs",
            "FooTest.php",
        ] {
            assert!(is_test_file(path), "{path}");
        }
        for path in [
            "foo.go",
            "foo.py",
            "a.ts",
            "a.spec.md",
            "__tests__/README.md",
            "not__tests__/a.js",
            "src/main.rs",
            "mytests/it.rs",
            "tests/a.go",
            "Foo.java",
            "Foo.kt",
            "foo.rb",
            "Foo.cs",
            "Foo.php",
            "FooTests.php",
        ] {
            assert!(!is_test_file(path), "{path}");
        }
    }

    #[test]
    fn legacy_json_defaults_to_searching_all_extensions_and_tests() {
        let query: SearchQuery = serde_json::from_str(
            r#"{
            "worktree_id":"all","pattern":"needle","mode":"file",
            "case_sensitive":false,"regex":false,"max_results":0
        }"#,
        )
        .unwrap();
        assert!(query.extensions.is_empty());
        assert!(query.include_tests);

        let hit: SearchMatch = serde_json::from_str(
            r#"{
            "worktree_id":"id","worktree_name":"main","path":"needle",
            "line":null,"column":null,"line_text":null,"match_ranges":[]
        }"#,
        )
        .unwrap();
        assert!(hit.project_id.is_empty());
        assert!(hit.project_name.is_empty());
    }
}
