//! One connect attempt of a saved connection, off the UI thread: the askpass server, the
//! headless master, its login, the helper and the first folder. The registry
//! ([`super::registry`]) runs [`run`] on a worker thread, answers the master's questions on the
//! UI thread and turns the worker's messages into connection states.
//!
//! Every blocking step goes through [`Backend`], so the machine runs on a fake one in tests.
//! Every way out of [`run`] after the master started ends it before the last message is sent:
//! no master outlives a failed, stopped or test attempt.

use std::ffi::OsString;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Weak};
use std::time::Duration;

use vr_remote::builds::HelperOptions;
use vr_remote::error::{ConnectError, Step};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;
use vr_remote::ssh::argv::{SshEndpoint, clean_path, find_ssh};
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::{self, ConnectOptions};
use vr_remote::ssh::master::{self, Master, MasterError, MasterExit, MasterSpec, SshNamesError};

use super::askpass::{
    self, AskpassServer, ExeProblem, ExeRefused, GHost, PromptClass, Replier, Token,
};
use super::model::{ConnId, Fail, Rejected, SavedConnection, Secret};
use crate::i18n::{self, Lang};
use crate::remote::connect::{Link, PlanRequest};

/// Longest Details text of a failure, in bytes.
pub const DETAILS_MAX: usize = 512;
/// ssh's `ConnectTimeout` for the master.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the master may take to log in: covers the host key question (120 s), an unlock of
/// the keyring (30 s) and typing a secret.
pub const UP_DEADLINE: Duration = Duration::from_secs(300);
/// The folder of the per-connection lock files, under vr-ide's state folder.
pub const LOCK_DIR: &str = "ssh-locks";

/// The answer channel of one question: each method answers once.
pub trait Reply: Send {
    fn secret(self: Box<Self>, secret: Secret) -> io::Result<()>;
    fn confirm(self: Box<Self>) -> io::Result<()>;
    fn refuse(self: Box<Self>) -> io::Result<()>;
}

impl Reply for Replier {
    fn secret(self: Box<Self>, secret: Secret) -> io::Result<()> {
        Replier::secret(*self, secret)
    }

    fn confirm(self: Box<Self>) -> io::Result<()> {
        Replier::confirm(*self)
    }

    fn refuse(self: Box<Self>) -> io::Result<()> {
        Replier::refuse(*self)
    }
}

/// One question of the master of attempt `attempt`, classified against the attempt's entry and
/// ssh's names for it ([`askpass::classify`]).
pub struct Question {
    pub attempt: u64,
    pub class: PromptClass,
    pub reply: Box<dyn Reply>,
}

impl std::fmt::Debug for Question {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Question")
            .field("attempt", &self.attempt)
            .field("class", &self.class)
            .finish_non_exhaustive()
    }
}

/// The askpass side of one attempt. Dropping it stops listening and removes its socket.
pub trait Questions: Send {
    /// The variables the master gets to reach this server with `exe` as its askpass program.
    fn master_env(&self, exe: &Path) -> Vec<(OsString, OsString)>;
    /// Admits the askpass children of master `pid` for `attempt`; their prompts are classified
    /// against `entry` (the one the master was started for) and `names`, ssh's own names for
    /// it from the master's config read.
    fn register(&mut self, pid: i32, attempt: u64, entry: &SavedConnection, names: &GHost);
    /// The questions that arrived since the last call.
    fn poll(&mut self) -> Vec<Question>;
}

/// The real askpass side: vr-ide's askpass server with a fresh token.
pub struct AskpassQuestions {
    server: AskpassServer,
    token: Token,
}

impl AskpassQuestions {
    pub fn start(cm_dir: &Path) -> io::Result<AskpassQuestions> {
        Ok(AskpassQuestions {
            server: AskpassServer::start(cm_dir)?,
            token: Token::random()?,
        })
    }
}

