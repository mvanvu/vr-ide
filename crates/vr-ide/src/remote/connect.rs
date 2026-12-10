//! The connect flow (R28): host, login tab, helper install, then the hand-over of a started
//! helper to the window (02_plan-remote.md "vr-remote client", 01_spec-remote.md flows 1–5).
//!
//! The flow is a stage machine ([`Connect`]) driven from the UI thread by
//! [`super::tick`]; everything that may block (`ssh -G`, `ssh -O check`, the install, `-O exit`)
//! runs on worker threads through a [`Backend`], so tests replace ssh with a fake. The machine
//! never touches the window itself: what the window must do (open, hide or close the login
//! tab, take the started helper) comes out as [`Event`]s that the app wiring acts on.
//!
//! Security notes: the target is checked by the one target validator before any argv is built
//! (SEC-S1); `remote.install_dir` is checked again here, so a value that reached the settings
//! by another way never starts ssh (SEC-R1); nothing connects without a [`Request`] from a user
//! action (SEC-R17); vr-ide's own master is closed on every way out (SEC-R24); text from the
//! server is shown only sanitized (SEC-R10).

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use vr_remote::builds::HelperOptions;
use vr_remote::error::{ConnectError, Step};
use vr_remote::remote::Remote;
use vr_remote::ssh::argv::{SshEndpoint, clean_path, find_ssh};
use vr_remote::ssh::control::{ControlMaster, user_config};
use vr_remote::ssh::install::{self, ConnectOptions, Uninstalled};
use vr_remote::ssh::scripts::InstallDir;
use vr_remote::supervisor::{Connector, SshConnector};

use crate::i18n::{self, Lang};
use crate::ssh::Target;
use crate::ssh::args::Line;
use crate::ui::dialog::ConfirmDialog;

/// How often the login watch asks whether the master answers.
pub const MASTER_POLL: Duration = Duration::from_millis(300);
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

/// The blocking ssh work of a connect. Every method may block for seconds: the machine calls
/// them on worker threads only.
pub trait Backend: Send + Sync {
    /// Finds ssh, reads the user's config and makes the window's control socket folder.
    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError>;
    /// The program and arguments of the visible login.
    fn login(&self, link: &Link) -> (PathBuf, Vec<OsString>) {
        (link.ep.ssh.clone(), link.cm.login_argv(&link.ep))
    }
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

    fn options(&self) -> HelperOptions {
        HelperOptions {
            exe_dir: self.exe_dir.clone(),
            cache_dir: self.cache_dir.clone(),
            download: self.download,
        }
    }
}

/// Variables older vr-ide versions set only for their own team sessions (the worker mark, the
/// overrides snapshot, the native leader mark). A value inherited from a shell one of them
/// started must not steer the ai-dev-team plugin inside a server session.
const RETIRED_TEAM_VARS: [&str; 3] = [
    "AI_DEV_TEAM_WORKER",
    "VR_TEAM_OVERRIDES",
    "AI_DEV_TEAM_NATIVE",
];

/// vr-ide's own variables in `vars`, current and retired: a server session never gets them.
pub fn internal_vars(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<OsString> {
    use std::os::unix::ffi::OsStrExt;
    vars.map(|(k, _)| k)
        .filter(|k| {
            k.as_bytes().starts_with(b"VR_IDE_")
                || RETIRED_TEAM_VARS.iter().any(|r| k.as_os_str() == *r)
        })
        .collect()
}

/// A connect the user asked for (a host row, a typed target or a recent row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// As typed or listed; checked by [`Target::parse`] before anything runs.
    pub target: String,
    /// A recent row's server folders; empty: the folder picker follows.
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

/// Why a request did not start; nothing was spawned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// The target is not valid (`SSH: not a valid target`).
    NotValid,
    /// `remote.install_dir` breaks the install folder rules (SEC-R1).
    BadInstallDir,
}

/// What the window must do for the connect. The wiring drains them after each tick.
#[derive(Debug)]
pub enum Event {
    /// Open a visible terminal tab titled `label` that runs `program args` in `cwd` with
    /// `env_remove` withheld and `path_env` as `PATH`; report its end with
    /// [`super::login_exited`].
    OpenLogin {
        label: String,
        program: PathBuf,
        args: Vec<OsString>,
        cwd: PathBuf,
        path_env: OsString,
        env_remove: Vec<OsString>,
    },
    /// The master answers: take the login tab out of view but keep it running
    /// (`ControlPersist=no` ties the master to that ssh).
    HideLogin,
    /// The connect ended: close the login tab (ending its ssh), if it is still open.
    CloseLogin,
    /// The helper runs: open the folder picker on the server's home (no `folders`) or open
    /// `folders`, then switch the window. The receiver owns the link from now on and closes
    /// the master when the window stops being remote or the switch is cancelled.
    Connected(Box<Connected>),
}

