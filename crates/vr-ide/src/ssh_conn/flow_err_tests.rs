//! Flows F5 (Host key unknown), F6 (Host key changed), F7 (Auth failed), F8 (Drop / reconnect /
//! offline), F16 (Refusals), F17 (Limits and other errors) and F18 (Reload and quit) of the UI
//! spec, through the explorer's requests and the whole window pass, on a fake attempt backend
//! (fake masters, fake askpass questions) whose helper is an in-process server, an in-memory
//! keyring and a real store file in a private state folder. A drop runs the place's own
//! supervisor and the connection's own restarter; only the master and the helper launch are fake.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_remote::error::{ConnectError, Step};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, LinkState, Remote};
use vr_remote::ssh::argv::SshEndpoint;
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::master::{MasterError, MasterExit, MasterSpec, SshNamesError};
use vr_remote::supervisor::{
    Attempt as Launch, Clock, Connector, RestartFn, Stop, Supervisor, restart_reason,
};
use vr_remote::testkit::{self, ServerHandle};
use vr_term::TermStatus;

use crate::app::App;
use crate::commands::CmdArgs;
use crate::commands::dialog::DialogAction;
use crate::commands::explorer_ssh::{self, SshRequest, SshRowKind};
use crate::commands::ssh_dialogs::{self, Note};
use crate::commands::terminal as term;
use crate::places::PlaceId;
use crate::reload::{self, Launcher, Mode, Plan};
use crate::remote::connect::{Link, PlanRequest};
use crate::session;
use crate::ssh_conn::askpass::{GHost, PromptClass};
use crate::ssh_conn::attempt::{self, Backend, MasterHandle, Question, Questions, Reply};
use crate::ssh_conn::connector::Connectors;
use crate::ssh_conn::model::{
    AuthKind, Busy, ConnId, ConnState, Fail, Rejected, SavedConnection, Secret, SecretKind,
    SecretStore, SshAction, StoreError, StoreKind, StoredSecret,
};
use crate::ssh_conn::secret_store::{self, MemOp, MemoryStore};
use crate::ssh_conn::store::{AuthChoice, Draft, Store};
use crate::ui::dialog::{DialogWidget, Outcome};

const WAIT: Duration = Duration::from_secs(30);

type Inbox = Arc<Mutex<Vec<Question>>>;

/// The connection's own restart closure (its `Restarter`), shared by the connectors that run it.
type SharedRestart = Arc<Mutex<Box<RestartFn>>>;

/// Shared by the test and every fake of one window.
struct Rig {
    log: Mutex<Vec<String>>,
    plans: AtomicUsize,
    spawns: AtomicUsize,
    next_pid: AtomicI32,
    /// The askpass inbox of the newest attempt or restart.
    inbox: Mutex<Option<Inbox>>,
    /// Attempts and restarts registered with their master, in order.
    attempts: Mutex<Vec<u64>>,
    /// The master's login waits while set (a question is asked meanwhile).
    hold: AtomicBool,
    /// How the next logins end (default: up once `hold` is clear).
    waits: Mutex<VecDeque<Result<(), MasterExit>>>,
    /// The next master spawn fails with this.
    spawn_error: Mutex<Option<MasterError>>,
    /// The next helper start fails with this.
    helper_error: Mutex<Option<ConnectError>>,
    /// What a master that ended before its login wrote on stderr.
    tail: Mutex<Vec<u8>>,
    /// Every helper started by a connect, with its server's handle.
    helpers: Mutex<Vec<(Remote, ServerHandle)>>,
    /// The place file systems the connects opened their folder in.
    fs: Mutex<Vec<RemoteFs>>,
    /// The connection's master is gone: a reconnect starts it again (its restarter).
    gone: AtomicBool,
    /// Masters started by a restart.
    restarts: AtomicUsize,
    /// Helper launches of the reconnects, and whether they come up.
    launches: AtomicUsize,
    launch_ok: AtomicBool,
    relaunched: Mutex<Vec<(Remote, ServerHandle)>>,
    /// ssh's names when its config changes them (default: those of the words ssh got).
    names: Mutex<Option<GHost>>,
    /// ssh's own lines of the newest master.
    own: Mutex<Vec<u8>>,
    /// The restart closure of the newest connection that came up.
    restart: Mutex<Option<SharedRestart>>,
    /// Waits a [`GateClock`] may end.
    permits: Mutex<usize>,
    install: tempfile::TempDir,
}

impl Rig {
    fn push(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }

    fn count(&self, prefix: &str) -> usize {
        let log = self.log.lock().unwrap();
        log.iter().filter(|l| l.starts_with(prefix)).count()
    }

    fn has(&self, prefix: &str) -> bool {
        self.count(prefix) > 0
    }

    /// Asks question `class` of the newest attempt or restart as its master would.
    fn ask(self: &Arc<Self>, class: PromptClass, tag: &str) {
        let attempt = *self.attempts.lock().unwrap().last().expect("an attempt");
        let inbox = self
            .inbox
            .lock()
            .unwrap()
            .clone()
            .expect("an askpass server");
        inbox.lock().unwrap().push(Question {
            attempt,
            reply: Box::new(FakeReply {
                rig: self.clone(),
                tag: tag.into(),
                host_key: matches!(class, PromptClass::HostKey { .. }),
            }),
            class,
        });
    }

    fn end_next(&self, how: Result<(), MasterExit>) {
        self.waits.lock().unwrap().push_back(how);
    }

    fn helper(&self, n: usize) -> Remote {
        self.helpers.lock().unwrap()[n].0.clone()
    }

    fn permit(&self) {
        *self.permits.lock().unwrap() += 1;
    }
}

struct FakeReply {
    rig: Arc<Rig>,
    tag: String,
    /// A host-key question: ssh exits with `HostKeyFailed` at once when it is refused.
    host_key: bool,
}

impl Reply for FakeReply {
    fn secret(self: Box<Self>, _secret: Secret) -> io::Result<()> {
        self.rig.push(format!("secret:{}", self.tag));
        Ok(())
    }

    fn confirm(self: Box<Self>) -> io::Result<()> {
        self.rig.push(format!("confirm:{}", self.tag));
        Ok(())
    }

    fn refuse(self: Box<Self>) -> io::Result<()> {
        self.rig.push(format!("refuse:{}", self.tag));
        if self.host_key {
            self.rig.end_next(Err(MasterExit::HostKeyFailed));
        }
        Ok(())
    }
}

struct FakeQuestions {
    rig: Arc<Rig>,
    inbox: Inbox,
}

impl Questions for FakeQuestions {
    fn master_env(&self, _exe: &Path) -> Vec<(OsString, OsString)> {
        Vec::new()
    }

    fn register(&mut self, pid: i32, attempt: u64, _entry: &SavedConnection, _names: &GHost) {
        self.rig.push(format!("register:{pid}"));
        self.rig.attempts.lock().unwrap().push(attempt);
    }

    fn poll(&mut self) -> Vec<Question> {
        std::mem::take(&mut *self.inbox.lock().unwrap())
    }
}

struct FakeMaster {
    rig: Arc<Rig>,
    pid: i32,
    /// The words ssh got: `[-p <port>] [user@]host`.
    words: Vec<String>,
    /// Its login ended without coming up.
    failed: AtomicBool,
}

impl FakeMaster {
    fn new(rig: &Arc<Rig>, link: &Link) -> FakeMaster {
        let words = link.ep.target.iter();
        FakeMaster {
            rig: rig.clone(),
            pid: rig.next_pid.fetch_add(1, Ordering::SeqCst),
            words: words.map(|w| w.to_str().unwrap().to_string()).collect(),
            failed: AtomicBool::new(false),
        }
    }

