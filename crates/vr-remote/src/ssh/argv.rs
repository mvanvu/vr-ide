//! The ssh endpoint and the argv of every ssh call vr-remote makes.
//!
//! vr-ide's own options always come first and nothing is added after the target words except,
//! on a channel, `--` and the constant remote command. No call widens ssh (SEC-R25): the words
//! in [`FORBIDDEN`] never appear, and every hidden call carries `-o BatchMode=yes`, so a login
//! prompt fails at once instead of waiting on a terminal nobody sees.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::control::ControlMaster;
use super::scripts::RemoteCommand;

/// How to run ssh for one host.
#[derive(Clone, PartialEq, Eq)]
pub struct SshEndpoint {
    /// Absolute path of the local `ssh` (see [`find_ssh`]). Private to this module: only
    /// [`SshEndpoint::command`] runs it, so the path reaches no other process builder (SEC-S2-26).
    ssh: PathBuf,
    /// The target words, built by vr-ide from its one validator (`ssh::Target`).
    pub target: Vec<OsString>,
    /// `PATH` for the ssh child; relative and empty entries are dropped (SEC-R3, SEC-4).
    pub path_env: OsString,
    /// Variables removed from the ssh child's environment.
    pub env_remove: Vec<OsString>,
    /// vr-ide's state folder: the working folder of every ssh child, never a workspace path, so
    /// the master and the channels can start while the remote fence is armed.
    pub cwd: PathBuf,
}

/// Variables that hand ssh an askpass program or its connection to vr-ide. Only the headless
/// master gets them (`ssh::master`); every other ssh child has them removed.
pub const ASKPASS_ENV: [&str; 4] = [
    "SSH_ASKPASS",
    "SSH_ASKPASS_REQUIRE",
    "VR_IDE_ASKPASS_SOCK",
    "VR_IDE_ASKPASS_TOKEN",
];

/// `StrictHostKeyChecking` values a login argv may carry: each one keeps or tightens ssh's own
/// host key check, none turns it off.
pub const HOST_KEY_WORDS: [&str; 3] = [
    "StrictHostKeyChecking=yes",
    "StrictHostKeyChecking=accept-new",
    "StrictHostKeyChecking=ask",
];

/// Option words vr-remote never passes, alone or as the start of an `-o` value (SEC-R25).
/// `-N` is allowed only in the login argv, where it is the master's own mechanics, and so are
/// the [`HOST_KEY_WORDS`].
pub const FORBIDDEN: [&str; 17] = [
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
    "GlobalKnownHostsFile",
    "UpdateHostKeys",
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
    /// The endpoint that runs the ssh program at `ssh` (from [`find_ssh`]) for `target`.
    pub fn new(
        ssh: PathBuf,
        target: Vec<OsString>,
        path_env: OsString,
        env_remove: Vec<OsString>,
        cwd: PathBuf,
    ) -> Self {
        Self {
            ssh,
            target,
            path_env,
            env_remove,
            cwd,
        }
    }

    /// Whether the ssh program is an absolute path (what [`find_ssh`] returns); a connect
    /// refuses any other.
    pub(crate) fn has_absolute_ssh(&self) -> bool {
        self.ssh.is_absolute()
    }

    /// The ssh child for `args`: argv only (no local shell), cwd the state folder, the cleaned
    /// PATH, the listed variables and the [`ASKPASS_ENV`] ones removed. Standard streams are
    /// left to the caller.
    pub fn command(&self, args: &[OsString]) -> Command {
        let mut cmd = Command::new(&self.ssh);
        cmd.args(args)
            .current_dir(&self.cwd)
            .env("PATH", clean_path(&self.path_env));
        for name in &self.env_remove {
            cmd.env_remove(name);
        }
        for name in ASKPASS_ENV {
            cmd.env_remove(name);
        }
        cmd
    }

    pub(crate) fn target_words(&self) -> impl Iterator<Item = OsString> + '_ {
        self.target.iter().cloned()
    }
}

/// Every field but the ssh path, which would leave this module as text through `{:?}`.
impl fmt::Debug for SshEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshEndpoint")
            .field("target", &self.target)
            .field("path_env", &self.path_env)
            .field("env_remove", &self.env_remove)
            .field("cwd", &self.cwd)
            .finish_non_exhaustive()
    }
}

pub(crate) fn opt(v: &mut Vec<OsString>, value: impl Into<OsString>) {
    v.push("-o".into());
    v.push(value.into());
}

pub(crate) fn control_path_value(p: &Path) -> OsString {
    let mut s = OsString::from("ControlPath=");
    s.push(p);
    s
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

/// `-G -N <target>`: the user's effective configuration, printed locally without connecting.
/// `-N` is there because a config with `ForkAfterAuthentication yes` makes `ssh -G` without a
/// command fail.
pub(crate) fn config(ep: &SshEndpoint) -> Vec<OsString> {
    let mut v: Vec<OsString> = vec!["-G".into(), "-N".into()];
    v.extend(ep.target_words());
    v
}

/// The first forbidden word among vr-remote's own words of `argv` (everything before the
/// target), if any. `login` says whether `-N` and the [`HOST_KEY_WORDS`] are allowed. Option
/// names match in any case and also in the joined `-oName=value` form, as ssh reads them.
pub fn forbidden_word(own: &[OsString], login: bool) -> Option<String> {
    own.iter().find_map(|w| {
        let w = w.to_string_lossy();
        let name = w.strip_prefix("-o").filter(|r| !r.is_empty()).unwrap_or(&w);
        let lower = name.to_ascii_lowercase();
        let allowed = login && HOST_KEY_WORDS.contains(&name);
        let bad = !allowed
            && (FORBIDDEN
                .iter()
                .any(|f| w == *f || (f.len() > 2 && lower.starts_with(&f.to_ascii_lowercase())))
                || (w == "-N" && !login));
        bad.then(|| w.into_owned())
    })
}