/// A started helper, handed to the window.
pub struct Connected {
    /// The validated target text (title, status row, recent list).
    pub target: String,
    pub link: Link,
    pub remote: Remote,
    /// A recent row's folders; empty: pick one.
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

/// Where the connect is.
#[derive(Debug)]
pub enum Stage {
    /// `ssh -G` and the control folder (popup).
    Planning,
    /// The login tab is open and asks; the popup is hidden so the tab can be used.
    Login,
    /// The helper install (popup with the steps).
    Progress(Progress),
    /// Esc was pressed during the install: waiting for it to stop before the master closes,
    /// so nothing is left half-installed.
    Cancelling(Progress),
    /// The account is root: "Connect as root?" (D36 Q7), Cancel chosen first.
    Root(RefCell<ConfirmDialog>),
    /// The connect failed; `message` and `details` are sanitized, `open` shows the details.
    Failed {
        message: String,
        details: Option<String>,
        open: bool,
    },
}

impl Stage {
    /// Whether the popup takes the keys, the mouse and pastes.
    pub fn modal(&self) -> bool {
        !matches!(self, Stage::Login)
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
    fn see(&mut self, step: Step) {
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

/// A message of a worker thread.
enum Msg {
    Planned(Result<(Link, bool), ConnectError>),
    MasterUp,
    Done(Result<Remote, ConnectError>),
}

/// What a tick or a key did, for the caller to tell the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Still going.
    Going,
    /// Ended; the window is unchanged. `Some` is the one notice to show.
    Ended(Option<Notice>),
}

/// The notices the flow gives; the caller turns them into catalog text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// The login tab ended before the master answered.
    LoginFailed,
    /// The user cancelled (Esc, Cancel on the root question).
    Cancelled,
}

/// One connect in progress.
pub struct Connect {
    /// The validated target text.
    pub target: String,
    pub stage: Stage,
    /// The user's config forwards the agent; the caller tells the user once.
    pub forward_agent_seen: bool,
    folders: Vec<PathBuf>,
    install_dir: InstallDir,
    helper: HelperSource,
    backend: Arc<dyn Backend>,
    link: Option<Link>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    steps: Option<Receiver<Step>>,
    /// Stops the current worker (watch or install).
    cancel: Arc<AtomicBool>,
    allow_root: bool,
    /// The login was opened a second time (a background call needed a login).
    relogged: bool,
    login_open: bool,
    events: Vec<Event>,
    lang: Lang,
}

impl Connect {
    /// Checks `req` and starts planning on a worker. Nothing runs when the target or the
    /// install folder is not valid.
    pub fn start(
        backend: Arc<dyn Backend>,
        req: Request,
        lang: Lang,
    ) -> Result<Connect, StartError> {
        let target = Target::parse(req.target.trim()).ok_or(StartError::NotValid)?;
        let line = Line::parse(target.as_str(), None).map_err(|_| StartError::NotValid)?;
        let install_dir =
            InstallDir::parse(&req.install_dir).map_err(|_| StartError::BadInstallDir)?;
        let plan = PlanRequest {
            words: line.words().iter().map(OsString::from).collect(),
            state_dir: req.state_dir,
            runtime_dir: req.runtime_dir,
            path_env: req.path_env,
            env_remove: req.env_remove,
        };
        let (tx, rx) = mpsc::channel();
        let worker_tx = tx.clone();
        let worker_backend = Arc::clone(&backend);
        std::thread::spawn(move || {
            let planned = worker_backend.plan(&plan).map(|link| {
                let alive = worker_backend.master_alive(&link);
                (link, alive)
            });
            // Esc during planning drops the connect, and with it the receiver: the control
            // folder this plan made would be left behind, so the worker closes it itself.
            if let Err(mpsc::SendError(Msg::Planned(Ok((link, _))))) =
                worker_tx.send(Msg::Planned(planned))
            {
                worker_backend.close(&link);
            }
        });
        Ok(Connect {
            target: target.as_str().to_string(),
            stage: Stage::Planning,
            forward_agent_seen: false,
            folders: req.folders,
            install_dir,
            helper: req.helper,
            backend,
            link: None,
            tx,
            rx,
            steps: None,
            cancel: Arc::new(AtomicBool::new(false)),
            allow_root: false,
            relogged: false,
            login_open: false,
            events: Vec::new(),
            lang,
        })
    }

