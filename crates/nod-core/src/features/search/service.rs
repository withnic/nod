//! Search use cases: query validation, limit clamping and result shaping.
//! Never imports `repo`; callers pass the resolved target worktrees.

use std::sync::Arc;

use regex::RegexBuilder;

use super::model::{
    normalize_extensions, truncate_line_text, SearchMatch, SearchQuery, SearchRequest,
    SearchTarget, DEFAULT_MAX_RESULTS, MAX_PATTERN_BYTES, MAX_RESULTS_LIMIT,
};
use super::port::SearchPort;
use crate::shared::error::AppError;

pub struct SearchService {
    port: Arc<dyn SearchPort>,
}

impl SearchService {
    pub fn new(port: Arc<dyn SearchPort>) -> Self {
        Self { port }
    }

    /// Searches `targets` in order until `max_results` matches are collected.
    pub fn search(
        &self,
        query: &SearchQuery,
        targets: &[SearchTarget],
    ) -> Result<Vec<SearchMatch>, AppError> {
        let request = validate_query(query)?;
        let mut out = Vec::new();
        for target in targets {
            let remaining = request.max_results - out.len();
            if remaining == 0 {
                break;
            }
            let hits = self.port.search(target, &request, remaining)?;
            out.extend(hits.into_iter().take(remaining).map(|hit| SearchMatch {
                project_id: target.project_id.clone(),
                project_name: target.project_name.clone(),
                worktree_id: target.id.clone(),
                worktree_name: target.name.clone(),
                path: hit.path,
                line: hit.line,
                column: hit.column,
                line_text: hit.line_text.as_deref().map(truncate_line_text),
                match_ranges: hit.match_ranges,
            }));
        }
        Ok(out)
    }
}

/// Validates a query and compiles its matcher.
///
/// * empty pattern / more than 512 bytes / invalid regex -> `InvalidInput`
/// * `max_results`: `0` -> 200, above 1000 -> 1000
pub fn validate_query(query: &SearchQuery) -> Result<SearchRequest, AppError> {
    if query.pattern.is_empty() {
        return Err(AppError::InvalidInput(
            "search pattern must not be empty".to_string(),
        ));
    }
    if query.pattern.len() > MAX_PATTERN_BYTES {
        return Err(AppError::InvalidInput(format!(
            "search pattern must be at most {MAX_PATTERN_BYTES} bytes"
        )));
    }
    let source = if query.regex {
        query.pattern.clone()
    } else {
        regex::escape(&query.pattern)
    };
    let matcher = RegexBuilder::new(&source)
        .case_insensitive(!query.case_sensitive)
        .build()
        .map_err(|_| AppError::InvalidInput("invalid regular expression".to_string()))?;
    Ok(SearchRequest {
        mode: query.mode,
        matcher,
        extensions: normalize_extensions(&query.extensions),
        include_tests: query.include_tests,
        max_results: clamp_max_results(query.max_results),
    })
}

