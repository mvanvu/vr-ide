//! The ssh side of an SSH place's connection (02_plan-remote.md "vr-remote client"): the
//! [`Backend`] that runs ssh, the [`Link`] it plans, the helper source and options of a
//! [`Request`], the started helper handed to the window ([`Connected`]), and the texts of a
//! connect failure.
//!
//! Every [`Backend`] method may block for seconds: callers run them on worker threads only, and
//! tests replace ssh with a fake.
//!
//! Security notes: the target is checked by the one target validator before any argv is built
//! (SEC-S1); `remote.install_dir` is checked again before it is used, so a value that reached
//! the settings by another way never starts ssh (SEC-R1); vr-ide's own master is closed on every
//! way out (SEC-R24); text from the server is shown only sanitized (SEC-R10).

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

use vr_remote::builds::HelperOptions;
use vr_remote::error::{ConnectError, Step};
use vr_remote::remote::Remote;
use vr_remote::ssh::argv::{SshEndpoint, clean_path, find_ssh};
use vr_remote::ssh::control::{ControlMaster, user_config};
use vr_remote::ssh::install::{self, ConnectOptions, Uninstalled};
use vr_remote::ssh::scripts::InstallDir;
use vr_remote::supervisor::{Connector, SshConnector};

use crate::i18n::{self, Lang};

/// Lines of "Details" kept (the newest).
pub const DETAIL_LINES: usize = 200;

/// The ssh side of one connect: how to run ssh for the host and the window's master.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub ep: SshEndpoint,
    pub cm: ControlMaster,
    /// The user's config forwards the agent (`ssh -G`): the user is told once.
    pub forward_agent: bool,
}

/// What [`Backend::plan`] needs to build a [`Link`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRequest {
    /// The target words from the one validator (`-p 2222 bob@h` for `bob@h:2222`).
    pub words: Vec<OsString>,
    /// vr-ide's state folder: ssh's working folder and the base of the control socket folder.
    pub state_dir: PathBuf,
    /// `$XDG_RUNTIME_DIR`, for a socket path the state folder would make too long.
    pub runtime_dir: Option<PathBuf>,
    /// The inherited `PATH`.
    pub path_env: OsString,
    /// Inherited variables ssh must not get (vr-ide's own).
    pub env_remove: Vec<OsString>,
}

/// The blocking ssh work of a connect. Every method may block for seconds: callers run them on
/// worker threads only.
pub trait Backend: Send + Sync {
    /// Finds ssh, reads the user's config and makes the window's control socket folder.
    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError>;
    /// Whether the master answers (`ssh -O check`).
    fn master_alive(&self, link: &Link) -> bool;
    /// Probe, helper lookup / download, upload and start, reporting each [`Step`].
    fn connect(
        &self,
        link: &Link,
        opts: ConnectOptions,
        progress: Sender<Step>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError>;
    /// Ends vr-ide's own master (`ssh -O exit`); nothing for the user's own `ControlPath`.
    fn close(&self, link: &Link);
    /// Removes the helper vr-ide installed in `dir` on the host, over the link's master (no new
    /// login); Forget SSH target (AC-S7) calls it after the place's helper ended and before the
    /// master closes. `InUse`: another vr-ide still runs that helper, so it was left in place.
    fn uninstall(&self, link: &Link, dir: &InstallDir) -> Result<Uninstalled, ConnectError>;
    /// What the reconnect supervisor of a remote window runs after a drop: the same endpoint,
    /// master and options as the connect the user started (SEC-R17, SEC-R25). `None`: no
    /// reconnect (a test backend without one).
    fn connector(&self, _link: &Link, _opts: ConnectOptions) -> Option<Box<dyn Connector>> {
        None
    }
}

/// The real backend: vr-remote's ssh bootstrap.
#[derive(Debug, Default, Clone, Copy)]
pub struct SshBackend;

impl Backend for SshBackend {
    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        let ssh = find_ssh(&req.path_env).ok_or(ConnectError::NoSsh)?;
        let ep = SshEndpoint {
            ssh,
            target: req.words.clone(),
            path_env: clean_path(&req.path_env),
            env_remove: req.env_remove.clone(),
            cwd: req.state_dir.clone(),
        };
        let user = user_config(&ep)?;
        let cm = ControlMaster::plan(
            &req.state_dir,
            req.runtime_dir.as_deref(),
            user.control_path,
        )?;
        Ok(Link {
            ep,
            cm,
            forward_agent: user.forward_agent,
        })
    }

    fn master_alive(&self, link: &Link) -> bool {
        link.cm.check(&link.ep)
    }

    fn connect(
        &self,
        link: &Link,
        opts: ConnectOptions,
        progress: Sender<Step>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        install::connect(&link.ep, &link.cm, opts, progress, cancel)
    }