    /// The events since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Applies what the workers sent.
    pub fn tick(&mut self) -> Outcome {
        if let Some(steps) = &self.steps {
            let seen: Vec<Step> = steps.try_iter().collect();
            if let Stage::Progress(p) | Stage::Cancelling(p) = &mut self.stage {
                for s in seen {
                    p.see(s);
                }
            }
        }
        while let Ok(msg) = self.rx.try_recv() {
            if let Outcome::Ended(n) = self.apply(msg) {
                return Outcome::Ended(n);
            }
        }
        Outcome::Going
    }

    fn apply(&mut self, msg: Msg) -> Outcome {
        match (msg, &self.stage) {
            (Msg::Planned(Ok((link, alive))), Stage::Planning) => {
                self.forward_agent_seen = link.forward_agent;
                self.link = Some(link);
                if alive {
                    self.install();
                } else {
                    self.open_login();
                }
                Outcome::Going
            }
            (Msg::Planned(Err(e)), Stage::Planning) => {
                self.fail(&e);
                Outcome::Going
            }
            (Msg::MasterUp, Stage::Login) => {
                self.events.push(Event::HideLogin);
                self.install();
                Outcome::Going
            }
            (Msg::Done(result), Stage::Cancelling(_)) => {
                drop(result);
                self.finish();
                Outcome::Ended(Some(Notice::Cancelled))
            }
            (Msg::Done(Ok(remote)), Stage::Progress(_)) => {
                self.steps = None;
                let Some(link) = self.link.take() else {
                    return Outcome::Ended(None);
                };
                self.events.push(Event::Connected(Box::new(Connected {
                    target: self.target.clone(),
                    link,
                    remote,
                    folders: std::mem::take(&mut self.folders),
                    root: self.allow_root,
                    reconnect: self.options(),
                })));
                // The login tab now belongs to the window with the link.
                self.login_open = false;
                Outcome::Ended(None)
            }
            (Msg::Done(Err(e)), Stage::Progress(_)) => {
                self.steps = None;
                match e {
                    ConnectError::RootRefused if !self.allow_root => {
                        self.stage = Stage::Root(RefCell::new(self.root_dialog()));
                    }
                    ConnectError::AuthNeeded | ConnectError::MasterGone if !self.relogged => {
                        self.relogged = true;
                        if self.login_open {
                            self.events.push(Event::CloseLogin);
                            self.login_open = false;
                        }
                        self.open_login();
                    }
                    ConnectError::Cancelled => {
                        self.finish();
                        return Outcome::Ended(Some(Notice::Cancelled));
                    }
                    e => self.fail(&e),
                }
                Outcome::Going
            }
            // A message for a stage that is over (a watch that saw the master as Esc was
            // pressed): nothing to do.
            _ => Outcome::Going,
        }
    }

    /// "Connect as root?" with Cancel chosen first, so a held Enter never confirms (D36 Q7).
    fn root_dialog(&self) -> ConfirmDialog {
        let mut d = ConfirmDialog::new(
            i18n::t(self.lang, "rconnect.root_title"),
            i18n::tf(
                self.lang,
                "rconnect.root_message",
                &[("target", &self.target)],
            ),
            &[
                i18n::t(self.lang, "rconnect.root_yes"),
                i18n::t(self.lang, "dialog.cancel"),
            ],
        );
        d.selected = 1;
        d
    }

