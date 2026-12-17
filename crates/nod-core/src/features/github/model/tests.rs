use super::*;
use serde_json::{json, Value};

const PR: &str = "https://github.com/o/r/pull/7";
const CHECKS: &str = "https://github.com/o/r/pull/7/checks";
const JOB: &str = "https://github.com/o/r/actions/runs/1";

#[test]
fn parses_pr_list_defaults_ignores_unknown_fields_and_sorts() {
    let output = json!([
        {"number": 1, "reviewDecision": "", "updatedAt": "2026-01-02T00:00:00Z"},
        {"number": 2, "title": "Fix", "author": {"login": "test"}, "url": PR,
         "headRefName": "feat", "headRefOid": "a".repeat(40), "baseRefName": "main",
         "isDraft": true, "isCrossRepository": true, "reviewDecision": "APPROVED",
         "statusCheckRollup": null, "updatedAt": "2026-01-03T00:00:00Z", "unused": 1},
        {"number": 3, "author": null, "reviewDecision": null},
        {"number": 4, "reviewDecision": "UNEXPECTED"},
        {"number": 5, "reviewDecision": "REVIEW_REQUIRED"},
        {"number": 6, "reviewDecision": "CHANGES_REQUESTED"}
    ]);
    let items = parse_pr_list(&output.to_string()).unwrap();
    assert_eq!(
        items.iter().map(|pr| pr.number).collect::<Vec<_>>(),
        [2, 1, 3, 4, 5, 6]
    );
    let pr = &items[0];
    assert_eq!(pr.title, "Fix");
    assert_eq!(pr.author, "test");
    assert_eq!(pr.url, PR);
    assert_eq!(pr.head_ref, "feat");
    assert_eq!(pr.head_sha, "a".repeat(40));
    assert_eq!(pr.base_ref, "main");
    assert!(pr.is_draft && pr.is_cross_repository);
    assert_eq!(pr.review_decision, ReviewDecision::Approved);
    assert_eq!(pr.ci_state, CiState::None);
    assert_eq!(pr.ci_url, None);
    for pr in &items[1..4] {
        assert_eq!(pr.review_decision, ReviewDecision::None);
        assert!(pr.author.is_empty() && pr.title.is_empty());
        assert!(!pr.is_draft && !pr.is_cross_repository);
    }
    assert_eq!(items[4].review_decision, ReviewDecision::ReviewRequired);
    assert_eq!(items[5].review_decision, ReviewDecision::ChangesRequested);
    assert!(parse_pr_list("invalid").is_err());
}

fn ci(checks: Value) -> (CiState, Option<String>) {
    let pr_json = json!({"number": 7, "state": "OPEN", "url": PR, "statusCheckRollup": checks});
    let pr = parse_open_pr(&pr_json.to_string()).unwrap();
    (pr.ci_state, pr.ci_url)
}

#[test]
fn ci_aggregates_failure_pending_success_and_unknown_checks() {
    for conclusion in [
        "FAILURE",
        "TIMED_OUT",
        "CANCELLED",
        "ACTION_REQUIRED",
        "STARTUP_FAILURE",
    ] {
        assert_eq!(
            ci(json!([{"status":"COMPLETED", "conclusion":conclusion}, {"status":"IN_PROGRESS"}]))
                .0,
            CiState::Failure
        );
    }
    for state in ["FAILURE", "ERROR"] {
        assert_eq!(ci(json!([{"state": state}])).0, CiState::Failure);
    }
    for state in ["EXPECTED", "PENDING", "unexpected"] {
        assert_eq!(
            ci(json!([{"state": "SUCCESS"}, {"state": state}])).0,
            CiState::Pending
        );
    }
    assert_eq!(
        ci(json!([{"status":"IN_PROGRESS","conclusion":"SUCCESS"}])).0,
        CiState::Pending
    );
    assert_eq!(
        ci(json!([{"status":"COMPLETED","conclusion":"unknown"}])).0,
        CiState::Pending
    );
    assert_eq!(
        ci(json!([
            {"status":"COMPLETED","conclusion":"SUCCESS"},
            {"status":"COMPLETED","conclusion":"NEUTRAL"},
            {"status":"COMPLETED","conclusion":"SKIPPED"},
            {"state":"SUCCESS"}
        ])),
        (CiState::Success, Some(CHECKS.into()))
    );
    assert_eq!(ci(json!([])), (CiState::None, None));
}

