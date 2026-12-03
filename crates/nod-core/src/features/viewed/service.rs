//! `viewed` use cases: validation, set / lookup with Stale Reset, 7-day GC.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::model::{
    DiffScopeType, ViewedDocument, ViewedEntry, VIEWED_DOC_VERSION, VIEWED_GC_SECS,
    WORKTREE_TARGET_REF,
};
use super::port::ViewedStore;
use crate::shared::clock::Clock;
use crate::shared::error::AppError;
use crate::shared::hash::{is_lower_hex, is_sha256_hex};
use crate::shared::rel_path::validate_rel_path;

const WORKTREE_ID_LEN: usize = 16;
const COMMIT_SHA_LEN: usize = 40;

pub struct ViewedService {
    store: Arc<dyn ViewedStore>,
    clock: Arc<dyn Clock>,
    repo_root: String,
    /// Cached document. The lock also serialises load -> modify -> GC -> save.
    doc: Mutex<Option<ViewedDocument>>,
}

impl ViewedService {
    pub fn new(
        store: Arc<dyn ViewedStore>,
        clock: Arc<dyn Clock>,
        repo_root: impl Into<String>,
    ) -> Self {
        Self {
            store,
            clock,
            repo_root: repo_root.into(),
            doc: Mutex::new(None),
        }
    }

    /// Marks (`viewed = true`) or unmarks (`viewed = false`, entry removed) a file.
    ///
    /// The caller must have resolved `worktree_id` to an existing worktree.
    /// Runs load -> modify -> GC -> save under one lock so concurrent calls
    /// never lose updates. `updated_at_unix` is refreshed only here.
    pub fn set_viewed(
        &self,
        worktree_id: &str,
        scope: DiffScopeType,
        target_ref: &str,
        path: &str,
        content_hash: &str,
        viewed: bool,
    ) -> Result<(), AppError> {
        let key = validated_key(worktree_id, scope, target_ref, path)?;
        if !is_sha256_hex(content_hash) {
            return Err(AppError::InvalidInput(
                "content_hash must be 64 lowercase hex characters".to_string(),
            ));
        }
        let now = self.clock.now_unix();

        let mut guard = self.lock();
        let mut doc = self.load_fresh()?;
        if viewed {
            doc.entries.insert(
                key.key,
                ViewedEntry {
                    worktree_id: worktree_id.to_string(),
                    scope,
                    target_ref: key.target_ref,
                    path: path.to_string(),
                    content_hash: content_hash.to_string(),
                    viewed: true,
                    updated_at_unix: now,
                },
            );
        } else {
            doc.entries.remove(&key.key);
        }
        gc(&mut doc, now);
        self.store.save(&doc)?;
        *guard = Some(doc);
        Ok(())
    }

    /// True only when a viewed record exists and its `content_hash` equals the
    /// current one (otherwise Stale Reset -> `false`). Never extends
    /// `updated_at_unix` and never writes.
    pub fn is_viewed(
        &self,
        worktree_id: &str,
        scope: DiffScopeType,
        target_ref: &str,
        path: &str,
        content_hash: &str,
    ) -> Result<bool, AppError> {
        let key = validated_key(worktree_id, scope, target_ref, path)?;
        let mut guard = self.lock();
        if guard.is_none() {
            *guard = Some(self.load_fresh()?);
        }
        Ok(guard
            .as_ref()
            .and_then(|doc| doc.entries.get(&key.key))
            .is_some_and(|e| e.viewed && e.content_hash == content_hash))
    }

    /// `path -> content_hash` of every viewed record of one
    /// `(worktree_id, scope, target_ref)`. Callers compare the hashes with the
    /// current ones (equal -> viewed, otherwise Stale Reset). Never writes.
    pub fn viewed_hashes(
        &self,
        worktree_id: &str,
        scope: DiffScopeType,
        target_ref: &str,
    ) -> Result<HashMap<String, String>, AppError> {
        validate_worktree_id(worktree_id)?;
        let target_ref = normalize_target_ref(scope, target_ref)?;
        let mut guard = self.lock();
        if guard.is_none() {
            *guard = Some(self.load_fresh()?);
        }
        Ok(guard
            .as_ref()
            .map(|doc| {
                doc.entries
                    .values()
                    .filter(|e| {
                        e.viewed
                            && e.worktree_id == worktree_id
                            && e.scope == scope
                            && e.target_ref == target_ref
                    })
                    .map(|e| (e.path.clone(), e.content_hash.clone()))
                    .collect()
            })
            .unwrap_or_default())
    }