    /// Waits for the login as the rig scripts it: the next scripted end, else up once `hold`
    /// is clear; a cancel or the test's bound ends it.
    fn login(&self, cancelled: &dyn Fn() -> bool) -> Result<(), MasterExit> {
        let end = Instant::now() + WAIT;
        loop {
            if cancelled() || Instant::now() > end {
                self.failed.store(true, Ordering::SeqCst);
                return Err(MasterExit::Other(None));
            }
            if let Some(r) = self.rig.waits.lock().unwrap().pop_front() {
                if r.is_err() {
                    self.failed.store(true, Ordering::SeqCst);
                    self.rig.push(format!("exit:{}", self.pid));
                }
                return r;
            }
            if !self.rig.hold.load(Ordering::SeqCst) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl MasterHandle for FakeMaster {
    fn pid(&self) -> i32 {
        self.pid
    }

    /// As `ssh -G` answers for the words it got, unless the rig has other names.
    fn names(&self) -> Result<GHost, SshNamesError> {
        if let Some(names) = self.rig.names.lock().unwrap().clone() {
            return Ok(names);
        }
        let port = self.words.iter().skip_while(|w| *w != "-p").nth(1);
        let (user, host) = (self.words.last().unwrap().split_once('@')).expect("a user");
        Ok(GHost {
            user: user.into(),
            hostname: host.into(),
            host_key_alias: None,
            port: port.map_or(22, |p| p.parse().unwrap()),
        })
    }

    fn own_lines_now(&self) -> attempt::OwnLinesNow {
        let rig = self.rig.clone();
        Arc::new(move || rig.own.lock().unwrap().clone())
    }

    fn keeps_host_keys(&self) -> bool {
        true
    }

    fn wait_up(
        &self,
        _link: &Link,
        _deadline: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), MasterExit> {
        self.login(&|| cancel.load(Ordering::SeqCst))
    }

    fn exited(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }

    fn stderr_tail(&self) -> Vec<u8> {
        self.rig.tail.lock().unwrap().clone()
    }

    /// Records the end and whether the connect's helper had ended by then, then removes the
    /// socket folder as a real master's end does.
    fn end(self: Box<Self>, link: &Link) {
        let helper = (self.rig.helpers.lock().unwrap().first()).map(|(r, _)| r.state());
        let closed = helper.is_none_or(|s| s == LinkState::Closed);
        self.rig.push(format!("end:{}", self.pid));
        self.rig.push(format!("ended-after-helper:{closed}"));
        if let Some(dir) = link.cm.socket().and_then(Path::parent) {
            attempt::remove_cm_dir(dir);
        }
    }
}

struct FakeBackend(Arc<Rig>);

impl Backend for FakeBackend {
    fn askpass_exe(&self) -> io::Result<PathBuf> {
        Ok(PathBuf::from("/usr/bin/vr-ide"))
    }

    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        self.0.plans.fetch_add(1, Ordering::SeqCst);
        let cm = ControlMaster::plan_owned(&req.state_dir, None)?;
        Ok(Link {
            ep: SshEndpoint::new(
                PathBuf::from("/usr/bin/ssh"),
                req.words.clone(),
                req.path_env.clone(),
                Vec::new(),
                req.state_dir.clone(),
            ),
            cm,
        })
    }

    fn questions(&self, _cm_dir: &Path) -> io::Result<Box<dyn Questions>> {
        let inbox: Inbox = Arc::default();
        *self.0.inbox.lock().unwrap() = Some(inbox.clone());
        Ok(Box::new(FakeQuestions {
            rig: self.0.clone(),
            inbox,
        }))
    }

    fn spawn_master(
        &self,
        link: &Link,
        _spec: &MasterSpec,
        _cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        if let Some(e) = self.0.spawn_error.lock().unwrap().take() {
            return Err(e);
        }
        self.0.spawns.fetch_add(1, Ordering::SeqCst);
        let m = FakeMaster::new(&self.0, link);
        self.0.push(format!("spawn:{}", m.pid));
        Ok(Box::new(m))
    }

    fn start_helper(
        &self,
        _link: &Link,
        _opts: ConnectOptions,
        _steps: Sender<Step>,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        if let Some(e) = self.0.helper_error.lock().unwrap().take() {
            return Err(e);
        }
        let (r, h) = testkit::remote(self.0.install.path());
        self.0.helpers.lock().unwrap().push((r.clone(), h));
        Ok(r)
    }

    fn open_root(&self, remote: &Remote, folder: &Path) -> Result<PathBuf, String> {
        self.open_root_in(&RemoteFs::new(remote.clone()), folder)
    }

    /// Opens the folder on the helper in the place's file system, as the real backend does,
    /// and keeps that file system for a supervisor the test starts itself.
    fn open_root_in(&self, fs: &RemoteFs, folder: &Path) -> Result<PathBuf, String> {
        self.0.fs.lock().unwrap().push(fs.clone());
        fs.open_root(folder).map_err(|e| e.to_string())
    }
}

/// The reconnect side of a live connection: its master is there unless the rig says it is
/// gone, when the connection's own restarter starts it again; its helper launches come up or
/// fail with an error worth retrying, as the rig says.
struct FlowConnector {
    rig: Arc<Rig>,
    restart: SharedRestart,
}

impl Connector for FlowConnector {
    fn master_alive(&mut self) -> bool {
        !self.rig.gone.load(Ordering::SeqCst)
    }

    fn launch(&mut self, _: bool, _: &Stop) -> Launch {
        self.rig.launches.fetch_add(1, Ordering::SeqCst);
        if !self.rig.launch_ok.load(Ordering::SeqCst) {
            return Launch {
                result: Err(ConnectError::HashMismatch),
                installed: false,
            };
        }
        let (remote, handle) = testkit::remote(self.rig.install.path());
        let result = (remote.session())
            .map(|s| (s, remote.info().clone()))
            .map_err(|_| ConnectError::MasterGone);
        self.rig.relaunched.lock().unwrap().push((remote, handle));
        Launch {
            result,
            installed: false,
        }
    }

    fn restart_master(&mut self, stop: &Stop) -> Result<(), FailReason> {
        let mut restart = self.restart.lock().unwrap();
        let r = (*restart)(stop);
        if r.is_ok() {
            self.rig.gone.store(false, Ordering::SeqCst);
        }
        r
    }
}

/// The connectors the registry builds a live connection's reconnects with.
struct FlowConnectors(Arc<Rig>);

impl Connectors for FlowConnectors {
    fn connector(
        &self,
        _link: &Link,
        _opts: ConnectOptions,
        restart: Box<RestartFn>,
    ) -> Box<dyn Connector> {
        let restart: SharedRestart = Arc::new(Mutex::new(restart));
        *self.0.restart.lock().unwrap() = Some(restart.clone());
        Box::new(FlowConnector {
            rig: self.0.clone(),
            restart,
        })
    }

    /// A restarted master: seen by the restarter (which admits its prompts) before its login,
    /// which ends as the rig scripts it.
    fn start_master(
        &self,
        link: &Link,
        _spec: &MasterSpec,
        stop: &Stop,
        spawned: &mut dyn FnMut(&dyn MasterHandle),
    ) -> Result<Box<dyn MasterHandle>, FailReason> {
        self.0.restarts.fetch_add(1, Ordering::SeqCst);
        let m = FakeMaster::new(&self.0, link);
        self.0.push(format!("restart:{}", m.pid));
        spawned(&m);
        match m.login(&|| stop.is_set()) {
            Ok(()) => Ok(Box::new(m)),
            Err(_) if stop.is_set() => Err(FailReason::Connect(ConnectError::Cancelled)),
            Err(exit) => Err(restart_reason(exit, &m.stderr_tail())),
        }
    }
}

/// Each reconnect wait lasts until the test permits it.
struct GateClock(Arc<Rig>);

impl Clock for GateClock {
    fn wait(&mut self, _: Duration, stop: &Stop) {
        let end = Instant::now() + WAIT;
        while !stop.is_set() && Instant::now() < end {
            let mut p = self.0.permits.lock().unwrap();
            if *p > 0 {
                *p -= 1;
                return;
            }
            drop(p);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// A launcher that looks at the rig when the new vr-ide would start.
struct AtExec {
    rig: Arc<Rig>,
    state: PathBuf,
    id: ConnId,
    /// Masters ended, every master ended after the helper, the lock free.
    seen: Option<(usize, bool, bool)>,
}

impl AtExec {
    fn look(&mut self) {
        let ended = self.rig.count("end:");
        let after = !self.rig.has("ended-after-helper:false");
        let free = attempt::lock_id(&self.state, &self.id).unwrap().is_some();
        self.seen = Some((ended, after, free));
    }
}

impl Launcher for AtExec {
    fn exec(&mut self, _: std::process::Command) -> io::Error {
        self.look();
        io::Error::other("recorded")
    }

    fn spawn(&mut self, _: std::process::Command) -> io::Result<()> {
        self.look();
        Ok(())
    }
}

/// A window with the saved connection `web-prod` (host.example, start folder `project-a` with
/// `a.txt` and `src`) in its store.
struct World {
    app: App,
    rig: Arc<Rig>,
    keyring: Arc<MemoryStore>,
    state: PathBuf,
    base: PathBuf,
    folder: PathBuf,
    id: ConnId,
    _dir: tempfile::TempDir,
}

impl Drop for World {
    fn drop(&mut self) {
        self.rig.hold.store(false, Ordering::SeqCst);
        *self.rig.permits.lock().unwrap() += 100;
        crate::remote::shutdown(&mut self.app);
        term::shutdown(&mut self.app);
    }
}

/// Saves `name` (host.example, user `user`, signing in with `auth`) started in `folder`.
fn save(state: &Path, name: &str, folder: &Path, auth: AuthChoice, key: &str) -> ConnId {
    session::create_private_dir_for_tests(state);
    let d = Draft {
        name: name.into(),
        host: "host.example".into(),
        port: "22".into(),
        user: "user".into(),
        auth,
        identity_file: key.into(),
        start_folder: folder.to_string_lossy().into_owned(),
        ..Draft::default()
    };
    Store::new(state)
        .save(None, &d, Path::new("/home/user"))
        .unwrap()
        .conn
        .id
}

fn new_rig() -> Arc<Rig> {
    Arc::new(Rig {
        log: Mutex::default(),
        plans: AtomicUsize::new(0),
        spawns: AtomicUsize::new(0),
        next_pid: AtomicI32::new(100),
        inbox: Mutex::default(),
        attempts: Mutex::default(),
        hold: AtomicBool::new(false),
        waits: Mutex::default(),
        spawn_error: Mutex::default(),
        helper_error: Mutex::default(),
        tail: Mutex::default(),
        helpers: Mutex::default(),
        fs: Mutex::default(),
        gone: AtomicBool::new(false),
        restarts: AtomicUsize::new(0),
        launches: AtomicUsize::new(0),
        launch_ok: AtomicBool::new(false),
        relaunched: Mutex::default(),
        names: Mutex::default(),
        own: Mutex::default(),
        restart: Mutex::default(),
        permits: Mutex::new(0),
        install: tempfile::tempdir().unwrap(),
    })
}

impl World {
    fn new() -> World {
        World::signing_in(AuthChoice::Default)
    }

    /// [`World::new`] whose `web-prod` signs in with `auth` (a key: `id_example` in the test
    /// folder).
    fn signing_in(auth: AuthChoice) -> World {
        let dir = crate::tmp_tests::short_dir("fe-");
        let base = dir.path().canonicalize().unwrap();
        let state = base.join("state");
        let folder = base.join("project-a");
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        std::fs::write(folder.join("src/b.txt"), "b\n").unwrap();
        let key = base.join("id_example");
        std::fs::write(&key, "key\n").unwrap();
        let key = if auth == AuthChoice::Key {
            key.to_string_lossy().into_owned()
        } else {
            String::new()
        };
        let id = save(&state, "web-prod", &folder, auth, &key);
        let mut app = crate::app_tests::empty_app();
        app.terminal.shell = Some(PathBuf::from("/bin/sh"));
        app.state_dir = Some(state.clone());
        let rig = new_rig();
        let keyring = Arc::new(MemoryStore::new(StoreKind::SecretService));
        let reg = &mut app.ssh.registry;
        reg.set_backend(Arc::new(FakeBackend(rig.clone())));
        reg.set_connectors(Arc::new(FlowConnectors(rig.clone())));
        reg.set_secret_store(keyring.clone());
        session::load_saved_connections(&mut app);
        World {
            app,
            rig,
            keyring,
            state,
            base,
            folder,
            id,
            _dir: dir,
        }
    }

    /// One whole window pass, its place jobs included.
    fn pass(&mut self) {
        self.app.tick(Instant::now());
        self.app.drain_ws_job();
    }

    fn passes(&mut self, n: usize) {
        for _ in 0..n {
            self.pass();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&World) -> bool) {
        let end = Instant::now() + WAIT;
        loop {
            self.pass();
            if done(self) {
                return;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}; state {:?}; notices {:?}; log {:?}",
                self.state(),
                self.notices(),
                self.rig.log.lock().unwrap()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the row menu asks for (explorer_menu: `MenuAction::Ssh`) on `id`, then one pass.
    fn menu_on(&mut self, action: SshAction, id: ConnId) {
        (self.app.explorer.ssh_requests).push(SshRequest::Do(action, id));
        self.pass();
    }

    fn menu(&mut self, action: SshAction) {
        self.menu_on(action, self.id);
    }

    fn state_of(&self, id: ConnId) -> Option<ConnState> {
        (crate::ssh_conn::registry::list(&self.app).iter())
            .find(|v| v.entry.id == id)
            .map(|v| v.state.clone())
    }

    fn state(&self) -> Option<ConnState> {
        self.state_of(self.id)
    }

    fn fail(&self) -> Option<Fail> {
        match self.state() {
            Some(ConnState::Failed { fail, .. }) => Some(fail),
            _ => None,
        }
    }

    fn entry(&self) -> SavedConnection {
        let list = crate::ssh_conn::registry::list(&self.app);
        (list.iter().find(|v| v.entry.id == self.id))
            .map(|v| v.entry.clone())
            .expect("web-prod")
    }

    fn place(&self) -> Option<PlaceId> {
        match self.state() {
            Some(ConnState::Connected { place }) => Some(place),
            _ => None,
        }
    }

    /// Connect from the menu, until the connection is up and the pass after it ran.
    fn connect(&mut self) -> PlaceId {
        self.menu(SshAction::Connect);
        self.until("connected", |w| w.place().is_some());
        self.pass();
        self.place().expect("connected")
    }

    /// The menu's Connect with the master's login held, until its master is registered.
    fn connect_held(&mut self) {
        self.rig.hold.store(true, Ordering::SeqCst);
        let before = self.rig.attempts.lock().unwrap().len();
        self.menu(SshAction::Connect);
        self.until("the master registered", |w| {
            w.rig.attempts.lock().unwrap().len() > before
        });
    }

    /// A master's login ended (as ssh exits), with no pass of the window meanwhile; then the time
    /// its attempt's worker needs to report it, so the next pass sees that end.
    fn until_exit(&self) {
        let end = Instant::now() + WAIT;
        while !self.rig.has("exit:") {
            assert!(
                Instant::now() < end,
                "timed out waiting for the master's exit"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    /// The attempt of `web-prod` ended (no attempt runs any more).
    fn until_ended(&mut self) {
        self.until("the attempt ended", |w| {
            let list = crate::ssh_conn::registry::list(&w.app);
            !list.iter().any(|v| v.entry.id == w.id && v.busy())
        });
    }

    fn tabs(&self) -> Vec<crate::ssh_conn::model::TermId> {
        self.app.terminal.editor_ids(self.id)
    }

    fn notices(&self) -> Vec<String> {
        self.app.notices.iter().map(|n| n.text.clone()).collect()
    }

    fn note(&self, note: Note) -> String {
        ssh_dialogs::note_text(self.app.lang(), &note, &self.entry()).1
    }

    /// How many notices read exactly `text`.
    fn told(&self, text: &str) -> usize {
        self.notices().iter().filter(|n| *n == text).count()
    }

    fn lock_free(&self) -> bool {
        attempt::lock_id(&self.state, &self.id).unwrap().is_some()
    }

    fn confirm(&self) -> (String, String, Vec<String>, usize) {
        match self.app.dialog.as_ref().map(|d| &d.widget) {
            Some(DialogWidget::Confirm(c)) => (
                c.title.clone(),
                c.message.clone(),
                c.buttons.clone(),
                c.selected,
            ),
            other => panic!("no confirm dialog: {other:?}"),
        }
    }

    fn note_line(&self) -> Option<String> {
        match self.app.dialog.as_ref().map(|d| &d.widget) {
            Some(DialogWidget::Confirm(c)) => c.note.clone(),
            _ => None,
        }
    }

    fn asks_host_key(&self) -> bool {
        matches!(
            self.app.dialog.as_ref().map(|d| &d.action),
            Some(DialogAction::Ssh(ssh_dialogs::SshAsk::HostKey { .. }))
        )
    }

    /// Answers the open dialog with button `n`, as the dialog keys do.
    fn choose(&mut self, n: usize) {
        let d = self.app.dialog.take().expect("a dialog");
        crate::commands::dialog::answer(&mut self.app, d, Outcome::Chosen(n));
        self.pass();
    }

    fn key_at(&mut self, code: KeyCode, at: Instant) {
        (self.app).handle_key_at(KeyEvent::new(code, KeyModifiers::NONE), at);
    }

    /// The status line the row shows when it has room (its longest form).
    fn status_line(&self) -> String {
        let state = self.state().expect("web-prod");
        let forms = explorer_ssh::status_forms(self.app.lang(), &state);
        (forms.first().into_iter().flatten())
            .map(|(t, _)| t.as_str())
            .collect()
    }

    /// The row's menu plan for its state (what a click and Enter do, menu item 1).
    fn plan(&self) -> explorer_ssh::Plan {
        explorer_ssh::plan(&self.state().expect("web-prod"))
    }

    /// The password `web-prod` keeps in the keyring.
    fn keep_secret(&self, kind: SecretKind, secret: &[u8]) {
        let stored = StoredSecret {
            binding: secret_store::binding(&self.entry(), kind),
            secret: Secret::new(secret.to_vec()),
        };
        self.keyring.set(&self.id, kind, &stored).unwrap();
    }

    /// The connection's master dies with its helper link: the place's supervisor waits for the
    /// user.
    fn drop_link(&mut self) {
        self.rig.gone.store(true, Ordering::SeqCst);
        self.rig.helpers.lock().unwrap()[0].1.kill();
    }

    /// The question about the drop comes and the user chooses Reconnect.
    fn agree(&mut self) {
        self.until("the question", |w| asks_reconnect(&w.app).is_some());
        assert_eq!(
            self.rig.launches.load(Ordering::SeqCst),
            0,
            "not before the yes"
        );
        assert_eq!(self.rig.restarts.load(Ordering::SeqCst), 0);
        self.choose(0);
    }

    /// The place's supervisor replaced by one over the same connector and the connection's own
    /// restarter whose waits end only when the test permits them.
    fn gate_reconnects(&mut self, place: PlaceId) {
        let restart = (self.rig.restart.lock().unwrap().clone()).expect("the connect's restarter");
        let fs = self.rig.fs.lock().unwrap()[0].clone();
        let ws = self.app.places.ssh_mut(place).unwrap();
        let crate::places::SshState::Live(live) = &mut ws.state else {
            panic!("live");
        };
        // The connect's supervisor ends first: only the one below writes the link state after
        // the drop.
        if let Some(old) = live.life.as_mut().and_then(|l| l.take_supervisor()) {
            old.stop();
        }
        let conn = FlowConnector {
            rig: self.rig.clone(),
            restart,
        };
        let sup = Supervisor::start(fs, Box::new(conn), Box::new(GateClock(self.rig.clone())));
        live.life = Some(crate::remote::lifecycle::life_with(&live.remote, Some(sup)));
    }

    /// The screen of the shown SSH tab holds `needle`.
    fn wait_screen(&mut self, needle: &str) {
        let end = Instant::now() + WAIT;
        loop {
            let k = term::shown_editor(&self.app).expect("an SSH tab is shown");
            if self.app.terminal.editor[k].screen_text().contains(needle) {
                return;
            }
            assert!(Instant::now() < end, "waiting for {needle}");
            self.pass();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Types `text` and Enter into the shown SSH tab.
    fn line(&mut self, text: &str) {
        for c in text.chars() {
            (self.app).handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        (self.app).handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }

    /// The whole window drawn at 100×30.
    fn screen(&mut self) -> String {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        t.draw(|f| crate::ui::render(f, &mut self.app)).unwrap();
        format!("{}", t.backend())
    }
}

fn host_key() -> PromptClass {
    PromptClass::HostKey {
        key_type: "ED25519".into(),
        fingerprint: format!("SHA256:{}", "A".repeat(43)),
    }
}

// ---- F5 Host key unknown ----

/// F5 / AC-4 / SEC-S2-17: Cancel on S4, or Esc after its input guard, refuses the key: the
/// attempt ends with no place and no tab, the row shows not connected and the `hk_cancelled`
/// notice is told once; the attempt is the only one.
#[test]
fn an_unknown_host_key_cancel_or_esc_ends_idle_with_one_notice() {
    for esc in [false, true] {
        let mut w = World::new();
        w.connect_held();
        w.rig.ask(host_key(), "h");
        w.until("S4", World::asks_host_key);
        if esc {
            w.key_at(KeyCode::Esc, Instant::now() + Duration::from_millis(600));
            w.pass();
        } else {
            w.choose(1);
        }
        assert!(w.rig.has("refuse:h"), "{esc}");
        assert!(!w.rig.has("confirm:h"));
        w.until_ended();
        w.passes(10);
        assert_eq!(
            w.state(),
            Some(ConnState::Idle),
            "row back to not connected"
        );
        assert!(w.app.dialog.is_none());
        assert!(w.tabs().is_empty() && w.app.places.all().is_empty());
        assert_eq!(
            w.told("web-prod: host key not accepted; nothing was saved"),
            1,
            "{:?}",
            w.notices()
        );
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "no retry");
        assert_eq!(w.rig.spawns.load(Ordering::SeqCst), 1);
        assert!(w.lock_free());
    }
}

/// F5 / S4: no answer in 2 minutes counts as Cancel: the dialog closes, the key is refused and
/// the `hk_timeout` notice is told once (never `hk_cancelled` beside it). Both 2-minute timers
/// end in one pass: the registry's refuses first and ssh exits at once, so the registry's notice
/// arrives in the next pass, before the dialog's queued refusal is handled. The next attempt's
/// own Cancel is still told once.
#[test]
fn an_unanswered_host_key_closes_after_two_minutes_with_one_timeout_notice() {
    let mut w = World::new();
    w.connect_held();
    w.rig.ask(host_key(), "h");
    w.until("S4", World::asks_host_key);
    w.app.tick(Instant::now() + Duration::from_secs(121));
    assert!(w.rig.has("refuse:h"));
    assert!(!w.asks_host_key(), "the dialog closed");
    w.until_exit();
    w.app.tick(Instant::now() + Duration::from_secs(122));
    w.until_ended();
    w.passes(10);
    assert_eq!(w.state(), Some(ConnState::Idle));
    let timeout = "web-prod: no answer about the host key in 2 minutes; nothing was saved";
    let cancelled = "web-prod: host key not accepted; nothing was saved";
    assert_eq!(w.told(timeout), 1, "{:?}", w.notices());
    assert_eq!(w.told(cancelled), 0, "{:?}", w.notices());
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1);
    w.connect_held();
    w.rig.ask(host_key(), "again");
    w.until("S4 again", World::asks_host_key);
    w.choose(1);
    w.until_ended();
    w.passes(10);
    assert_eq!(w.told(cancelled), 1, "{:?}", w.notices());
    assert_eq!(w.told(timeout), 1, "{:?}", w.notices());
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 2);
}

/// SEC-S2-17: Enter during the input guard does nothing, and Enter on the default [Cancel]
/// refuses; no key press accepts.
#[test]
fn enter_never_accepts_a_host_key() {
    let mut w = World::new();
    w.connect_held();
    w.rig.ask(host_key(), "h");
    w.until("S4", World::asks_host_key);
    let opened = Instant::now();
    w.key_at(KeyCode::Enter, opened + Duration::from_millis(100));
    assert!(w.asks_host_key(), "still open inside the guard");
    w.key_at(KeyCode::Enter, opened + Duration::from_millis(700));
    w.pass();
    assert!(w.rig.has("refuse:h"));
    assert!(!w.rig.has("confirm:h"));
}

/// F5 / F6 / F7 / F8 / SEC-S2-17 / SEC-S2-19: a reconnect runs the connection's own restarter; a
/// restart that meets a host-key question, a locked keyring, a rejected password or a changed
/// host key asks the user nothing, starts one master and gives at most one secret, then stops
/// every automatic try at once in the matching state with its notice.
#[test]
fn a_reconnect_that_needs_the_user_stops_at_once_without_a_question() {
    #[derive(Debug, Clone, Copy)]
    enum Case {
        HostKey,
        Locked,
        Rejected,
        Changed,
    }
    for case in [Case::HostKey, Case::Locked, Case::Rejected, Case::Changed] {
        let auth = match case {
            Case::Locked | Case::Rejected => AuthChoice::Password,
            Case::HostKey | Case::Changed => AuthChoice::Default,
        };
        let mut w = World::signing_in(auth);
        if auth == AuthChoice::Password {
            w.keep_secret(SecretKind::Password, b"pw");
        }
        w.rig.hold.store(true, Ordering::SeqCst);
        w.menu(SshAction::Connect);
        w.until("the master registered", |w| {
            !w.rig.attempts.lock().unwrap().is_empty()
        });
        if auth == AuthChoice::Password {
            w.rig.ask(PromptClass::Password, "connect");
            w.until("the connect's secret", |w| w.rig.has("secret:connect"));
        }
        w.rig.hold.store(false, Ordering::SeqCst);
        w.until("connected", |w| w.place().is_some());
        w.pass();
        assert_eq!(w.tabs().len(), 1);
        w.rig.hold.store(true, Ordering::SeqCst);
        if matches!(case, Case::Locked) {
            w.keyring.fail(MemOp::Get, Some(StoreError::Locked));
        }
        w.drop_link();
        w.agree();
        w.until("the restart's master registered", |w| {
            w.rig.attempts.lock().unwrap().len() == 2
        });
        assert!(
            matches!(
                w.state(),
                Some(ConnState::Busy(Busy::Reconnecting { n: 1 }))
            ),
            "{:?}",
            w.state()
        );
        let exit = match case {
            Case::HostKey => {
                w.rig.ask(host_key(), "auto");
                w.until("the refusal", |w| w.rig.has("refuse:auto"));
                MasterExit::HostKeyFailed
            }
            Case::Locked => {
                w.rig.ask(PromptClass::Password, "auto");
                w.until("the refusal", |w| w.rig.has("refuse:auto"));
                MasterExit::AuthFailed
            }
            Case::Rejected => {
                w.rig.ask(PromptClass::Password, "auto");
                w.until("the restart's secret", |w| w.rig.has("secret:auto"));
                w.rig.ask(PromptClass::Password, "again");
                w.until("the second prompt refused", |w| w.rig.has("refuse:again"));
                MasterExit::AuthFailed
            }
            Case::Changed => {
                *w.rig.tail.lock().unwrap() =
                    b"@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n".to_vec();
                MasterExit::HostKeyChanged
            }
        };
        assert!(w.app.dialog.is_none(), "{case:?}: nothing asks the user");
        // A refused host-key question ends ssh by itself (the rig's ssh).
        if !matches!(exit, MasterExit::HostKeyFailed) {
            w.rig.end_next(Err(exit));
        }
        let (fail, note) = match case {
            Case::HostKey => (Fail::HostKeyUnknown, Note::HostKeyUnknown),
            Case::Locked => (Fail::KeyringLocked, Note::KeyringLocked),
            Case::Rejected => (
                Fail::Rejected(Rejected::Password),
                Note::Rejected(Rejected::Password),
            ),
            Case::Changed => (
                Fail::HostKeyChanged {
                    hint: "ssh-keygen -R host.example".into(),
                },
                Note::HostKeyChanged,
            ),
        };
        w.until("the stop", |w| w.fail().is_some());
        assert_eq!(w.fail(), Some(fail), "{case:?}");
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(1500) {
            w.passes(5);
        }
        assert!(w.app.dialog.is_none(), "{case:?}: still nothing asks");
        assert_eq!(
            w.rig.restarts.load(Ordering::SeqCst),
            1,
            "{case:?}: one restart"
        );
        assert_eq!(w.rig.launches.load(Ordering::SeqCst), 0, "{case:?}");
        assert_eq!(
            w.rig.count("secret:auto"),
            usize::from(matches!(case, Case::Rejected))
        );
        assert!(
            !w.rig.has("secret:again"),
            "{case:?}: one secret per attempt"
        );
        assert!(
            crate::ssh_conn::registry::list(&w.app)[0].automation_stopped(),
            "{case:?}"
        );
        assert_eq!(w.told(&w.note(note)), 1, "{case:?}: {:?}", w.notices());
        assert_eq!(
            w.rig.plans.load(Ordering::SeqCst),
            1,
            "{case:?}: no new connect"
        );
        if matches!(case, Case::HostKey) {
            let line = w.status_line();
            assert!(line.contains("host key unknown"), "{line}");
            assert!(line.contains("Connect"), "{line}");
        }
        assert_eq!(w.tabs().len(), 1, "{case:?}: the tab stays");
        if matches!(case, Case::Changed) {
            // Connect on the kept place: a new user attempt meets the same changed key, and
            // nothing offers to accept it.
            w.rig.end_next(Err(MasterExit::HostKeyChanged));
            w.menu(SshAction::Connect);
            w.until("the user attempt", |w| {
                w.rig.plans.load(Ordering::SeqCst) == 2
            });
            w.until_ended();
            w.passes(10);
            assert!(w.app.dialog.is_none(), "no dialog");
            assert!(!w.rig.has("confirm:"), "{:?}", w.rig.log.lock().unwrap());
            assert!(
                matches!(w.fail(), Some(Fail::HostKeyChanged { .. })),
                "{:?}",
                w.state()
            );
            // The lost tabs are not asserted here: `registry::retry` retires them when the
            // user attempt starts.
        }
    }
}

/// F5 after a reconnect stopped at a host-key question: the row's own action (Connect, menu
/// item 1 and Enter) starts a user attempt, which may ask S4; Accept brings the connection back.
#[test]
fn connect_after_a_reconnect_stopped_at_the_host_key_asks_the_user() {
    let mut w = World::new();
    w.connect();
    w.rig.hold.store(true, Ordering::SeqCst);
    w.drop_link();
    w.agree();
    w.until("the restart's master registered", |w| {
        w.rig.attempts.lock().unwrap().len() == 2
    });
    w.rig.ask(host_key(), "auto");
    w.until("the refusal", |w| w.rig.has("refuse:auto"));
    w.until("host key unknown", |w| {
        w.fail() == Some(Fail::HostKeyUnknown)
    });
    let plan = w.plan();
    assert_eq!(
        (plan.click, plan.enter, plan.first),
        (
            Some(SshAction::Connect),
            SshAction::Connect,
            SshAction::Connect
        )
    );
    w.menu(SshAction::Connect);
    w.until("a user attempt", |w| {
        w.rig.plans.load(Ordering::SeqCst) == 2
    });
    w.until("its master registered", |w| {
        w.rig.attempts.lock().unwrap().len() == 3
    });
    w.rig.ask(host_key(), "user");
    w.until("S4", World::asks_host_key);
    w.choose(0);
    assert!(w.rig.has("confirm:user"));
    w.rig.hold.store(false, Ordering::SeqCst);
    w.until("connected", |w| w.place().is_some());
}

// ---- F6 Host key changed ----

/// F6 / AC-5 / SEC-S2-18: a changed key blocks: no S4, the row shows `host key changed ·
/// Details`, the warning notice tells it once; Details shows S5 with the `ssh-keygen -R` hint,
/// ssh's words on the `ssh said:` line and only [Copy Command] [Close]; Copy Command copies the
/// command and keeps the dialog. Nothing retries; Connect runs the same blocking check again.
#[test]
fn a_changed_host_key_blocks_with_the_hint_and_offers_no_accept() {
    let mut w = World::new();
    *w.rig.tail.lock().unwrap() =
        b"@@@@@@@@@@@@@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION \
        HAS CHANGED!     @\nHost key verification failed.\n"
            .to_vec();
    w.connect_held();
    w.rig.end_next(Err(MasterExit::HostKeyChanged));
    w.until_ended();
    w.passes(10);
    let hint = "ssh-keygen -R host.example";
    assert_eq!(w.fail(), Some(Fail::HostKeyChanged { hint: hint.into() }));
    assert!(w.app.dialog.is_none(), "no host key question");
    assert!(
        w.status_line().contains("host key changed"),
        "{}",
        w.status_line()
    );
    let notice = "web-prod: the host key of host.example changed; not connected (Details in its \
                  explorer menu)";
    assert_eq!(w.told(notice), 1, "{:?}", w.notices());
    let plan = w.plan();
    assert_eq!(
        (plan.click, plan.enter, plan.first),
        (
            Some(SshAction::Details),
            SshAction::Details,
            SshAction::Connect
        )
    );
    assert!(plan.details);
    w.menu(SshAction::Details);
    let (title, body, buttons, selected) = w.confirm();
    assert_eq!(title, "Host Key Changed");
    assert!(body.contains(&format!("  {hint}")), "{body}");
    assert_eq!(buttons, ["Copy Command", "Close"], "no accept anywhere");
    assert_eq!(selected, 1, "starts on Close");
    let said = w.note_line().expect("the ssh said line");
    assert!(said.starts_with("ssh said:"), "{said}");
    assert!(
        said.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "{said}"
    );
    w.choose(0);
    assert_eq!(w.app.clipboard.get().as_deref(), Some(hint));
    assert_eq!(w.confirm().0, "Host Key Changed", "the dialog stays");
    w.choose(1);
    assert!(w.app.dialog.is_none());
    w.passes(20);
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "nothing retries");
    assert!(w.app.places.all().is_empty() && w.tabs().is_empty());
    // Connect: a new attempt, the same check, the same block.
    w.rig.end_next(Err(MasterExit::HostKeyChanged));
    w.menu(SshAction::Connect);
    w.until("the second check", |w| {
        w.rig.plans.load(Ordering::SeqCst) == 2
    });
    w.until_ended();
    assert_eq!(w.fail(), Some(Fail::HostKeyChanged { hint: hint.into() }));
    assert!(w.app.dialog.is_none());
    assert!(w.app.places.all().is_empty());
}

// ---- F7 Auth failed ----

/// F7 / AC-6 / SEC-S2-19: a rejected stored password: one attempt, one secret (a second prompt
/// of the same attempt is refused), the row shows `password rejected · Edit · Retry`, the
/// warning notice tells it once, and nothing runs again until Retry, which is one new attempt.
/// A key connection reads `key not accepted`, a passphrase `wrong passphrase`.
#[test]
fn a_rejected_password_gets_one_attempt_and_waits_for_retry() {
    for (auth, kind) in [
        (AuthChoice::Password, Some(SecretKind::Password)),
        (AuthChoice::Default, None),
        (AuthChoice::Key, Some(SecretKind::Passphrase)),
    ] {
        let mut w = World::signing_in(auth);
        let class = match kind {
            Some(SecretKind::Password) => Some(PromptClass::Password),
            Some(SecretKind::Passphrase) => Some(PromptClass::Passphrase),
            None => None,
        };
        if let Some(kind) = kind {
            w.keep_secret(kind, b"stored");
        }
        w.connect_held();
        if let Some(class) = &class {
            w.rig.ask(class.clone(), "first");
            w.until("the secret", |w| w.rig.has("secret:first"));
            w.rig.ask(class.clone(), "second");
            w.until("the second prompt refused", |w| w.rig.has("refuse:second"));
        }
        w.rig.end_next(Err(MasterExit::AuthFailed));
        w.until_ended();
        w.passes(50);
        let rejected = match kind {
            Some(SecretKind::Password) => Rejected::Password,
            Some(SecretKind::Passphrase) => Rejected::Passphrase,
            None => Rejected::Key,
        };
        assert_eq!(w.fail(), Some(Fail::Rejected(rejected)), "{auth:?}");
        assert_eq!(
            w.rig.count("secret:"),
            usize::from(kind.is_some()),
            "{auth:?}"
        );
        let word = match rejected {
            Rejected::Password => "password rejected",
            Rejected::Key => "key not accepted",
            Rejected::Passphrase => "wrong passphrase",
        };
        let line = w.status_line();
        assert!(line.contains(word), "{line}");
        assert!(line.contains("Edit") && line.contains("Retry"), "{line}");
        let plan = w.plan();
        assert_eq!(
            (plan.enter, plan.first),
            (SshAction::Edit, SshAction::Retry)
        );
        let notice = if rejected == Rejected::Passphrase {
            "web-prod: the key file's passphrase was wrong (checked on this machine); nothing is tried again until you Retry or Edit".to_string()
        } else {
            format!(
                "web-prod: {word} by host.example; nothing is tried again until you Retry or Edit"
            )
        };
        assert_eq!(w.told(&notice), 1, "{:?}", w.notices());
        assert_eq!(
            w.rig.plans.load(Ordering::SeqCst),
            1,
            "{auth:?}: nothing loops"
        );
        assert_eq!(w.rig.spawns.load(Ordering::SeqCst), 1);
        assert!(w.lock_free());
        // Retry: one new attempt, one secret again.
        w.connect_held();
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 2);
        if let Some(class) = &class {
            w.rig.ask(class.clone(), "retry");
            w.until("the retry's secret", |w| w.rig.has("secret:retry"));
        }
        w.rig.hold.store(false, Ordering::SeqCst);
        w.until("connected", |w| w.place().is_some());
        assert_eq!(w.rig.count("secret:"), 2 * usize::from(kind.is_some()));
    }
}

// ---- F8 Drop / reconnect / offline ----

/// F8 / AC-10 / SEC-S2-19: after the user's yes a drop shows `reconnecting (1/3)`, `(2/3)`,
/// `(3/3)`, each a try of its own; the open SSH tabs show the loss in the strip; after the third
/// failed try the row shows `offline · Retry` and nothing more runs. Retry runs one more cycle,
/// which comes back: the row shows connected in the same place and Enter restarts a lost tab's shell.
#[test]
fn a_drop_shows_reconnecting_1_2_3_then_offline_and_retry_comes_back() {
    let mut w = World::new();
    let place = w.connect();
    w.gate_reconnects(place);
    w.rig.helpers.lock().unwrap()[0].1.kill();
    w.agree();
    for n in 1..=3u8 {
        w.until("the try", |w| {
            w.state() == Some(ConnState::Busy(Busy::Reconnecting { n }))
        });
        let line = w.status_line();
        assert!(line.contains(&format!("reconnecting ({n}/3)")), "{line}");
        assert_eq!(w.rig.launches.load(Ordering::SeqCst), usize::from(n - 1));
        w.rig.permit();
    }
    w.until("offline", |w| w.fail() == Some(Fail::Offline));
    assert_eq!(w.rig.launches.load(Ordering::SeqCst), 3, "three tries");
    let line = w.status_line();
    assert!(line.contains("offline") && line.contains("Retry"), "{line}");
    assert_eq!(w.plan().first, SshAction::Retry);
    w.until("the tab shows the loss", |w| {
        (w.app.terminal.editor.iter()).all(|t| t.status() == TermStatus::ConnectionLost)
    });
    assert_eq!(w.tabs().len(), 1, "the tab stays");
    let full = w.screen();
    assert!(full.contains("[ended: connection lost]"), "{full}");
    // Out of full screen the strip shows the tab's loss; F11 again goes back.
    let f11 = KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE);
    w.app.handle_key(f11);
    let strip = w.screen();
    assert!(strip.contains("web-prod [connection lost]"), "{strip}");
    w.app.handle_key(f11);
    w.rig.permit();
    w.passes(30);
    assert_eq!(w.rig.launches.load(Ordering::SeqCst), 3, "no fourth try");
    assert_eq!(w.fail(), Some(Fail::Offline));
    // Retry: a new cycle that comes back.
    w.rig.launch_ok.store(true, Ordering::SeqCst);
    w.menu(SshAction::Retry);
    w.until("connected again", |w| w.place() == Some(place));
    assert_eq!(w.rig.launches.load(Ordering::SeqCst), 4);
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "the same connection");
    assert_eq!(w.tabs().len(), 1, "no second tab");
    w.line("");
    w.until("the shell again", |w| {
        (w.app.terminal.editor.iter()).all(|t| t.status() != TermStatus::ConnectionLost)
    });
    w.line("echo B-$((4*4))");
    w.wait_screen("B-16");
}

/// The place the open question offers to reconnect.
fn asks_reconnect(app: &App) -> Option<PlaceId> {
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::Reconnect(id)) => Some(*id),
        _ => None,
    }
}

impl World {
    /// The place is up again and its reconnect ended: the notice comes after the lost saves were
    /// sent again, while the link and `lost_saves` already look right before that.
    fn reconnected(&self, place: PlaceId) -> bool {
        self.place() == Some(place) && self.notices().iter().any(|n| n.contains("reconnected to"))
    }

    /// Opens `a.txt` of the place and saves it with `held ` in front while the server's answers
    /// are held: all of it went out, its answer never comes, and the file holds the old text.
    /// Then `unsaved ` is typed.
    fn save_without_an_answer(&mut self, place: PlaceId) -> (PathBuf, RemoteFs) {
        let file = self.folder.join("a.txt");
        crate::place_jobs::open_at(&mut self.app, place, file.clone(), false);
        self.until("the server file", |w| !w.app.docs.is_empty());
        self.app.docs[0].buffer.insert_text("held ");
        self.rig.helpers.lock().unwrap()[0].1.cut_answers();
        let saving = crate::commands::file::save_doc(&mut self.app, 0);
        assert_eq!(saving, crate::commands::file::SaveOutcome::Pending);
        self.until("the save on the server", |_| {
            std::fs::read_to_string(&file).unwrap() == "held a\n"
        });
        // As if it had never run there: only sending it again can land it.
        std::fs::write(&file, "a\n").unwrap();
        self.app.docs[0].buffer.insert_text("unsaved ");
        let fs = self.rig.fs.lock().unwrap()[0].clone();
        (file, fs)
    }
}

/// AC-5: a drop starts nothing and asks once, naming the saved connection. Not now keeps the
/// document, its unsaved text and the save whose answer was lost, and the row stays offline with
/// Retry; Retry reconnects with no second question and lands that save, and the next save goes
/// through. The next drop asks again.
#[test]
fn a_drop_asks_once_and_not_now_leaves_everything_for_retry() {
    let mut w = World::new();
    let place = w.connect();
    w.gate_reconnects(place);
    let (file, fs) = w.save_without_an_answer(place);
    w.drop_link();
    w.until("the question", |w| asks_reconnect(&w.app) == Some(place));
    w.until("the lost save", |_| fs.lost_saves() == 1);
    let (title, message, buttons, selected) = w.confirm();
    assert_eq!(title, "Connection Lost");
    assert!(message.contains("web-prod"), "{message}");
    assert_eq!(
        (buttons, selected),
        (vec!["Reconnect".into(), "Not now".into()], 1)
    );

    w.choose(1);
    w.passes(50);
    assert!(w.app.dialog.is_none(), "asked once");
    assert_eq!(
        w.rig.launches.load(Ordering::SeqCst),
        0,
        "nothing was launched"
    );
    assert_eq!(crate::place_jobs::pending(&w.app), 0);
    assert_eq!(
        w.rig.restarts.load(Ordering::SeqCst),
        0,
        "no ssh was started"
    );
    assert_eq!(w.fail(), Some(Fail::Offline));
    let line = w.status_line();
    assert!(line.contains("offline") && line.contains("Retry"), "{line}");
    assert_eq!(w.plan().first, SshAction::Retry);
    assert_eq!(fs.lost_saves(), 1);
    assert!(w.app.docs[0].is_modified());
    let text = w.app.docs[0].buffer.text().to_string();
    assert!(
        text.contains("held ") && text.contains("unsaved "),
        "{text}"
    );

    w.rig.launch_ok.store(true, Ordering::SeqCst);
    w.rig.permit();
    w.menu(SshAction::Retry);
    w.until("connected again", |w| {
        assert_eq!(asks_reconnect(&w.app), None, "Retry is the consent");
        w.reconnected(place)
    });
    assert_eq!(fs.lost_saves(), 0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "held a\n");
    assert_eq!(w.app.docs[0].buffer.text().to_string(), text);
    crate::commands::file::save_doc(&mut w.app, 0);
    w.until("the next save", |w| !w.app.docs[0].is_modified());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);

    // The next drop asks again; Reconnect runs the cycle.
    w.rig.permit();
    for (_, h) in w.rig.relaunched.lock().unwrap().iter() {
        h.kill();
    }
    w.until("the second question", |w| {
        asks_reconnect(&w.app) == Some(place)
    });
    assert_eq!(w.rig.launches.load(Ordering::SeqCst), 1);
    w.choose(0);
    w.until("connected again", |w| w.place() == Some(place));
    assert_eq!(w.rig.launches.load(Ordering::SeqCst), 2);
}

/// AC-5: Reconnect goes back to the server that dropped, also when the saved connection was
/// edited or deleted (in another window) while the question waited: the tabs, the unsaved text
/// and the lost save stay with their place, and no new connection is planned.
#[test]
fn reconnect_on_an_edited_connection_goes_back_to_the_server_that_dropped() {
    for change in ["host", "sign-in", "deleted"] {
        let mut w = World::new();
        let place = w.connect();
        w.gate_reconnects(place);
        let (file, fs) = w.save_without_an_answer(place);
        let target = w.app.places.ssh(place).unwrap().target.clone();
        w.drop_link();
        w.until("the question", |w| asks_reconnect(&w.app) == Some(place));
        w.until("the lost save", |_| fs.lost_saves() == 1);
        let mut entry = w.entry();
        match change {
            "host" => entry.host = "moved.example".into(),
            "sign-in" => entry.auth = AuthKind::Password,
            _ => {}
        }
        let left = if change == "deleted" {
            vec![]
        } else {
            vec![entry]
        };
        w.app.ssh.registry.set_entries(left);
        let text = w.app.docs[0].buffer.text().to_string();

        w.rig.launch_ok.store(true, Ordering::SeqCst);
        w.rig.permit();
        w.choose(0);
        w.until("connected again", |w| {
            assert_eq!(w.app.docs.len(), 1, "{change}: the tab stays");
            w.reconnected(place)
        });
        assert_eq!(fs.lost_saves(), 0);
        assert_eq!(w.app.places.ssh(place).unwrap().target, target, "{change}");
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "{change}");
        assert_eq!(w.rig.restarts.load(Ordering::SeqCst), 1, "{change}");
        assert_eq!(w.tabs().len(), 1, "{change}: the terminal tab stays");
        assert_eq!(w.app.docs[0].buffer.text().to_string(), text, "{change}");
        assert!(w.app.docs[0].is_modified(), "{change}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "held a\n");
    }
}

impl World {
    /// Another window saves `change` on connection `id`, and this window reads the store.
    fn edit(&mut self, id: ConnId, change: impl FnOnce(&mut SavedConnection)) {
        let mut entry = (crate::ssh_conn::registry::list(&self.app).iter())
            .map(|v| v.entry.clone())
            .find(|e| e.id == id)
            .expect("saved");
        change(&mut entry);
        (Store::new(&self.state))
            .save(Some(id), &Draft::of(&entry), Path::new("/home/user"))
            .unwrap();
        session::load_saved_connections(&mut self.app);
    }

    /// Another window removes `web-prod`, and this window reads the store.
    fn delete(&mut self) {
        Store::new(&self.state).remove(self.id, false).unwrap();
        session::load_saved_connections(&mut self.app);
    }

    /// Another window makes `change` to `web-prod`; a change it does not know is none.
    fn meanwhile(&mut self, change: &str) {
        let id = self.id;
        match change {
            "host" | "own port" => self.edit(id, |e| e.host = "moved.example".into()),
            "twice" => {
                self.edit(id, |e| e.host = "moved.example".into());
                self.edit(id, |e| {
                    e.host = "third.example".into();
                    e.port = 2200;
                });
            }
            "port" => self.edit(id, |e| e.port = 2200),
            "back" => {
                self.edit(id, |e| e.host = "moved.example".into());
                self.edit(id, |e| e.host = "host.example".into());
            }
            "name" => self.edit(id, |e| e.name = "web-new".into()),
            "deleted" => self.delete(),
            _ => {}
        }
    }

    /// The user types `text` into the open secret dialog and confirms it.
    fn type_secret(&mut self, text: &str) {
        for c in text.chars() {
            self.key_at(KeyCode::Char(c), Instant::now());
        }
        self.key_at(KeyCode::Enter, Instant::now());
    }

    /// The name and `user@host` of the explorer row of `web-prod`.
    fn row(&self) -> (String, String) {
        let view = self.app.explorer.ssh.as_ref().expect("the section");
        let c = view.conns.iter().find(|c| c.id == self.id).expect("a row");
        (c.name.clone(), c.target())
    }

    /// `web-prod` connected (with its stored secret when `secret` is asked), then dropped, up to
    /// the question.
    fn connect_and_drop(&mut self, secret: Option<PromptClass>) {
        self.connect_held();
        if let Some(class) = secret {
            self.rig.ask(class, "connect");
            self.until("the connect's secret", |w| w.rig.has("secret:connect"));
        }
        self.rig.hold.store(false, Ordering::SeqCst);
        self.until("connected", |w| w.place().is_some());
        self.pass();
        self.rig.hold.store(true, Ordering::SeqCst);
        self.drop_link();
        self.until("the question", |w| asks_reconnect(&w.app).is_some());
    }

    /// Reconnect in the question, until the restart's master is registered.
    fn reconnect_held(&mut self) {
        let before = self.rig.attempts.lock().unwrap().len();
        self.choose(0);
        self.until("the restart's master registered", |w| {
            w.rig.attempts.lock().unwrap().len() > before
        });
    }

    fn until_stopped(&mut self) {
        self.until("the stop", |w| w.fail().is_some_and(|f| f != Fail::Offline));
        self.pass();
    }
}

/// D-FIX5-12 / SEC-S2-18: a reconnect that meets a changed host key warns about the server it
/// reached, whatever was edited meanwhile: the row, the notice, Details and the copied command
/// never name a server that was not contacted. The next Connect uses and names the edit.
#[test]
fn a_changed_host_key_after_an_edit_names_and_copies_the_connected_server() {
    let old = "ssh-keygen -R host.example";
    let cases = [
        ("host", 22, old),
        ("twice", 22, old),
        ("port", 22, old),
        ("back", 22, old),
        ("name", 22, old),
        ("deleted", 22, old),
        ("after the stop", 22, old),
        ("own port", 2222, "ssh-keygen -R '[host.example]:2222'"),
    ];
    for (change, port, hint) in cases {
        let mut w = World::new();
        let id = w.id;
        w.edit(id, |e| e.port = port);
        w.connect_and_drop(None);
        w.meanwhile(change);
        w.reconnect_held();
        w.rig.end_next(Err(MasterExit::HostKeyChanged));
        w.until_stopped();
        if change == "after the stop" {
            w.edit(id, |e| e.host = "moved.example".into());
            w.passes(3);
        }
        assert_eq!(
            w.fail(),
            Some(Fail::HostKeyChanged { hint: hint.into() }),
            "{change}"
        );
        let name = if change == "name" {
            "web-new"
        } else {
            "web-prod"
        };
        assert_eq!(
            w.row(),
            (name.to_string(), "user@host.example".to_string()),
            "{change}"
        );
        let notice = format!(
            "{name}: the host key of host.example changed; not connected (Details in its explorer \
             menu)"
        );
        assert_eq!(w.told(&notice), 1, "{change}: {:?}", w.notices());
        w.menu(SshAction::Details);
        let (title, body, _, _) = w.confirm();
        assert_eq!(title, "Host Key Changed");
        assert!(
            body.contains("The host key of host.example is not"),
            "{change}: {body}"
        );
        assert!(body.ends_with(&format!("\n  {hint}")), "{change}: {body}");
        w.choose(0);
        assert_eq!(w.app.clipboard.get().as_deref(), Some(hint), "{change}");
        w.choose(1);
        let said = format!("{body} {:?}", w.notices());
        assert!(
            !said.contains("moved.example") && !said.contains("third.example"),
            "{change}: {said}"
        );

        if change == "host" {
            w.menu(SshAction::Connect);
            w.until("the attempt with the edit", |w| {
                w.rig.attempts.lock().unwrap().len() == 3
            });
            assert_eq!(w.row().1, "user@moved.example");
            w.rig.end_next(Err(MasterExit::AuthFailed));
            w.until_ended();
            w.pass();
            let note = w.note(Note::Rejected(Rejected::Key));
            assert!(note.contains("moved.example"), "{note}");
            assert_eq!(w.told(&note), 1, "{:?}", w.notices());
        }
    }
}

/// D-FIX5-12: every other stop of a connection edited meanwhile (host, port, user and sign-in)
/// names the server and the sign-in that were used, and a real one-time code prompt keeps its
/// text.
#[test]
fn every_stop_of_an_edited_connection_names_the_connected_server() {
    for case in ["offline", "refused", "unknown key", "code"] {
        let mut w = World::new();
        let id = w.id;
        w.connect_and_drop(None);
        w.edit(id, |e| {
            e.host = "moved.example".into();
            e.port = 2222;
            e.user = Some("other".into());
            e.auth = AuthKind::Password;
        });
        let (fail, says) = match case {
            "offline" => (Fail::Offline, "The connection to host.example was lost"),
            "refused" => (
                Fail::Rejected(Rejected::Key),
                "host.example did not accept the key file",
            ),
            "unknown key" => (
                Fail::HostKeyUnknown,
                "host.example showed a host key vr-ide has not seen",
            ),
            _ => (
                Fail::NeedsInput { jump: false },
                "host.example asked for a one-time code",
            ),
        };
        if case == "offline" {
            w.choose(1);
            w.passes(3);
        } else {
            w.reconnect_held();
            match case {
                "refused" => w.rig.end_next(Err(MasterExit::AuthFailed)),
                // A refused host-key question ends the rig's ssh by itself.
                "unknown key" => w.rig.ask(host_key(), "auto"),
                _ => {
                    w.rig.ask(PromptClass::Other, "auto");
                    w.until("the code refused", |w| w.rig.has("refuse:auto"));
                    w.rig.end_next(Err(MasterExit::AuthFailed));
                }
            }
            w.until_stopped();
        }
        assert_eq!(w.fail(), Some(fail), "{case}");
        assert_eq!(w.row().1, "user@host.example", "{case}");
        w.menu(SshAction::Details);
        let (_, body, _, _) = w.confirm();
        assert!(body.contains(says), "{case}: {body}");
        if case == "code" {
            assert!(body.contains("(ssh user@host.example)"), "{body}");
        }
        if case == "refused" {
            let notice = "web-prod: key not accepted by host.example; nothing is tried again until \
                          you Retry or Edit";
            assert_eq!(w.told(notice), 1, "{:?}", w.notices());
        }
        let said = format!("{body} {:?}", w.notices());
        assert!(!said.contains("moved.example"), "{case}: {said}");
    }
}

/// D-FIX5-12: while the connection is up, its row, its SSH tab and the Welcome line name the
/// server they run on, also after an edit; only the saved name follows the edit at once.
#[test]
fn a_live_connection_shows_its_own_server_until_the_next_connect() {
    let mut w = World::new();
    let id = w.id;
    w.edit(id, |e| e.port = 2222);
    w.connect();
    w.edit(id, |e| {
        e.name = "web-new".into();
        e.host = "moved.example".into();
        e.port = 22;
        e.user = Some("other".into());
    });
    w.pass();
    assert_eq!(w.row(), ("web-new".into(), "user@host.example".into()));
    let line = &crate::commands::welcome_ws::ssh_entries(&w.app)[0];
    assert_eq!(line.detail, "user@host.example:2222");
    let screen = w.screen();
    assert!(screen.contains("user@host.example:2222"), "{screen}");
    assert!(!screen.contains("moved.example"), "{screen}");

    w.menu(SshAction::Disconnect);
    w.until("not connected", |w| w.state() == Some(ConnState::Idle));
    w.pass();
    assert_eq!(w.row(), ("web-new".into(), "other@moved.example".into()));
}

/// Remove says whose helper and recovery copies stay by the servers the connections run on: an
/// edit of a live one neither hides nor invents a shared server.
#[test]
fn remove_names_a_shared_server_by_where_the_connections_really_are() {
    let mut w = World::new();
    let one = w.id;
    let two = save(&w.state, "web-two", &w.folder, AuthChoice::Default, "");
    let other = save(&w.state, "web-other", &w.folder, AuthChoice::Default, "");
    session::load_saved_connections(&mut w.app);
    w.edit(other, |e| e.host = "other.example".into());
    for id in [one, two, other] {
        w.menu_on(SshAction::Connect, id);
        w.until("connected", |w| {
            matches!(w.state_of(id), Some(ConnState::Connected { .. }))
        });
    }
    w.edit(one, |e| e.host = "moved.example".into());
    w.edit(other, |e| e.host = "host.example".into());
    w.pass();
    for (id, shared) in [
        (one, Some("web-two")),
        (two, Some("web-prod")),
        (other, None),
    ] {
        w.menu_on(SshAction::Remove, id);
        let (title, body, _, cancel) = w.confirm();
        match shared {
            Some(name) => assert!(
                body.contains(&format!("{name} is open on the same server")),
                "{title}: {body}"
            ),
            None => assert!(!body.contains("open on the same server"), "{title}: {body}"),
        }
        w.choose(cancel);
    }
    assert_eq!(w.row().1, "user@host.example");
}

/// D-FIX5-12: a reconnect that has no stored secret to send says so in the row and in Details,
/// never that the server asked for a code; its Connect asks for the secret and connects.
#[test]
fn a_reconnect_without_a_stored_secret_says_so_and_connect_asks_for_it() {
    for case in ["password", "passphrase", "edited back", "deleted"] {
        let (auth, kind, class, word) = if case == "passphrase" {
            let class = PromptClass::Passphrase;
            (AuthChoice::Key, SecretKind::Passphrase, class, "passphrase")
        } else {
            let class = PromptClass::Password;
            (
                AuthChoice::Password,
                SecretKind::Password,
                class,
                "password",
            )
        };
        let mut w = World::signing_in(auth);
        let id = w.id;
        w.keep_secret(kind, b"old");
        w.connect_and_drop(Some(class.clone()));
        if case == "edited back" {
            w.edit(id, |e| e.host = "moved.example".into());
            w.keep_secret(kind, b"for the edit");
            w.edit(id, |e| e.host = "host.example".into());
        } else {
            w.keyring.delete(&id, kind).unwrap();
        }
        if case == "deleted" {
            w.delete();
        }
        w.reconnect_held();
        w.rig.ask(class.clone(), "auto");
        w.until("the refusal", |w| w.rig.has("refuse:auto"));
        w.rig.end_next(Err(MasterExit::AuthFailed));
        w.until_stopped();
        let line = w.status_line();
        assert_eq!(line.trim(), format!("no saved {word}Connect"), "{case}");
        w.menu(SshAction::Details);
        let (title, body, _, _) = w.confirm();
        assert_eq!(title, format!("web-prod: no saved {word}"), "{case}");
        assert_eq!(
            body,
            format!(
                "vr-ide has no saved {word} to sign in to host.example again. Choose Connect to \
                 enter it."
            ),
            "{case}"
        );
        w.choose(0);
        let plan = w.plan();
        assert_eq!(
            (plan.click, plan.enter, plan.first, plan.details),
            (
                Some(SshAction::Connect),
                SshAction::Connect,
                SshAction::Connect,
                true
            ),
            "{case}"
        );

        w.menu(SshAction::Connect);
        w.until("the new attempt", |w| {
            w.rig.attempts.lock().unwrap().len() == 3
        });
        w.rig.ask(class, "typed");
        w.until("the secret question", |w| {
            ssh_dialogs::is_asking(&w.app, id)
        });
        w.type_secret("pw");
        w.until("the typed secret", |w| w.rig.has("secret:typed"));
        w.rig.hold.store(false, Ordering::SeqCst);
        w.until("connected", |w| w.place().is_some());
    }
}

/// AC-5: a Reconnect that has no secret left because the saved connection was edited says so in
/// the row and in Details, never that the server asked for a code; its Connect uses the edit.
#[test]
fn a_reconnect_stopped_by_an_edit_says_so_and_offers_connect() {
    for change in ["host", "sign-in"] {
        let mut w = World::signing_in(AuthChoice::Password);
        w.keep_secret(SecretKind::Password, b"old");
        w.connect_held();
        w.rig.ask(PromptClass::Password, "connect");
        w.until("the connect's secret", |w| w.rig.has("secret:connect"));
        w.rig.hold.store(false, Ordering::SeqCst);
        w.until("connected", |w| w.place().is_some());
        w.pass();
        w.rig.hold.store(true, Ordering::SeqCst);
        w.drop_link();
        w.until("the question", |w| asks_reconnect(&w.app).is_some());

        // Another window saves the edit: this one reads it from the store.
        let (host, auth) = match change {
            "host" => ("moved.example", AuthChoice::Password),
            _ => ("host.example", AuthChoice::Default),
        };
        let draft = Draft {
            name: "web-prod".into(),
            host: host.into(),
            port: "22".into(),
            user: "user".into(),
            auth,
            start_folder: w.folder.to_string_lossy().into_owned(),
            ..Draft::default()
        };
        (Store::new(&w.state))
            .save(Some(w.id), &draft, Path::new("/home/user"))
            .unwrap();
        w.until("the edit", |w| {
            let e = w.entry();
            e.host == host && (e.auth == AuthKind::Password) == (auth == AuthChoice::Password)
        });
        if change == "host" {
            w.keep_secret(SecretKind::Password, b"new");
        } else {
            w.keyring.delete(&w.id, SecretKind::Password).unwrap();
        }
        w.choose(0);
        w.until("the restart's master registered", |w| {
            w.rig.attempts.lock().unwrap().len() == 2
        });
        w.rig.ask(PromptClass::Password, "auto");
        w.until("the refusal", |w| w.rig.has("refuse:auto"));
        w.rig.end_next(Err(MasterExit::AuthFailed));
        w.until("the stop", |w| w.fail().is_some_and(|f| f != Fail::Offline));
        let line = w.status_line();
        w.menu(SshAction::Details);
        let (_, body, _, _) = w.confirm();
        assert_eq!(line.trim(), "connection editedConnect", "{change}");
        assert!(
            body.contains("was edited, and vr-ide did not sign in with the old details"),
            "{body}"
        );
        assert!(
            body.contains("Choose Connect to use the new details"),
            "{body}"
        );
        assert!(!body.contains("moved.example"), "never contacted: {body}");
        assert!(!body.contains("one-time code"), "{body}");
        let plan = w.plan();
        assert_eq!(
            (plan.click, plan.enter, plan.first, plan.details),
            (
                Some(SshAction::Connect),
                SshAction::Connect,
                SshAction::Connect,
                true
            )
        );
        assert_eq!(w.tabs().len(), 1, "{change}: the tab stays");
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "{change}");

        w.choose(0);
        w.rig.hold.store(false, Ordering::SeqCst);
        w.menu(SshAction::Connect);
        w.until("connected with the edit", |w| w.place().is_some());
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 2, "{change}");
        let place = w.place().unwrap();
        let target = &w.app.places.ssh(place).unwrap().target;
        assert_eq!(target.contains("moved.example"), change == "host");
    }
}

// ---- the server a failed connect names, and the host key command ----

/// D-FIX5-13: a connect that meets a changed key names the server it tried in the row, the
/// notice, Details and the command, whatever was edited while it ran or since; the next Connect
/// names the edit.
#[test]
fn a_failed_connect_names_the_server_it_tried() {
    let hint = "ssh-keygen -R host.example";
    for change in ["host", "after", "twice", "port", "back", "name", "deleted"] {
        let mut w = World::new();
        w.connect_held();
        w.meanwhile(change);
        w.pass();
        assert_eq!(w.row().1, "user@host.example", "{change}: while it runs");
        w.rig.end_next(Err(MasterExit::HostKeyChanged));
        w.until_ended();
        w.pass();
        if change == "after" {
            w.meanwhile("host");
            w.passes(3);
        }
        let name = if change == "name" {
            "web-new"
        } else {
            "web-prod"
        };
        let row = (name.to_string(), "user@host.example".to_string());
        assert_eq!(w.row(), row, "{change}");
        let notice = format!(
            "{name}: the host key of host.example changed; not connected (Details in its explorer \
             menu)"
        );
        assert_eq!(w.told(&notice), 1, "{change}: {:?}", w.notices());
        w.menu(SshAction::Details);
        let (_, body, _, _) = w.confirm();
        assert!(
            body.contains("The host key of host.example is not"),
            "{change}: {body}"
        );
        assert!(body.ends_with(&format!("\n  {hint}")), "{change}: {body}");
        w.choose(0);
        assert_eq!(w.app.clipboard.get().as_deref(), Some(hint), "{change}");
        w.choose(1);
        if change == "host" {
            w.connect_held();
            assert_eq!(w.row().1, "user@moved.example", "the edit is tried now");
            w.rig.end_next(Err(MasterExit::HostKeyChanged));
            w.until_ended();
            let hint = "ssh-keygen -R moved.example".to_string();
            assert_eq!(w.fail(), Some(Fail::HostKeyChanged { hint }));
        }
    }
}

/// D-FIX5-13: every other end of a connect edited while it ran names the server it tried.
#[test]
fn every_end_of_an_edited_connect_names_the_server_it_tried() {
    let cases = [
        (
            MasterExit::AuthFailed,
            Fail::Rejected(Rejected::Key),
            "host.example did not accept the key file",
        ),
        (
            MasterExit::Timeout,
            Fail::Unreachable,
            "host.example could not be reached",
        ),
        (
            MasterExit::HostKeyFailed,
            Fail::HostKeyUnknown,
            "host.example showed a host key vr-ide has not seen",
        ),
    ];
    for (exit, fail, says) in cases {
        let mut w = World::new();
        let id = w.id;
        w.connect_held();
        w.edit(id, |e| {
            e.host = "moved.example".into();
            e.port = 2222;
            e.user = Some("other".into());
        });
        w.rig.end_next(Err(exit));
        w.until_ended();
        w.passes(3);
        assert_eq!(w.fail(), Some(fail), "{exit:?}");
        assert_eq!(w.row().1, "user@host.example", "{exit:?}");
        w.menu(SshAction::Details);
        let (_, body, _, _) = w.confirm();
        assert!(body.contains(says), "{exit:?}: {body}");
        let said = format!("{body} {:?}", w.notices());
        assert!(!said.contains("moved.example"), "{exit:?}: {said}");
    }
}

/// A Connect refused before it starts leaves the failure on the row, so the row still names the
/// server that failed.
#[test]
fn a_connect_over_the_limit_keeps_the_name_of_the_server_that_failed() {
    let mut w = World::new();
    w.connect_held();
    w.rig.end_next(Err(MasterExit::Timeout));
    w.until_ended();
    let ids: Vec<ConnId> = (2..=17)
        .map(|k| {
            let name = format!("web-prod ({k})");
            save(&w.state, &name, &w.folder, AuthChoice::Default, "")
        })
        .collect();
    w.meanwhile("host");
    w.rig.hold.store(false, Ordering::SeqCst);
    for id in ids {
        w.menu_on(SshAction::Connect, id);
        w.until("connected", |w| {
            matches!(w.state_of(id), Some(ConnState::Connected { .. }))
        });
    }
    w.menu(SshAction::Connect);
    w.passes(5);
    assert_eq!(w.told("16 connections are open; disconnect one first"), 1);
    assert_eq!(w.fail(), Some(Fail::Unreachable));
    assert_eq!(w.row().1, "user@host.example");
}

impl World {
    /// A connect, or a reconnect after a drop, meets a changed host key: the text and buttons of
    /// its Details, left open.
    fn meets_a_changed_key(&mut self, reconnect: bool) -> (String, Vec<String>) {
        if reconnect {
            self.connect_and_drop(None);
            self.reconnect_held();
        } else {
            self.connect_held();
        }
        self.rig.end_next(Err(MasterExit::HostKeyChanged));
        self.until_stopped();
        self.menu(SshAction::Details);
        let (title, body, buttons, _) = self.confirm();
        assert_eq!(title, "Host Key Changed");
        (body, buttons)
    }
}

/// D-FIX5-13: the command names the key ssh refused the way ssh stores it, on a connect and on a
/// reconnect; a name vr-ide cannot check gives no command, never one for the saved host.
#[test]
fn the_removal_command_names_the_key_ssh_refused() {
    let of = |alias: Option<&str>, hostname: &str, port| {
        Some(GHost {
            user: "user".into(),
            hostname: hostname.into(),
            host_key_alias: alias.map(String::from),
            port,
        })
    };
    let v6 = "[2001:db8::1]";
    let real = "real.example";
    let cases = [
        (v6, 22, None, "2001:db8::1"),
        (v6, 2222, None, "'[2001:db8::1]:2222'"),
        ("web", 22, of(None, real, 22), "real.example"),
        ("web", 22, of(None, real, 2222), "'[real.example]:2222'"),
        ("web", 2222, of(Some("box-key"), real, 2222), "box-key"),
        ("web", 22, of(None, "a;b", 22), ""),
        ("web", 22, of(Some("a b"), real, 22), ""),
    ];
    for reconnect in [false, true] {
        for (host, port, names, key) in &cases {
            let mut w = World::new();
            let id = w.id;
            w.edit(id, |e| {
                e.host = host.to_string();
                e.port = *port;
            });
            *w.rig.names.lock().unwrap() = names.clone();
            let (body, buttons) = w.meets_a_changed_key(reconnect);
            let what = format!("{reconnect} {host} {port} {names:?}: {body}");
            assert!(
                body.contains(&format!("The host key of {host} is not")),
                "{what}"
            );
            if key.is_empty() {
                assert_eq!(buttons, ["Close"], "{what}");
                assert!(!body.contains("ssh-keygen"), "{what}");
                continue;
            }
            let command = format!("ssh-keygen -R {key}");
            assert!(body.ends_with(&format!("\n  {command}")), "{what}");
            w.choose(0);
            assert_eq!(w.app.clipboard.get(), Some(command), "{what}");
        }
    }
}

/// D-FIX5-15: `ssh-keygen -R` edits only `~/.ssh/known_hosts`: when ssh says that the key it
/// refused is in another file, no command is shown, and the text names no file.
#[test]
fn a_key_kept_in_another_file_gives_no_removal_command() {
    let own = session::home_dir().unwrap().join(".ssh/known_hosts");
    let own = own.to_str().unwrap();
    let second = format!("{own}2");
    let files = [
        (own, true),
        (second.as_str(), false),
        ("/etc/ssh/ssh_known_hosts", false),
        ("/srv/my keys/hosts", false),
    ];
    for reconnect in [false, true] {
        for (file, command) in files {
            let mut w = World::new();
            *w.rig.own.lock().unwrap() = format!(
                "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
                 Add correct host key in {own} to get rid of this message.\r\n\
                 Offending ED25519 key in {file}:3\r\n\
                 Host key for host.example has changed and you have requested strict checking.\r\n\
                 Host key verification failed.\r\n"
            )
            .into_bytes();
            let (body, buttons) = w.meets_a_changed_key(reconnect);
            let what = format!("{reconnect} {file}: {body}");
            assert_eq!(
                body.contains("ssh-keygen -R host.example"),
                command,
                "{what}"
            );
            assert_eq!(body.contains("known_hosts"), command, "{what}");
            assert_eq!(buttons.len(), if command { 2 } else { 1 }, "{what}");
        }
    }
}

/// D-FIX5-13: a secret typed for a connection another window removed meanwhile does not stay in
/// the keyring, also when the keyring gave no answer in time and stored it all the same; one that
/// cannot be deleted is on the pending list and told once.
#[test]
fn a_typed_secret_of_a_removed_connection_is_not_kept() {
    for (auth, class, kind) in [
        (
            AuthChoice::Password,
            PromptClass::Password,
            SecretKind::Password,
        ),
        (
            AuthChoice::Key,
            PromptClass::Passphrase,
            SecretKind::Passphrase,
        ),
    ] {
        for (late, stuck) in [(false, false), (false, true), (true, false), (true, true)] {
            let what = format!("{kind:?}, no answer in time {late}, delete fails {stuck}");
            let mut w = World::signing_in(auth);
            let id = w.id;
            w.connect_held();
            w.rig.ask(class.clone(), "typed");
            w.until("the secret question", |w| {
                ssh_dialogs::is_asking(&w.app, id)
            });
            w.type_secret("pw");
            w.until("the typed secret", |w| w.rig.has("secret:typed"));
            w.delete();
            if late {
                w.keyring.fail(MemOp::Set, Some(StoreError::Timeout));
                w.keyring.put_raw(&id, kind, b"pw");
            }
            if stuck {
                w.keyring.fail(MemOp::Delete, Some(StoreError::Locked));
            }
            w.rig.hold.store(false, Ordering::SeqCst);
            w.until("the secret deleted again", |w| {
                w.keyring.calls().contains(&(MemOp::Delete, id, kind))
            });
            w.passes(20);
            assert!(w.place().is_some(), "{what}: the connection stays up");
            assert_eq!(w.keyring.holds(&id, kind), stuck, "{what}");
            let word = if kind == SecretKind::Password {
                "password"
            } else {
                "passphrase"
            };
            let told = format!(
                "web-prod removed; its saved {word} could not be deleted from the keyring and is \
                 deleted at the next start"
            );
            assert_eq!(w.told(&told), usize::from(stuck), "{:?}", w.notices());
            let pending = Store::new(&w.state).load().unwrap().pending_delete;
            assert_eq!(pending, if stuck { vec![id] } else { vec![] }, "{what}");
        }
    }
}

/// D-FIX5-13: an Edit saved while a connect waits for its secret stops it, and the row says the
/// connection was edited, never that the server asked for a code; Connect uses the edit.
#[test]
fn an_edit_during_a_connect_says_so_and_connect_uses_it() {
    for (when, lang) in [
        ("before the prompt", crate::i18n::Lang::En),
        ("in the keyring", crate::i18n::Lang::En),
        ("in the dialog", crate::i18n::Lang::En),
        ("before the prompt", crate::i18n::Lang::Vi),
    ] {
        let mut w = World::signing_in(AuthChoice::Password);
        w.app.settings.language = lang;
        let id = w.id;
        let ring = w.keyring.clone();
        let gets = ring.hold_gets();
        w.connect_held();
        if when == "before the prompt" {
            w.meanwhile("host");
        } else if when == "in the keyring" {
            w.keep_secret(SecretKind::Password, b"stored");
        }
        w.rig.ask(PromptClass::Password, "auto");
        if when != "before the prompt" {
            w.until("the keyring asked", |w| {
                let get = (MemOp::Get, id, SecretKind::Password);
                w.keyring.calls().contains(&get)
            });
        }
        if when == "in the keyring" {
            w.meanwhile("host");
        }
        drop(gets);
        if when == "in the dialog" {
            w.until("the secret question", |w| {
                ssh_dialogs::is_asking(&w.app, id)
            });
            w.meanwhile("host");
            w.type_secret("pw");
        }
        w.until("the refusal", |w| w.rig.has("refuse:auto"));
        w.rig.end_next(Err(MasterExit::AuthFailed));
        w.until_ended();
        w.pass();
        assert_eq!(w.fail(), Some(Fail::Edited), "{when}");
        assert!(!w.rig.has("secret:"), "{when}");
        assert_eq!(w.row().1, "user@host.example", "{when}");
        w.menu(SshAction::Details);
        let (_, body, _, _) = w.confirm();
        let (says, never) = match lang {
            crate::i18n::Lang::En => ("Choose Connect to use the new details", "after it"),
            crate::i18n::Lang::Vi => ("Chọn Kết nối để dùng thông tin mới", "sau khi kết nối"),
        };
        assert!(body.contains(says) && !body.contains(never), "{body}");
        w.choose(0);
        w.rig.hold.store(false, Ordering::SeqCst);
        w.connect();
        assert_eq!(w.row().1, "user@moved.example", "{when}");
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 2, "{when}");
    }
}

