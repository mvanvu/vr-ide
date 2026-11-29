//! The window's own ssh control master (SEC-R24, D36 Q6/Q10).
//!
//! The socket lives in a fresh per-window folder `<state>/cm/<pid>-<6 hex>/` (or, when that path
//! is too long for a socket, `$XDG_RUNTIME_DIR/vr-ide-cm/…`; never `/tmp`). Both folders are made
//! 0700 and checked with lstat: a folder, not a link, owned by this uid, no group/other access.
//! When the user's own config sets a `ControlPath` (`ssh -G`), vr-ide adds no control option,
//! uses the user's master and never sends `-O exit` to it.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::argv::{self, SshEndpoint};
use super::process;
use crate::error::ConnectError;

/// Longest control socket path. sun_path holds 108 bytes and ssh first binds the socket under
/// the path plus a 17-byte random suffix before renaming it.
pub const SOCKET_PATH_MAX: usize = 90;
/// Deadline of `-O check`, `-O exit` and `-G`: all three stay on the local machine.
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(10);
const SOCKET_NAME: &str = "m";
/// Folders a runtime folder must not be under.
const REFUSED: [&str; 3] = ["/tmp", "/var/tmp", "/dev/shm"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlMaster {
    /// vr-ide's socket; `None` when the user's own `ControlPath` is used.
    socket: Option<PathBuf>,
}

/// What `ssh -G` says about the user's configuration for a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UserConfig {
    /// A `controlpath` other than `none`.
    pub control_path: bool,
    /// `forwardagent yes`: vr-ide shows a notice and changes nothing.
    pub forward_agent: bool,
}

/// Reads `controlpath` and `forwardagent` from `ssh -G` output.
pub fn parse_config(out: &[u8]) -> UserConfig {
    let text = String::from_utf8_lossy(out);
    let mut cfg = UserConfig::default();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        match (w.next().map(str::to_ascii_lowercase).as_deref(), w.next()) {
            (Some("controlpath"), Some(v)) => cfg.control_path = v != "none",
            (Some("forwardagent"), Some(v)) => cfg.forward_agent = v != "no",
            _ => {}
        }
    }
    cfg
}

/// Runs `ssh -G <target>` (local only, no connection).
pub fn user_config(ep: &SshEndpoint) -> Result<UserConfig, ConnectError> {
    let out = process::run(
        ep.command(&argv::config(ep)),
        None,
        CONTROL_TIMEOUT,
        &AtomicBool::new(false),
        &|_| {},
    )
    .map_err(|_| ConnectError::NoSsh)?;
    if out.code != Some(0) {
        return Err(ConnectError::Ssh {
            code: out.code,
            tail: crate::error::details(&out.stderr),
        });
    }
    Ok(parse_config(&out.stdout))
}

fn local_err(dir: &Path, why: &'static str) -> ConnectError {
    ConnectError::LocalDir {
        dir: dir.to_path_buf(),
        why,
    }
}

/// `dir` exists (made 0700 when missing) and is a private folder of this uid.
fn private_dir(dir: &Path, create_new: bool) -> Result<(), ConnectError> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && !create_new => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            return Err(local_err(dir, "already exists"));
        }
        Err(_) => return Err(local_err(dir, "cannot be created")),
    }
    check_private(dir)
}

fn check_private(dir: &Path) -> Result<(), ConnectError> {
    let m = fs::symlink_metadata(dir).map_err(|_| local_err(dir, "cannot be read"))?;
    if m.file_type().is_symlink() {
        return Err(local_err(dir, "is a link"));
    }
    if !m.is_dir() {
        return Err(local_err(dir, "is not a folder"));
    }
    if m.uid() != rustix::process::getuid().as_raw() {
        return Err(local_err(dir, "belongs to another user"));
    }
    if m.mode() & 0o077 != 0 {
        return Err(local_err(dir, "can be used by group or others"));
    }
    Ok(())
}

fn window_name() -> String {
    let mut b = [0u8; 3];
    // A short read leaves zeros: the folder is created new, so a clash fails instead of sharing.
    let _ = rustix::rand::getrandom(&mut b, rustix::rand::GetRandomFlags::empty());
    format!(
        "{}-{:02x}{:02x}{:02x}",
        std::process::id(),
        b[0],
        b[1],
        b[2]
    )
}

impl ControlMaster {
    /// Picks and makes the socket folder of this window. `user_control_path`: the user's config
    /// sets a `ControlPath` ([`user_config`]); vr-ide then adds no control option.
    pub fn plan(
        state_dir: &Path,
        runtime_dir: Option<&Path>,
        user_control_path: bool,
    ) -> Result<Self, ConnectError> {
        if user_control_path {
            return Ok(ControlMaster { socket: None });
        }
        let name = window_name();
        let mut bases = vec![state_dir.join("cm")];
        if let Some(rt) =
            runtime_dir.filter(|rt| rt.is_absolute() && !REFUSED.iter().any(|r| rt.starts_with(r)))
        {
            bases.push(rt.join("vr-ide-cm"));
        }
        let base = bases
            .iter()
            .find(|b| b.join(&name).join(SOCKET_NAME).as_os_str().len() <= SOCKET_PATH_MAX)
            .ok_or_else(|| local_err(state_dir, "makes the control socket path too long"))?;
        private_dir(base, false)?;
        let dir = base.join(&name);
        private_dir(&dir, true)?;
        Ok(ControlMaster {
            socket: Some(dir.join(SOCKET_NAME)),
        })
    }

    /// vr-ide's control socket, `None` with the user's own `ControlPath`.
    pub fn socket(&self) -> Option<&Path> {
        self.socket.as_deref()
    }

    /// Whether vr-ide owns the master (and may send `-O exit`).
    pub fn owned(&self) -> bool {
        self.socket.is_some()
    }

    /// Arguments of the visible login (the program is `ep.ssh`): `-o ControlMaster=auto
    /// [-o ControlPath=<p> -o ControlPersist=no] -N <target>`.
    pub fn login_argv(&self, ep: &SshEndpoint) -> Vec<OsString> {
        argv::login(self, ep)
    }

    /// `ssh -O check`: whether the master answers. Blocks up to [`CONTROL_TIMEOUT`]; call it off
    /// the UI thread.
    pub fn check(&self, ep: &SshEndpoint) -> bool {
        process::run(
            ep.command(&argv::control(self, ep, "check")),
            None,
            CONTROL_TIMEOUT,
            &AtomicBool::new(false),
            &|_| {},
        )
        .is_ok_and(|o| o.code == Some(0))
    }

    /// Ends vr-ide's own master (`ssh -O exit`) and removes its socket and folder. With the
    /// user's `ControlPath` nothing is sent; vr-ide only ends its own login ssh (D36 Q10).
    pub fn close(&self, ep: &SshEndpoint) {
        let Some(sock) = &self.socket else { return };
        let _ = process::run(
            ep.command(&argv::control(self, ep, "exit")),
            None,
            CONTROL_TIMEOUT,
            &AtomicBool::new(false),
            &|_| {},
        );
        // ssh removes the socket when the master ends; a leftover (a killed master) goes here.
        if fs::symlink_metadata(sock).is_ok_and(|m| m.file_type().is_socket()) {
            let _ = fs::remove_file(sock);
        }
        if let Some(dir) = sock.parent() {
            let _ = fs::remove_dir(dir);
        }
    }
}