impl Questions for AskpassQuestions {
    fn master_env(&self, exe: &Path) -> Vec<(OsString, OsString)> {
        self.server.master_env(exe, &self.token)
    }

    fn register(&mut self, pid: i32, attempt: u64, entry: &SavedConnection, names: &GHost) {
        self.server
            .register(&self.token, pid, attempt, entry, names);
    }

    fn poll(&mut self) -> Vec<Question> {
        self.server
            .poll()
            .into_iter()
            .map(|p| Question {
                attempt: p.attempt,
                class: p.class,
                reply: Box::new(p.reply),
            })
            .collect()
    }
}

/// Reads ssh's own lines of a running master so far, up to the call
/// ([`vr_remote::ssh::master::OwnLines`]): never its stderr, where a jump host's banner lands.
pub type OwnLinesNow = Arc<dyn Fn() -> Vec<u8> + Send + Sync>;

/// A started headless master.
pub trait MasterHandle: Send {
    fn pid(&self) -> i32;
    /// The user, host name, host key alias and port ssh resolved for the target in the
    /// master's one config read.
    fn names(&self) -> Result<GHost, SshNamesError>;
    /// The config keeps host keys: its first `userknownhostsfile` is not `/dev/null`.
    fn keeps_host_keys(&self) -> bool;
    /// Waits for the login (see [`Master::wait_up`]).
    fn wait_up(
        &self,
        link: &Link,
        deadline: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), MasterExit>;
    /// The master is gone.
    fn exited(&self) -> bool;
    /// What the master printed (its stderr, then ssh's own lines), for Details; call once it is
    /// gone.
    fn stderr_tail(&self) -> Vec<u8>;
    /// Reads ssh's own lines of the master so far while it runs. The default reads nothing; only
    /// test fakes keep it.
    fn own_lines_now(&self) -> OwnLinesNow {
        Arc::new(Vec::new)
    }
    /// Ends the master in order and removes its socket folder.
    fn end(self: Box<Self>, link: &Link);
}

impl MasterHandle for Master {
    fn pid(&self) -> i32 {
        Master::pid(self)
    }

    fn names(&self) -> Result<GHost, SshNamesError> {
        self.config().names.clone()
    }

    fn keeps_host_keys(&self) -> bool {
        self.config()
            .known_hosts
            .first()
            .is_some_and(|p| p != Path::new("/dev/null"))
    }

    fn wait_up(
        &self,
        link: &Link,
        deadline: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), MasterExit> {
        Master::wait_up(self, &link.cm, &link.ep, deadline, cancel)
    }

    fn exited(&self) -> bool {
        Master::exited(self).is_some()
    }

    fn stderr_tail(&self) -> Vec<u8> {
        Master::stderr_tail(self)
    }

    fn own_lines_now(&self) -> OwnLinesNow {
        let now = Master::own_lines_now(self);
        Arc::new(move || now.read())
    }

    fn end(self: Box<Self>, link: &Link) {
        let _ = Master::end(*self, &link.ep, &link.cm);
    }
}