    fn open_login(&mut self) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let (program, args) = self.backend.login(&link);
        self.events.push(Event::OpenLogin {
            label: i18n::tf(
                self.lang,
                "rconnect.login_label",
                &[("target", &self.target)],
            ),
            program,
            args,
            cwd: link.ep.cwd.clone(),
            path_env: link.ep.path_env.clone(),
            env_remove: link.ep.env_remove.clone(),
        });
        self.login_open = true;
        self.stage = Stage::Login;
        let cancel = self.new_cancel();
        let backend = Arc::clone(&self.backend);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            while !cancel.load(Ordering::Relaxed) {
                if backend.master_alive(&link) {
                    let _ = tx.send(Msg::MasterUp);
                    return;
                }
                std::thread::sleep(MASTER_POLL);
            }
        });
    }

    fn install(&mut self) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let opts = self.options();
        let cancel = self.new_cancel();
        let (step_tx, step_rx) = mpsc::channel();
        self.steps = Some(step_rx);
        self.stage = Stage::Progress(Progress::default());
        let backend = Arc::clone(&self.backend);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let done = backend.connect(&link, opts, step_tx, cancel);
            let _ = tx.send(Msg::Done(done));
        });
    }

    /// The helper options of this connect (install folder, helper source, root answer).
    fn options(&self) -> ConnectOptions {
        let mut opts = ConnectOptions::new(self.install_dir.clone(), self.helper.options());
        opts.allow_root = self.allow_root;
        opts
    }

    fn new_cancel(&mut self) -> Arc<AtomicBool> {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        Arc::clone(&self.cancel)
    }

    fn fail(&mut self, e: &ConnectError) {
        let details = match e {
            ConnectError::Ssh { tail, .. } => Some(tail.as_str()),
            ConnectError::StartGarbage { details } => Some(details.as_str()),
            _ => None,
        };
        self.stage = Stage::Failed {
            message: crate::ui::safe_text::sanitize(&error_text(self.lang, e)),
            details: details.map(clean_details).filter(|d| !d.is_empty()),
            open: false,
        };
    }

    /// The login tab ended (`ctrl+c`, closed, wrong password). Before the master answered this
    /// ends the connect with one notice; later the install notices the lost master itself.
    pub fn login_exited(&mut self) -> Outcome {
        self.login_open = false;
        if matches!(self.stage, Stage::Login) {
            self.finish();
            return Outcome::Ended(Some(Notice::LoginFailed));
        }
        Outcome::Going
    }

    /// Esc in the popup: planning and the failure end at once; the install is told to stop
    /// and the master closes when it has.
    pub fn escape(&mut self) -> Outcome {
        match &self.stage {
            Stage::Progress(p) => {
                let p = *p;
                self.cancel.store(true, Ordering::Relaxed);
                self.stage = Stage::Cancelling(p);
                Outcome::Going
            }
            Stage::Cancelling(_) => Outcome::Going,
            Stage::Failed { .. } => {
                self.finish();
                Outcome::Ended(None)
            }
            Stage::Planning | Stage::Login | Stage::Root(_) => {
                self.finish();
                Outcome::Ended(Some(Notice::Cancelled))
            }
        }
    }

    /// "Connect as root" on the root question: the install runs again with the confirmation.
    pub fn confirm_root(&mut self) {
        if matches!(self.stage, Stage::Root(_)) {
            self.allow_root = true;
            self.install();
        }
    }

    /// Enter on a failure shows or hides the details.
    pub fn toggle_details(&mut self) {
        if let Stage::Failed { details, open, .. } = &mut self.stage
            && details.is_some()
        {
            *open = !*open;
        }
    }

    /// The window goes away while connecting: stop the workers, close the login and the master.
    pub fn abort(mut self) -> Vec<Event> {
        self.finish();
        self.take_events()
    }

    /// Takes the link out (the caller closes the master itself, e.g. synchronously when the
    /// process exits); `finish` then closes nothing.
    pub fn take_link(&mut self) -> Option<Link> {
        self.link.take()
    }

    /// Stops the workers, closes the login tab and the master (on a worker: `-O exit` may take
    /// seconds).
    fn finish(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.steps = None;
        if self.login_open {
            self.events.push(Event::CloseLogin);
            self.login_open = false;
        }
        if let Some(link) = self.link.take() {
            let backend = Arc::clone(&self.backend);
            std::thread::spawn(move || backend.close(&link));
        }
    }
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
        E::AuthNeeded => t(lang, "rconnect.err_auth_needed").into(),
        E::MasterGone => t(lang, "rconnect.err_master_gone").into(),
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
            ("AI_DEV_TEAM_WORKER", "1"),
            ("AI_DEV_TEAM_WORKERS", "kept"),
            ("VR_TEAM_OVERRIDES", "/inherited/overrides.md"),
            ("VR_TEAM_OVERRIDES_X", "kept"),
            ("AI_DEV_TEAM_NATIVE", "1"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        assert_eq!(
            internal_vars(vars.into_iter()),
            [
                OsString::from("VR_IDE_LOG"),
                OsString::from("VR_IDE_"),
                OsString::from("AI_DEV_TEAM_WORKER"),
                OsString::from("VR_TEAM_OVERRIDES"),
                OsString::from("AI_DEV_TEAM_NATIVE")
            ]
        );
    }
}