/// D-FIX5-13: a reconnect refused because the server wants another sign-in than the connect used
/// says so after an edit; without one the server asked for input, as before.
#[test]
fn a_reconnect_refused_for_another_sign_in_says_edited_only_after_an_edit() {
    for (auth, class) in [
        (AuthChoice::Default, PromptClass::Password),
        (AuthChoice::Key, PromptClass::Password),
        (AuthChoice::Default, PromptClass::Passphrase),
    ] {
        for (edit, fail) in [
            (true, Fail::Edited),
            (false, Fail::NeedsInput { jump: false }),
        ] {
            let mut w = World::signing_in(auth);
            let id = w.id;
            w.connect_and_drop(None);
            if edit {
                w.edit(id, |e| {
                    e.auth = AuthKind::Password;
                    e.host = "moved.example".into();
                });
            }
            w.reconnect_held();
            w.rig.ask(class.clone(), "auto");
            w.until("the refusal", |w| w.rig.has("refuse:auto"));
            w.rig.end_next(Err(MasterExit::AuthFailed));
            w.until_stopped();
            assert_eq!(w.fail(), Some(fail), "{auth:?} {class:?}");
            assert_eq!(w.row().1, "user@host.example");
        }
    }
}

/// D-FIX5-13: a place kept after its connection ended is still on the server it was opened on:
/// Remove compares that server, not the one an edit names.
#[test]
fn remove_of_a_kept_place_names_who_shares_the_server_it_is_on() {
    let mut w = World::new();
    let one = w.id;
    let two = save(&w.state, "web-two", &w.folder, AuthChoice::Default, "");
    let other = save(&w.state, "web-other", &w.folder, AuthChoice::Default, "");
    session::load_saved_connections(&mut w.app);
    w.edit(other, |e| e.host = "moved.example".into());
    for (id, install) in [(one, 1), (two, 1), (other, 2)] {
        w.menu_on(SshAction::Connect, id);
        w.until("connected", |w| {
            matches!(w.state_of(id), Some(ConnState::Connected { .. }))
        });
        let Some(ConnState::Connected { place }) = w.state_of(id) else {
            unreachable!()
        };
        w.app.places.ssh_mut(place).unwrap().install_id = [install; 16];
    }
    w.drop_link();
    w.until("the question", |w| asks_reconnect(&w.app).is_some());
    w.choose(1);
    w.meanwhile("host");
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Retry);
    w.until("the attempt with the edit", |w| {
        w.rig.attempts.lock().unwrap().len() == 4
    });
    w.rig.end_next(Err(MasterExit::Timeout));
    w.until_ended();
    w.pass();
    assert_eq!(w.row().1, "user@moved.example");
    w.menu(SshAction::Remove);
    let (_, body, _, _) = w.confirm();
    assert!(
        body.contains("web-two is open on the same server") && !body.contains("web-other"),
        "{body}"
    );
}