/// The blocking work of an attempt; every method runs on the attempt's worker thread.
pub trait Backend: Send + Sync {
    /// The program ssh runs for askpass (see [`askpass::askpass_exe`]).
    fn askpass_exe(&self) -> io::Result<PathBuf>;
    /// Finds ssh and makes the connection's own control socket folder. Runs no `ssh -G`: the
    /// master's start reads the config once.
    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError>;
    /// The askpass server of one attempt, listening in the control socket folder.
    fn questions(&self, cm_dir: &Path) -> io::Result<Box<dyn Questions>>;
    fn spawn_master(
        &self,
        link: &Link,
        spec: &MasterSpec,
        cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError>;
    /// Probe, helper lookup, upload and start over the master.
    fn start_helper(
        &self,
        link: &Link,
        opts: ConnectOptions,
        steps: Sender<Step>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError>;
    /// The server folder `folder` as the place's first folder, resolved by the server.
    fn open_root(&self, remote: &Remote, folder: &Path) -> Result<PathBuf, String>;
    /// [`Backend::open_root`] on `fs`, the place's own file system: the helper's answers for
    /// that folder go through `fs` only once it opened it there.
    fn open_root_in(&self, fs: &RemoteFs, folder: &Path) -> Result<PathBuf, String> {
        self.open_root(fs.remote(), folder)
    }
}

/// The real backend: vr-remote's headless master and helper start.
#[derive(Debug, Default, Clone, Copy)]
pub struct MasterBackend;

impl Backend for MasterBackend {
    fn askpass_exe(&self) -> io::Result<PathBuf> {
        askpass::askpass_exe()
    }

    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        let ssh = find_ssh(&req.path_env).ok_or(ConnectError::NoSsh)?;
        let ep = SshEndpoint::new(
            ssh,
            req.words.clone(),
            clean_path(&req.path_env),
            req.env_remove.clone(),
            req.state_dir.clone(),
        );
        let cm = ControlMaster::plan_owned(&req.state_dir, req.runtime_dir.as_deref())?;
        Ok(Link { ep, cm })
    }

    fn questions(&self, cm_dir: &Path) -> io::Result<Box<dyn Questions>> {
        Ok(Box::new(AskpassQuestions::start(cm_dir)?))
    }

    fn spawn_master(
        &self,
        link: &Link,
        spec: &MasterSpec,
        cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        let m = master::spawn_master(&link.ep, &link.cm, spec, cancel)?;
        Ok(Box::new(m))
    }

    fn start_helper(
        &self,
        link: &Link,
        opts: ConnectOptions,
        steps: Sender<Step>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        install::connect(&link.ep, &link.cm, opts, steps, cancel)
    }

    fn open_root(&self, remote: &Remote, folder: &Path) -> Result<PathBuf, String> {
        (RemoteFs::new(remote.clone()).open_root(folder)).map_err(|e| e.to_string())
    }

    /// Opens the folder in `fs` itself, so the place's reads, watches and saves under it pass
    /// the file system's root check (AC-7).
    fn open_root_in(&self, fs: &RemoteFs, folder: &Path) -> Result<PathBuf, String> {
        fs.open_root(folder).map_err(|e| e.to_string())
    }
}

/// The helper options of the settings: `remote.install_dir` and `remote.helper_download`, the
/// helper beside this binary or in the user's cache. Root logins are allowed (the form warns).
pub fn connect_options(install_dir: &str, download: bool) -> Result<ConnectOptions, ConnectError> {
    let source = crate::remote::connect::HelperSource::from_env(download);
    let mut opts = ConnectOptions::new(
        vr_remote::ssh::scripts::InstallDir::parse(install_dir)?,
        HelperOptions {
            exe_dir: source.exe_dir,
            cache_dir: source.cache_dir,
            download: source.download,
        },
    );
    opts.allow_root = true;
    Ok(opts)
}

/// What one worker run needs.
pub struct Job {
    pub attempt: u64,
    pub req: PlanRequest,
    pub auth: master::MasterAuth,
    /// `None`: a connection test, which ends at the login.
    pub opts: Option<ConnectOptions>,
    /// The saved start folder; `None`: the server home.
    pub folder: Option<PathBuf>,
}

/// A connection that came up, for the registry to turn into a place.
pub struct Reached {
    pub master: Box<dyn MasterHandle>,
    pub link: Link,
    pub remote: Remote,
    /// The place's file system, with `folder` open in it.
    pub server: RemoteFs,
    /// The first folder as the server resolved it.
    pub folder: PathBuf,
}

/// Why a worker run ended without a connection.
#[derive(Debug)]
pub enum Ended {
    /// The askpass program was refused.
    Exe(io::Error),
    Plan(ConnectError),
    Askpass(io::Error),
    Master(MasterError),
    /// ssh's config read gave no usable names for the target: no prompt could be matched.
    Names(SshNamesError),
    /// The master ended before it was up; `tail` is its last stderr bytes.
    Exit {
        exit: MasterExit,
        tail: Vec<u8>,
    },
    Helper(ConnectError),
    /// The first folder could not be opened (the server's sanitized text).
    Folder(String),
}

/// What the worker tells the registry, in order. `Connected`, `Tested`, `Failed` and `Stopped`
/// are last; the master is ended before any of them but `Connected`.
pub enum Msg {
    /// The connection's control socket folder exists.
    Planned {
        cm_dir: PathBuf,
    },
    /// The askpass server listens; it is the registry's from now on.
    Questions(Box<dyn Questions>),
    /// The master runs; `names` are ssh's own names for the target from its config read;
    /// `own_lines` reads ssh's own lines so far.
    Spawned {
        pid: i32,
        keeps_host_keys: bool,
        names: GHost,
        own_lines: OwnLinesNow,
    },
    /// The login succeeded.
    Up,
    Connected(Box<Reached>),
    Tested,
    Failed(Ended),
    Stopped,
}

impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Msg::Planned { .. } => f.write_str("Planned"),
            Msg::Questions(_) => f.write_str("Questions"),
            Msg::Spawned { pid, .. } => write!(f, "Spawned({pid})"),
            Msg::Up => f.write_str("Up"),
            Msg::Connected(_) => f.write_str("Connected"),
            Msg::Tested => f.write_str("Tested"),
            Msg::Failed(e) => write!(f, "Failed({e:?})"),
            Msg::Stopped => f.write_str("Stopped"),
        }
    }
}

