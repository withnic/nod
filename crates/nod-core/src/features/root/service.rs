//! Repository Root use cases: summary and allow-listed Markdown reads.

use std::sync::Arc;

use super::model::{RootWorkspaceSummary, REIFU_ROOT_MODE, ROOT_MARKDOWN_FILES};
use super::port::RootConfigPort;
use crate::features::diff::model::FileContentResponse;
use crate::features::diff::port::{FileTreeRoot, WorktreeFsPort};
use crate::features::diff::service::DiffService;
use crate::shared::error::AppError;

pub struct RootService {
    fs: Arc<dyn WorktreeFsPort>,
    config: Arc<dyn RootConfigPort>,
}

impl RootService {
    /// `fs` should be the same instance the project's `DiffService` uses.
    pub fn new(fs: Arc<dyn WorktreeFsPort>, config: Arc<dyn RootConfigPort>) -> Self {
        Self { fs, config }
    }

    /// Accepts only an exact [`ROOT_MARKDOWN_FILES`] name; everything else
    /// (separators, `..`, absolute paths, other case, empty) is
    /// [`AppError::InvalidInput`]. Never touches the file system.
    pub fn validate_markdown_name(name: &str) -> Result<&'static str, AppError> {
        ROOT_MARKDOWN_FILES
            .iter()
            .copied()
            .find(|allowed| *allowed == name)
            .ok_or_else(|| AppError::InvalidInput("not an allowed root file".to_string()))
    }

    /// One listing of the direct children of `root_dir` plus one reifu mode
    /// lookup. Directories and links (not listed by the port) are ignored.
    pub fn summary(&self, root_dir: &str, is_bare: bool) -> Result<RootWorkspaceSummary, AppError> {
        let entries = self.fs.list_dir(FileTreeRoot::Project(root_dir), "")?;
        let markdown_files: Vec<String> = ROOT_MARKDOWN_FILES
            .iter()
            .filter(|name| entries.iter().any(|e| !e.is_dir && e.name == **name))
            .map(|name| name.to_string())
            .collect();
        let mode = self.config.read_reifu_mode(root_dir)?;
        let has = |name: &str| markdown_files.iter().any(|f| f == name);
        Ok(RootWorkspaceSummary {
            root_dir: root_dir.to_string(),
            is_bare_parent: is_bare,
            has_reifu_root: has("BASE.md") || mode.as_deref() == Some(REIFU_ROOT_MODE),
            has_status_md: has("STATUS.md"),
            has_handoff_md: has("HANDOFF.md"),
            markdown_files,
        })
    }

    /// Validates `name` before any I/O, then reads it through
    /// [`DiffService::read_root_file`].
    pub fn read_markdown(
        &self,
        diff: &DiffService,
        root_dir: &str,
        name: &str,
    ) -> Result<FileContentResponse, AppError> {
        let name = Self::validate_markdown_name(name)?;
        diff.read_root_file(root_dir, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use crate::features::diff::model::{DiffEntryContent, FileRead, TreeEntry};
    use crate::features::diff::service::fakes::{viewed_service, FakeDiffGit};

    const ROOT: &str = "/work/proj";

    #[derive(Default)]
    struct MockFs {
        children: Vec<TreeEntry>,
        list_calls: Mutex<Vec<(bool, String, String)>>,
        read_calls: Mutex<Vec<(bool, String, String)>>,
    }

    fn describe(root: FileTreeRoot<'_>) -> (bool, String) {
        match root {
            FileTreeRoot::Project(p) => (true, p.to_string()),
            FileTreeRoot::Worktree(p) => (false, p.to_string()),
        }
    }

    impl WorktreeFsPort for MockFs {
        fn read_entry_for_diff(&self, _: &str, _: &str) -> Result<DiffEntryContent, AppError> {
            panic!("root must not read diff entries")
        }
        fn read_file(
            &self,
            root: FileTreeRoot<'_>,
            rel_path: &str,
            _max_bytes: usize,
        ) -> Result<FileRead, AppError> {
            let (project, path) = describe(root);
            self.read_calls
                .lock()
                .unwrap()
                .push((project, path, rel_path.to_string()));
            Ok(FileRead {
                bytes: b"# Status\n".to_vec(),
                size_bytes: 9,
            })
        }
        fn list_dir(
            &self,
            root: FileTreeRoot<'_>,
            rel_dir: &str,
        ) -> Result<Vec<TreeEntry>, AppError> {
            let (project, path) = describe(root);
            self.list_calls
                .lock()
                .unwrap()
                .push((project, path, rel_dir.to_string()));
            Ok(self.children.clone())
        }
    }

    struct MockConfig {
        mode: Option<String>,
        calls: Mutex<Vec<String>>,
    }

    impl RootConfigPort for MockConfig {
        fn read_reifu_mode(&self, root_dir: &str) -> Result<Option<String>, AppError> {
            self.calls.lock().unwrap().push(root_dir.to_string());
            Ok(self.mode.clone())
        }
    }

    fn entry(name: &str, is_dir: bool) -> TreeEntry {
        TreeEntry {
            name: name.to_string(),
            path: name.to_string(),
            is_dir,
            is_ignored: false,
            size_bytes: (!is_dir).then_some(1),
        }
    }

    fn service(
        children: Vec<TreeEntry>,
        mode: Option<&str>,
    ) -> (RootService, Arc<MockFs>, Arc<MockConfig>) {
        let fs = Arc::new(MockFs {
            children,
            ..MockFs::default()
        });
        let config = Arc::new(MockConfig {
            mode: mode.map(str::to_string),
            calls: Mutex::new(Vec::new()),
        });
        (RootService::new(fs.clone(), config.clone()), fs, config)
    }

    #[test]
    fn validate_markdown_name_accepts_only_exact_allow_listed_names() {
        for name in ROOT_MARKDOWN_FILES {
            assert_eq!(RootService::validate_markdown_name(name).unwrap(), name);
        }
        for bad in [
            "../STATUS.md",
            "sub/STATUS.md",
            "STATUS.md\\",
            "STATUS.md/",
            "status.md",
            "Status.md",
            "/STATUS.md",
            "C:/STATUS.md",
            "C:\\STATUS.md",
            "./STATUS.md",
            " STATUS.md",
            "README.md",
            "",
        ] {
            assert!(
                matches!(
                    RootService::validate_markdown_name(bad),
                    Err(AppError::InvalidInput(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn summary_lists_existing_allow_listed_files_in_fixed_order() {
        let (svc, fs, config) = service(
            vec![
                entry("AGENTS.md", false),
                entry("STATUS.md", true),
                entry("status.md", false),
                entry("README.md", false),
                entry("HANDOFF.md", false),
                entry("main", true),
            ],
            None,
        );
        let summary = svc.summary(ROOT, true).unwrap();
        assert_eq!(
            summary,
            RootWorkspaceSummary {
                root_dir: ROOT.to_string(),
                is_bare_parent: true,
                has_reifu_root: false,
                has_status_md: false,
                has_handoff_md: true,
                markdown_files: vec!["HANDOFF.md".into(), "AGENTS.md".into()],
            }
        );
        assert_eq!(
            fs.list_calls.lock().unwrap().as_slice(),
            &[(true, ROOT.to_string(), String::new())]
        );
        assert!(fs.read_calls.lock().unwrap().is_empty());
        let config_calls = config.calls.lock().unwrap();
        assert_eq!(*config_calls, [ROOT.to_string()]);
    }

    #[test]
    fn summary_detects_reifu_root_from_base_md_or_mode() {
        let cases = [
            (vec![entry("BASE.md", false)], None, true),
            (vec![entry("STATUS.md", false)], Some("root"), true),
            (vec![entry("STATUS.md", false)], Some("worktree"), false),
            (vec![], None, false),
            (vec![entry("BASE.md", true)], Some("Root"), false),
        ];
        for (children, mode, expected) in cases {
            let (svc, fs, config) = service(children, mode);
            let summary = svc.summary(ROOT, false).unwrap();
            assert_eq!(summary.has_reifu_root, expected, "{mode:?}");
            assert!(!summary.is_bare_parent);
            assert_eq!(fs.list_calls.lock().unwrap().len(), 1);
            assert_eq!(config.calls.lock().unwrap().len(), 1);
        }
        let (svc, _, _) = service(vec![entry("STATUS.md", false)], None);
        let summary = svc.summary(ROOT, false).unwrap();
        assert!(summary.has_status_md && !summary.has_handoff_md);
    }

    #[test]
    fn read_markdown_validates_before_reading_through_project_root() {
        let (svc, fs, _) = service(Vec::new(), None);
        let diff = DiffService::new(
            Arc::new(FakeDiffGit::default()),
            fs.clone(),
            viewed_service(),
        );
        for bad in ["../STATUS.md", "status.md", "sub/AGENTS.md", ""] {
            assert!(matches!(
                svc.read_markdown(&diff, ROOT, bad),
                Err(AppError::InvalidInput(_))
            ));
        }
        assert!(fs.read_calls.lock().unwrap().is_empty());

        let file = svc.read_markdown(&diff, ROOT, "STATUS.md").unwrap();
        assert_eq!(file.worktree_id, "");
        assert_eq!(file.path, "STATUS.md");
        assert_eq!(file.content, "# Status\n");
        assert!(!file.is_binary && !file.truncated);
        assert_eq!(
            fs.read_calls.lock().unwrap().as_slice(),
            &[(true, ROOT.to_string(), "STATUS.md".to_string())]
        );
    }

    #[test]
    fn root_open_target_uses_external_tagging() {
        use crate::features::editor::model::ExternalEditor;
        use crate::features::root::model::RootOpenTarget;
        assert_eq!(
            serde_json::from_str::<RootOpenTarget>(r#"{"editor":"code"}"#).unwrap(),
            RootOpenTarget::Editor(ExternalEditor::Code)
        );
        assert_eq!(
            serde_json::from_str::<RootOpenTarget>(r#""file_manager""#).unwrap(),
            RootOpenTarget::FileManager
        );
        for bad in [r#"{"editor":"vim"}"#, r#""editor""#, r#""FileManager""#] {
            assert!(
                serde_json::from_str::<RootOpenTarget>(bad).is_err(),
                "{bad}"
            );
        }
    }
}
