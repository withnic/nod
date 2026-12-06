use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use nod_core::features::terminal::model::{OsKind, MAX_PTY_SESSIONS, WINDOWS_PWSH};
use nod_core::features::terminal::service::{clamp_size, select_shell};
use nod_core::AppError;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use uuid::Uuid;

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;
type ExitCallback = Box<dyn FnOnce(&str) + Send>;

struct Session {
    owner: String,
    child: Box<dyn Child + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    writer: Writer,
    on_exit: ExitCallback,
    exit_emitted: AtomicBool,
}

impl Session {
    fn reap(&mut self, terminate: bool) -> Result<bool, AppError> {
        if self
            .child
            .try_wait()
            .map_err(|_| pty_error("failed to check shell status"))?
            .is_some()
        {
            return Ok(true);
        }
        if !terminate {
            return Ok(false);
        }
        if self.child.kill().is_err() && !matches!(self.child.try_wait(), Ok(Some(_))) {
            return Err(pty_error("failed to terminate shell"));
        }
        self.child
            .wait()
            .map_err(|_| pty_error("failed to reap shell"))?;
        Ok(true)
    }

    fn notify_exit(self, id: &str) {
        let Self {
            master,
            writer,
            on_exit,
            exit_emitted,
            ..
        } = self;
        drop(master);
        drop(writer);
        if !exit_emitted.swap(true, Ordering::AcqRel) {
            on_exit(id);
        }
    }
}

#[derive(Default)]
struct Sessions {
    entries: HashMap<String, Session>,
    shutting_down: bool,
    closed_windows: HashSet<String>,
}

pub struct PtyManager {
    sessions: Arc<Mutex<Sessions>>,
    shell: CommandBuilder,
    limit: usize,
}

impl Default for PtyManager {
    fn default() -> Self {
        let os = if cfg!(windows) {
            OsKind::Windows
        } else if cfg!(target_os = "macos") {
            OsKind::MacOs
        } else {
            OsKind::Linux
        };
        let shell_env = std::env::var("SHELL").ok();
        let has_pwsh = cfg!(windows)
            && std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|dir| dir.join(WINDOWS_PWSH).is_file())
            });
        Self::with_shell_override(CommandBuilder::new(select_shell(
            os,
            shell_env.as_deref(),
            has_pwsh,
        )))
    }
}