/// One attempt from the plan to the first folder (or to the login for a test). Every exit
/// after the master started ends it first; a `cancel` seen anywhere ends as `Stopped`.
pub fn run(
    backend: &dyn Backend,
    job: Job,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Msg>,
    steps: Sender<Step>,
) {
    let send = |m: Msg| {
        let _ = tx.send(m);
    };
    let stopped = || cancel.load(Ordering::SeqCst);
    if stopped() {
        return send(Msg::Stopped);
    }
    let exe = match backend.askpass_exe() {
        Ok(exe) => exe,
        Err(e) => return send(Msg::Failed(Ended::Exe(e))),
    };
    let link = match backend.plan(&job.req) {
        Ok(link) => link,
        Err(e) => return send(Msg::Failed(Ended::Plan(e))),
    };
    let Some(cm_dir) = link
        .cm
        .socket()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
    else {
        return send(Msg::Failed(Ended::Askpass(io::Error::other(
            "no control socket folder",
        ))));
    };
    send(Msg::Planned {
        cm_dir: cm_dir.clone(),
    });
    let questions = match backend.questions(&cm_dir) {
        Ok(q) => q,
        Err(e) => return send(Msg::Failed(Ended::Askpass(e))),
    };
    let spec = MasterSpec {
        auth: job.auth,
        connect_timeout: CONNECT_TIMEOUT,
        env: questions.master_env(&exe),
    };
    send(Msg::Questions(questions));
    let master = match backend.spawn_master(&link, &spec, cancel) {
        Ok(m) => m,
        Err(_) if stopped() => return send(Msg::Stopped),
        Err(MasterError::Cancelled) => return send(Msg::Stopped),
        Err(e) => return send(Msg::Failed(Ended::Master(e))),
    };
    // Without ssh's own names no prompt can be matched: end here rather than let every prompt
    // be closed unanswered and read as a rejected login.
    let names = match master.names() {
        Ok(names) => names,
        Err(e) => {
            master.end(&link);
            return send(if stopped() {
                Msg::Stopped
            } else {
                Msg::Failed(Ended::Names(e))
            });
        }
    };
    send(Msg::Spawned {
        pid: master.pid(),
        keeps_host_keys: master.keeps_host_keys(),
        names,
        own_lines: master.own_lines_now(),
    });
    if let Err(exit) = master.wait_up(&link, UP_DEADLINE, cancel) {
        // A stop makes wait_up give up with `Other(None)`: read the flag before the result.
        if stopped() {
            master.end(&link);
            return send(Msg::Stopped);
        }
        let tail = if master.exited() {
            master.stderr_tail()
        } else {
            Vec::new()
        };
        master.end(&link);
        return send(Msg::Failed(Ended::Exit { exit, tail }));
    }
    if stopped() {
        master.end(&link);
        return send(Msg::Stopped);
    }
    send(Msg::Up);
    let Some(opts) = job.opts else {
        master.end(&link);
        return send(Msg::Tested);
    };
    let remote = match backend.start_helper(&link, opts, steps, cancel.clone()) {
        Ok(r) => r,
        Err(e) => {
            master.end(&link);
            return send(if stopped() {
                Msg::Stopped
            } else {
                Msg::Failed(Ended::Helper(e))
            });
        }
    };
    let folder = job.folder.unwrap_or_else(|| remote.info().home.clone());
    let server = RemoteFs::new(remote.clone());
    let folder = match backend.open_root_in(&server, &folder) {
        Ok(f) => f,
        Err(why) => {
            remote.shutdown(true);
            master.end(&link);
            return send(Msg::Failed(Ended::Folder(why)));
        }
    };
    if stopped() {
        remote.shutdown(true);
        master.end(&link);
        return send(Msg::Stopped);
    }
    send(Msg::Connected(Box::new(Reached {
        master,
        link,
        remote,
        server,
        folder,
    })));
}