    fn lock(&self) -> MutexGuard<'_, Option<ViewedDocument>> {
        // A panic while holding the lock leaves at worst a stale cache; the
        // next write reloads from the store anyway.
        self.doc.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn load_fresh(&self) -> Result<ViewedDocument, AppError> {
        let mut doc = self.store.load()?;
        if doc.version != VIEWED_DOC_VERSION {
            doc = ViewedDocument::empty(self.repo_root.clone());
        }
        doc.repo_root.clone_from(&self.repo_root);
        Ok(doc)
    }
}

struct ValidatedKey {
    key: String,
    target_ref: String,
}

fn validated_key(
    worktree_id: &str,
    scope: DiffScopeType,
    target_ref: &str,
    path: &str,
) -> Result<ValidatedKey, AppError> {
    validate_worktree_id(worktree_id)?;
    validate_rel_path(path)?;
    if path.is_empty() {
        return Err(AppError::InvalidInput("path must not be empty".to_string()));
    }
    let target_ref = normalize_target_ref(scope, target_ref)?;
    Ok(ValidatedKey {
        key: entry_key(worktree_id, scope, &target_ref, path),
        target_ref,
    })
}

fn validate_worktree_id(worktree_id: &str) -> Result<(), AppError> {
    if is_lower_hex(worktree_id, WORKTREE_ID_LEN) {
        Ok(())
    } else {
        Err(AppError::InvalidInput(
            "worktree_id must be 16 lowercase hex characters".to_string(),
        ))
    }
}

/// `<worktree_id>::<scope>::<target_ref>::<relative_path>`
pub fn entry_key(worktree_id: &str, scope: DiffScopeType, target_ref: &str, path: &str) -> String {
    format!("{worktree_id}::{}::{target_ref}::{path}", scope.as_str())
}

/// Validates `target_ref` for `scope` and returns its normalised form:
/// `WORKTREE` (uncommitted), 40 hex (commit) or `<40 hex>..<40 hex>` (range),
/// hex lower-cased.
pub fn normalize_target_ref(scope: DiffScopeType, target_ref: &str) -> Result<String, AppError> {
    let normalized = match scope {
        DiffScopeType::Uncommitted => {
            (target_ref == WORKTREE_TARGET_REF).then(|| target_ref.to_string())
        }
        DiffScopeType::Commit => normalize_sha(target_ref),
        DiffScopeType::Range => target_ref.split_once("..").and_then(|(from, to)| {
            Some(format!("{}..{}", normalize_sha(from)?, normalize_sha(to)?))
        }),
    };
    normalized.ok_or_else(|| {
        AppError::InvalidInput(format!(
            "target_ref is invalid for scope {}",
            scope.as_str()
        ))
    })
}

fn normalize_sha(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    is_lower_hex(&lower, COMMIT_SHA_LEN).then_some(lower)
}