#[test]
fn ci_url_uses_first_failure_then_first_pending_and_falls_back_to_checks() {
    let later = "https://github.com/o/r/actions/runs/2";
    let pending = json!({"state":"PENDING","targetUrl":later});
    let failure = json!({"status":"COMPLETED","conclusion":"FAILURE","detailsUrl":JOB});
    assert_eq!(
        ci(json!([pending, failure, {"state":"ERROR", "targetUrl":later}])),
        (CiState::Failure, Some(JOB.into()))
    );
    assert_eq!(
        ci(json!([pending, {"status":"QUEUED", "detailsUrl":JOB}])),
        (CiState::Pending, Some(later.into()))
    );
    for invalid in [
        "",
        "https://example.org/build",
        "https://github.com/has a space",
    ] {
        assert_eq!(
            ci(json!([{"state":"ERROR","targetUrl":invalid}, failure])),
            (CiState::Failure, Some(CHECKS.into()))
        );
    }
}

#[test]
fn github_urls_have_a_strict_host_alphabet_and_length_limit() {
    assert!(validate_github_url("https://github.com/a-b_1/~.x?x=y&y=%20+@!$,;:#").is_ok());
    let max = format!(
        "{GITHUB_URL_PREFIX}{}",
        "a".repeat(2048 - GITHUB_URL_PREFIX.len())
    );
    assert!(validate_github_url(&max).is_ok());
    for invalid in [
        "http://github.com/o/r",
        "https://evil.example/",
        "https://github.com.evil.example/",
        "https://github.com@evil.example/",
        "https://github.com/o r",
        "https://github.com/\"a",
        "https://github.com/'a",
        "https://github.com/a\n",
        "https://github.com/é",
        &format!("{max}a"),
    ] {
        assert!(matches!(
            validate_github_url(invalid),
            Err(AppError::InvalidInput(_))
        ));
    }
}

fn local(id: &str, branch: &str) -> WorktreeInfo {
    serde_json::from_value(json!({
        "id": id, "project_id": "p", "name": id, "path": format!("/r/{id}"), "branch": branch,
        "head_sha": "", "base_commit_sha": "", "is_main": false, "is_locked": false,
        "dirty_count": 0, "viewed_count": 0, "updated_at": ""
    }))
    .unwrap()
}