/// The lock that keeps one saved connection in one vr-ide window at a time: an exclusive
/// `flock` on `<state>/ssh-locks/<id>`, released when dropped.
#[derive(Debug)]
pub struct IdLock {
    fd: OwnedFd,
    /// Dropped with the lock's fields, so only after the unlock in [`Drop`]: a [`Weak`] of it
    /// ([`IdLock::held_mark`]) is alive exactly while this window may still hold the lock.
    held: Arc<()>,
}

impl IdLock {
    /// A handle that tells whether this lock is still held: it upgrades until the lock was let
    /// go (its strong count is 0 only after the unlock).
    pub fn held_mark(&self) -> Weak<()> {
        Arc::downgrade(&self.held)
    }
}

impl Drop for IdLock {
    /// Unlocks before the fd closes. A child another thread of vr-ide forked holds a copy of
    /// every fd until its exec; the lock belongs to the open file, so closing only our copy would
    /// leave it held by that child, and a connect of the id in that moment would be refused.
    fn drop(&mut self) {
        // place: local-state (the unlock of the connection's lock file)
        let _ = rustix::fs::flock(&self.fd, rustix::fs::FlockOperation::Unlock);
    }
}

/// Takes the lock of `id`; `Ok(None)`: another window holds it. The lock folder must be our own
/// and private, the lock file is never followed through a link.
pub fn lock_id(state: &Path, id: &ConnId) -> io::Result<Option<IdLock>> {
    // place: local-state (the lock file's open and lock flags)
    use rustix::fs::{FlockOperation, Mode, OFlags};
    use std::os::unix::fs::MetadataExt;
    let dir = state.join(LOCK_DIR);
    // place: local-state (vr-ide's lock folder under its state folder)
    match rustix::fs::mkdir(&dir, Mode::RWXU) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(e) => return Err(e.into()),
    }
    // place: local-state (the lock folder's owner and mode)
    let meta = std::fs::symlink_metadata(&dir)?;
    let uid = rustix::process::getuid().as_raw();
    // place: local-state (the lock folder is a private folder of ours)
    if !meta.file_type().is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the ssh lock folder is not private to this account",
        ));
    }
    let flags = OFlags::CREATE | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    // place: local-state (the connection's lock file in the lock folder)
    let fd = rustix::fs::open(dir.join(id.to_string()), flags, Mode::RUSR | Mode::WUSR)?;
    // place: local-state (the lock on that file)
    match rustix::fs::flock(&fd, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(IdLock {
            fd,
            held: Arc::new(()),
        })),
        Err(rustix::io::Errno::WOULDBLOCK) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Removes an attempt's control socket folder once its master and askpass server are gone; a
