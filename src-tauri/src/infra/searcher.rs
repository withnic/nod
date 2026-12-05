//! Bounded file name and text search within a resolved worktree.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::{DirEntry, WalkBuilder, WalkState};
use nod_core::features::diff::model::{is_binary, MAX_FILE_TEXT_BYTES};
use nod_core::features::search::model::{
    truncate_line_text, SearchHit, SearchMode, SearchRequest, SearchTarget,
};
use nod_core::features::search::port::SearchPort;
use nod_core::shared::rel_path::validate_rel_path;
use nod_core::AppError;

use super::path_guard::resolve_in_worktree;

#[derive(Debug, Default)]
pub struct Searcher;

impl SearchPort for Searcher {
    fn search(
        &self,
        target: &SearchTarget,
        request: &SearchRequest,
        limit: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        let limit = limit.min(request.max_results);
        if limit == 0 {
            return Ok(Vec::new());
        }
        let root = resolve_in_worktree(&target.path, "")?;
        // The built-in matcher opens .gitignore by name, even when it is
        // a symlink, and can probe parent rules with parents(false).
        // Use the guarded matcher when either would read outside the worktree.
        let has_parent_rules = root.ancestors().skip(1).any(|dir| {
            !matches!(
                fs::symlink_metadata(dir.join(".gitignore")),
                Err(err) if err.kind() == io::ErrorKind::NotFound
            )
        });
        if has_parent_rules || unsafe_ignore_file(&root) {
            return Ok(search_with_guarded_rules(&root, target, request, limit));
        }

        let filter_root = root.clone();
        let needs_guarded_rules = Arc::new(AtomicBool::new(false));
        let detected = needs_guarded_rules.clone();
        let mut walker = walk_builder(&root);
        walker.git_ignore(true).filter_entry(move |entry| {
            if !searchable(&filter_root, entry) {
                return false;
            }
            if entry.file_type().is_some_and(|kind| kind.is_dir())
                && unsafe_ignore_file(entry.path())
            {
                detected.store(true, Ordering::Relaxed);
                return false;
            }
            true
        });
        let hits = walk_search(&walker, &root, target, request, limit);
        if needs_guarded_rules.load(Ordering::Relaxed) {
            return Ok(search_with_guarded_rules(&root, target, request, limit));
        }
        Ok(hits)
    }
}

fn walk_builder(root: &Path) -> WalkBuilder {
    let mut walker = WalkBuilder::new(root);
    walker
        .follow_links(false)
        .hidden(false)
        .ignore(false)
        .parents(false)
        .git_global(false)
        .git_exclude(false)
        .require_git(false);
    walker
}

fn searchable(root: &Path, entry: &DirEntry) -> bool {
    !entry.path_is_symlink() && relative_path(root, entry.path()).is_some()
}

fn unsafe_ignore_file(directory: &Path) -> bool {
    match fs::symlink_metadata(directory.join(".gitignore")) {
        Ok(metadata) => !metadata.file_type().is_file(),
        Err(err) => err.kind() != io::ErrorKind::NotFound,
    }
}

fn search_with_guarded_rules(
    root: &Path,
    target: &SearchTarget,
    request: &SearchRequest,
    limit: usize,
) -> Vec<SearchHit> {
    let filter_root = root.to_owned();
    let rules = Mutex::new(HashMap::<PathBuf, Gitignore>::new());
    let mut walker = walk_builder(root);
    walker.git_ignore(false).filter_entry(move |entry| {
        if !searchable(&filter_root, entry) {
            return false;
        }
        let mut rules = rules.lock().unwrap();
        let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
        for directory in entry.path().ancestors().skip(1) {
            if !directory.starts_with(&filter_root) {
                break;
            }
            let matcher = rules.entry(directory.to_owned()).or_insert_with(|| {
                let mut builder = GitignoreBuilder::new(directory);
                let ignore = directory.join(".gitignore");
                if fs::symlink_metadata(&ignore).is_ok_and(|meta| meta.file_type().is_file()) {
                    let _ = builder.add(ignore);
                }
                builder.build().unwrap_or_else(|_| Gitignore::empty())
            });
            let matched = matcher.matched(entry.path(), is_dir);
            if !matched.is_none() {
                return matched.is_whitelist();
            }
        }
        true
    });
    walk_search(&walker, root, target, request, limit)
}

fn walk_search(
    walker: &WalkBuilder,
    root: &Path,
    target: &SearchTarget,
    request: &SearchRequest,
    limit: usize,
) -> Vec<SearchHit> {
    let hits = Mutex::new(Vec::new());
    walker.build_parallel().run(|| {
        Box::new(|entry| {
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                return WalkState::Continue;
            }
            let remaining = limit.saturating_sub(hits.lock().unwrap().len());
            if remaining == 0 {
                return WalkState::Quit;
            }
            let Some(path) = relative_path(root, entry.path()) else {
                return WalkState::Continue;
            };
            if !request.matches_path_filters(&path) {
                return WalkState::Continue;
            }
            let found = match request.mode {
                SearchMode::File if request.matcher.is_match(&path) => vec![SearchHit {
                    match_ranges: request.match_ranges(&path, path.len()),
                    path,
                    line: None,
                    column: None,
                    line_text: None,
                }],
                SearchMode::File => Vec::new(),
                SearchMode::Grep => grep(&target.path, &path, request, remaining),
            };
            let mut hits = hits.lock().unwrap();
            let remaining = limit - hits.len();
            hits.extend(found.into_iter().take(remaining));
            if hits.len() == limit {
                WalkState::Quit
            } else {
                WalkState::Continue
            }
        })
    });
    hits.into_inner().unwrap()
}

fn relative_path(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    let relative = if cfg!(windows) {
        relative.replace('\\', "/")
    } else {
        relative.to_owned()
    };
    validate_rel_path(&relative).ok()?;
    Some(relative)
}

fn grep(worktree: &str, path: &str, request: &SearchRequest, limit: usize) -> Vec<SearchHit> {
    let Ok(resolved) = resolve_in_worktree(worktree, path) else {
        return Vec::new();
    };
    let Ok(metadata) = resolved.metadata() else {
        return Vec::new();
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE_TEXT_BYTES as u64 {
        return Vec::new();
    }
    let Ok(file) = File::open(resolved) else {
        return Vec::new();
    };
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    if file
        .take(MAX_FILE_TEXT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_FILE_TEXT_BYTES
        || is_binary(&bytes)
    {
        return Vec::new();
    }

    String::from_utf8_lossy(&bytes)
        .lines()
        .enumerate()
        .filter_map(|(index, text)| {
            let matched = request.matcher.find(text)?;
            let snippet = truncate_line_text(text);
            Some(SearchHit {
                path: path.to_owned(),
                line: Some(index + 1),
                column: Some(text[..matched.start()].chars().count() + 1),
                match_ranges: request.match_ranges(text, snippet.len()),
                line_text: Some(snippet),
            })
        })
        .take(limit)
        .collect()
}