// ---- F16 Refusals ----

/// F16 / SEC-S2-13: ssh older than 8.4: no master runs, the row shows `ssh older than 8.4 ·
/// Details` and S5 names the version ssh reported.
#[test]
fn ssh_older_than_8_4_is_refused_with_details_naming_the_version() {
    let mut w = World::new();
    *w.rig.spawn_error.lock().unwrap() = Some(MasterError::TooOld {
        version: Some("OpenSSH_8.2p1".into()),
    });
    w.menu(SshAction::Connect);
    w.until_ended();
    assert!(
        matches!(w.fail(), Some(Fail::SshTooOld { .. })),
        "{:?}",
        w.state()
    );
    assert!(
        w.status_line().contains("ssh older than 8.4"),
        "{}",
        w.status_line()
    );
    assert_eq!(w.rig.spawns.load(Ordering::SeqCst), 0);
    w.menu(SshAction::Details);
    let (title, body, buttons, _) = w.confirm();
    assert!(title.starts_with("web-prod: "), "{title}");
    assert!(
        body.contains("needs OpenSSH 8.4 or newer") && body.contains("OpenSSH_8.2p1"),
        "{body}"
    );
    assert_eq!(buttons, ["Close"]);
    w.passes(20);
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "nothing retries");
    assert!(w.lock_free());
}

