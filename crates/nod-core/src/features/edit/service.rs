//! In-app file editing, unsaved draft management, and `.nod/` AI edit history.

use std::sync::{Arc, Mutex};

use super::model::{
    draft_key, is_nod_metadata_path, DraftDocument, DraftEntry, EditSaveResult, ManualEditRecord,
    DRAFT_GC_SECONDS, DRAFT_STORE_VERSION, MAX_EDIT_BYTES, MAX_HISTORY_RECORDS,
    MAX_LATEST_MD_RECORDS, MAX_NOTE_CHARS, NOD_EDITS_DIR,
};
use super::port::{DraftStore, FileEditPort};
use crate::shared::clock::{unix_to_rfc3339, Clock};
use crate::shared::error::AppError;
use crate::shared::hash::{is_lower_hex, is_sha256_hex, sha256_hex, short_hash16};
use crate::shared::rel_path::validate_rel_path;

const DIFF_CONTEXT_LINES: usize = 3;
const MAX_LCS_CELLS: usize = 400_000;
const NOD_GITIGNORE: &str = ".gitignore";
const HISTORY_JSONL: &str = "edits/history.jsonl";
const LATEST_MD: &str = "edits/LATEST.md";

pub struct EditService {
    drafts: Arc<dyn DraftStore>,
    files: Arc<dyn FileEditPort>,
    clock: Arc<dyn Clock>,
    repo_root: String,
    draft_lock: Mutex<()>,
    history_lock: Mutex<()>,
}

impl EditService {
    pub fn new(
        drafts: Arc<dyn DraftStore>,
        files: Arc<dyn FileEditPort>,
        clock: Arc<dyn Clock>,
        repo_root: impl Into<String>,
    ) -> Self {
        Self {
            drafts,
            files,
            clock,
            repo_root: repo_root.into(),
            draft_lock: Mutex::new(()),
            history_lock: Mutex::new(()),
        }
    }

    /// Lists all active unsaved drafts belonging to `worktree_id`.
    pub fn list_drafts(&self, worktree_id: &str) -> Result<Vec<DraftEntry>, AppError> {
        validate_worktree_id(worktree_id)?;
        let _guard = self.lock_drafts()?;
        let doc = self.load_document()?;
        let now = self.clock.now_unix();
        let mut items: Vec<DraftEntry> = doc
            .entries
            .into_values()
            .filter(|entry| {
                entry.worktree_id == worktree_id && now - entry.updated_at_unix < DRAFT_GC_SECONDS
            })
            .collect();
        items.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(items)
    }

    /// Persists an unsaved draft for `(worktree_id, path)` so it survives restart.
    pub fn save_draft(
        &self,
        worktree_id: &str,
        path: &str,
        content: String,
        base_hash: String,
    ) -> Result<DraftEntry, AppError> {
        validate_worktree_id(worktree_id)?;
        validate_edit_path(path)?;
        validate_text_content(&content)?;
        if !base_hash.is_empty() && !is_sha256_hex(&base_hash) {
            return Err(AppError::InvalidInput("invalid base content hash".into()));
        }
        let _guard = self.lock_drafts()?;
        let mut doc = self.load_document()?;
        let now = self.clock.now_unix();
        gc_drafts(&mut doc, now);
        let entry = DraftEntry {
            worktree_id: worktree_id.to_owned(),
            path: path.to_owned(),
            content,
            base_hash,
            updated_at_unix: now,
        };
        doc.entries
            .insert(draft_key(worktree_id, path), entry.clone());
        self.drafts.save(&doc)?;
        Ok(entry)
    }

    /// Removes the saved draft for `(worktree_id, path)`.
    pub fn discard_draft(&self, worktree_id: &str, path: &str) -> Result<(), AppError> {
        validate_worktree_id(worktree_id)?;
        validate_edit_path(path)?;
        let _guard = self.lock_drafts()?;
        let mut doc = self.load_document()?;
        let now = self.clock.now_unix();
        let removed = doc.entries.remove(&draft_key(worktree_id, path)).is_some();
        let gc_removed = gc_drafts(&mut doc, now);
        if removed || gc_removed {
            self.drafts.save(&doc)?;
        }
        Ok(())
    }