impl PtyManager {
    pub fn with_shell_override(shell: CommandBuilder) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(Sessions::default())),
            shell,
            limit: MAX_PTY_SESSIONS,
        }
    }

    /// The caller supplies a validated worktree directory.
    pub fn spawn(
        &self,
        owner: &str,
        cwd: &Path,
        cols: u16,
        rows: u16,
        on_output: impl Fn(&str, Vec<u8>) + Send + 'static,
        on_exit: impl FnOnce(&str) + Send + 'static,
    ) -> Result<String, AppError> {
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.shutting_down {
            return Err(pty_error("terminal manager is shutting down"));
        }
        if sessions.closed_windows.contains(owner) {
            return Err(pty_error("terminal window is closed"));
        }
        if sessions.entries.len() >= self.limit {
            return Err(pty_error("terminal session limit reached"));
        }

        let id = Uuid::new_v4().to_string();
        let pair = native_pty_system()
            .openpty(pty_size(cols, rows))
            .map_err(|_| pty_error("failed to open terminal"))?;
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|_| pty_error("failed to open terminal output"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|_| pty_error("failed to open terminal input"))?;

        // Start the workers before creating the child, so thread creation
        // failure never leaves a process to clean up.
        let registry = Arc::downgrade(&self.sessions);
        let wait_id = id.clone();
        thread::Builder::new()
            .name("nod-pty-reaper".into())
            .spawn(move || loop {
                let Some(registry) = registry.upgrade() else {
                    break;
                };
                match reap_session(&registry, None, &wait_id, false) {
                    Ok(false) => thread::sleep(Duration::from_millis(20)),
                    _ => break,
                }
            })
            .map_err(|_| pty_error("failed to start terminal reaper"))?;

        let output_id = id.clone();
        thread::Builder::new()
            .name("nod-pty-output".into())
            .spawn(move || {
                let mut buffer = [0; 8192];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(n) => on_output(&output_id, buffer[..n].to_vec()),
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })
            .map_err(|_| pty_error("failed to start terminal reader"))?;

        let mut command = self.shell.clone();
        command.cwd(cwd);
        command.env("TERM", "xterm-256color");
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|_| pty_error("failed to start shell"))?;
        sessions.entries.insert(
            id.clone(),
            Session {
                owner: owner.to_owned(),
                child,
                master: pair.master,
                writer: Arc::new(Mutex::new(writer)),
                on_exit: Box::new(on_exit),
                exit_emitted: AtomicBool::new(false),
            },
        );
        Ok(id)
    }

    pub fn write(&self, owner: &str, id: &str, data: &[u8]) -> Result<(), AppError> {
        reap_session(&self.sessions, Some(owner), id, false)?;
        let writer = Arc::clone(
            &self
                .sessions
                .lock()
                .unwrap()
                .entries
                .get(id)
                .filter(|session| session.owner == owner)
                .ok_or_else(missing_session)?
                .writer,
        );
        let mut guard = writer.lock().unwrap();
        guard
            .write_all(data)
            .and_then(|()| guard.flush())
            .map_err(|_| pty_error("failed to write terminal input"))?;
        Ok(())
    }

    pub fn resize(&self, owner: &str, id: &str, cols: u16, rows: u16) -> Result<(), AppError> {
        reap_session(&self.sessions, Some(owner), id, false)?;
        self.sessions
            .lock()
            .unwrap()
            .entries
            .get(id)
            .filter(|session| session.owner == owner)
            .ok_or_else(missing_session)?
            .master
            .resize(pty_size(cols, rows))
            .map_err(|_| pty_error("failed to resize terminal"))
    }

    pub fn close(&self, owner: &str, id: &str) -> Result<(), AppError> {
        reap_session(&self.sessions, Some(owner), id, true).map(|_| ())
    }

    pub fn close_window(&self, owner: &str) -> Result<(), AppError> {
        self.sessions
            .lock()
            .unwrap()
            .closed_windows
            .insert(owner.to_owned());
        self.close_matching(Some(owner))
    }

    pub fn close_all(&self) -> Result<(), AppError> {
        self.close_matching(None)
    }

    fn close_matching(&self, owner: Option<&str>) -> Result<(), AppError> {
        let ids: Vec<_> = self
            .sessions
            .lock()
            .unwrap()
            .entries
            .iter()
            .filter(|(_, session)| owner.map_or(true, |label| session.owner == label))
            .map(|(id, _)| id.clone())
            .collect();
        let mut result = Ok(());
        for id in ids {
            if let Err(err) = reap_session(&self.sessions, owner, &id, true) {
                result = Err(err);
            }
        }
        result
    }

    pub(crate) fn shutdown(&self) -> Result<(), AppError> {
        self.sessions.lock().unwrap().shutting_down = true;
        self.close_all()
    }
}

impl Drop for PtyManager {
    fn drop(&mut self) {
        let _ = self.close_all();
    }
}

