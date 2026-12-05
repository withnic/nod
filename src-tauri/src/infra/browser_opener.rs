use std::ffi::OsString;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;

use nod_core::features::github::{model::validate_github_url, port::BrowserPort};
use nod_core::AppError;

pub struct BrowserOpener {
    program: OsString,
}

#[cfg(target_os = "windows")]
const DEFAULT_PROGRAM: &str = "rundll32.exe";
#[cfg(target_os = "macos")]
const DEFAULT_PROGRAM: &str = "/usr/bin/open";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const DEFAULT_PROGRAM: &str = "xdg-open";

impl Default for BrowserOpener {
    fn default() -> Self {
        Self::new(DEFAULT_PROGRAM)
    }
}

impl BrowserOpener {
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
        }
    }

    fn command(&self, url: &str) -> Command {
        let mut command = Command::new(&self.program);
        #[cfg(target_os = "windows")]
        command.arg("url.dll,FileProtocolHandler");
        command
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }
}

impl BrowserPort for BrowserOpener {
    fn open(&self, url: &str) -> Result<(), AppError> {
        validate_github_url(url)?;
        let (sender, receiver) = mpsc::channel::<Child>();
        std::thread::Builder::new()
            .spawn(move || {
                if let Ok(mut child) = receiver.recv() {
                    let _ = child.wait();
                }
            })
            .map_err(|err| {
                AppError::Io(format!("could not start browser reaper: {}", err.kind()))
            })?;
        let child = self
            .command(url)
            .spawn()
            .map_err(|err| AppError::Io(format!("could not launch browser: {}", err.kind())))?;
        if let Err(mpsc::SendError(mut child)) = sender.send(child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AppError::Io("browser reaper stopped".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
