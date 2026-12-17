use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use nod_core::features::terminal::model::{
    OsKind, DEFAULT_GRACEFUL_CLOSE_MS, MAX_PTY_SESSIONS, WINDOWS_PWSH,
};
use nod_core::features::terminal::service::{clamp_size, select_shell};
use nod_core::AppError;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use uuid::Uuid;

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;
type ExitCallback = Box<dyn FnOnce(&str) + Send>;
/// PTY handles released off the registry lock to request a close (ConPTY).
type Detached = (Option<Box<dyn MasterPty + Send>>, Option<Writer>);

/// Interval between `try_wait` checks while a close waits for the shell.
const CLOSE_POLL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reap {
    Running,
    Exited,
    Killed,
}

/// Per-session result of a close: whether the session had to be killed.
#[derive(Debug, Default)]
pub struct CloseReport {
    pub(crate) forced: HashMap<String, bool>,
}

impl CloseReport {
    /// `true` when this close killed the session after the grace period.
    #[cfg(test)]
    pub(crate) fn forced(&self, id: &str) -> bool {
        self.forced.get(id).copied().unwrap_or(false)
    }
}

struct Session {
    owner: String,
    worktree_id: Option<String>,
    child: Box<dyn Child + Send + Sync>,
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Option<Writer>,
    on_exit: ExitCallback,
    exit_emitted: AtomicBool,
    /// Set once the close request was sent; input and resize are rejected.
    closing: bool,
}

impl Session {
    fn reap(&mut self, terminate: bool) -> Result<Reap, AppError> {
        if self
            .child
            .try_wait()
            .map_err(|_| pty_error("failed to check shell status"))?
            .is_some()
        {
            return Ok(Reap::Exited);
        }
        if !terminate {
            return Ok(Reap::Running);
        }
        if self.force_kill().is_err() {
            return match self.child.try_wait() {
                Ok(Some(_)) => Ok(Reap::Exited),
                _ => Err(pty_error("failed to terminate shell")),
            };
        }
        self.child
            .wait()
            .map_err(|_| pty_error("failed to reap shell"))?;
        Ok(Reap::Killed)
    }

    /// Kills the shell immediately. On Unix, portable-pty's `Child::kill`
    /// sends SIGHUP and sleeps up to 200ms before SIGKILL, which would run
    /// under the registry lock once per session, so SIGKILL is sent directly.
    #[cfg(unix)]
    fn force_kill(&mut self) -> io::Result<()> {
        let Some(pid) = self.child.process_id() else {
            return self.child.kill();
        };
        // SAFETY: plain signal delivery to an unreaped child.
        if unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    #[cfg(not(unix))]
    fn force_kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }

    /// Sends the close request once. Unix signals the foreground job and the
    /// shell; Windows hands back the PTY handles so the caller can drop them
    /// (which calls `ClosePseudoConsole`) outside the registry lock.
    #[cfg(unix)]
    fn request_close(&mut self) -> Option<Detached> {
        let shell = self.child.process_id()? as libc::pid_t;
        if let Some(group) = self
            .master
            .as_ref()
            .and_then(|master| master.process_group_leader())
            .filter(|&group| group > 0 && group != shell)
        {
            // SAFETY: plain signal delivery; the shell is not yet reaped, so
            // its PID (and its foreground group) cannot have been reused.
            unsafe { libc::kill(-group, libc::SIGTERM) };
        }
        // SAFETY: as above.
        unsafe { libc::kill(shell, libc::SIGHUP) };
        None
    }

