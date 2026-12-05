// Copyright 2019-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{
    io::{BufWriter, Error, ErrorKind, Read, Write},
    net::Shutdown,
    os::fd::AsRawFd,
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    time::Duration,
};

#[cfg(feature = "semver")]
use crate::semver_compat::semver_compat_string;
use crate::{SingleInstanceCallback, manage_instance_lock};
use tauri::{
    AppHandle, Config, Manager, Resource, Runtime,
    plugin::{self, TauriPlugin},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const FORWARD_TIMEOUT: Duration = Duration::from_secs(10);
const ACK: u8 = 1;

/// Owns the Unix socket file, removed when the app exits (see [`crate::destroy`]).
struct InstanceLock(PathBuf);

impl Resource for InstanceLock {}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        socket_cleanup(&self.0);
    }
}

pub fn init<R: Runtime>(cb: Box<SingleInstanceCallback<R>>) -> TauriPlugin<R> {
    plugin::Builder::new("single-instance")
        .setup(|app, _api| {
            let socket = socket_path(app.config(), app.package_info());

            match notify_singleton(&socket) {
                Ok(()) => std::process::exit(0),
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::NotFound | ErrorKind::ConnectionRefused
                    ) =>
                {
                    if error.kind() == ErrorKind::ConnectionRefused {
                        socket_cleanup(&socket);
                    }
                    match UnixListener::bind(&socket) {
                        Ok(listener) => {
                            manage_instance_lock(app, InstanceLock(socket));
                            listener.set_nonblocking(true)?;
                            listen_for_other_instances(listener, app.clone(), cb);
                        }
                        Err(error)
                            if error.kind() == ErrorKind::AddrInUse
                                && notify_singleton(&socket).is_ok() =>
                        {
                            std::process::exit(0);
                        }
                        Err(error) => {
                            tracing::warn!("single_instance could not bind socket: {error}")
                        }
                    }
                }
                Err(error) => tracing::debug!(
                    "single_instance failed to notify - launching normally: {error}"
                ),
            }
            Ok(())
        })
        .build()
}

fn socket_path(config: &Config, _package_info: &tauri::PackageInfo) -> PathBuf {
    let identifier = config.identifier.replace(['.', '-'].as_ref(), "_");

    #[cfg(feature = "semver")]
    let identifier = format!(
        "{identifier}_{}",
        semver_compat_string(&_package_info.version),
    );

    // Use /tmp as socket path must be shorter than 100 chars.
    PathBuf::from(format!("/tmp/{identifier}_{}_si.sock", unsafe {
        libc::geteuid()
    }))
}

fn socket_cleanup(socket: &PathBuf) {
    let _ = std::fs::remove_file(socket);
}

fn notify_singleton(socket: &Path) -> Result<(), Error> {
    let stream = UnixStream::connect(socket)?;
    let (mut uid, mut gid) = (0, 0);
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return Err(Error::last_os_error());
    }
    if uid != unsafe { libc::geteuid() } {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "unexpected socket owner",
        ));
    }
    stream.set_write_timeout(Some(FORWARD_TIMEOUT))?;
    stream.set_read_timeout(Some(FORWARD_TIMEOUT))?;
    let mut bf = BufWriter::new(&stream);
    let cwd = std::env::current_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    bf.write_all(cwd.as_bytes())?;
    bf.write_all(b"\0\0")?;
    let args_joined = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<String>>()
        .join("\0");
    bf.write_all(args_joined.as_bytes())?;
    bf.flush()?;
    stream.shutdown(Shutdown::Write)?;
    let mut reply = [0];
    (&stream).read_exact(&mut reply)?;
    if reply != [ACK] {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "unexpected forwarding reply",
        ));
    }
    Ok(())
}

fn listen_for_other_instances<A: Runtime>(
    listener: UnixListener,
    app: AppHandle<A>,
    mut cb: Box<SingleInstanceCallback<A>>,
) {
    tauri::async_runtime::spawn(async move {
        match tokio::net::UnixListener::from_std(listener) {
            Ok(listener) => loop {
                match listener.accept().await {
                    Ok((mut stream, _addr)) => {
                        if !stream
                            .peer_cred()
                            .is_ok_and(|cred| cred.uid() == unsafe { libc::geteuid() })
                        {
                            continue;
                        }
                        let mut s = String::new();
                        match tokio::time::timeout(FORWARD_TIMEOUT, stream.read_to_string(&mut s))
                            .await
                        {
                            Ok(Ok(_)) => {
                                let (cwd, args) = s.split_once("\0\0").unwrap_or_default();
                                let args: Vec<String> =
                                    args.split('\0').map(String::from).collect();
                                cb(app.app_handle(), args, cwd.to_string());
                                let _ = stream.write_all(&[ACK]).await;
                            }
                            result => {
                                tracing::debug!("single_instance failed to be notified: {result:?}")
                            }
                        }
                    }
                    Err(err) => {
                        tracing::debug!("single_instance failed to be notified: {}", err);
                        continue;
                    }
                }
            },
            Err(err) => {
                tracing::error!(
                    "single_instance failed to listen to other processes - launching normally: {}",
                    err
                );
            }
        }
    });
}