    /// Writes `content` to `path`, clears its draft, and optionally records the diff in `.nod/`.
    #[allow(clippy::too_many_arguments)]
    pub fn save_file(
        &self,
        worktree_id: &str,
        worktree_path: &str,
        branch: &str,
        path: &str,
        content: &str,
        note: Option<&str>,
        record_history: bool,
    ) -> Result<EditSaveResult, AppError> {
        validate_worktree_id(worktree_id)?;
        validate_edit_path(path)?;
        validate_text_content(content)?;
        let clean_note = sanitize_note(note)?;

        let old_bytes = self.files.read_existing(worktree_path, path)?;
        let old_hash = old_bytes
            .as_deref()
            .map(sha256_hex)
            .unwrap_or_else(|| sha256_hex(b""));
        let new_bytes = content.as_bytes();
        let new_hash = sha256_hex(new_bytes);
        let changed = old_bytes.as_deref() != Some(new_bytes);

        let old_text = old_bytes
            .as_deref()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        let diff = compute_unified_diff(path, &old_text, content);

        self.files
            .write_worktree_file(worktree_path, path, new_bytes)?;

        // Always clear any pending draft for this file after a successful write.
        self.discard_draft(worktree_id, path)?;

        let edit_log_path = if record_history && changed && !is_nod_metadata_path(path) {
            Some(self.record_manual_edit(
                worktree_path,
                branch,
                path,
                &old_hash,
                &new_hash,
                clean_note,
                &diff,
            )?)
        } else {
            None
        };

        Ok(EditSaveResult {
            worktree_id: worktree_id.to_owned(),
            path: path.to_owned(),
            content_hash: new_hash,
            size_bytes: new_bytes.len() as u64,
            changed,
            lines_added: diff.lines_added,
            lines_removed: diff.lines_removed,
            edit_log_path,
        })
    }

    /// Returns recorded manual edits from `<worktree>/.nod/edits/history.jsonl` (newest first).
    pub fn list_manual_edits(
        &self,
        worktree_path: &str,
    ) -> Result<Vec<ManualEditRecord>, AppError> {
        let _guard = self.lock_history()?;
        let Some(raw) = self.files.read_nod_file(worktree_path, HISTORY_JSONL)? else {
            return Ok(Vec::new());
        };
        let mut records: Vec<ManualEditRecord> = raw
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str::<ManualEditRecord>(line).ok())
            .collect();
        records.reverse();
        Ok(records)
    }

    #[allow(clippy::too_many_arguments)]
    fn record_manual_edit(
        &self,
        worktree_path: &str,
        branch: &str,
        path: &str,
        base_hash: &str,
        new_hash: &str,
        note: Option<String>,
        diff: &ComputedDiff,
    ) -> Result<String, AppError> {
        let _guard = self.lock_history()?;
        let now = self.clock.now_unix();
        let timestamp = unix_to_rfc3339(now);
        let stamp_slug = timestamp.replace(['-', ':'], "");
        let file_slug = safe_slug(path);
        let id = format!(
            "{stamp_slug}_{}",
            short_hash16(format!("{timestamp}:{path}:{new_hash}").as_bytes())
        );
        let record = ManualEditRecord {
            id: id.clone(),
            timestamp: timestamp.clone(),
            branch: branch.to_owned(),
            path: path.to_owned(),
            base_hash: base_hash.to_owned(),
            new_hash: new_hash.to_owned(),
            note,
            lines_added: diff.lines_added,
            lines_removed: diff.lines_removed,
            unified_diff: diff.patch.clone(),
        };

        // Keep `.nod/` ignored by Git inside the worktree without touching tracked `.gitignore`.
        if self
            .files
            .read_nod_file(worktree_path, NOD_GITIGNORE)?
            .is_none()
        {
            self.files
                .write_nod_file(worktree_path, NOD_GITIGNORE, "# Managed by nod\n*\n")?;
        }

        let mut history: Vec<ManualEditRecord> = self
            .files
            .read_nod_file(worktree_path, HISTORY_JSONL)?
            .map(|raw| {
                raw.lines()
                    .filter(|line| !line.trim().is_empty())
                    .filter_map(|line| serde_json::from_str::<ManualEditRecord>(line).ok())
                    .collect()
            })
            .unwrap_or_default();
        history.push(record.clone());
        if history.len() > MAX_HISTORY_RECORDS {
            let drop_count = history.len() - MAX_HISTORY_RECORDS;
            history.drain(0..drop_count);
        }

        let mut jsonl = String::new();
        for item in &history {
            let encoded = serde_json::to_string(item)
                .map_err(|e| AppError::Io(format!("could not encode edit history: {e}")))?;
            jsonl.push_str(&encoded);
            jsonl.push('\n');
        }
        self.files
            .write_nod_file(worktree_path, HISTORY_JSONL, &jsonl)?;

        let record_rel = format!("edits/{stamp_slug}_{file_slug}.md");
        self.files
            .write_nod_file(worktree_path, &record_rel, &render_single_edit_md(&record))?;
        self.files
            .write_nod_file(worktree_path, LATEST_MD, &render_latest_md(&history))?;

        Ok(format!("{NOD_EDITS_DIR}/{stamp_slug}_{file_slug}.md"))
    }

    fn load_document(&self) -> Result<DraftDocument, AppError> {
        match self.drafts.load()? {
            Some(doc) if doc.version == DRAFT_STORE_VERSION => Ok(doc),
            _ => Ok(DraftDocument::empty(self.repo_root.clone())),
        }
    }

    fn lock_drafts(&self) -> Result<std::sync::MutexGuard<'_, ()>, AppError> {
        self.draft_lock
            .lock()
            .map_err(|_| AppError::Io("draft lock poisoned".into()))
    }

    fn lock_history(&self) -> Result<std::sync::MutexGuard<'_, ()>, AppError> {
        self.history_lock
            .lock()
            .map_err(|_| AppError::Io("edit history lock poisoned".into()))
    }
}