/// F16 / SEC-S2-19: the same connection being connected by another window (its lock held):
/// nothing runs here, the row shows `connecting in another window · Retry`; once the other
/// window let go, Retry connects.
#[test]
fn a_connection_held_by_another_window_is_refused_until_it_is_free() {
    let mut w = World::new();
    let other = attempt::lock_id(&w.state, &w.id).unwrap().expect("free");
    w.menu(SshAction::Connect);
    w.passes(5);
    assert_eq!(w.fail(), Some(Fail::OtherWindow));
    let line = w.status_line();
    assert!(
        line.contains("connecting in another window") && line.contains("Retry"),
        "{line}"
    );
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 0, "nothing runs here");
    assert_eq!(w.rig.spawns.load(Ordering::SeqCst), 0);
    w.passes(20);
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 0, "no retry on its own");
    drop(other);
    w.menu(SshAction::Retry);
    w.until("connected", |w| w.place().is_some());
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1);
}

/// F16 / SEC-S2-16: a prompt vr-ide does not answer (a one-time code, an unknown question) is
/// refused, also after the one granted password, and the row shows `server asked for input ·
/// Details`, whose S5 says to sign in from a terminal; no further secret is given.
#[test]
fn a_server_prompt_vr_ide_does_not_answer_needs_the_terminal() {
    for auth in [AuthChoice::Default, AuthChoice::Password] {
        let mut w = World::signing_in(auth);
        w.keep_secret(SecretKind::Password, b"stored");
        w.connect_held();
        if auth == AuthChoice::Password {
            w.rig.ask(PromptClass::Password, "pw");
            w.until("the secret", |w| w.rig.has("secret:pw"));
        } else {
            w.rig.ask(PromptClass::Password, "pw");
            w.until("refused on a default sign-in", |w| w.rig.has("refuse:pw"));
        }
        w.rig.ask(PromptClass::Other, "otp");
        w.until("the code refused", |w| w.rig.has("refuse:otp"));
        w.rig.end_next(Err(MasterExit::AuthFailed));
        w.until_ended();
        assert_eq!(w.fail(), Some(Fail::NeedsInput { jump: false }), "{auth:?}");
        assert_eq!(
            w.rig.count("secret:"),
            usize::from(auth == AuthChoice::Password)
        );
        assert!(
            w.status_line().contains("server asked for input"),
            "{}",
            w.status_line()
        );
        w.menu(SshAction::Details);
        let (_, body, buttons, _) = w.confirm();
        assert!(
            body.contains("host.example asked for a one-time code or other input"),
            "{body}"
        );
        assert!(body.contains("ssh user@host.example"), "{body}");
        assert_eq!(buttons, ["Close"]);
        w.passes(20);
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "{auth:?}: no retry");
    }
}

