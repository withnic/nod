use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use nod_core::features::editor::port::EditorPort;
use nod_core::shared::clock::FakeClock;
use nod_lib::app::NodService;
use tempfile::TempDir;

pub struct GitFixture {
    dir: TempDir,
}

impl GitFixture {
    pub fn new() -> Self {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        fs::write(dir.path().join("gitconfig"), b"").unwrap();
        Self { dir }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn init(&self, bare: bool) -> PathBuf {
        let path = self.path().join(if bare { ".bare" } else { "repo" });
        fs::create_dir(&path).unwrap();
        let args = if bare {
            &["init", "--bare", "-b", "main", "--object-format=sha1"][..]
        } else {
            &["init", "-b", "main", "--object-format=sha1"][..]
        };
        self.git(&path, args);
        for key in ["core.excludesFile", "core.attributesFile"] {
            self.git(
                &path,
                &[
                    "config",
                    "--local",
                    key,
                    self.path().join("gitconfig").to_str().unwrap(),
                ],
            );
        }
        path
    }

    pub fn run(&self, cwd: &Path, args: &[&str]) -> Output {
        Command::new("git")
            .current_dir(cwd)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_CONFIG")
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env_remove("GIT_TEMPLATE_DIR")
            .env("GIT_CONFIG_GLOBAL", self.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test User")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test User")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .args(["-c", "core.autocrlf=false", "-c", "core.hooksPath="])
            .args(args)
            .output()
            .unwrap()
    }

    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let output = self.run(cwd, args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    pub fn service(&self, start: &Path, editor: Arc<dyn EditorPort>) -> NodService {
        NodService::with_dependencies(
            start,
            &self.path().join("state"),
            Arc::new(FakeClock::new(1_700_000_000)),
            editor,
        )
        .unwrap()
    }
}