/// Drops entries with `now - updated_at_unix >= VIEWED_GC_SECS`.
fn gc(doc: &mut ViewedDocument, now_unix: i64) {
    doc.entries
        .retain(|_, e| now_unix.saturating_sub(e.updated_at_unix) < VIEWED_GC_SECS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::clock::FakeClock;
    use crate::shared::hash::sha256_hex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    const WT: &str = "a1b2c3d4e5f60708";
    const T0: i64 = 1_735_689_600;

    struct FakeStore {
        doc: Mutex<ViewedDocument>,
        loads: AtomicUsize,
        saves: AtomicUsize,
    }

    impl FakeStore {
        fn new() -> Self {
            Self::with(ViewedDocument::empty("/repo"))
        }
        fn with(doc: ViewedDocument) -> Self {
            Self {
                doc: Mutex::new(doc),
                loads: AtomicUsize::new(0),
                saves: AtomicUsize::new(0),
            }
        }
        fn snapshot(&self) -> ViewedDocument {
            self.doc.lock().unwrap().clone()
        }
    }

    impl ViewedStore for FakeStore {
        fn load(&self) -> Result<ViewedDocument, AppError> {
            self.loads.fetch_add(1, Ordering::SeqCst);
            let doc = self.doc.lock().unwrap().clone();
            // Widen the window between load and save to expose lost updates.
            thread::yield_now();
            Ok(doc)
        }
        fn save(&self, doc: &ViewedDocument) -> Result<(), AppError> {
            thread::yield_now();
            self.saves.fetch_add(1, Ordering::SeqCst);
            *self.doc.lock().unwrap() = doc.clone();
            Ok(())
        }
    }

    fn setup() -> (ViewedService, Arc<FakeStore>, Arc<FakeClock>) {
        let store = Arc::new(FakeStore::new());
        let clock = Arc::new(FakeClock::new(T0));
        let svc = ViewedService::new(store.clone(), clock.clone(), "/repo");
        (svc, store, clock)
    }

    fn h(s: &str) -> String {
        sha256_hex(s.as_bytes())
    }

    fn sha(c: char) -> String {
        c.to_string().repeat(40)
    }

    #[test]
    fn set_viewed_persists_entry_with_composite_key() {
        let (svc, store, _) = setup();
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "src/main.rs",
            &h("v1"),
            true,
        )
        .unwrap();
        let doc = store.snapshot();
        assert_eq!(doc.version, 1);
        assert_eq!(doc.repo_root, "/repo");
        let entry = &doc.entries[&format!("{WT}::uncommitted::WORKTREE::src/main.rs")];
        assert_eq!(entry.worktree_id, WT);
        assert_eq!(entry.path, "src/main.rs");
        assert_eq!(entry.content_hash, h("v1"));
        assert!(entry.viewed);
        assert_eq!(entry.updated_at_unix, T0);
        assert!(svc
            .is_viewed(
                WT,
                DiffScopeType::Uncommitted,
                "WORKTREE",
                "src/main.rs",
                &h("v1")
            )
            .unwrap());
    }

    #[test]
    fn set_viewed_false_removes_entry() {
        let (svc, store, _) = setup();
        let args = (WT, DiffScopeType::Uncommitted, "WORKTREE", "a.rs");
        svc.set_viewed(args.0, args.1, args.2, args.3, &h("x"), true)
            .unwrap();
        svc.set_viewed(args.0, args.1, args.2, args.3, &h("x"), false)
            .unwrap();
        assert!(store.snapshot().entries.is_empty());
        assert!(!svc
            .is_viewed(args.0, args.1, args.2, args.3, &h("x"))
            .unwrap());
    }

    #[test]
    fn stale_reset_when_content_hash_changes() {
        let (svc, store, _) = setup();
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "a.rs",
            &h("v1"),
            true,
        )
        .unwrap();
        assert!(!svc
            .is_viewed(WT, DiffScopeType::Uncommitted, "WORKTREE", "a.rs", &h("v2"))
            .unwrap());
        // Lookup never writes.
        assert_eq!(store.saves.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn rejects_invalid_content_hash() {
        let (svc, store, _) = setup();
        for bad in [
            String::new(),
            "abc".to_string(),
            h("x").to_uppercase(),
            "g".repeat(64),
            format!("{}0", h("x")),
        ] {
            assert!(
                matches!(
                    svc.set_viewed(
                        WT,
                        DiffScopeType::Uncommitted,
                        "WORKTREE",
                        "a.rs",
                        &bad,
                        true
                    ),
                    Err(AppError::InvalidInput(_))
                ),
                "content_hash {bad:?}"
            );
        }
        assert_eq!(store.saves.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn validates_target_ref_per_scope() {
        let (svc, store, _) = setup();
        let upper = "A".repeat(40);
        let range = format!("{}..{}", sha('a'), sha('b'));
        let ok: [(DiffScopeType, &str, String); 4] = [
            (DiffScopeType::Uncommitted, "WORKTREE", "WORKTREE".into()),
            (DiffScopeType::Commit, &sha('c'), sha('c')),
            (DiffScopeType::Commit, &upper, "a".repeat(40)),
            (DiffScopeType::Range, &range, range.clone()),
        ];
        for (scope, target, normalized) in ok {
            svc.set_viewed(WT, scope, target, "a.rs", &h("x"), true)
                .unwrap();
            let key = entry_key(WT, scope, &normalized, "a.rs");
            assert!(store.snapshot().entries.contains_key(&key), "{key}");
        }

        let short = "a".repeat(39);
        let range_bad = format!("{}...{}", sha('a'), sha('b'));
        let range_one = format!("{}..", sha('a'));
        let bad: [(DiffScopeType, &str); 9] = [
            (DiffScopeType::Uncommitted, "worktree"),
            (DiffScopeType::Uncommitted, &sha('a')),
            (DiffScopeType::Commit, "WORKTREE"),
            (DiffScopeType::Commit, &short),
            (DiffScopeType::Commit, "HEAD"),
            (DiffScopeType::Commit, &range),
            (DiffScopeType::Range, &sha('a')),
            (DiffScopeType::Range, &range_bad),
            (DiffScopeType::Range, &range_one),
        ];
        for (scope, target) in bad {
            assert!(
                matches!(
                    svc.set_viewed(WT, scope, target, "a.rs", &h("x"), true),
                    Err(AppError::InvalidInput(_))
                ),
                "{scope:?} {target:?}"
            );
        }
    }

    #[test]
    fn rejects_invalid_path_and_worktree_id() {
        let (svc, _, _) = setup();
        for path in ["../x", "/abs", ".git/config", "a\\b", "GIT~1/x"] {
            assert!(
                matches!(
                    svc.set_viewed(
                        WT,
                        DiffScopeType::Uncommitted,
                        "WORKTREE",
                        path,
                        &h("x"),
                        true
                    ),
                    Err(AppError::PathOutOfBounds(_))
                ),
                "{path:?}"
            );
        }
        assert!(matches!(
            svc.set_viewed(
                WT,
                DiffScopeType::Uncommitted,
                "WORKTREE",
                "",
                &h("x"),
                true
            ),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            svc.set_viewed(
                "a::b",
                DiffScopeType::Uncommitted,
                "WORKTREE",
                "a.rs",
                &h("x"),
                true
            ),
            Err(AppError::InvalidInput(_))
        ));
        // Deleted files are allowed: no existence check is involved.
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "foo..bar",
            &h("x"),
            true,
        )
        .unwrap();
    }

    #[test]
    fn gc_boundary_keeps_604_799_and_drops_604_800_seconds() {
        let (svc, store, clock) = setup();
        let old_key = entry_key(WT, DiffScopeType::Uncommitted, "WORKTREE", "old.rs");
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "old.rs",
            &h("o"),
            true,
        )
        .unwrap();

        clock.set(T0 + 604_799);
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "t1.rs",
            &h("1"),
            true,
        )
        .unwrap();
        assert!(store.snapshot().entries.contains_key(&old_key));

        clock.set(T0 + 604_800);
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "t2.rs",
            &h("2"),
            true,
        )
        .unwrap();
        let doc = store.snapshot();
        assert!(!doc.entries.contains_key(&old_key));
        assert_eq!(doc.entries.len(), 2);
    }

    #[test]
    fn lookup_does_not_extend_updated_at() {
        let (svc, store, clock) = setup();
        let key = entry_key(WT, DiffScopeType::Uncommitted, "WORKTREE", "a.rs");
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "a.rs",
            &h("a"),
            true,
        )
        .unwrap();

        clock.set(T0 + 600_000);
        assert!(svc
            .is_viewed(WT, DiffScopeType::Uncommitted, "WORKTREE", "a.rs", &h("a"))
            .unwrap());
        assert_eq!(store.snapshot().entries[&key].updated_at_unix, T0);

        clock.set(T0 + 604_800);
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "b.rs",
            &h("b"),
            true,
        )
        .unwrap();
        assert!(!store.snapshot().entries.contains_key(&key));
        assert!(!svc
            .is_viewed(WT, DiffScopeType::Uncommitted, "WORKTREE", "a.rs", &h("a"))
            .unwrap());
    }

    #[test]
    fn re_marking_refreshes_updated_at() {
        let (svc, store, clock) = setup();
        let key = entry_key(WT, DiffScopeType::Uncommitted, "WORKTREE", "a.rs");
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "a.rs",
            &h("a"),
            true,
        )
        .unwrap();
        clock.advance(100);
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "a.rs",
            &h("a"),
            true,
        )
        .unwrap();
        assert_eq!(store.snapshot().entries[&key].updated_at_unix, T0 + 100);
    }

    #[test]
    fn incompatible_version_from_store_starts_empty() {
        let mut doc = ViewedDocument::empty("/elsewhere");
        doc.version = 2;
        doc.entries.insert(
            "k".into(),
            ViewedEntry {
                worktree_id: WT.into(),
                scope: DiffScopeType::Uncommitted,
                target_ref: "WORKTREE".into(),
                path: "a.rs".into(),
                content_hash: h("a"),
                viewed: true,
                updated_at_unix: T0,
            },
        );
        let store = Arc::new(FakeStore::with(doc));
        let svc = ViewedService::new(store.clone(), Arc::new(FakeClock::new(T0)), "/repo");
        svc.set_viewed(
            WT,
            DiffScopeType::Uncommitted,
            "WORKTREE",
            "b.rs",
            &h("b"),
            true,
        )
        .unwrap();
        let saved = store.snapshot();
        assert_eq!(saved.version, 1);
        assert_eq!(saved.repo_root, "/repo");
        assert_eq!(saved.entries.len(), 1);
    }

    #[test]
    fn viewed_hashes_filters_by_worktree_scope_and_target_ref() {
        let (svc, store, _) = setup();
        let other = "ffffffffffffffff";
        let range = format!("{}..{}", sha('a'), sha('b'));
        let marks: [(&str, DiffScopeType, &str, &str); 4] = [
            (WT, DiffScopeType::Uncommitted, "WORKTREE", "a.rs"),
            (WT, DiffScopeType::Uncommitted, "WORKTREE", "b.rs"),
            (other, DiffScopeType::Uncommitted, "WORKTREE", "a.rs"),
            (WT, DiffScopeType::Range, &range, "a.rs"),
        ];
        for (wt, scope, target, path) in marks {
            svc.set_viewed(wt, scope, target, path, &h(path), true)
                .unwrap();
        }
        let hashes = svc
            .viewed_hashes(WT, DiffScopeType::Uncommitted, "WORKTREE")
            .unwrap();
        assert_eq!(hashes.len(), 2);
        assert_eq!(hashes["a.rs"], h("a.rs"));
        // Upper-case SHAs are normalised like `set_viewed` does.
        let upper = range.to_uppercase();
        let ranged = svc.viewed_hashes(WT, DiffScopeType::Range, &upper).unwrap();
        assert_eq!(ranged.keys().collect::<Vec<_>>(), vec!["a.rs"]);
        assert!(matches!(
            svc.viewed_hashes("bad", DiffScopeType::Uncommitted, "WORKTREE"),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            svc.viewed_hashes(WT, DiffScopeType::Commit, "HEAD"),
            Err(AppError::InvalidInput(_))
        ));
        // Lookup never writes.
        assert_eq!(store.saves.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn concurrent_set_viewed_loses_no_updates() {
        let (svc, store, _) = setup();
        let svc = Arc::new(svc);
        let threads = 8;
        let per_thread = 25;
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let svc = Arc::clone(&svc);
                thread::spawn(move || {
                    for i in 0..per_thread {
                        svc.set_viewed(
                            WT,
                            DiffScopeType::Uncommitted,
                            "WORKTREE",
                            &format!("t{t}/f{i}.rs"),
                            &sha256_hex(format!("{t}-{i}").as_bytes()),
                            true,
                        )
                        .unwrap();
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let doc = store.snapshot();
        assert_eq!(doc.entries.len(), threads * per_thread);
        assert_eq!(store.saves.load(Ordering::SeqCst), threads * per_thread);
        assert!(store.loads.load(Ordering::SeqCst) >= threads * per_thread);
    }
}