/// F16 / SEC-S2-19: a jump host's prompt (ProxyJump in ~/.ssh/config) gets no secret, not even
/// the stored one; the row shows `server asked for input · Details`, whose S5 names the jump host,
/// says it may ask a password or a host key question and says to sign in from a terminal and use
/// a key or agent for it (D-SSH2-64).
#[test]
fn a_jump_hosts_prompt_is_refused_and_the_row_says_why() {
    for auth in [AuthChoice::Default, AuthChoice::Password] {
        let mut w = World::signing_in(auth);
        w.keep_secret(SecretKind::Password, b"stored");
        w.connect_held();
        w.rig.ask(PromptClass::JumpHost, "jump");
        w.until("the jump prompt refused", |w| w.rig.has("refuse:jump"));
        // ssh's ProxyJump connection closes, and the master with it.
        w.rig.end_next(Err(MasterExit::Other(Some(255))));
        w.until_ended();
        assert_eq!(w.fail(), Some(Fail::NeedsInput { jump: true }), "{auth:?}");
        assert_eq!(w.rig.count("secret:"), 0, "{auth:?}");
        assert!(
            w.status_line().contains("server asked for input"),
            "{}",
            w.status_line()
        );
        w.menu(SshAction::Details);
        let (_, body, buttons, _) = w.confirm();
        assert!(
            body.contains("A jump host set in ~/.ssh/config asked for input")
                && body.contains("a host key confirmation")
                && body.contains("sign in once from a terminal to trust the jump host's key")
                && body.contains("use a key or agent for it"),
            "{body}"
        );
        assert!(!body.contains("one-time code"), "{body}");
        assert_eq!(buttons, ["Close"]);
        w.passes(20);
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "{auth:?}: no retry");
    }
}

