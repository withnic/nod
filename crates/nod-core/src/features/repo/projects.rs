//! Project registration state and operations without filesystem access.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::shared::hash::short_hash16;

pub const PROJECTS_VERSION: u32 = 2;

pub fn project_id_for(normalized_root: &str) -> String {
    short_hash16(normalized_root.as_bytes())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub root_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowEntry {
    pub projects: Vec<String>,
    pub active: Option<String>,
}

impl WindowEntry {
    pub fn prepend(&mut self, roots: impl IntoIterator<Item = String>) {
        let mut seen = HashSet::new();
        self.projects
            .retain(|root| seen.insert(project_id_for(root)));
        let new: Vec<_> = roots
            .into_iter()
            .filter(|root| seen.insert(project_id_for(root)))
            .collect();
        self.projects.splice(..0, new);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredProjectsState")]
pub struct ProjectsState {
    pub version: u32,
    pub projects: Vec<ProjectEntry>,
    pub windows: Vec<WindowEntry>,
}

#[derive(Deserialize)]
struct StoredProjectsState {
    version: u32,
    projects: Vec<ProjectEntry>,
    windows: Option<Vec<WindowEntry>>,
}

impl TryFrom<StoredProjectsState> for ProjectsState {
    type Error = &'static str;

    fn try_from(stored: StoredProjectsState) -> Result<Self, Self::Error> {
        let windows = match stored.version {
            1 => {
                let projects: Vec<_> = stored.projects.iter().map(|p| p.root_dir.clone()).collect();
                vec![WindowEntry {
                    active: projects.first().cloned(),
                    projects,
                }]
            }
            PROJECTS_VERSION => stored.windows.ok_or("missing projects.json windows")?,
            _ => return Err("unsupported projects.json version"),
        };
        Ok(Self {
            version: PROJECTS_VERSION,
            projects: stored.projects,
            windows,
        })
    }
}

impl Default for ProjectsState {
    fn default() -> Self {
        Self {
            version: PROJECTS_VERSION,
            projects: Vec::new(),
            windows: Vec::new(),
        }
    }
}

impl ProjectsState {
    pub fn first_window_mut(&mut self) -> &mut WindowEntry {
        if self.windows.is_empty() {
            self.windows.push(WindowEntry {
                projects: Vec::new(),
                active: None,
            });
        }
        &mut self.windows[0]
    }

    pub fn deduplicate(&mut self) {
        let mut seen = HashSet::new();
        self.projects
            .retain(|entry| seen.insert(project_id_for(&entry.root_dir)));
    }

    /// Prepends only unregistered roots, preserving the order of both lists.
    pub fn prepend(&mut self, entries: impl IntoIterator<Item = ProjectEntry>) -> bool {
        let mut seen: HashSet<_> = self
            .projects
            .iter()
            .map(|entry| project_id_for(&entry.root_dir))
            .collect();
        let new: Vec<_> = entries
            .into_iter()
            .filter(|entry| seen.insert(project_id_for(&entry.root_dir)))
            .collect();
        let changed = !new.is_empty();
        self.projects.splice(..0, new);
        changed
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.projects.len();
        self.projects
            .retain(|entry| project_id_for(&entry.root_dir) != id);
        self.projects.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_the_normalized_root() {
        assert_eq!(project_id_for("/repos/sample"), "27ddc2157bb8ec44");
    }

    #[test]
    fn parses_deduplicates_prepends_and_removes() {
        let mut state: ProjectsState = serde_json::from_str(
            r#"{"version":1,"projects":[{"root_dir":"/one"},{"root_dir":"/one"}]}"#,
        )
        .unwrap();
        assert_eq!(state.version, PROJECTS_VERSION);
        assert_eq!(
            state.windows,
            [WindowEntry {
                projects: vec!["/one".into(), "/one".into()],
                active: Some("/one".into()),
            }]
        );
        state.deduplicate();
        let entry = |root: &str| ProjectEntry {
            root_dir: root.into(),
        };
        assert!(state.prepend([entry("/two"), entry("/one"), entry("/three"), entry("/two")]));
        assert_eq!(
            state.projects,
            [entry("/two"), entry("/three"), entry("/one")]
        );
        assert!(!state.prepend([entry("/one")]));
        assert!(state.remove(&project_id_for("/three")));
        assert!(!state.remove(&project_id_for("/three")));
        assert_eq!(state.projects, [entry("/two"), entry("/one")]);
    }
}