/// folder that still holds anything stays.
pub fn remove_cm_dir(cm_dir: &Path) {
    // place: local-state (the attempt's own empty control socket folder)
    let _ = std::fs::remove_dir(cm_dir);
}

/// ssh output for Details: one line, control characters made visible, at most
/// [`DETAILS_MAX`] bytes (its end, cut on a character boundary). `None` when nothing is left.
pub fn details(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw).replace(['\r', '\n', '\t'], " ");
    let clean = crate::ui::safe_text::sanitize(&text);
    let clean = clean.trim();
    if clean.is_empty() {
        return None;
    }
    let mut from = clean.len().saturating_sub(DETAILS_MAX);
    while !clean.is_char_boundary(from) {
        from += 1;
    }
    Some(clean[from..].trim_start().to_string())
}

/// `ssh-keygen -R` edits only `~/.ssh/known_hosts`: `false` when ssh's own lines say that the key
/// it refused is in another file, where that command would remove a key that was not refused.
pub fn in_plain_known_hosts(own: &[u8]) -> bool {
    master::changed_key_file(own).is_none_or(|file| {
        crate::session::home_dir().is_some_and(|home| file == home.join(".ssh/known_hosts"))
    })
}

/// ssh stores a key under the HostKeyAlias as set, whatever the port, else under the host name,
/// as `[host]:port` when the port is not 22. Empty without `names` or when the name fails the
/// target's host rules: a command for another name may remove a valid key.
pub fn changed_key_hint(names: Option<&GHost>) -> String {
    let valid = |h: &str| crate::ssh::host_name_ok(h) || crate::ssh::v6_ok(h);
    let (host, port) = match names.map(|n| (n.host_key_alias.as_deref(), n)) {
        Some((Some(alias), _)) if valid(alias) => return format!("ssh-keygen -R {alias}"),
        Some((None, n)) if valid(&n.hostname) => (n.hostname.as_str(), n.port),
        _ => return String::new(),
    };
    if port == 22 {
        format!("ssh-keygen -R {host}")
    } else {
        format!("ssh-keygen -R '[{host}]:{port}'")
    }
}

/// The Details text of a refused askpass program: the problem in the language in use, with the
/// path sanitized. A binary that is gone (replaced by an update) asks for a restart.
pub fn exe_refusal(lang: Lang, e: &io::Error) -> String {
    let refused = e
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ExeRefused>());
    let Some(r) = refused else {
        return i18n::t(lang, "ssh_attempt.restart").to_string();
    };
    let path = crate::ui::safe_text::sanitize(&shell_quote(&r.path.display().to_string()));
    let args: [(&str, &dyn std::fmt::Display); 1] = [("path", &path)];
    match r.problem {
        ExeProblem::NotAFile => i18n::tf(lang, "ssh_attempt.exe_not_file", &args),
        ExeProblem::NotAFolder => i18n::tf(lang, "ssh_attempt.exe_not_folder", &args),
        ExeProblem::OtherOwner => i18n::tf(lang, "ssh_attempt.exe_other_owner", &args),
        ExeProblem::GroupWritable => i18n::tf(lang, "ssh_attempt.exe_group_writable", &args),
        ExeProblem::OtherWritable => i18n::tf(lang, "ssh_attempt.exe_other_writable", &args),
    }
}

/// `text` as one shell word in single quotes.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// A translated message as Details: one sanitized line of at most [`DETAILS_MAX`] bytes.
pub fn text_details(text: &str) -> Option<String> {
    details(text.as_bytes())
}