#[test]
fn matches_imported_branch_first_and_does_not_match_fork_head_names() {
    let mut pr = parse_open_pr(r#"{"number":7, "state":"OPEN", "headRefName":"feat"}"#).unwrap();
    let head = local("head", "feat");
    let imported = local("imported", "pr/7");
    match_worktree(&mut pr, "p", &[head.clone(), imported.clone()]);
    assert_eq!(pr.local_worktree_id.as_deref(), Some("imported"));
    assert!(pr.is_imported);
    match_worktree(&mut pr, "p", std::slice::from_ref(&head));
    assert_eq!(pr.local_worktree_id.as_deref(), Some("head"));
    assert!(!pr.is_imported);
    pr.is_cross_repository = true;
    match_worktree(&mut pr, "p", &[head]);
    assert_eq!(pr.local_worktree_id, None);
    match_worktree(&mut pr, "other", &[imported]);
    assert_eq!(pr.local_worktree_id, None);
    match_worktree(&mut pr, "p", &[]);
    assert_eq!(pr.local_worktree_id, None);
    assert!(!pr.is_imported);
}

#[test]
fn derives_checkout_paths_and_recognizes_only_canonical_pr_branches() {
    let mut repo = RepoContext {
        root_dir: "/repo".into(),
        bare_dir: "/repo/.bare".into(),
        is_bare: true,
        default_branch: "main".into(),
        worktrees: Vec::new(),
    };
    assert_eq!(checkout_path(&repo, 7).unwrap(), "/repo/pr-7");
    repo.is_bare = false;
    for (root, path) in [
        ("/repo", "/repo.pr-7"),
        ("C:\\work\\repo", "C:/work/repo.pr-7"),
        ("//host/share/repo", "//host/share/repo.pr-7"),
    ] {
        repo.root_dir = root.into();
        assert_eq!(checkout_path(&repo, 7).unwrap(), path);
    }
    for root in ["/", "C:/", "//host/share", "repo"] {
        repo.root_dir = root.into();
        assert!(matches!(
            checkout_path(&repo, 7),
            Err(AppError::InvalidInput(_))
        ));
    }
    for branch in [
        "main",
        "pr/",
        "pr/0",
        "pr/04",
        "pr/+7",
        "pr/7/other",
        "pr/4294967296",
    ] {
        assert_eq!(imported_pr_number(branch), None);
    }
    assert_eq!(
        imported_pr_number(&imported_branch(u64::from(u32::MAX))),
        Some(u64::from(u32::MAX))
    );
}

#[test]
fn parses_all_pr_states_and_handles_missing_fields_without_assuming_same_repository() {
    let prs = parse_pr_states(r#"[
        {"number":1,"state":"MERGED","headRefName":"feat","headRefOid":"tip","isCrossRepository":false},
        {"number":2,"state":"CLOSED","headRefName":"fork","isCrossRepository":true},
        {"number":3,"state":"OPEN","headRefName":"unknown-origin","headRefOid":null},
        {"number":4},{"state":"MERGED"},{}
    ]"#).unwrap();
    assert_eq!(
        prs.iter().map(|pr| pr.state.as_str()).collect::<Vec<_>>(),
        ["MERGED", "CLOSED", "OPEN"]
    );
    assert_eq!(
        (
            prs[0].number,
            prs[0].head_ref.as_str(),
            prs[0].head_sha.as_str(),
            prs[0].is_cross_repository
        ),
        (1, "feat", "tip", false)
    );
    assert!(prs[1].is_cross_repository);
    assert!(prs[1].head_sha.is_empty());
    assert!(prs[2].is_cross_repository);
    assert!(prs[2].head_sha.is_empty());
    assert!(parse_pr_states("{}").is_err());
}

#[test]
fn parses_actions_run_and_job_ids_and_extracts_token_bounded_error_excerpts() {
    assert_eq!(
        parse_actions_ids("https://github.com/o/r/actions/runs/987654/job/112233"),
        (Some(987654), Some(112233))
    );
    assert_eq!(
        parse_actions_ids("https://github.com/o/r/actions/runs/42?check_suite_focus=true"),
        (Some(42), None)
    );
    assert_eq!(
        parse_actions_ids("https://github.com/o/r/pull/1/checks"),
        (None, None)
    );

    let mut raw = String::new();
    for i in 0..40 {
        raw.push_str(&format!(
            "ci\tSetup\t2026-12-17T00:00:{i:02}.0000000Z Downloading crate {i}\n"
        ));
    }
    raw.push_str(
        "ci\tTest\t2026-12-17T00:01:00.0000000Z \x1b[31merror[E0308]: mismatched types\x1b[0m\n",
    );
    raw.push_str("ci\tTest\t2026-12-17T00:01:01.0000000Z   --> src/main.rs:10:5\n");
    raw.push_str(
        "ci\tTest\t2026-12-17T00:01:02.0000000Z ##[error]Process completed with exit code 101.\n",
    );

    let (total, excerpt_lines, truncated, excerpt) = extract_ci_error_excerpt(&raw);
    assert_eq!(total, 43);
    assert!(excerpt_lines < 15);
    assert!(!truncated);
    assert!(excerpt.contains("error[E0308]: mismatched types"));
    assert!(excerpt.contains("src/main.rs:10:5"));
    assert!(!excerpt.contains("Downloading crate 0"));
    assert!(!excerpt.contains("\x1b[31m"));

    // Fallback keeps tail lines when no explicit error keyword appears.
    let no_keyword = (1..=80)
        .map(|i| format!("job\tstep\t2026-12-17T00:00:00Z output line {i}\n"))
        .collect::<String>();
    let (_, fallback_lines, _, fallback_excerpt) = extract_ci_error_excerpt(&no_keyword);
    assert_eq!(fallback_lines, 60);
    assert!(fallback_excerpt.contains("output line 80"));
    assert!(!fallback_excerpt.contains("output line 10"));
}