/// `0` -> [`DEFAULT_MAX_RESULTS`], otherwise at most [`MAX_RESULTS_LIMIT`].
pub fn clamp_max_results(requested: usize) -> usize {
    if requested == 0 {
        DEFAULT_MAX_RESULTS
    } else {
        requested.min(MAX_RESULTS_LIMIT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::search::model::{SearchHit, SearchMode, MAX_LINE_TEXT_CHARS};
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeSearch {
        hits_per_target: usize,
        line_text: String,
        calls: Mutex<Vec<(String, usize)>>,
    }

    impl SearchPort for FakeSearch {
        fn search(
            &self,
            target: &SearchTarget,
            request: &SearchRequest,
            limit: usize,
        ) -> Result<Vec<SearchHit>, AppError> {
            self.calls.lock().unwrap().push((target.id.clone(), limit));
            // Deliberately ignore `limit` to prove the service enforces it.
            Ok((0..self.hits_per_target)
                .map(|i| SearchHit {
                    path: format!("f{i}.rs"),
                    line: (request.mode == SearchMode::Grep).then_some(i + 1),
                    column: (request.mode == SearchMode::Grep).then_some(1),
                    line_text: (request.mode == SearchMode::Grep).then(|| self.line_text.clone()),
                    match_ranges: Vec::new(),
                })
                .collect())
        }
    }

    #[test]
    fn highlights_use_utf16_offsets_and_match_before_snippet_truncation() {
        let mut query = query("(?i:view)|tail$");
        query.regex = true;
        let request = validate_query(&query).unwrap();
        let text = "😀View tail omitted";
        assert_eq!(request.match_ranges(text, "😀Vi".len()), vec![[2, 4]]);
        assert_eq!(
            request.match_ranges(text, "😀View tail".len()),
            vec![[2, 6]]
        );
    }

    fn query(pattern: &str) -> SearchQuery {
        SearchQuery {
            worktree_id: "all".into(),
            pattern: pattern.into(),
            mode: SearchMode::Grep,
            case_sensitive: false,
            regex: false,
            max_results: 0,
            extensions: Vec::new(),
            include_tests: true,
        }
    }

    fn targets(n: usize) -> Vec<SearchTarget> {
        (0..n)
            .map(|i| SearchTarget {
                project_id: "project-id".into(),
                project_name: "project".into(),
                id: format!("{i:016x}"),
                name: format!("wt{i}"),
                path: format!("/repo/wt{i}"),
            })
            .collect()
    }

    #[test]
    fn rejects_empty_and_oversized_patterns() {
        assert!(matches!(
            validate_query(&query("")),
            Err(AppError::InvalidInput(_))
        ));
        assert!(validate_query(&query(&"a".repeat(MAX_PATTERN_BYTES))).is_ok());
        assert!(matches!(
            validate_query(&query(&"a".repeat(MAX_PATTERN_BYTES + 1))),
            Err(AppError::InvalidInput(_))
        ));
        // The limit is in bytes: 171 x 3-byte chars = 513 bytes.
        assert!(matches!(
            validate_query(&query(&"あ".repeat(171))),
            Err(AppError::InvalidInput(_))
        ));
    }

    #[test]
    fn rejects_invalid_regex_but_escapes_literals() {
        let mut q = query("fn (");
        q.regex = true;
        assert!(matches!(validate_query(&q), Err(AppError::InvalidInput(_))));
        q.regex = false;
        let req = validate_query(&q).unwrap();
        assert!(req.matcher.is_match("pub fn (x)"));
        assert!(!req.matcher.is_match("fn x"));
    }

    #[test]
    fn case_sensitivity_and_regex_mode() {
        let mut q = query("Foo.*Bar");
        q.regex = true;
        assert!(validate_query(&q).unwrap().matcher.is_match("foo x bar"));
        q.case_sensitive = true;
        let req = validate_query(&q).unwrap();
        assert!(req.matcher.is_match("Foo x Bar"));
        assert!(!req.matcher.is_match("foo x bar"));
    }

    #[test]
    fn clamps_max_results() {
        assert_eq!(clamp_max_results(0), 200);
        assert_eq!(clamp_max_results(1), 1);
        assert_eq!(clamp_max_results(1000), 1000);
        assert_eq!(clamp_max_results(1001), 1000);
        assert_eq!(clamp_max_results(usize::MAX), 1000);
    }

    #[test]
    fn truncates_line_text_to_512_chars_on_utf8_boundary() {
        let long = "あ".repeat(MAX_LINE_TEXT_CHARS + 10);
        let cut = truncate_line_text(&long);
        assert_eq!(cut.chars().count(), MAX_LINE_TEXT_CHARS);
        assert_eq!(cut.len(), MAX_LINE_TEXT_CHARS * 3);
        let exact = "x".repeat(MAX_LINE_TEXT_CHARS);
        assert_eq!(truncate_line_text(&exact), exact);
        assert_eq!(truncate_line_text(""), "");
    }

    #[test]
    fn search_attributes_worktrees_truncates_and_stops_at_limit() {
        let port = Arc::new(FakeSearch {
            hits_per_target: 150,
            line_text: "é".repeat(600),
            ..FakeSearch::default()
        });
        let svc = SearchService::new(port.clone());
        let results = svc.search(&query("x"), &targets(3)).unwrap();
        assert_eq!(results.len(), DEFAULT_MAX_RESULTS);
        assert_eq!(results[0].worktree_name, "wt0");
        assert_eq!(results[149].worktree_id, format!("{:016x}", 0));
        assert_eq!(results[150].worktree_name, "wt1");
        assert!(results
            .iter()
            .all(|m| m.line_text.as_ref().unwrap().chars().count() == MAX_LINE_TEXT_CHARS));
        // Second target asked only for the remainder; the third was never searched.
        assert_eq!(
            port.calls.lock().unwrap().as_slice(),
            &[
                ("0000000000000000".to_string(), 200),
                ("0000000000000001".to_string(), 50)
            ]
        );
    }

    #[test]
    fn file_mode_results_have_no_line_info() {
        let port = Arc::new(FakeSearch {
            hits_per_target: 2,
            ..FakeSearch::default()
        });
        let svc = SearchService::new(port);
        let mut q = query("f");
        q.mode = SearchMode::File;
        let results = svc.search(&q, &targets(1)).unwrap();
        assert_eq!(results.len(), 2);
        assert!(results
            .iter()
            .all(|m| m.line.is_none() && m.column.is_none() && m.line_text.is_none()));
    }

    #[test]
    fn invalid_query_never_reaches_the_port() {
        let port = Arc::new(FakeSearch::default());
        let svc = SearchService::new(port.clone());
        assert!(svc.search(&query(""), &targets(1)).is_err());
        assert!(port.calls.lock().unwrap().is_empty());
    }
}