    #[cfg(not(unix))]
    fn request_close(&mut self) -> Option<Detached> {
        Some((self.master.take(), self.writer.take()))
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

impl Sessions {
    fn active(&self, owner: &str, id: &str) -> Result<&Session, AppError> {
        self.entries
            .get(id)
            .filter(|session| session.owner == owner && !session.closing)
            .ok_or_else(missing_session)
    }
}

pub struct PtyManager {
    sessions: Arc<Mutex<Sessions>>,
    shell: CommandBuilder,
    limit: usize,
    close_timeout: Duration,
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
            close_timeout: Duration::from_millis(DEFAULT_GRACEFUL_CLOSE_MS),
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
        self.spawn_for_worktree(owner, None, cwd, cols, rows, on_output, on_exit)
    }

    /// Spawns a terminal session associated with an optional `worktree_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_for_worktree(
        &self,
        owner: &str,
        worktree_id: Option<&str>,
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
                    Ok(Reap::Running) => thread::sleep(Duration::from_millis(20)),
                    _ => break,
                }
            })
            .map_err(|_| pty_error("failed to start terminal reaper"))?;

        // Keeps reading during a close: ConPTY's close blocks while output is
        // pending.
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
        // `pair.slave` is dropped on return, so the master holds the last
        // reference to the pseudo console and dropping it closes the console.
        sessions.entries.insert(
            id.clone(),
            Session {
                owner: owner.to_owned(),
                worktree_id: worktree_id.map(str::to_owned),
                child,
                master: Some(pair.master),
                writer: Some(Arc::new(Mutex::new(writer))),
                on_exit: Box::new(on_exit),
                exit_emitted: AtomicBool::new(false),
                closing: false,
            },
        );
        Ok(id)
    }

    pub fn write(&self, owner: &str, id: &str, data: &[u8]) -> Result<(), AppError> {
        reap_session(&self.sessions, Some(owner), id, false)?;
        let writer = Arc::clone(
            self.sessions
                .lock()
                .unwrap()
                .active(owner, id)?
                .writer
                .as_ref()
                .ok_or_else(missing_session)?,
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
            .active(owner, id)?
            .master
            .as_ref()
            .ok_or_else(missing_session)?
            .resize(pty_size(cols, rows))
            .map_err(|_| pty_error("failed to resize terminal"))
    }

    /// Requests the shell to exit, waits up to `timeout_ms`, then kills it.
    /// `timeout_ms` is already clamped by the caller (`clamp_close_timeout`).
    pub fn close(&self, owner: &str, id: &str, timeout_ms: u64) -> Result<CloseReport, AppError> {
        self.close_where(
            Some(owner),
            Some(id),
            None,
            Duration::from_millis(timeout_ms),
        )
    }

    /// Stops new sessions for the window label without closing existing ones.
    pub fn mark_window_closed(&self, owner: &str) {
        self.sessions
            .lock()
            .unwrap()
            .closed_windows
            .insert(owner.to_owned());
    }

    pub fn close_window(&self, owner: &str) -> Result<CloseReport, AppError> {
        self.mark_window_closed(owner);
        self.close_where(Some(owner), None, None, self.close_timeout)
    }

    pub fn close_all(&self) -> Result<CloseReport, AppError> {
        self.close_where(None, None, None, self.close_timeout)
    }

    /// Counts live sessions bound to each worktree: `(current_window, other_windows)`.
    pub fn worktree_session_counts(
        &self,
        worktree_ids: &[String],
        current_owner: &str,
    ) -> HashMap<String, (usize, usize)> {
        let wanted: HashSet<&str> = worktree_ids.iter().map(String::as_str).collect();
        let mut counts: HashMap<String, (usize, usize)> = HashMap::new();
        let sessions = self.sessions.lock().unwrap();
        for session in sessions.entries.values() {
            if session.closing {
                continue;
            }
            let Some(wt_id) = session.worktree_id.as_deref() else {
                continue;
            };
            if !wanted.contains(wt_id) {
                continue;
            }
            let entry = counts.entry(wt_id.to_owned()).or_insert((0, 0));
            if session.owner == current_owner {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
        }
        counts
    }

    /// Closes every session bound to any of `worktree_ids` across all windows.
    pub fn close_worktrees(&self, worktree_ids: &[String]) -> Result<CloseReport, AppError> {
        if worktree_ids.is_empty() {
            return Ok(CloseReport::default());
        }
        let wanted: HashSet<&str> = worktree_ids.iter().map(String::as_str).collect();
        self.close_where(None, None, Some(&wanted), self.close_timeout)
    }

    /// Sends every matching session its close request first, then waits for
    /// all of them within one shared grace period. Never sleeps while holding
    /// the registry lock.
    fn close_where(
        &self,
        owner: Option<&str>,
        id: Option<&str>,
        worktree_ids: Option<&HashSet<&str>>,
        timeout: Duration,
    ) -> Result<CloseReport, AppError> {
        let deadline = Instant::now() + timeout;
        let (mut pending, detached) = {
            let mut sessions = self.sessions.lock().unwrap();
            let mut pending = Vec::new();
            let mut detached = Vec::new();
            for (sid, session) in sessions.entries.iter_mut() {
                if id.is_some_and(|wanted| wanted != sid)
                    || owner.is_some_and(|label| session.owner != label)
                    || worktree_ids.is_some_and(|ids| {
                        session
                            .worktree_id
                            .as_deref()
                            .map_or(true, |wt_id| !ids.contains(wt_id))
                    })
                {
                    continue;
                }
                if !session.closing {
                    session.closing = true;
                    detached.extend(session.request_close());
                }
                pending.push(sid.clone());
            }
            (pending, detached)
        };
        for handles in detached {
            // `ClosePseudoConsole` may block for seconds before Windows 11
            // 24H2; the grace period is counted without waiting for it. If
            // the thread cannot start, the handles are dropped right here.
            let _ = thread::Builder::new()
                .name("nod-pty-close".into())
                .spawn(move || drop(handles));
        }

        let mut report = CloseReport::default();
        let mut result = Ok(());
        loop {
            pending.retain(
                |sid| match reap_session(&self.sessions, owner, sid, false) {
                    Ok(Reap::Running) | Err(_) => true,
                    Ok(_) => {
                        report.forced.insert(sid.clone(), false);
                        false
                    }
                },
            );
            let now = Instant::now();
            if pending.is_empty() || now >= deadline {
                break;
            }
            thread::sleep((deadline - now).min(CLOSE_POLL));
        }
        for sid in pending {
            match reap_session(&self.sessions, owner, &sid, true) {
                Ok(reaped) => {
                    report.forced.insert(sid, reaped == Reap::Killed);
                }
                Err(err) => result = Err(err),
            }
        }
        result.map(|()| report)
    }

    pub(crate) fn shutdown(&self) -> Result<(), AppError> {
        self.sessions.lock().unwrap().shutting_down = true;
        self.close_all().map(|_| ())
    }
}

impl Drop for PtyManager {
    fn drop(&mut self) {
        let _ = self.close_all();
    }
}

/// Checks (and with `terminate`, kills) the session under the registry lock.
/// A missing or foreign session counts as `Exited`.
fn reap_session(
    sessions: &Mutex<Sessions>,
    owner: Option<&str>,
    id: &str,
    terminate: bool,
) -> Result<Reap, AppError> {
    let (reaped, ended) = {
        let mut sessions = sessions.lock().unwrap();
        let Some(session) = sessions.entries.get_mut(id) else {
            return Ok(Reap::Exited);
        };
        if owner.is_some_and(|label| session.owner != label) {
            return Ok(Reap::Exited);
        }
        let reaped = session.reap(terminate)?;
        if reaped == Reap::Running {
            return Ok(reaped);
        }
        (reaped, sessions.entries.remove(id))
    };
    if let Some(session) = ended {
        session.notify_exit(id);
    }
    Ok(reaped)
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
        manager.close("main", id, 0).unwrap();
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
                .as_ref()
                .unwrap()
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
            let other_close = scope.spawn(|| manager.close("main", &id, 1000));
            manager.close("main", &id, 1000).unwrap();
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
        manager.close("main", &second, 0).unwrap();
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
        manager.close("main", &first, 1000).unwrap();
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

    #[test]
    fn close_request_lets_the_shell_exit_without_force() {
        let cwd = tempfile::tempdir().unwrap();
        let manager = test_manager();
        let (output, chunks) = mpsc::channel();
        let (exit, exited) = mpsc::channel();
        let id = manager
            .spawn(
                "main",
                cwd.path(),
                80,
                24,
                move |_, data| {
                    let _ = output.send(data);
                },
                move |id| exit.send(id.to_owned()).unwrap(),
            )
            .unwrap();
        // A PowerShell that is still loading does not handle the console
        // close event in time, so close it once its prompt is shown.
        let deadline = Instant::now() + TIMEOUT;
        let mut seen = Vec::new();
        let mut scanned = 0;
        let prompt: &[u8] = if cfg!(windows) { b"PS " } else { b"$ " };
        while !seen.windows(prompt.len()).any(|part| part == prompt) {
            seen.extend(
                chunks
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap_or_else(|err| panic!("{err}: {}", String::from_utf8_lossy(&seen))),
            );
            while let Some(offset) = seen[scanned..]
                .windows(4)
                .position(|part| part == b"\x1b[6n")
            {
                manager.write("main", &id, b"\x1b[1;1R").unwrap();
                scanned += offset + 4;
            }
            scanned = scanned.max(seen.len().saturating_sub(3));
        }
        let report = manager.close("main", &id, 1000).unwrap();
        assert!(!report.forced(&id));
        assert_eq!(report.forced.len(), 1);
        assert_eq!(exited.recv_timeout(TIMEOUT).unwrap(), id);
        assert_eq!(
            exited.recv_timeout(TIMEOUT),
            Err(RecvTimeoutError::Disconnected)
        );
        assert_closed(&manager, &id);
    }

    /// Spawns `/bin/sh` that ignores SIGHUP / SIGTERM, returning once the
    /// trap is installed (its output, not the input echo, was seen).
    #[cfg(unix)]
    fn spawn_ignoring_shell(
        manager: &PtyManager,
        cwd: &Path,
        exit: mpsc::Sender<String>,
    ) -> String {
        let (output, chunks) = mpsc::channel();
        let id = manager
            .spawn(
                "main",
                cwd,
                80,
                24,
                move |_, data| {
                    let _ = output.send(data);
                },
                move |id| {
                    let _ = exit.send(id.to_owned());
                },
            )
            .unwrap();
        manager
            .write("main", &id, b"trap '' HUP TERM; echo nod_trap_ready\n")
            .unwrap();
        let deadline = Instant::now() + TIMEOUT;
        let mut seen = Vec::new();
        // Skip the echoed (or redrawn) input, where `echo ` precedes the
        // marker; the command's output may follow the prompt on any line.
        let marker = b"nod_trap_ready";
        let printed = |seen: &[u8]| {
            seen.windows(marker.len())
                .enumerate()
                .any(|(at, text)| text == marker && !seen[..at].ends_with(b"echo "))
        };
        while !printed(&seen) {
            let chunk = chunks
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|err| panic!("{err}: {}", String::from_utf8_lossy(&seen)));
            seen.extend(chunk);
        }
        id
    }

    #[cfg(unix)]
    #[test]
    fn ignoring_shell_is_killed_after_the_grace_period_and_notified_once() {
        let cwd = tempfile::tempdir().unwrap();
        let manager = test_manager();
        let (exit, exited) = mpsc::channel();
        let id = spawn_ignoring_shell(&manager, cwd.path(), exit);
        let pid = manager.sessions.lock().unwrap().entries[&id]
            .child
            .process_id()
            .unwrap();

        let started = Instant::now();
        let reports = thread::scope(|scope| {
            let first = scope.spawn(|| manager.close("main", &id, 300));
            // While closing, the session stays registered but rejects I/O.
            while !manager.sessions.lock().unwrap().entries[&id].closing {
                thread::yield_now();
            }
            assert!(matches!(
                manager.write("main", &id, b"x"),
                Err(AppError::NotFound(_))
            ));
            assert!(matches!(
                manager.resize("main", &id, 80, 24),
                Err(AppError::NotFound(_))
            ));
            let second = scope.spawn(|| manager.close("main", &id, 50));
            [
                first.join().unwrap().unwrap(),
                second.join().unwrap().unwrap(),
            ]
        });
        assert!(started.elapsed() < Duration::from_millis(1000));
        // The shorter close kills it; the other one finds it already reaped.
        assert!(reports[1].forced(&id));
        assert!(!reports[0].forced(&id));
        assert_reaped(pid);
        assert_eq!(exited.recv_timeout(TIMEOUT).unwrap(), id);
        assert_eq!(
            exited.recv_timeout(TIMEOUT),
            Err(RecvTimeoutError::Disconnected)
        );
        assert_closed(&manager, &id);
    }

    #[cfg(unix)]
    #[test]
    fn ignoring_shell_is_forced_after_a_short_grace_period() {
        let cwd = tempfile::tempdir().unwrap();
        let manager = test_manager();
        let (exit, exited) = mpsc::channel();
        let id = spawn_ignoring_shell(&manager, cwd.path(), exit);
        let report = manager.close("main", &id, 50).unwrap();
        assert!(report.forced(&id));
        assert_eq!(exited.recv_timeout(TIMEOUT).unwrap(), id);
        assert_closed(&manager, &id);
    }

    #[cfg(unix)]
    #[test]
    fn close_all_shares_one_grace_period() {
        let cwd = tempfile::tempdir().unwrap();
        let mut manager = test_manager();
        manager.close_timeout = Duration::from_millis(300);
        let (exit, exited) = mpsc::channel();
        let ids: Vec<_> = (0..3)
            .map(|_| spawn_ignoring_shell(&manager, cwd.path(), exit.clone()))
            .collect();
        drop(exit);
        let started = Instant::now();
        let report = manager.close_all().unwrap();
        assert!(started.elapsed() < Duration::from_millis(900));
        for id in &ids {
            assert!(report.forced(id), "{id}");
            assert_closed(&manager, id);
        }
        let notified: HashSet<_> = exited.iter().take(3).collect();
        assert_eq!(notified, ids.iter().cloned().collect());
    }
}
