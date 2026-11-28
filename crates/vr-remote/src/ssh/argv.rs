//! The ssh endpoint and the argv of every ssh call vr-remote makes.
//!
//! vr-ide's own options always come first and nothing is added after the target words except,
//! on a channel, `--` and the constant remote command. No call widens ssh (SEC-R25): the words
//! in [`FORBIDDEN`] never appear, and every hidden call carries `-o BatchMode=yes`, so a login
//! prompt fails at once instead of waiting on a terminal nobody sees.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::control::ControlMaster;
use super::scripts::RemoteCommand;

/// How to run ssh for one host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshEndpoint {
    /// Absolute path of the local `ssh` (see [`find_ssh`]).
    pub ssh: PathBuf,
    /// The target words, built by vr-ide from its one validator (`ssh::Target`).
    pub target: Vec<OsString>,
    /// `PATH` for the ssh child; relative and empty entries are dropped (SEC-R3, SEC-4).
    pub path_env: OsString,
    /// Variables removed from the ssh child's environment.
    pub env_remove: Vec<OsString>,
    /// vr-ide's state folder: the working folder of every ssh child, never a workspace path, so
    /// the login tab and the channels can start while the remote fence is armed.
    pub cwd: PathBuf,
}

/// Option words vr-remote never passes, alone or as the start of an `-o` value (SEC-R25).
/// `-N` is allowed only in the login argv, where it is the master's own mechanics.
pub const FORBIDDEN: [&str; 15] = [
    "-A",
    "-X",
    "-Y",
    "-L",
    "-R",
    "-D",
    "-W",
    "-f",
    "ForwardAgent",
    "ForwardX11",
    "StrictHostKeyChecking",
    "UserKnownHostsFile",
    "PermitLocalCommand",
    "ProxyCommand",
    "LocalCommand",
];

/// The first absolute PATH entry holding an executable `ssh`.
pub fn find_ssh(path_env: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_env)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("ssh"))
        .find(|c| {
            std::fs::metadata(c).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// `path_env` without empty or relative entries, so the ssh child never runs a program from its
/// working folder.
pub fn clean_path(path_env: &OsStr) -> OsString {
    let dirs: Vec<PathBuf> = std::env::split_paths(path_env)
        .filter(|d| d.is_absolute())
        .collect();
    std::env::join_paths(dirs).unwrap_or_default()
}

impl SshEndpoint {
    /// The ssh child for `args`: argv only (no local shell), cwd the state folder, the cleaned
    /// PATH, the listed variables removed. Standard streams are left to the caller.
    pub fn command(&self, args: &[OsString]) -> Command {
        let mut cmd = Command::new(&self.ssh);
        cmd.args(args)
            .current_dir(&self.cwd)
            .env("PATH", clean_path(&self.path_env));
        for name in &self.env_remove {
            cmd.env_remove(name);
        }
        cmd
    }

    fn target_words(&self) -> impl Iterator<Item = OsString> + '_ {
        self.target.iter().cloned()
    }
}

fn opt(v: &mut Vec<OsString>, value: impl Into<OsString>) {
    v.push("-o".into());
    v.push(value.into());
}

fn control_path_value(p: &Path) -> OsString {
    let mut s = OsString::from("ControlPath=");
    s.push(p);
    s
}

/// The visible login: `-o ControlMaster=auto [-o ControlPath=<p> -o ControlPersist=no] -N
/// <target>`. `ControlPersist=no` ties the master to that ssh process, so it ends with the tab.
pub(crate) fn login(cm: &ControlMaster, ep: &SshEndpoint) -> Vec<OsString> {
    let mut v = Vec::new();
    opt(&mut v, "ControlMaster=auto");
    if let Some(p) = cm.socket() {
        opt(&mut v, control_path_value(p));
        opt(&mut v, "ControlPersist=no");
    }
    v.push("-N".into());
    v.extend(ep.target_words());
    v
}

/// A hidden channel through the master: `[-o ControlPath=<p>] -o ControlMaster=no -o
/// BatchMode=yes -T <target> -- <remote command words>`.
pub(crate) fn channel(cm: &ControlMaster, ep: &SshEndpoint, cmd: &RemoteCommand) -> Vec<OsString> {
    let mut v = Vec::new();
    if let Some(p) = cm.socket() {
        opt(&mut v, control_path_value(p));
    }
    opt(&mut v, "ControlMaster=no");
    opt(&mut v, "BatchMode=yes");
    v.push("-T".into());
    v.extend(ep.target_words());
    v.push("--".into());
    v.extend(cmd.words());
    v
}

/// `-O check` / `-O exit` on the master: `[-o ControlPath=<p>] -o BatchMode=yes -O <op> <target>`.
pub(crate) fn control(cm: &ControlMaster, ep: &SshEndpoint, op: &str) -> Vec<OsString> {
    let mut v = Vec::new();
    if let Some(p) = cm.socket() {
        opt(&mut v, control_path_value(p));
    }
    opt(&mut v, "BatchMode=yes");
    v.push("-O".into());
    v.push(op.into());
    v.extend(ep.target_words());
    v
}

/// `-G <target>`: the user's effective configuration, printed locally without connecting.
pub(crate) fn config(ep: &SshEndpoint) -> Vec<OsString> {
    let mut v: Vec<OsString> = vec!["-G".into()];
    v.extend(ep.target_words());
    v
}

/// The first forbidden word among vr-remote's own words of `argv` (everything before the
/// target), if any. `login` says whether `-N` is allowed.
pub fn forbidden_word(own: &[OsString], login: bool) -> Option<String> {
    own.iter().find_map(|w| {
        let w = w.to_string_lossy();
        let bad = FORBIDDEN
            .iter()
            .any(|f| w == *f || (f.len() > 2 && w.starts_with(f)))
            || (w == "-N" && !login);
        bad.then(|| w.into_owned())
    })
}