/// [`Fail::HelperFailed`] with vr-ide's own `text` as its detail.
pub fn helper_failed(text: &str) -> Fail {
    Fail::HelperFailed {
        detail: text_details(text),
    }
}

/// The detail of a config read without usable names: the `ssh -G` key only, never the value ssh
/// printed.
fn names_text(lang: Lang, e: &SshNamesError) -> String {
    let (SshNamesError::Missing(key) | SshNamesError::Malformed(key)) = e;
    i18n::tf(lang, "ssh_attempt.names", &[("key", key)])
}

/// The failure of a worker run that ended in `ended`, before any question changed it.
/// `rejected`: which answer ssh rejected on an authentication failure; `names`: ssh's names
/// for the target once the master read its config. vr-ide's own texts go in the failure's
/// detail, ssh's output in the second value.
pub fn fail_of(
    lang: Lang,
    ended: &Ended,
    rejected: Rejected,
    names: Option<&GHost>,
) -> (Fail, Option<String>) {
    use ConnectError as C;
    let no_detail = Fail::HelperFailed { detail: None };
    match ended {
        Ended::Exe(e) => (helper_failed(&exe_refusal(lang, e)), None),
        Ended::Plan(C::NoSsh) => (Fail::SshTooOld { version: None }, None),
        Ended::Plan(e) => (
            helper_failed(&crate::remote::connect::error_text(lang, e)),
            None,
        ),
        Ended::Askpass(_) => (
            helper_failed(i18n::t(lang, "ssh_attempt.askpass_failed")),
            None,
        ),
        Ended::Names(e) => (helper_failed(&names_text(lang, e)), None),
        Ended::Master(e) => match e {
            MasterError::NoSsh => (Fail::SshTooOld { version: None }, None),
            MasterError::TooOld { version } => (
                Fail::SshTooOld {
                    version: version.as_deref().and_then(text_details),
                },
                None,
            ),
            MasterError::Config { tail, .. } => (Fail::Unreachable, details(tail.as_bytes())),
            MasterError::NotOwned | MasterError::BadWord(_) => (Fail::InvalidEntry, None),
            MasterError::Running | MasterError::Spawn | MasterError::Cancelled => (no_detail, None),
        },
        Ended::Exit { exit, tail } => {
            let d = details(tail);
            match exit {
                MasterExit::HostKeyChanged => (
                    Fail::HostKeyChanged {
                        hint: changed_key_hint(names),
                    },
                    d,
                ),
                MasterExit::HostKeyDnsMismatch => (Fail::HostKeyDnsMismatch, d),
                MasterExit::HostKeyFailed => (Fail::HostKeyUnknown, d),
                MasterExit::AuthFailed => (Fail::Rejected(rejected), d),
                MasterExit::Refused | MasterExit::Timeout | MasterExit::Other(_) => {
                    (Fail::Unreachable, d)
                }
                MasterExit::ForkedAway => (no_detail, d),
            }
        }
        Ended::Helper(e) => {
            let text = crate::remote::connect::error_text(lang, e);
            match e {
                C::Unsupported { .. }
                | C::NoHelperBuild
                | C::NoExec { .. }
                | C::Proto { .. }
                | C::Protocol(_) => (
                    Fail::ServerNotSupported {
                        detail: text_details(&text),
                    },
                    None,
                ),
                // "ssh said:" shows only ssh's own words: its stderr tail, never vr-ide's text.
                C::Ssh { tail, .. } => (Fail::Offline, details(tail.as_bytes())),
                C::MasterGone | C::Timeout(_) => (Fail::Offline, None),
                _ => (helper_failed(&text), None),
            }
        }
        Ended::Folder(why) => (helper_failed(why), None),
    }
}

#[cfg(test)]
#[path = "attempt_tests.rs"]
mod tests;