/// F16 on a reconnect after a drop (D-SSH2-63): a jump host's prompt met by the restart gets no
/// secret and asks the user nothing; the reconnect stops at once and the row and its Details show
/// the same jump-host text as the user's own Connect.
#[test]
fn a_reconnect_meeting_a_jump_hosts_prompt_shows_the_jump_text() {
    for auth in [AuthChoice::Default, AuthChoice::Password] {
        let mut w = World::signing_in(auth);
        w.keep_secret(SecretKind::Password, b"stored");
        w.connect();
        w.rig.hold.store(true, Ordering::SeqCst);
        w.drop_link();
        w.agree();
        w.until("the restart's master registered", |w| {
            w.rig.attempts.lock().unwrap().len() == 2
        });
        w.rig.ask(PromptClass::JumpHost, "jump");
        w.until("the jump prompt refused", |w| w.rig.has("refuse:jump"));
        // ssh's ProxyJump connection closes, and the master with it.
        w.rig.end_next(Err(MasterExit::Other(Some(255))));
        w.until("the stop", |w| w.fail().is_some());
        assert_eq!(w.fail(), Some(Fail::NeedsInput { jump: true }), "{auth:?}");
        assert_eq!(w.rig.count("secret:"), 0, "{auth:?}");
        assert!(w.app.dialog.is_none(), "{auth:?}: nothing asks the user");
        assert!(
            crate::ssh_conn::registry::list(&w.app)[0].automation_stopped(),
            "{auth:?}"
        );
        assert!(
            w.status_line().contains("server asked for input"),
            "{}",
            w.status_line()
        );
        w.menu(SshAction::Details);
        let (_, body, buttons, _) = w.confirm();
        assert_eq!(body, w.app.t("ssh_conn.jump_body"), "{auth:?}");
        assert_eq!(buttons, ["Close"]);
        assert_eq!(w.rig.restarts.load(Ordering::SeqCst), 1, "{auth:?}");
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "{auth:?}");
    }
}