    fn close(&self, link: &Link) {
        link.cm.close(&link.ep);
    }

    fn uninstall(&self, link: &Link, dir: &InstallDir) -> Result<Uninstalled, ConnectError> {
        install::uninstall(&link.ep, &link.cm, dir)
    }

    fn connector(&self, link: &Link, opts: ConnectOptions) -> Option<Box<dyn Connector>> {
        Some(Box::new(SshConnector::new(
            link.ep.clone(),
            link.cm.clone(),
            opts,
        )))
    }
}

/// Where the local helper comes from (AC-R21): beside the app, in the cache, or downloaded
/// when `remote.helper_download` allows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperSource {
    pub exe_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub download: bool,
}

impl HelperSource {
    /// The running binary's folder and the user's cache folder (`$XDG_CACHE_HOME` when
    /// absolute, else `~/.cache`); `download` is `remote.helper_download`.
    pub fn from_env(download: bool) -> HelperSource {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_default();
        let cache_dir = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|h| h.join(".cache"))
            })
            .unwrap_or_default();
        HelperSource {
            exe_dir,
            cache_dir,
            download,
        }
    }

    /// The helper options of a connect with this source.
    pub fn options(&self) -> HelperOptions {
        HelperOptions {
            exe_dir: self.exe_dir.clone(),
            cache_dir: self.cache_dir.clone(),
            download: self.download,
        }
    }
}

/// vr-ide's own variables in `vars`: a server session never gets them.
pub fn internal_vars(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<OsString> {
    use std::os::unix::ffi::OsStrExt;
    vars.map(|(k, _)| k)
        .filter(|k| k.as_bytes().starts_with(b"VR_IDE_"))
        .collect()
}

/// A connect to one target: the target, its folders, the install folder and the process
/// environment ssh runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// As the user gave it; checked by [`crate::ssh::Target::parse`] before anything runs.
    pub target: String,
    /// The server folders to open.
    pub folders: Vec<PathBuf>,
    /// `remote.install_dir` (vr-config validates it too; it is checked again here).
    pub install_dir: String,
    pub helper: HelperSource,
    pub state_dir: PathBuf,
    pub runtime_dir: Option<PathBuf>,
    pub path_env: OsString,
    pub env_remove: Vec<OsString>,
}

impl Request {
    /// A request with the process environment: `PATH`, `$XDG_RUNTIME_DIR`, vr-ide's own
    /// variables withheld, the helper beside this binary or in the user's cache.
    pub fn from_env(
        target: &str,
        folders: Vec<PathBuf>,
        install_dir: &str,
        helper_download: bool,
        state_dir: PathBuf,
    ) -> Request {
        Request {
            target: target.to_string(),
            folders,
            install_dir: install_dir.to_string(),
            helper: HelperSource::from_env(helper_download),
            state_dir,
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
            path_env: std::env::var_os("PATH").unwrap_or_default(),
            env_remove: internal_vars(std::env::vars_os()),
        }
    }
}

/// A started helper, handed to the window ([`super::start_handover`]).
pub struct Connected {
    /// The validated target text (title, status row).
    pub target: String,
    pub link: Link,
    pub remote: Remote,
    /// The server folders the new place opens.
    pub folders: Vec<PathBuf>,
    /// The user confirmed starting the helper as root.
    pub root: bool,
    /// The options of this connect, for the reconnects after a drop (the same install folder,
    /// helper source and root answer).
    pub reconnect: ConnectOptions,
}

impl std::fmt::Debug for Connected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connected")
            .field("target", &self.target)
            .field("folders", &self.folders)
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

/// The install steps seen so far. Downloading and copying show only when they happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    /// Percent of the download, once one started.
    pub download: Option<u8>,
    /// Percent of the upload, once one started.
    pub upload: Option<u8>,
}

impl Default for Progress {
    fn default() -> Self {
        Progress {
            step: Step::Probing,
            download: None,
            upload: None,
        }
    }
}

impl Progress {
    /// Takes in the step a helper install reported.
    pub fn see(&mut self, step: Step) {
        match step {
            Step::Downloading { got, total } => self.download = Some(percent(got, total)),
            Step::Uploading { sent, total } => self.upload = Some(percent(sent, total)),
            _ => {}
        }
        self.step = step;
    }
}

fn percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    (done.min(total).saturating_mul(100) / total) as u8
}

