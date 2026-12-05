//! Window selection rules for normalized repository roots.

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    Existing,
    Add,
    Reuse,
    New,
}

pub struct OpenWindow {
    pub label: String,
    pub roots: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OpenPlan {
    Focus {
        window: String,
        select_project: Option<String>,
    },
    /// Only roots absent from the target. Select the first root of the request,
    /// even if it was already present and is omitted from this list.
    AddTo {
        window: String,
        roots: Vec<String>,
    },
    ReplaceIn {
        window: String,
        roots: Vec<String>,
    },
    NewWindow {
        roots: Vec<String>,
    },
}

pub fn plan_open(
    mode: OpenMode,
    roots: &[String],
    windows: &[OpenWindow],
    last_focused: Option<&str>,
) -> OpenPlan {
    let focused = windows
        .iter()
        .find(|window| Some(window.label.as_str()) == last_focused);
    let target = focused.or_else(|| windows.first());
    let mut seen = HashSet::new();
    let roots: Vec<_> = roots
        .iter()
        .filter(|root| seen.insert(root.as_str()))
        .cloned()
        .collect();

    match (mode, target) {
        (OpenMode::Existing, _) => {
            let contains_all =
                |window: &&OpenWindow| roots.iter().all(|root| window.roots.contains(root));
            let matching = focused
                .filter(contains_all)
                .or_else(|| windows.iter().find(contains_all));
            match matching {
                Some(window) => OpenPlan::Focus {
                    window: window.label.clone(),
                    select_project: roots.first().cloned(),
                },
                None => OpenPlan::NewWindow { roots },
            }
        }
        (OpenMode::Add, Some(window)) => OpenPlan::AddTo {
            window: window.label.clone(),
            roots: roots
                .into_iter()
                .filter(|root| !window.roots.contains(root))
                .collect(),
        },
        (OpenMode::Reuse, Some(window)) => OpenPlan::ReplaceIn {
            window: window.label.clone(),
            roots,
        },
        _ => OpenPlan::NewWindow { roots },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows() -> [OpenWindow; 3] {
        [
            OpenWindow {
                label: "main".into(),
                roots: vec!["a".into(), "b".into()],
            },
            OpenWindow {
                label: "partial".into(),
                roots: vec!["b".into(), "c".into()],
            },
            OpenWindow {
                label: "matching".into(),
                roots: vec!["a".into(), "b".into(), "c".into()],
            },
        ]
    }

    #[test]
    fn existing_prefers_focused_match_then_first_complete_match() {
        let roots = ["b".into(), "a".into()];
        for (last_focused, expected) in [
            (Some("matching"), "matching"),
            (Some("partial"), "main"),
            (Some("closed"), "main"),
            (None, "main"),
        ] {
            assert_eq!(
                plan_open(OpenMode::Existing, &roots, &windows(), last_focused),
                OpenPlan::Focus {
                    window: expected.into(),
                    select_project: Some("b".into()),
                }
            );
        }
        assert_eq!(
            plan_open(OpenMode::Existing, &roots, &windows()[1..2], None),
            OpenPlan::NewWindow {
                roots: roots.into()
            }
        );
        assert_eq!(
            plan_open(OpenMode::Existing, &[], &windows(), Some("partial")),
            OpenPlan::Focus {
                window: "partial".into(),
                select_project: None
            }
        );
    }

    #[test]
    fn add_omits_existing_and_duplicate_roots() {
        assert_eq!(
            plan_open(
                OpenMode::Add,
                &["c".into(), "a".into(), "a".into(), "d".into()],
                &windows(),
                Some("partial"),
            ),
            OpenPlan::AddTo {
                window: "partial".into(),
                roots: vec!["a".into(), "d".into()],
            }
        );
        assert_eq!(
            plan_open(OpenMode::Add, &["a".into()], &windows(), None),
            OpenPlan::AddTo {
                window: "main".into(),
                roots: vec![]
            }
        );
    }

    #[test]
    fn reuse_replaces_and_new_always_creates() {
        let roots = ["c".into(), "c".into(), "b".into()];
        let distinct = vec!["c".into(), "b".into()];
        assert_eq!(
            plan_open(OpenMode::Reuse, &roots, &windows(), Some("partial")),
            OpenPlan::ReplaceIn {
                window: "partial".into(),
                roots: distinct.clone()
            }
        );
        assert_eq!(
            plan_open(OpenMode::New, &roots, &windows(), Some("matching")),
            OpenPlan::NewWindow {
                roots: distinct.clone()
            }
        );
        for mode in [
            OpenMode::Existing,
            OpenMode::Add,
            OpenMode::Reuse,
            OpenMode::New,
        ] {
            assert_eq!(
                plan_open(mode, &roots, &[], Some("closed")),
                OpenPlan::NewWindow {
                    roots: distinct.clone()
                }
            );
        }
    }
}
