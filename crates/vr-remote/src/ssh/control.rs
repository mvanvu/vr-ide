//! The window's own ssh control master (SEC-R24, D36 Q6/Q10).
//!
//! The socket lives in a fresh per-window folder `<state>/cm/<pid>-<6 hex>/` (or, when that path
//! is too long for a socket, `$XDG_RUNTIME_DIR/vr-ide-cm/…`; never `/tmp`). Both folders are made
//! 0700 and checked with lstat: a folder, not a link, owned by this uid, no group/other access.
//! When the user's own config sets a `ControlPath` (`ssh -G`), vr-ide adds no control option,
//! uses the user's master and never sends `-O exit` to it.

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
/// ssh's own log lines of the master (`ssh -E`), beside its socket.
const LOG_NAME: &str = "log";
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

/// Why `ssh -G` gave no configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConfigReadError {
    /// ssh could not be run, or did not answer within [`CONTROL_TIMEOUT`].
    NoSsh,
    Cancelled,
    /// ssh refused; `tail` is its sanitized stderr for Details.
    Failed {
        code: Option<i32>,
        tail: String,
    },
}

/// Runs `ssh -G -N <target>` (local only, no connection) and returns what it printed. The one
/// `ssh -G` run of vr-remote: [`user_config`] and the headless master's read share it.
pub(crate) fn read_config(
    ep: &SshEndpoint,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, ConfigReadError> {
    let out = process::run(
        ep.command(&argv::config(ep)),
        None,
        CONTROL_TIMEOUT,
        cancel,
        &|_| {},
    )
    .map_err(|f| match f {
        process::RunFail::Cancelled => ConfigReadError::Cancelled,
        process::RunFail::Spawn | process::RunFail::Timeout => ConfigReadError::NoSsh,
    })?;
    if out.code != Some(0) {
        return Err(ConfigReadError::Failed {
            code: out.code,
            tail: crate::error::details(&out.stderr),
        });
    }
    Ok(out.stdout)
}

/// Runs `ssh -G -N <target>` (local only, no connection).
pub fn user_config(ep: &SshEndpoint) -> Result<UserConfig, ConnectError> {
    match read_config(ep, &AtomicBool::new(false)) {
        Ok(out) => Ok(parse_config(&out)),
        Err(ConfigReadError::NoSsh) => Err(ConnectError::NoSsh),
        Err(ConfigReadError::Cancelled) => Err(ConnectError::Cancelled),
        Err(ConfigReadError::Failed { code, tail }) => Err(ConnectError::Ssh { code, tail }),
    }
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
            .ok_or_else(|| ConnectError::ControlPathTooLong {
                dir: state_dir.to_path_buf(),
            })?;
        private_dir(base, false)?;
        let dir = base.join(&name);
        private_dir(&dir, true)?;
        Ok(ControlMaster {
            socket: Some(dir.join(SOCKET_NAME)),
        })
    }

    /// The socket folder of a saved connection's headless master: always vr-ide's own, whatever
    /// `ControlPath` the user's config sets (SEC-S2-14).
    pub fn plan_owned(state_dir: &Path, runtime_dir: Option<&Path>) -> Result<Self, ConnectError> {
        ControlMaster::plan(state_dir, runtime_dir, false)
    }

    /// vr-ide's control socket, `None` with the user's own `ControlPath`.
    pub fn socket(&self) -> Option<&Path> {
        self.socket.as_deref()
    }

    /// The file the headless master writes ssh's own log lines to (`ssh -E`), beside vr-ide's
    /// socket; `None` with the user's `ControlPath`.
    pub fn log_path(&self) -> Option<PathBuf> {
        self.socket.as_deref().map(|s| s.with_file_name(LOG_NAME))
    }

    /// Whether vr-ide owns the master (and may send `-O exit`).
    pub fn owned(&self) -> bool {
        self.socket.is_some()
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

    /// `ssh -O check` with the pid the answering master names: `None` when no master answers,
    /// `Some(None)` when one answers without a readable pid. Gives up at `cancel`.
    pub fn running_pid(&self, ep: &SshEndpoint, cancel: &AtomicBool) -> Option<Option<i32>> {
        let out = process::run(
            ep.command(&argv::control(self, ep, "check")),
            None,
            CONTROL_TIMEOUT,
            cancel,
            &|_| {},
        )
        .ok()
        .filter(|o| o.code == Some(0))?;
        Some(parse_master_pid(&out.stderr))
    }

    /// Ends vr-ide's own master (`ssh -O exit`) and removes its socket and folder. With the
    /// user's `ControlPath` nothing is sent; vr-ide only ends its own login ssh (D36 Q10).
    pub fn close(&self, ep: &SshEndpoint) {
        self.send_exit(ep, CONTROL_TIMEOUT);
        self.remove_socket_dir();
    }

    /// Removes vr-ide's own socket folder once every master known to use it ended: a socket
    /// still at the path gets `ssh -O exit` first ([`ControlMaster::close`]), so a master nobody
    /// tracked does not outlive its folder; with no socket left no ssh runs. Nothing happens with
    /// the user's `ControlPath`.
    pub fn close_left(&self, ep: &SshEndpoint) {
        let Some(sock) = &self.socket else {
            return;
        };
        if fs::symlink_metadata(sock).is_ok() {
            self.close(ep);
        } else {
            self.remove_socket_dir();
        }
    }

    /// `ssh -O exit` to vr-ide's own master, waiting at most `timeout`; nothing with the user's
    /// `ControlPath`.
    pub(crate) fn send_exit(&self, ep: &SshEndpoint, timeout: Duration) {
        if self.socket.is_none() {
            return;
        }
        let _ = process::run(
            ep.command(&argv::control(self, ep, "exit")),
            None,
            timeout,
            &AtomicBool::new(false),
            &|_| {},
        );
    }

    /// Removes a socket left at vr-ide's own path (ssh removes it when its master ends; a killed
    /// master leaves it). Anything else at that path stays.
    pub(crate) fn remove_stale_socket(&self) {
        if let Some(sock) = &self.socket
            && fs::symlink_metadata(sock).is_ok_and(|m| m.file_type().is_socket())
        {
            let _ = fs::remove_file(sock);
        }
    }

    /// Removes a leftover socket and the window's socket folder once it is empty.
    pub(crate) fn remove_socket_dir(&self) {
        self.remove_stale_socket();
        if let Some(log) = self.log_path() {
            let _ = fs::remove_file(log);
        }
        if let Some(dir) = self.socket.as_deref().and_then(Path::parent) {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// The pid in ssh's `-O check` answer `Master running (pid=<n>)`.
fn parse_master_pid(stderr: &[u8]) -> Option<i32> {
    let text = String::from_utf8_lossy(stderr);
    text.lines().find_map(|l| {
        l.trim_end()
            .strip_prefix("Master running (pid=")?
            .strip_suffix(')')?
            .parse()
            .ok()
    })
}

/// Sockets a window's socket folder may hold: the control socket and the askpass socket. Beside
/// them it may hold the master's log file [`LOG_NAME`].
const SOCKET_FILES: [&str; 2] = [SOCKET_NAME, "askpass"];

/// Removes the socket folders `<pid>-<6 hex>` of windows whose process is gone, under
/// `<state>/cm` and the runtime fallback (SEC-S2-14, SEC-S2-22). A base folder that fails the
/// private-folder checks is left alone; so is an entry that is not a private folder of this
/// uid, one whose pid runs (or cannot be told dead), and one holding anything but sockets named
/// like vr-ide's and the master's own log file [`LOG_NAME`]. Returns the folders removed.
pub fn sweep_stale(state_dir: &Path, runtime_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut bases = vec![state_dir.join("cm")];
    if let Some(rt) =
        runtime_dir.filter(|rt| rt.is_absolute() && !REFUSED.iter().any(|r| rt.starts_with(r)))
    {
        bases.push(rt.join("vr-ide-cm"));
    }
    let mut removed = Vec::new();
    for base in bases {
        if check_private(&base).is_err() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&base) else {
            continue;
        };
        for e in entries.flatten() {
            let dir = e.path();
            if let Some(pid) = window_pid(&e.file_name())
                && !pid_alive(pid)
                && check_private(&dir).is_ok()
                && clear_sockets(&dir)
                && fs::remove_dir(&dir).is_ok()
            {
                removed.push(dir);
            }
        }
    }
    removed
}

/// The pid of a folder named `<pid>-<6 lowercase hex>`.
fn window_pid(name: &std::ffi::OsStr) -> Option<i32> {
    let (pid, hex) = name.to_str()?.split_once('-')?;
    let hex_ok = hex.len() == 6
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let pid_ok = !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit());
    (hex_ok && pid_ok).then(|| pid.parse().ok()).flatten()
}

/// `false` only when the kernel says no such process.
fn pid_alive(pid: i32) -> bool {
    let Some(p) = rustix::process::Pid::from_raw(pid) else {
        return true;
    };
    !matches!(
        rustix::process::test_kill_process(p),
        Err(rustix::io::Errno::SRCH)
    )
}

/// Removes the sockets and the master's log file of a dead window's folder; `false` (nothing
/// removed) when it holds anything else.
fn clear_sockets(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut sockets = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name();
        let ok = fs::symlink_metadata(e.path()).is_ok_and(|m| {
            (SOCKET_FILES.iter().any(|n| name == *n) && m.file_type().is_socket())
                || (name == LOG_NAME && m.file_type().is_file())
        });
        if !ok {
            return false;
        }
        sockets.push(e.path());
    }
    sockets.iter().all(|s| fs::remove_file(s).is_ok())
}