fn gc_drafts(doc: &mut DraftDocument, now: i64) -> bool {
    let before = doc.entries.len();
    doc.entries
        .retain(|_, entry| now - entry.updated_at_unix < DRAFT_GC_SECONDS);
    doc.entries.len() != before
}

fn validate_worktree_id(worktree_id: &str) -> Result<(), AppError> {
    if !is_lower_hex(worktree_id, 16) {
        return Err(AppError::InvalidInput("invalid worktree id".into()));
    }
    Ok(())
}

fn validate_edit_path(path: &str) -> Result<(), AppError> {
    if path.is_empty() {
        return Err(AppError::InvalidInput("file path must not be empty".into()));
    }
    validate_rel_path(path)
}

fn validate_text_content(content: &str) -> Result<(), AppError> {
    if content.len() > MAX_EDIT_BYTES {
        return Err(AppError::InvalidInput(
            "file exceeds the 2 MiB editing limit".into(),
        ));
    }
    if content.as_bytes().contains(&0) {
        return Err(AppError::InvalidInput(
            "binary content (NUL byte) cannot be saved as text".into(),
        ));
    }
    Ok(())
}

fn sanitize_note(note: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(raw) = note else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().any(|ch| ch.is_control() && ch != '\t') {
        return Err(AppError::InvalidInput(
            "edit note must not contain control characters".into(),
        ));
    }
    let truncated: String = trimmed.chars().take(MAX_NOTE_CHARS).collect();
    Ok(Some(truncated))
}

fn safe_slug(path: &str) -> String {
    let mut out = String::new();
    for ch in path.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "file".into()
    } else {
        trimmed.to_owned()
    }
}

fn render_single_edit_md(record: &ManualEditRecord) -> String {
    let mut md = format!(
        "# Manual Edit: `{}`\n\n\
         - **Timestamp**: {}\n\
         - **Branch**: `{}`\n\
         - **Changes**: +{} / -{}\n\
         - **Content Hash**: `{}` -> `{}`\n",
        record.path,
        record.timestamp,
        record.branch,
        record.lines_added,
        record.lines_removed,
        &record.base_hash[..record.base_hash.len().min(12)],
        &record.new_hash[..record.new_hash.len().min(12)],
    );
    if let Some(note) = &record.note {
        md.push_str(&format!("- **Developer Note**: {note}\n"));
    }
    md.push_str("\n```diff\n");
    md.push_str(&record.unified_diff);
    if !record.unified_diff.ends_with('\n') {
        md.push('\n');
    }
    md.push_str("```\n");
    md
}