fn reap_session(
    sessions: &Mutex<Sessions>,
    owner: Option<&str>,
    id: &str,
    terminate: bool,
) -> Result<bool, AppError> {
    let ended = {
        let mut sessions = sessions.lock().unwrap();
        let Some(session) = sessions.entries.get_mut(id) else {
            return Ok(true);
        };
        if owner.is_some_and(|label| session.owner != label) {
            return Ok(true);
        }
        if !session.reap(terminate)? {
            return Ok(false);
        }
        sessions.entries.remove(id)
    };
    if let Some(session) = ended {
        session.notify_exit(id);
    }
    Ok(true)
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    let size = clamp_size(cols, rows);
    PtySize {
        cols: size.cols,
        rows: size.rows,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn missing_session() -> AppError {
    AppError::NotFound("terminal session".into())
}

fn pty_error(message: &str) -> AppError {
    AppError::Pty(message.into())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Instant;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(4);

    fn test_manager() -> PtyManager {
        let mut shell = CommandBuilder::new(if cfg!(windows) {
            "powershell.exe"
        } else {
            "/bin/sh"
        });
        if cfg!(windows) {
            shell.args(["-NoLogo", "-NoProfile"]);
        }
        shell.env_remove("ENV");
        PtyManager::with_shell_override(shell)
    }

    fn assert_closed(manager: &PtyManager, id: &str) {
        assert!(!manager.sessions.lock().unwrap().entries.contains_key(id));
        assert!(matches!(
            manager.write("main", id, b"x"),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            manager.resize("main", id, 80, 24),
            Err(AppError::NotFound(_))
        ));
        manager.close("main", id).unwrap();
    }

    #[test]
    fn round_trips_shell_output_in_cwd_and_clamps_dimensions() {
        let cwd = tempfile::tempdir().unwrap();
        std::fs::write(cwd.path().join("marker.txt"), "nod_pty_ok\n").unwrap();
        let manager = test_manager();
        let (output, chunks) = mpsc::channel();
        let (exit, exited) = mpsc::channel();
        let id = manager
            .spawn(
                "main",
                cwd.path(),
                0,
                1001,
                move |_, data| {
                    let _ = output.send(data);
                },
                move |id| exit.send(id.to_owned()).unwrap(),
            )
            .unwrap();
        let size = || {
            manager.sessions.lock().unwrap().entries[&id]
                .master
                .get_size()
                .unwrap()
        };
        assert_eq!((size().cols, size().rows), (1, 1000));
        manager.resize("main", &id, 1001, 0).unwrap();
        assert_eq!((size().cols, size().rows), (1000, 1));

        manager.resize("main", &id, 80, 24).unwrap();
        // Verify the command's output rather than the PTY's input echo.
        let read_marker = if cfg!(windows) {
            b"Get-Content marker.txt\r".as_slice()
        } else {
            b"read line < marker.txt; echo \"$line\"\n".as_slice()
        };
        let deadline = Instant::now() + TIMEOUT;
        let mut output = Vec::new();
        if cfg!(windows) {
            // This test owns the rendering side of ConPTY, so it must
            // answer cursor reports before sending a command to PowerShell.
            let mut scanned = 0;
            while !output.windows(3).any(|part| part == b"PS ") {
                output.extend(
                    chunks
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .expect("PowerShell startup output"),
                );
                while let Some(offset) = output[scanned..]
                    .windows(4)
                    .position(|part| part == b"\x1b[6n")
                {
                    manager.write("main", &id, b"\x1b[1;1R").unwrap();
                    scanned += offset + 4;
                }
                scanned = scanned.max(output.len().saturating_sub(3));
            }
        }
        manager.write("main", &id, read_marker).unwrap();
        while !output
            .windows(b"nod_pty_ok".len())
            .any(|text| text == b"nod_pty_ok")
        {
            let chunk = chunks
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|err| panic!("{err}: {}", String::from_utf8_lossy(&output)));
            output.extend(chunk);
        }

        manager
            .write(
                "main",
                &id,
                if cfg!(windows) { b"exit\r" } else { b"exit\n" },
            )
            .unwrap();
        assert_eq!(exited.recv_timeout(TIMEOUT).unwrap(), id);
        assert_closed(&manager, &id);
    }

    #[test]
    fn concurrent_close_and_shell_exit_notify_once() {
        let cwd = tempfile::tempdir().unwrap();
        let manager = test_manager();
        let (exit, exited) = mpsc::channel();
        let id = manager
            .spawn(
                "main",
                cwd.path(),
                80,
                24,
                |_, _| {},
                move |id| {
                    exit.send(id.to_owned()).unwrap();
                },
            )
            .unwrap();
        manager
            .write(
                "main",
                &id,
                if cfg!(windows) { b"exit\r" } else { b"exit\n" },
            )
            .unwrap();
        thread::scope(|scope| {
            let other_close = scope.spawn(|| manager.close("main", &id));
            manager.close("main", &id).unwrap();
            other_close.join().unwrap().unwrap();
        });
        assert_eq!(exited.recv_timeout(TIMEOUT).unwrap(), id);
        assert_eq!(
            exited.recv_timeout(TIMEOUT),
            Err(RecvTimeoutError::Disconnected)
        );
        assert_closed(&manager, &id);
    }

    #[cfg(unix)]
    fn assert_reaped(pid: u32) {
        // A zombie still has a PID and responds to signal 0.
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", "kill -0 \"$1\" 2>/dev/null", "sh", &pid.to_string()])
            .env_remove("ENV")
            .status()
            .unwrap();
        assert!(!status.success(), "terminal child {pid} still exists");
    }

    #[test]
    fn closing_a_window_reaps_only_its_terminals() {
        let cwd = tempfile::tempdir().unwrap();
        let manager = test_manager();
        let (exit, exited) = mpsc::channel();
        let spawn = |label| {
            let exit = exit.clone();
            manager.spawn(
                label,
                cwd.path(),
                80,
                24,
                |_, _| {},
                move |id| {
                    exit.send(id.to_owned()).unwrap();
                },
            )
        };
        let first = spawn("main").unwrap();
        let second = spawn("win-1").unwrap();
        let third = spawn("main").unwrap();
        #[cfg(unix)]
        let closed_pids = [&first, &third].map(|id| {
            manager.sessions.lock().unwrap().entries[id]
                .child
                .process_id()
                .unwrap()
        });
        assert!(matches!(
            manager.resize("main", &second, 80, 24),
            Err(AppError::NotFound(_))
        ));
        manager.close("main", &second).unwrap();
        manager.close_window("main").unwrap();
        let closed: HashSet<_> = [exited.try_recv().unwrap(), exited.try_recv().unwrap()].into();
        assert_eq!(closed, [first.clone(), third.clone()].into());
        #[cfg(unix)]
        for pid in closed_pids {
            assert_reaped(pid);
        }
        assert_closed(&manager, &first);
        assert_closed(&manager, &third);
        manager.resize("win-1", &second, 80, 24).unwrap();
        assert!(matches!(spawn("main"), Err(AppError::Pty(_))));
        manager.shutdown().unwrap();
        assert_eq!(exited.try_recv().unwrap(), second);
    }

    #[test]
    fn limits_sessions_and_reaps_every_child_on_close_all() {
        let cwd = tempfile::tempdir().unwrap();
        let mut manager = test_manager();
        assert_eq!(manager.limit, 16);
        manager.limit = 2;
        let (exit, exited) = mpsc::channel();
        let open = || {
            let exit = exit.clone();
            manager.spawn(
                "main",
                cwd.path(),
                80,
                24,
                |_, _| {},
                move |id| {
                    exit.send(id.to_owned()).unwrap();
                },
            )
        };
        assert_closed(&manager, "missing");
        let first = open().unwrap();
        let second = open().unwrap();
        #[cfg(unix)]
        let pid = |id: &str| {
            manager.sessions.lock().unwrap().entries[id]
                .child
                .process_id()
                .unwrap()
        };
        #[cfg(unix)]
        let (first_pid, second_pid) = (pid(&first), pid(&second));
        assert!(matches!(open(), Err(AppError::Pty(_))));
        manager.close("main", &first).unwrap();
        #[cfg(unix)]
        assert_reaped(first_pid);
        assert_eq!(exited.try_recv().unwrap(), first);
        assert_closed(&manager, &first);

        let third = open().unwrap();
        #[cfg(unix)]
        let third_pid = pid(&third);
        manager.close_all().unwrap();
        #[cfg(unix)]
        for pid in [second_pid, third_pid] {
            assert_reaped(pid);
        }
        let actual: std::collections::BTreeSet<_> =
            [exited.try_recv().unwrap(), exited.try_recv().unwrap()].into();
        assert_eq!(actual, [second.clone(), third.clone()].into());
        assert_closed(&manager, &second);
        assert_closed(&manager, &third);

        manager.shutdown().unwrap();
        assert!(matches!(open(), Err(AppError::Pty(_))));
    }
}