/// The newest [`DETAIL_LINES`] lines of a details text, each made safe to show (vr-remote
/// sanitized it already; the screen filter runs again so nothing raw can reach the terminal).
pub fn clean_details(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(DETAIL_LINES);
    let mut out: Vec<String> = lines[from..]
        .iter()
        .map(|l| crate::ui::safe_text::sanitize(l))
        .collect();
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// A connect failure in the language in use (D102). Folder names in a message are the install
/// folder as configured or vr-ide's own control folder, never a path the server sent; details
/// that only vr-remote words (a download error, a protocol violation of stream ids) stay as
/// that fixed English text inside the translated sentence. The caller sanitizes the result.
pub fn error_text(lang: Lang, e: &ConnectError) -> String {
    use ConnectError as E;
    use i18n::{t, tf};
    match e {
        E::NoHelperBuild => t(lang, "rconnect.err_no_helper_build").into(),
        E::HelperFileMismatch => t(lang, "rconnect.err_helper_mismatch").into(),
        E::PackageHelperMismatch => t(lang, "rconnect.err_package_helper_mismatch").into(),
        E::ExeReplaced => t(lang, "rconnect.err_exe_replaced").into(),
        E::HelperFileChanged { path } => tf(
            lang,
            "rconnect.err_helper_changed",
            &[("path", &path.display())],
        ),
        E::DownloadOff => t(lang, "rconnect.err_download_off").into(),
        E::DownloadFailed { why } => tf(lang, "rconnect.err_download_failed", &[("why", why)]),
        E::DownloadMismatch => t(lang, "rconnect.err_download_mismatch").into(),
        E::NoCurl => t(lang, "rconnect.err_no_curl").into(),
        E::StartGarbage { .. } => t(lang, "rconnect.err_start_garbage").into(),
        E::Proto { server } => tf(lang, "rconnect.err_proto", &[("server", server)]),
        E::Timeout(step) => tf(
            lang,
            "rconnect.err_timeout",
            &[("step", &step_text(lang, step))],
        ),
        E::Ssh { code: Some(c), .. } => tf(lang, "rconnect.err_ssh_code", &[("code", c)]),
        E::Ssh { code: None, .. } => t(lang, "rconnect.err_ssh").into(),
        E::Protocol(v) => tf(lang, "rconnect.err_protocol", &[("detail", v)]),
        E::Cancelled => t(lang, "rconnect.err_cancelled").into(),
        E::BadInstallDir => t(lang, "rconnect.bad_install_dir").into(),
        E::NoSsh => t(lang, "rconnect.err_no_ssh").into(),
        E::LocalDir { dir, why } => tf(
            lang,
            "rconnect.err_local_dir",
            &[("dir", &dir.display()), ("why", why)],
        ),
        E::Unsupported { os, arch } => tf(
            lang,
            "rconnect.err_unsupported",
            &[("os", os), ("arch", arch)],
        ),
        E::NoExec { dir } => tf(lang, "rconnect.err_noexec", &[("dir", dir)]),
        E::BadDir { dir, .. } => tf(lang, "rconnect.err_bad_dir", &[("dir", dir)]),
        E::NoParent { dir } => tf(lang, "rconnect.err_no_parent", &[("dir", dir)]),
        E::InstallIdRefused { dir } => tf(lang, "rconnect.err_install_id", &[("dir", dir)]),
        E::NotWritable { dir } => tf(lang, "rconnect.err_not_writable", &[("dir", dir)]),
        E::NoSpace { dir } => tf(lang, "rconnect.err_no_space", &[("dir", dir)]),
        E::NoHasher => t(lang, "rconnect.err_no_hasher").into(),
        E::HashMismatch => t(lang, "rconnect.err_hash_mismatch").into(),
        // Both mean the host needs a login again (the supervisor shows it as LoginNeeded).
        E::AuthNeeded | E::MasterGone => t(lang, "rlife.st_login_short").into(),
        E::RootRefused => t(lang, "rconnect.err_root_refused").into(),
        E::Elevated => t(lang, "rconnect.err_elevated").into(),
    }
}

/// The step a timeout happened in, as the progress popup names it.
fn step_text(lang: Lang, s: &Step) -> &'static str {
    match s {
        Step::Locating => i18n::t(lang, "rconnect.step_locating"),
        Step::Downloading { .. } => i18n::t(lang, "rconnect.step_downloading"),
        Step::Probing => i18n::t(lang, "rconnect.step_probing"),
        Step::Uploading { .. } => i18n::t(lang, "rconnect.step_uploading"),
        Step::Starting => i18n::t(lang, "rconnect.step_starting"),
        Step::Ready => i18n::t(lang, "rconnect.step_ready"),
    }
}

#[cfg(test)]
mod internal_vars_tests {
    use super::*;

    #[test]
    fn internal_variables_are_picked_out_of_the_environment() {
        let vars = [
            ("VR_IDE_LOG", "1"),
            ("HOME", "/home/u"),
            ("VR_IDEX", "kept"),
            ("VR_IDE_", "x"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        assert_eq!(
            internal_vars(vars.into_iter()),
            [OsString::from("VR_IDE_LOG"), OsString::from("VR_IDE_")]
        );
    }
}