fn render_latest_md(history: &[ManualEditRecord]) -> String {
    let mut md = String::from(
        "# Manual Edits Recorded by nod\n\n\
         > This file summarizes recent manual edits made by the developer in `nod`.\n\
         > AI coding agents can use these diffs and notes to preserve developer intent, naming, and style preferences.\n\n",
    );
    for record in history.iter().rev().take(MAX_LATEST_MD_RECORDS) {
        md.push_str(&format!(
            "## `{}` ({}, branch `{}` | +{} -{}) \n\n",
            record.path, record.timestamp, record.branch, record.lines_added, record.lines_removed
        ));
        if let Some(note) = &record.note {
            md.push_str(&format!("Note: {note}\n\n"));
        }
        md.push_str("```diff\n");
        md.push_str(&record.unified_diff);
        if !record.unified_diff.ends_with('\n') {
            md.push('\n');
        }
        md.push_str("```\n\n");
    }
    md
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputedDiff {
    pub patch: String,
    pub lines_added: usize,
    pub lines_removed: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffOp<'a> {
    Equal(&'a str),
    Delete(&'a str),
    Insert(&'a str),
}

/// Computes a unified diff with 3 lines of context between `old_text` and `new_text`.
pub fn compute_unified_diff(path: &str, old_text: &str, new_text: &str) -> ComputedDiff {
    if old_text == new_text {
        return ComputedDiff {
            patch: String::new(),
            lines_added: 0,
            lines_removed: 0,
        };
    }
    let old_lines = split_lines(old_text);
    let new_lines = split_lines(new_text);

    let prefix = old_lines
        .iter()
        .zip(new_lines.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let old_rem = &old_lines[prefix..];
    let new_rem = &new_lines[prefix..];
    let suffix = old_rem
        .iter()
        .rev()
        .zip(new_rem.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();

    let old_mid = &old_rem[..old_rem.len() - suffix];
    let new_mid = &new_rem[..new_rem.len() - suffix];

    let mut ops = Vec::with_capacity(old_lines.len() + new_lines.len());
    for line in &old_lines[..prefix] {
        ops.push(DiffOp::Equal(line));
    }
    if old_mid.len().saturating_mul(new_mid.len()) <= MAX_LCS_CELLS {
        append_lcs_ops(old_mid, new_mid, &mut ops);
    } else {
        for line in old_mid {
            ops.push(DiffOp::Delete(line));
        }
        for line in new_mid {
            ops.push(DiffOp::Insert(line));
        }
    }
    for line in &old_rem[old_rem.len() - suffix..] {
        ops.push(DiffOp::Equal(line));
    }

    let lines_added = ops
        .iter()
        .filter(|op| matches!(op, DiffOp::Insert(_)))
        .count();
    let lines_removed = ops
        .iter()
        .filter(|op| matches!(op, DiffOp::Delete(_)))
        .count();

    let patch = format_unified_hunks(path, &ops);
    ComputedDiff {
        patch,
        lines_added,
        lines_removed,
    }
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

fn append_lcs_ops<'a>(old: &[&'a str], new: &[&'a str], out: &mut Vec<DiffOp<'a>>) {
    let n = old.len();
    let m = new.len();
    let cols = m + 1;
    let mut dp = vec![0u32; (n + 1) * cols];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * cols + j] = if old[i] == new[j] {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old[i] == new[j] {
            out.push(DiffOp::Equal(old[i]));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            out.push(DiffOp::Delete(old[i]));
            i += 1;
        } else {
            out.push(DiffOp::Insert(new[j]));
            j += 1;
        }
    }
    while i < n {
        out.push(DiffOp::Delete(old[i]));
        i += 1;
    }
    while j < m {
        out.push(DiffOp::Insert(new[j]));
        j += 1;
    }
}

fn format_unified_hunks(path: &str, ops: &[DiffOp<'_>]) -> String {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (idx, op) in ops.iter().enumerate() {
        if !matches!(op, DiffOp::Equal(_)) {
            let start = idx.saturating_sub(DIFF_CONTEXT_LINES);
            let end = (idx + DIFF_CONTEXT_LINES + 1).min(ops.len());
            if let Some(last) = ranges.last_mut() {
                if start <= last.1 {
                    last.1 = end;
                    continue;
                }
            }
            ranges.push((start, end));
        }
    }
    if ranges.is_empty() {
        return String::new();
    }

    let mut patch = format!("--- a/{path}\n+++ b/{path}\n");
    for (start, end) in ranges {
        let mut old_start = 1usize;
        let mut new_start = 1usize;
        for op in &ops[..start] {
            match op {
                DiffOp::Equal(_) => {
                    old_start += 1;
                    new_start += 1;
                }
                DiffOp::Delete(_) => old_start += 1,
                DiffOp::Insert(_) => new_start += 1,
            }
        }
        let mut old_count = 0usize;
        let mut new_count = 0usize;
        for op in &ops[start..end] {
            match op {
                DiffOp::Equal(_) => {
                    old_count += 1;
                    new_count += 1;
                }
                DiffOp::Delete(_) => old_count += 1,
                DiffOp::Insert(_) => new_count += 1,
            }
        }
        patch.push_str(&format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
        ));
        for op in &ops[start..end] {
            match op {
                DiffOp::Equal(line) => {
                    patch.push(' ');
                    patch.push_str(line);
                    patch.push('\n');
                }
                DiffOp::Delete(line) => {
                    patch.push('-');
                    patch.push_str(line);
                    patch.push('\n');
                }
                DiffOp::Insert(line) => {
                    patch.push('+');
                    patch.push_str(line);
                    patch.push('\n');
                }
            }
        }
    }
    patch
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use crate::shared::clock::FakeClock;

    const WT_ID: &str = "0123456789abcdef";

    #[derive(Default)]
    struct MemDraftStore {
        doc: Mutex<Option<DraftDocument>>,
    }

    impl DraftStore for MemDraftStore {
        fn load(&self) -> Result<Option<DraftDocument>, AppError> {
            Ok(self.doc.lock().unwrap().clone())
        }
        fn save(&self, doc: &DraftDocument) -> Result<(), AppError> {
            *self.doc.lock().unwrap() = Some(doc.clone());
            Ok(())
        }
    }

    #[derive(Default)]
    struct MemFileEditPort {
        files: Mutex<BTreeMap<String, Vec<u8>>>,
        nod_files: Mutex<BTreeMap<String, String>>,
    }

    impl FileEditPort for MemFileEditPort {
        fn read_existing(
            &self,
            _worktree_path: &str,
            rel_path: &str,
        ) -> Result<Option<Vec<u8>>, AppError> {
            Ok(self.files.lock().unwrap().get(rel_path).cloned())
        }

        fn write_worktree_file(
            &self,
            _worktree_path: &str,
            rel_path: &str,
            bytes: &[u8],
        ) -> Result<(), AppError> {
            self.files
                .lock()
                .unwrap()
                .insert(rel_path.to_owned(), bytes.to_vec());
            Ok(())
        }

        fn read_nod_file(
            &self,
            _worktree_path: &str,
            nod_rel_path: &str,
        ) -> Result<Option<String>, AppError> {
            Ok(self.nod_files.lock().unwrap().get(nod_rel_path).cloned())
        }

        fn write_nod_file(
            &self,
            _worktree_path: &str,
            nod_rel_path: &str,
            content: &str,
        ) -> Result<(), AppError> {
            self.nod_files
                .lock()
                .unwrap()
                .insert(nod_rel_path.to_owned(), content.to_owned());
            Ok(())
        }
    }

    fn setup() -> (
        EditService,
        Arc<MemDraftStore>,
        Arc<MemFileEditPort>,
        Arc<FakeClock>,
    ) {
        let drafts = Arc::new(MemDraftStore::default());
        let files = Arc::new(MemFileEditPort::default());
        let clock = Arc::new(FakeClock::new(1_735_689_600));
        let svc = EditService::new(drafts.clone(), files.clone(), clock.clone(), "/repo");
        (svc, drafts, files, clock)
    }

    #[test]
    fn drafts_persist_filter_and_gc_after_30_days() {
        let (svc, _drafts, _files, clock) = setup();
        let hash = sha256_hex(b"orig");
        svc.save_draft(WT_ID, "src/lib.rs", "edited".into(), hash.clone())
            .unwrap();
        let listed = svc.list_drafts(WT_ID).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].content, "edited");

        clock.advance(DRAFT_GC_SECONDS - 1);
        assert_eq!(svc.list_drafts(WT_ID).unwrap().len(), 1);
        clock.advance(1);
        assert!(svc.list_drafts(WT_ID).unwrap().is_empty());
    }

    #[test]
    fn save_file_writes_clears_draft_and_records_nod_history() {
        let (svc, _drafts, files, _clock) = setup();
        files.files.lock().unwrap().insert(
            "src/main.rs".into(),
            b"fn main() {\n    old();\n}\n".to_vec(),
        );
        let base_hash = sha256_hex(b"fn main() {\n    old();\n}\n");
        svc.save_draft(
            WT_ID,
            "src/main.rs",
            "fn main() {\n    new_call();\n}\n".into(),
            base_hash,
        )
        .unwrap();

        let res = svc
            .save_file(
                WT_ID,
                "/repo/main",
                "feat/edit",
                "src/main.rs",
                "fn main() {\n    new_call();\n}\n",
                Some("Rename helper to match API"),
                true,
            )
            .unwrap();
        assert!(res.changed);
        assert_eq!(res.lines_added, 1);
        assert_eq!(res.lines_removed, 1);
        assert!(res.edit_log_path.is_some());
        assert!(svc.list_drafts(WT_ID).unwrap().is_empty());

        let nod = files.nod_files.lock().unwrap();
        assert!(nod.get(".gitignore").unwrap().contains('*'));
        assert!(nod.get("edits/LATEST.md").unwrap().contains("new_call()"));
        assert!(nod
            .get("edits/LATEST.md")
            .unwrap()
            .contains("Rename helper to match API"));
        assert!(nod
            .get("edits/history.jsonl")
            .unwrap()
            .contains("feat/edit"));
        drop(nod);

        let edits = svc.list_manual_edits("/repo/main").unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].path, "src/main.rs");
        assert_eq!(edits[0].note.as_deref(), Some("Rename helper to match API"));
    }

    #[test]
    fn rejects_traversal_nul_bytes_and_oversized_content() {
        let (svc, _drafts, _files, _clock) = setup();
        assert!(matches!(
            svc.save_draft(WT_ID, "../escape.rs", "x".into(), String::new()),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            svc.save_draft(WT_ID, ".git/config", "x".into(), String::new()),
            Err(AppError::PathOutOfBounds(_))
        ));
        assert!(matches!(
            svc.save_file(WT_ID, "/repo", "main", "bin.dat", "abc\0def", None, true),
            Err(AppError::InvalidInput(_))
        ));
        let huge = "a".repeat(MAX_EDIT_BYTES + 1);
        assert!(matches!(
            svc.save_file(WT_ID, "/repo", "main", "big.txt", &huge, None, true),
            Err(AppError::InvalidInput(_))
        ));
    }

    #[test]
    fn editing_inside_nod_dir_does_not_recursively_record_history() {
        let (svc, _drafts, files, _clock) = setup();
        let res = svc
            .save_file(
                WT_ID,
                "/repo/main",
                "main",
                ".nod/notes.md",
                "manual note\n",
                None,
                true,
            )
            .unwrap();
        assert!(res.edit_log_path.is_none());
        assert!(files.nod_files.lock().unwrap().is_empty());
    }

    #[test]
    fn unified_diff_builds_context_hunks() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\n";
        let new = "a\nb\nc\nD\ne\nf\ng\nh\n";
        let diff = compute_unified_diff("demo.txt", old, new);
        assert_eq!(diff.lines_added, 1);
        assert_eq!(diff.lines_removed, 1);
        assert!(diff.patch.contains("--- a/demo.txt\n+++ b/demo.txt\n"));
        assert!(diff.patch.contains("-d\n+D\n"));
    }
}