// ---- F17 Limits and other errors ----

/// F17 / SEC-S2-30: with 16 connections open (one still connecting counts), a 17th connect is
/// refused with the notice and its row stays not connected; nothing of it runs. Once one
/// disconnects, it connects.
#[test]
fn the_17th_connection_is_refused_and_its_row_stays_idle() {
    let mut w = World::new();
    let ids: Vec<ConnId> = (2..=17)
        .map(|k| {
            let name = format!("web-prod ({k})");
            save(&w.state, &name, &w.folder, AuthChoice::Default, "")
        })
        .collect();
    session::load_saved_connections(&mut w.app);
    let mut open = vec![w.id];
    open.extend(&ids[..14]);
    for &id in &open {
        w.menu_on(SshAction::Connect, id);
        w.until("connected", |w| {
            matches!(w.state_of(id), Some(ConnState::Connected { .. }))
        });
    }
    let connecting = ids[14];
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu_on(SshAction::Connect, connecting);
    w.until("the 16th registered", |w| {
        w.rig.attempts.lock().unwrap().len() == 16
    });
    let last = ids[15];
    w.menu_on(SshAction::Connect, last);
    w.passes(10);
    assert_eq!(w.state_of(last), Some(ConnState::Idle), "the row stays");
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 16, "no 17th attempt");
    let refused = "16 connections are open; disconnect one first";
    assert_eq!(w.told(refused), 1, "{:?}", w.notices());
    w.rig.hold.store(false, Ordering::SeqCst);
    w.until("the 16th up", |w| {
        matches!(w.state_of(connecting), Some(ConnState::Connected { .. }))
    });
    w.menu_on(SshAction::Connect, last);
    w.passes(5);
    assert_eq!(w.state_of(last), Some(ConnState::Idle));
    assert_eq!(w.told(refused), 2);
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 16);
    w.menu(SshAction::Disconnect);
    w.until("web-prod ended", |w| {
        w.state() == Some(ConnState::Idle) && w.lock_free()
    });
    w.menu_on(SshAction::Connect, last);
    w.until("the 17th connected", |w| {
        matches!(w.state_of(last), Some(ConnState::Connected { .. }))
    });
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 17);
}

/// F17 / AC-7: a server with no helper build for it: the attempt fails as `server not supported
/// · Details` (S5 with the connect's own text), no place or tab opens, and its master and lock
/// end.
#[test]
fn a_server_without_a_helper_build_fails_as_not_supported_and_ends_everything() {
    let mut w = World::new();
    *w.rig.helper_error.lock().unwrap() = Some(ConnectError::NoHelperBuild);
    w.menu(SshAction::Connect);
    w.until_ended();
    assert!(
        matches!(w.fail(), Some(Fail::ServerNotSupported { detail: Some(_) })),
        "{:?}",
        w.state()
    );
    assert!(
        w.status_line().contains(crate::i18n::t(
            crate::i18n::Lang::En,
            "ssh_conn.row_unsupported"
        )),
        "{}",
        w.status_line()
    );
    assert!(w.app.places.all().is_empty() && w.tabs().is_empty());
    w.until("the master's end and the lock", |w| {
        w.rig.count("end:") == 1 && w.lock_free()
    });
    let Some(Fail::ServerNotSupported {
        detail: Some(detail),
    }) = w.fail()
    else {
        unreachable!()
    };
    w.menu(SshAction::Details);
    let (title, body, buttons, _) = w.confirm();
    assert!(title.starts_with("web-prod: "), "{title}");
    assert!(body.contains(&detail), "{body}");
    assert_eq!(buttons, ["Close"]);
}

/// F17 / S1-f / AC-7: a folder the server cannot read shows an error row under that folder
/// only; the rest of the tree still lists.
#[test]
fn a_folder_read_error_shows_under_that_folder_only() {
    if rustix::process::geteuid().as_raw() == 0 {
        return;
    }
    let mut w = World::new();
    let place = w.connect();
    let src = w.folder.join("src");
    w.until("the start folder listed", |w| {
        (w.app.explorer.rows.iter()).any(|r| r.place == place && r.path == src)
    });
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o000)).unwrap();
    let row = (w.app.explorer.rows.iter())
        .position(|r| r.place == place && r.path == src)
        .unwrap();
    w.app.explorer.cursor = row;
    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);
    crate::commands::explorer::handle_builtin_key(&mut w.app, &right);
    w.until("the folder error row", |w| {
        (w.app.explorer.rows.iter())
            .any(|r| r.place == place && r.ssh == Some(SshRowKind::FolderError))
    });
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o755)).unwrap();
    let rows = &w.app.explorer.rows;
    let errors: Vec<_> = (rows.iter())
        .filter(|r| r.ssh == Some(SshRowKind::FolderError))
        .collect();
    assert_eq!(errors.len(), 1, "one error row");
    assert_eq!(errors[0].path.parent(), Some(src.as_path()), "under src");
    assert!(
        (rows.iter()).any(|r| r.place == place && r.path == w.folder.join("a.txt")),
        "the rest still lists"
    );
    assert_eq!(w.place(), Some(place), "still connected");
}

// ---- F18 Reload and quit ----

/// F18 / SEC-S2-22: `ide.reload` with a live connection asks first, naming it and its
/// terminals; Cancel ends nothing. A reload that goes on ends the tabs, then the helper, then the
/// master, and lets the lock go before the new vr-ide starts; that vr-ide shows the row not
/// connected and runs nothing.
#[test]
fn reload_asks_first_and_ends_tabs_helper_master_and_lock_before_the_exec() {
    let mut w = World::new();
    let place = w.connect();
    w.menu(SshAction::NewTerminal);
    assert_eq!(w.tabs().len(), 2);
    w.app.run_command("ide.reload", CmdArgs::None);
    let (title, message, buttons, selected) = w.confirm();
    assert_eq!(title, "Reload vr-ide");
    assert_eq!(
        message,
        "1 SSH connection is open (2 terminals); reloading disconnects it and does not reopen \
         its terminals."
    );
    assert_eq!(buttons, ["Reload", "Cancel"]);
    assert_eq!(selected, 1, "starts on Cancel");
    w.choose(1);
    w.passes(5);
    assert_eq!(w.place(), Some(place), "Cancel ends nothing");
    assert_eq!(w.tabs().len(), 2);
    assert!(w.app.reload.is_none() && !w.app.quit);
    // The reload goes on (what `reload::request` leaves for the exit, D-SSH2-47 order).
    w.app.reload = Some(Plan {
        exe: PathBuf::from("/opt/vr-ide"),
        pid: std::process::id(),
        file: w.state.join("reload-test.toml"),
        commands: 0,
        skipped: 0,
    });
    let mut at = AtExec {
        rig: w.rig.clone(),
        state: w.state.clone(),
        id: w.id,
        seen: None,
    };
    let app = std::mem::replace(&mut w.app, crate::app_tests::empty_app());
    assert!(reload::finish(app, Ok(()), Mode::Tui, &mut at).is_err());
    let (ended, after_helper, free) = at.seen.expect("the exec ran");
    assert_eq!(ended, 1, "the master ended before the exec");
    assert!(after_helper, "the helper ended before the master");
    assert!(free, "the lock is free before the exec");
    assert_eq!(w.rig.helper(0).state(), LinkState::Closed);
    // The new vr-ide: the row is not connected and nothing runs before a click.
    let started = session::start(&w.state);
    let mut app = crate::app_tests::test_app(&w.base).0;
    app.state_dir = Some(w.state.clone());
    let rig = new_rig();
    let reg = &mut app.ssh.registry;
    reg.set_backend(Arc::new(FakeBackend(rig.clone())));
    reg.set_connectors(Arc::new(FlowConnectors(rig.clone())));
    session::restore(&mut app, started.restore);
    for _ in 0..10 {
        app.tick(Instant::now());
    }
    let list = crate::ssh_conn::registry::list(&app);
    let v = list.iter().find(|v| v.entry.id == w.id).expect("web-prod");
    assert_eq!(v.state, ConnState::Idle);
    assert!(app.terminal.editor.is_empty());
    assert_eq!(rig.plans.load(Ordering::SeqCst), 0);
    crate::remote::shutdown(&mut app);
}

/// F18 / SEC-S2-23: quit with a live connection asks first, naming it and its terminals;
/// Cancel keeps it; Quit anyway quits, and the exit ends its tabs, then its helper, then its
/// master, and lets its lock go.
#[test]
fn quit_asks_first_and_the_exit_ends_every_connection_in_order() {
    let mut w = World::new();
    let place = w.connect();
    w.menu(SshAction::NewTerminal);
    w.app.run_command("app.quit", CmdArgs::None);
    let (title, message, buttons, selected) = w.confirm();
    assert_eq!(title, "Quit");
    assert_eq!(
        message,
        "1 SSH connection is open (2 terminals); quitting disconnects it."
    );
    assert_eq!(buttons, ["Quit anyway", "Cancel"]);
    assert_eq!(selected, 1);
    w.choose(1);
    assert!(!w.app.quit);
    assert_eq!(w.place(), Some(place));
    w.app.run_command("app.quit", CmdArgs::None);
    w.choose(0);
    assert!(w.app.quit, "Quit anyway quits");
    // The exit sequence (event_loop::exit_with).
    crate::remote::shutdown(&mut w.app);
    assert!(w.app.terminal.editor.is_empty(), "the tabs closed");
    assert!(w.app.places.ssh(place).is_none());
    assert_eq!(w.rig.count("end:"), 1, "the master ended");
    assert!(!w.rig.has("ended-after-helper:false"), "after the helper");
    assert_eq!(w.rig.helper(0).state(), LinkState::Closed);
    assert!(w.lock_free());
}
