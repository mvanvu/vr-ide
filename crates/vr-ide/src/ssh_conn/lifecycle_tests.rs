//! Disconnect, Remove, the window's close, master restarts and the link-state pass on a fake
//! attempt backend, fake masters and a fake reconnect connector over an in-process helper.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use vr_remote::error::Step;
use vr_remote::remote::Remote;
use vr_remote::ssh::argv::SshEndpoint;
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::master::{MasterError, MasterExit, MasterSpec, SshNamesError};
use vr_remote::supervisor::{Attempt as Launch, Connector, RestartFn, Stop};

use super::*;
use crate::remote::connect::{Link, PlanRequest};
use crate::ssh_conn::askpass::{GHost, PromptClass};
use crate::ssh_conn::attempt::{Backend, MasterHandle, Question, Questions, Reply, lock_id};
use crate::ssh_conn::connector::{Connectors, Masters, SharedHeld};
use crate::ssh_conn::model::{Secret, SecretStore, Started, StoredSecret};
use crate::ssh_conn::secret_store::{MemOp, MemoryStore};

type Log = Arc<Mutex<Vec<String>>>;

fn push(log: &Log, s: impl Into<String>) {
    log.lock().unwrap().push(s.into());
}

fn lines(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

/// Where `line` first is in `log` (panics when it is not there).
fn at(log: &Log, prefix: &str) -> usize {
    let all = lines(log);
    all.iter()
        .position(|l| l.starts_with(prefix))
        .unwrap_or_else(|| panic!("no {prefix:?} in {all:?}"))
}

struct FakeReply {
    log: Log,
    tag: String,
}

impl Reply for FakeReply {
    fn secret(self: Box<Self>, secret: Secret) -> io::Result<()> {
        let text = String::from_utf8_lossy(secret.expose()).to_string();
        push(&self.log, format!("secret:{}:{text}", self.tag));
        Ok(())
    }

    fn confirm(self: Box<Self>) -> io::Result<()> {
        push(&self.log, format!("confirm:{}", self.tag));
        Ok(())
    }

    fn refuse(self: Box<Self>) -> io::Result<()> {
        push(&self.log, format!("refuse:{}", self.tag));
        Ok(())
    }
}

type Inbox = Arc<Mutex<Vec<Question>>>;

/// Shared by every fake of one window.
struct Rig {
    log: Log,
    state: PathBuf,
    next_pid: AtomicI32,
    /// Askpass servers made so far (the connect's and each restart's).
    servers: AtomicUsize,
    /// The inbox of the newest askpass server.
    inbox: Mutex<Option<Inbox>>,
    /// The token of each master a restart started, from its spec.
    tokens: Mutex<Vec<String>>,
    /// `(pid, attempt, server)` of each registration.
    registered: Mutex<Vec<(i32, u64, usize)>>,
    /// Prompts the next restarted master asks after it runs.
    prompts: Mutex<VecDeque<PromptClass>>,
    /// What each restart's login ends with (default: up).
    outcomes: Mutex<VecDeque<Result<(), FailReason>>>,
    starts: AtomicUsize,
    /// The connect's master waits for its login until this is set.
    hold_login: AtomicBool,
    /// Every master reads as gone (a drop that took the master with it).
    all_gone: AtomicBool,
    /// A restart's master waits for its login until the stop, then takes this long to end.
    hold_restart: Mutex<Option<Duration>>,
    /// Cuts that end short (a test lets the held restart go before it ends).
    release_restart: AtomicBool,
    restart: Mutex<Option<Box<RestartFn>>>,
    /// The helper the next connect starts.
    helpers: Mutex<VecDeque<Remote>>,
    /// The newest helper: what a master's end looks at.
    helper_now: Mutex<Option<Remote>>,
    handles: Mutex<Vec<vr_remote::testkit::ServerHandle>>,
    /// The connection whose lock a master's end looks at.
    lock_of: Mutex<Option<ConnId>>,
    install: tempfile::TempDir,
    /// The host name ssh reads for the saved host.
    hostname: Mutex<&'static str>,
    /// A connect starts its helper only while this is free (a helper start that outlasts a stop).
    helper_gate: Mutex<()>,
}

impl Rig {
    fn lock_held(&self) -> bool {
        let id = (*self.lock_of.lock().unwrap()).unwrap_or(ConnId([0; 16]));
        lock_id(&self.state, &id).unwrap().is_none()
    }

    fn new_helper(&self) {
        let (r, h) = vr_remote::testkit::remote(self.install.path());
        *self.helper_now.lock().unwrap() = Some(r.clone());
        self.helpers.lock().unwrap().push_back(r);
        self.handles.lock().unwrap().push(h);
    }
}

struct FakeQuestions {
    rig: Arc<Rig>,
    server: usize,
    inbox: Inbox,
}

impl Questions for FakeQuestions {
    fn master_env(&self, _exe: &Path) -> Vec<(OsString, OsString)> {
        vec![(
            "VR_IDE_ASKPASS_TOKEN".into(),
            format!("token-{}", self.server).into(),
        )]
    }

    fn register(&mut self, pid: i32, attempt: u64, _entry: &SavedConnection, _names: &GHost) {
        push(&self.rig.log, format!("register:{pid}"));
        let r = &self.rig.registered;
        r.lock().unwrap().push((pid, attempt, self.server));
    }

    fn poll(&mut self) -> Vec<Question> {
        std::mem::take(&mut *self.inbox.lock().unwrap())
    }
}

/// A master: its end records the helper's state and whether the connection's lock is held at
/// that moment.
struct FakeMaster {
    rig: Arc<Rig>,
    pid: i32,
    helper: Option<Remote>,
    gone: Arc<AtomicBool>,
}

impl MasterHandle for FakeMaster {
    fn pid(&self) -> i32 {
        self.pid
    }

    fn names(&self) -> Result<GHost, SshNamesError> {
        Ok(GHost {
            user: "dev".into(),
            hostname: (*self.rig.hostname.lock().unwrap()).into(),
            host_key_alias: None,
            port: 22,
        })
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
        while self.rig.hold_login.load(Ordering::SeqCst) {
            if cancel.load(Ordering::SeqCst) {
                return Err(MasterExit::Other(None));
            }
            thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn exited(&self) -> bool {
        self.gone.load(Ordering::SeqCst) || self.rig.all_gone.load(Ordering::SeqCst)
    }

    fn stderr_tail(&self) -> Vec<u8> {
        Vec::new()
    }

    /// Records the end, then removes the socket folder as a real master's end does.
    fn end(self: Box<Self>, link: &Link) {
        let helper = self.helper.as_ref().map(Remote::state);
        let line = format!(
            "end:{}:helper={helper:?}:locked={}",
            self.pid,
            self.rig.lock_held()
        );
        push(&self.rig.log, line);
        if let Some(dir) = link.cm.socket().and_then(Path::parent) {
            crate::ssh_conn::attempt::remove_cm_dir(dir);
        }
    }
}

struct FakeBackend(Arc<Rig>);

impl FakeBackend {
    fn questions_of(rig: &Arc<Rig>) -> Box<dyn Questions> {
        let server = rig.servers.fetch_add(1, Ordering::SeqCst) + 1;
        let inbox: Inbox = Arc::default();
        *rig.inbox.lock().unwrap() = Some(inbox.clone());
        Box::new(FakeQuestions {
            rig: rig.clone(),
            server,
            inbox,
        })
    }

    fn master(rig: &Arc<Rig>) -> FakeMaster {
        FakeMaster {
            rig: rig.clone(),
            pid: rig.next_pid.fetch_add(1, Ordering::SeqCst),
            helper: rig.helper_now.lock().unwrap().clone(),
            gone: Arc::default(),
        }
    }
}

impl Backend for FakeBackend {
    fn askpass_exe(&self) -> io::Result<PathBuf> {
        Ok(PathBuf::from("/usr/bin/vr-ide"))
    }

    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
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
        Ok(FakeBackend::questions_of(&self.0))
    }

    fn spawn_master(
        &self,
        _link: &Link,
        _spec: &MasterSpec,
        _cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        Ok(Box::new(FakeBackend::master(&self.0)))
    }

    fn start_helper(
        &self,
        _link: &Link,
        _opts: ConnectOptions,
        _steps: Sender<Step>,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        drop(self.0.helper_gate.lock().unwrap_or_else(|e| e.into_inner()));
        (self.0.helpers.lock().unwrap().pop_front()).ok_or(ConnectError::MasterGone)
    }

    fn open_root(&self, _remote: &Remote, folder: &Path) -> Result<PathBuf, String> {
        Ok(folder.to_path_buf())
    }
}

/// The reconnect connector of a live connection: the master is never there, so every try
/// restarts it through the connection's restarter; a launch never comes back.
struct FakeConn(Arc<Rig>);

impl Connector for FakeConn {
    fn master_alive(&mut self) -> bool {
        false
    }

    fn launch(&mut self, _: bool, _: &Stop) -> Launch {
        Launch {
            result: Err(ConnectError::HashMismatch),
            installed: false,
        }
    }

    fn restart_master(&mut self, stop: &Stop) -> Result<(), FailReason> {
        restart(&self.0, stop)
    }
}

impl Drop for FakeConn {
    fn drop(&mut self) {
        push(&self.0.log, "supervisor-ended");
    }
}

/// One restart through the connection's restarter.
fn restart(rig: &Rig, stop: &Stop) -> Result<(), FailReason> {
    let mut slot = rig.restart.lock().unwrap();
    let f = slot.as_mut().expect("a restarter");
    f(stop)
}

struct FakeConnectors(Arc<Rig>);

impl Connectors for FakeConnectors {
    fn connector(
        &self,
        _link: &Link,
        _opts: ConnectOptions,
        restart: Box<RestartFn>,
    ) -> Box<dyn Connector> {
        *self.0.restart.lock().unwrap() = Some(restart);
        Box::new(FakeConn(self.0.clone()))
    }

    fn start_master(
        &self,
        link: &Link,
        spec: &MasterSpec,
        stop: &Stop,
        spawned: &mut dyn FnMut(&dyn MasterHandle),
    ) -> Result<Box<dyn MasterHandle>, FailReason> {
        let rig = &self.0;
        rig.starts.fetch_add(1, Ordering::SeqCst);
        let token = (spec.env.iter())
            .find(|(k, _)| k == "VR_IDE_ASKPASS_TOKEN")
            .map(|(_, v)| v.to_string_lossy().to_string())
            .unwrap_or_default();
        rig.tokens.lock().unwrap().push(token);
        let m = FakeBackend::master(rig);
        spawned(&m);
        push(&rig.log, format!("login:{}", m.pid));
        let held = *rig.hold_restart.lock().unwrap();
        if let Some(takes) = held {
            let end = Instant::now() + Duration::from_secs(10);
            while !stop.is_set() && Instant::now() < end {
                thread::sleep(Duration::from_millis(2));
            }
            push(&rig.log, format!("restart-stop-seen:{}", m.pid));
            // The master's own end ladder after the stop (`-O exit`, waits, TERM).
            let end = Instant::now() + takes;
            while Instant::now() < end && !rig.release_restart.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(2));
            }
            let folder = (link.cm.socket().and_then(Path::parent)).is_some_and(Path::exists);
            let line = format!(
                "restart-stopped:{}:locked={}:folder={folder}",
                m.pid,
                rig.lock_held()
            );
            push(&rig.log, line);
            return Err(FailReason::Connect(ConnectError::Cancelled));
        }
        let attempt = (rig.registered.lock().unwrap().last()).map_or(0, |r| r.1);
        let asked: Vec<PromptClass> = rig.prompts.lock().unwrap().drain(..).collect();
        let inbox = rig.inbox.lock().unwrap().clone().expect("a server");
        let before = lines(&rig.log).len();
        for (k, class) in asked.iter().enumerate() {
            inbox.lock().unwrap().push(Question {
                attempt,
                class: class.clone(),
                reply: Box::new(FakeReply {
                    log: rig.log.clone(),
                    tag: m.pid.to_string(),
                }),
            });
            // One at a time, as ssh asks: the next after the answer.
            let want = before + 1 + k;
            let end = Instant::now() + Duration::from_secs(5);
            while lines(&rig.log).len() < want && Instant::now() < end {
                thread::sleep(Duration::from_millis(2));
            }
        }
        match rig.outcomes.lock().unwrap().pop_front().unwrap_or(Ok(())) {
            Ok(()) => Ok(Box::new(m)),
            Err(e) => {
                m.gone.store(true, Ordering::SeqCst);
                Err(e)
            }
        }
    }
}

fn entry_of(id: u8, auth: AuthKind) -> SavedConnection {
    SavedConnection {
        id: ConnId([id; 16]),
        name: format!("box{id}"),
        host: "box.example".into(),
        port: 22,
        user: Some("dev".into()),
        auth,
        start_folder: Some(PathBuf::from("/srv/app")),
        has_password: false,
        has_passphrase: false,
    }
}

const A: ConnId = ConnId([7; 16]);

/// A window with saved connections on the fakes, an in-memory keyring and the fake ssh
/// bootstrap of the remote side (its `uninstall` and `close` are recorded).
struct World {
    app: App,
    rig: Arc<Rig>,
    store: Arc<MemoryStore>,
    remote_fake: Arc<crate::remote_connect_tests::Fake>,
    events: Vec<ConnEvent>,
    _state: tempfile::TempDir,
}

impl World {
    fn new(entries: Vec<SavedConnection>) -> World {
        let mut app = crate::app_tests::empty_app();
        let state = crate::tmp_tests::short_dir("l-");
        app.state_dir = Some(state.path().to_path_buf());
        let rig = Arc::new(Rig {
            log: Log::default(),
            state: state.path().to_path_buf(),
            next_pid: AtomicI32::new(100),
            servers: AtomicUsize::new(0),
            inbox: Mutex::new(None),
            tokens: Mutex::default(),
            registered: Mutex::default(),
            prompts: Mutex::default(),
            outcomes: Mutex::default(),
            starts: AtomicUsize::new(0),
            hold_login: AtomicBool::new(false),
            all_gone: AtomicBool::new(false),
            hold_restart: Mutex::new(None),
            release_restart: AtomicBool::new(false),
            restart: Mutex::new(None),
            helpers: Mutex::default(),
            helper_now: Mutex::new(None),
            handles: Mutex::default(),
            lock_of: Mutex::new(Some(A)),
            install: tempfile::tempdir().unwrap(),
            hostname: Mutex::new("box.example"),
            helper_gate: Mutex::new(()),
        });
        let store = Arc::new(MemoryStore::new(StoreKind::SecretService));
        let remote_fake = crate::remote_connect_tests::Fake::new(true);
        app.remote_ui.backend = remote_fake.clone();
        let reg = &mut app.ssh.registry;
        reg.set_backend(Arc::new(FakeBackend(rig.clone())));
        reg.set_connectors(Arc::new(FakeConnectors(rig.clone())));
        reg.set_secret_store(store.clone());
        reg.set_entries(entries);
        World {
            app,
            rig,
            store,
            remote_fake,
            events: Vec::new(),
            _state: state,
        }
    }

    fn one(auth: AuthKind) -> World {
        World::new(vec![entry_of(7, auth)])
    }

    fn tick(&mut self) {
        let now = Instant::now();
        registry::tick(&mut self.app, now);
        super::tick(&mut self.app, now);
        self.events.extend(registry::take_events(&mut self.app));
    }

    fn until(&mut self, what: &str, done: impl Fn(&World) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            self.tick();
            if done(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn state(&self, id: ConnId) -> Option<ConnState> {
        let list = registry::list(&self.app);
        list.iter()
            .find(|v| v.entry.id == id)
            .map(|v| v.state.clone())
    }

    /// Connects `id` and waits until it is up; its place.
    fn up(&mut self, id: ConnId) -> PlaceId {
        self.rig.new_helper();
        registry::connect(&mut self.app, id, Started::User);
        self.until("connected", |w| {
            matches!(w.state(id), Some(ConnState::Connected { .. }))
        });
        match self.state(id) {
            Some(ConnState::Connected { place }) => place,
            s => panic!("{s:?}"),
        }
    }

    fn lock_free(&self, id: ConnId) -> bool {
        lock_id(&self.rig.state, &id).unwrap().is_some()
    }

    fn notices(&self, kind: NoticeKind) -> usize {
        let of = |e: &&ConnEvent| matches!(e, ConnEvent::Notice(k, _) if *k == kind);
        self.events.iter().filter(of).count()
    }

    fn masters(&mut self, id: ConnId) -> Masters {
        let v = self.app.ssh.registry.get_mut(&id).unwrap();
        v.live.as_ref().expect("up").masters.clone()
    }

    /// The control socket folder of the live connection `id`.
    fn cm_dir(&mut self, id: ConnId) -> PathBuf {
        let v = self.app.ssh.registry.get_mut(&id).unwrap();
        let link = &v.live.as_ref().expect("up").link;
        let socket = link.cm.socket().expect("vr-ide's own socket");
        socket.parent().expect("a folder").to_path_buf()
    }

    fn put_secret(&self, kind: SecretKind, text: &str) {
        let e = &registry::list(&self.app)[0].entry;
        let stored = StoredSecret {
            binding: super::super::secret_store::binding(e, kind),
            secret: Secret::new(text.as_bytes().to_vec()),
        };
        self.store.set(&e.id, kind, &stored).unwrap();
    }
}

fn pids(masters: &Masters) -> Vec<i32> {
    super::super::connector::lock(masters)
        .iter()
        .map(|m| m.pid())
        .collect()
}

/// The state of connection A's own link.
fn link_of(w: &World) -> Option<LinkState> {
    let v = (registry::list(&w.app).iter()).find(|v| v.entry.id == A)?;
    crate::remote::remote_of(&w.app, v.live.as_ref()?.place).map(Remote::state)
}

/// Every helper dies; once the drop shows, the user agrees to the reconnect.
fn drop_and_agree(w: &mut World) {
    for h in w.rig.handles.lock().unwrap().iter() {
        h.kill();
    }
    let offline = ConnState::Failed {
        fail: Fail::Offline,
        details: None,
    };
    w.until("the drop", |w| {
        link_of(w) == Some(LinkState::Stalled) && w.state(A).as_ref() == Some(&offline)
    });
    assert_eq!(w.rig.starts.load(Ordering::SeqCst), 0, "nothing starts yet");
    registry::retry(&mut w.app, A);
}

/// The reconnect the user agreed to ended for good, and the row shows how: the drop alone shows
/// a `Failed` row too, so the link itself is looked at first.
fn until_stopped(w: &mut World) {
    w.until("the end of the reconnect", |w| {
        matches!(link_of(w), Some(LinkState::Failed(_)))
    });
    w.tick();
    assert!(matches!(w.state(A), Some(ConnState::Failed { .. })));
}

// ---- end order, locks, notices ----

#[test]
fn disconnect_ends_tabs_then_helper_then_masters_newest_first_then_lock() {
    let mut w = World::one(AuthKind::Default);
    let place = w.up(A);
    assert!(!w.lock_free(A), "the lock stays with the live connection");
    let cm_dir = w.cm_dir(A);
    assert!(cm_dir.is_dir(), "the connection's socket folder");
    restart(&w.rig, &Stop::default()).expect("a restart");
    assert_eq!(pids(&w.masters(A)), vec![100, 101]);
    let mut tab = crate::commands::terminal::TermTab::fake(
        Default::default(),
        "sh",
        vr_term::TermStatus::Running,
    );
    tab.set_place(place);
    let ours = tab.id();
    w.app.terminal.tabs.push(tab);
    w.tick();
    let tabs = registry::list(&w.app)[0].tabs.clone();
    // This one only: a saved connection's place starts no panel server tab (its SSH tab is
    // opened by the actions, which this world does not run).
    assert_eq!(tabs, vec![ours], "the tab is the connection's");

    disconnect(&mut w.app, A);
    assert!(
        w.app.terminal.tabs.is_empty(),
        "tabs close first, on the UI thread"
    );
    assert!(
        w.app.places.ssh(place).is_none(),
        "the place left the window"
    );
    w.tick();
    assert_eq!(w.state(A), Some(ConnState::Idle));
    assert_eq!(w.notices(NoticeKind::Disconnected), 1);
    crate::remote::wait_closed(&mut w.app);

    let log = &w.rig.log;
    let newest = "end:101:helper=Some(Closed):locked=true";
    let oldest = "end:100:helper=Some(Closed):locked=true";
    assert!(
        at(log, "supervisor-ended") < at(log, newest),
        "{:?}",
        lines(log)
    );
    assert!(at(log, newest) < at(log, oldest), "newest master first");
    assert!(
        w.lock_free(A),
        "the lock goes last, once every master ended"
    );
    assert!(!cm_dir.exists(), "the socket folder goes");
    assert!(w.app.ssh.registry.list()[0].live.is_none());
}

/// SEC-S2-14: the master died on a drop and was let go, its restart never came up and the
/// link stopped: no master is listed, yet the connection's socket folder goes at the end
/// (GaveUp after three tries ends the same way, after 21 s of backoff).
#[test]
fn a_connection_whose_masters_are_all_gone_still_removes_its_socket_folder() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    let cm_dir = w.cm_dir(A);
    let masters = w.masters(A);
    w.rig.all_gone.store(true, Ordering::SeqCst);
    let refused = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(refused));
    drop_and_agree(&mut w);
    until_stopped(&mut w);
    assert!(pids(&masters).is_empty(), "the gone master was let go");
    assert!(cm_dir.is_dir());

    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
    assert!(
        !cm_dir.exists(),
        "the socket folder goes with no master listed"
    );
    assert!(w.lock_free(A));
}

/// A Disconnect while a restart's master waits for its login: the lock and the socket folder
/// stay until that master ended, however long its end takes past [`crate::remote::CLOSE_WAIT`].
#[test]
fn a_disconnect_during_a_restart_keeps_the_lock_and_folder_until_that_master_ended() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    let cm_dir = w.cm_dir(A);
    let takes = crate::remote::CLOSE_WAIT + Duration::from_millis(500);
    *w.rig.hold_restart.lock().unwrap() = Some(takes);
    drop_and_agree(&mut w);
    w.until("a restart master waits for its login", |w| {
        w.rig.starts.load(Ordering::SeqCst) == 1
    });

    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
    let end = Instant::now() + Duration::from_secs(10);
    let stopped = loop {
        let found = (lines(&w.rig.log).into_iter()).find(|l| l.starts_with("restart-stopped:"));
        if let Some(line) = found {
            break line;
        }
        assert!(Instant::now() < end, "{:?}", lines(&w.rig.log));
        thread::sleep(Duration::from_millis(2));
    };
    assert!(
        stopped.ends_with(":locked=true:folder=true"),
        "the lock and folder outlive the restart master: {stopped}"
    );
    assert!(!cm_dir.exists());
    assert!(w.lock_free(A));
}

/// Connection A is up, its helper dropped and a restart's master waits for its login; once
/// stopped, that master takes `takes` to end (until the rig lets it go). Its socket folder.
fn up_with_a_held_restart(w: &mut World, takes: Duration) -> PathBuf {
    w.up(A);
    let cm_dir = w.cm_dir(A);
    *w.rig.hold_restart.lock().unwrap() = Some(takes);
    drop_and_agree(w);
    w.until("a restart master waits for its login", |w| {
        w.rig.starts.load(Ordering::SeqCst) == 1
    });
    cm_dir
}

/// The first log line starting with `prefix`, waited for.
fn wait_line(w: &World, prefix: &str) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(l) = (lines(&w.rig.log).into_iter()).find(|l| l.starts_with(prefix)) {
            return l;
        }
        assert!(Instant::now() < end, "{prefix}: {:?}", lines(&w.rig.log));
        thread::sleep(Duration::from_millis(2));
    }
}

/// After the window's close: the connect's master ended while the lock was still held, the
/// socket folder and the lock went, all without waiting for the held restart master.
fn assert_ended_in_order_without_the_restart(w: &World, cm_dir: &Path) {
    let log = lines(&w.rig.log);
    assert!(
        (log.iter()).any(|l| l.starts_with("end:100:") && l.ends_with(":locked=true")),
        "the connect's master ended, before the lock: {log:?}"
    );
    assert!(!cm_dir.exists(), "the socket folder goes: {log:?}");
    assert!(w.lock_free(A), "the lock goes last");
    assert!(
        !log.iter().any(|l| l.starts_with("restart-stopped:")),
        "the end did not wait for the held restart master: {log:?}"
    );
}

/// SEC-S2-21 at quit: a restart master that ignores its stop for longer than the window's close
/// waits for one end ([`END_ALL_WAIT`]): the ordered end still runs, the supervisor waited for
/// at most [`crate::remote::CLOSE_WAIT`] once the window closes.
#[test]
fn at_quit_a_stuck_supervisor_does_not_hold_back_the_ordered_end() {
    let mut w = World::one(AuthKind::Default);
    let cm_dir = up_with_a_held_restart(&mut w, END_ALL_WAIT + Duration::from_secs(5));

    let started = Instant::now();
    crate::remote::shutdown(&mut w.app);
    let took = started.elapsed();
    assert_ended_in_order_without_the_restart(&w, &cm_dir);
    assert!(took < END_ALL_WAIT, "within the window's close: {took:?}");
    w.rig.release_restart.store(true, Ordering::SeqCst);
    wait_line(&w, "restart-stopped:");
}

/// A Disconnect's end waits for the supervisor without a bound; the window closing meanwhile
/// bounds that wait from then on, and the rest of the end runs in order.
#[test]
fn a_quit_during_a_disconnect_bounds_the_supervisor_wait_it_started_without_one() {
    let mut w = World::one(AuthKind::Default);
    let cm_dir = up_with_a_held_restart(&mut w, END_ALL_WAIT + Duration::from_secs(5));
    disconnect(&mut w.app, A);
    wait_line(&w, "restart-stop-seen:");
    // The end waits for the supervisor past CLOSE_WAIT while the window is open.
    thread::sleep(crate::remote::CLOSE_WAIT + Duration::from_millis(200));
    assert!(!w.lock_free(A), "{:?}", lines(&w.rig.log));

    let started = Instant::now();
    crate::remote::shutdown(&mut w.app);
    let took = started.elapsed();
    assert_ended_in_order_without_the_restart(&w, &cm_dir);
    assert!(took < END_ALL_WAIT, "within the window's close: {took:?}");
    w.rig.release_restart.store(true, Ordering::SeqCst);
    wait_line(&w, "restart-stopped:");
}

/// A Connect right after Disconnect, while this window's own end still holds the lock: the row
/// shows Connecting (never another window's), a second Connect changes nothing, and the
/// connect starts once that end let the lock go.
#[test]
fn a_connect_right_after_disconnect_waits_for_this_windows_end_then_connects() {
    let mut w = World::one(AuthKind::Default);
    up_with_a_held_restart(&mut w, Duration::from_secs(30));
    disconnect(&mut w.app, A);
    w.rig.new_helper();
    registry::connect(&mut w.app, A, Started::User);
    assert_eq!(
        w.state(A),
        Some(ConnState::Busy(Busy::Connecting)),
        "this window's own end, not another window"
    );
    registry::connect(&mut w.app, A, Started::User);
    w.tick();
    assert_eq!(w.state(A), Some(ConnState::Busy(Busy::Connecting)));
    assert!(!w.lock_free(A), "the end still holds the lock");
    assert_eq!(w.rig.next_pid.load(Ordering::SeqCst), 102, "no master yet");

    w.rig.release_restart.store(true, Ordering::SeqCst);
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        w.tick();
        let s = w.state(A);
        assert!(!matches!(s, Some(ConnState::Failed { .. })), "{s:?}");
        if matches!(s, Some(ConnState::Connected { .. })) {
            break;
        }
        assert!(Instant::now() < end, "{s:?}: {:?}", lines(&w.rig.log));
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(pids(&w.masters(A)), vec![102], "one new connect");
    assert_eq!(w.rig.next_pid.load(Ordering::SeqCst), 103);
    assert!(!w.lock_free(A), "the new connection holds the lock");
}

/// A connect that still waits has contacted nobody: its row names the entry it will use, also
/// after an edit, not the server of the connection that ended.
#[test]
fn a_connect_that_waits_is_named_by_the_entry_it_will_use() {
    let mut w = World::one(AuthKind::Default);
    up_with_a_held_restart(&mut w, Duration::from_secs(30));
    disconnect(&mut w.app, A);
    registry::connect(&mut w.app, A, Started::User);
    assert_eq!(w.state(A), Some(ConnState::Busy(Busy::Connecting)));
    let mut entry = entry_of(7, AuthKind::Default);
    entry.host = "moved.example".into();
    w.app.ssh.registry.set_entries(vec![entry]);
    assert_eq!(registry::list(&w.app)[0].shown().host, "moved.example");
    registry::stop(&mut w.app, A);
    w.rig.release_restart.store(true, Ordering::SeqCst);
    w.until("the end let the lock go", |w| w.lock_free(A));
}

/// Stop drops a connect that waits for this window's own end: Idle at once, nothing starts
/// once the end let the lock go.
#[test]
fn stopping_a_connect_that_waits_for_this_windows_end_starts_nothing() {
    let mut w = World::one(AuthKind::Default);
    up_with_a_held_restart(&mut w, Duration::from_secs(30));
    disconnect(&mut w.app, A);
    w.rig.new_helper();
    registry::connect(&mut w.app, A, Started::User);
    assert_eq!(w.state(A), Some(ConnState::Busy(Busy::Connecting)));
    registry::stop(&mut w.app, A);
    assert_eq!(w.state(A), Some(ConnState::Idle));

    w.rig.release_restart.store(true, Ordering::SeqCst);
    w.until("the end let the lock go", |w| w.lock_free(A));
    for _ in 0..5 {
        w.tick();
    }
    assert_eq!(w.state(A), Some(ConnState::Idle));
    assert_eq!(w.rig.next_pid.load(Ordering::SeqCst), 102, "no new master");
}

/// The window's close drops a connect that waits for this window's own end of it: no connect
/// starts once that end let the lock go.
#[test]
fn a_quit_drops_a_connect_that_waits_for_this_windows_end() {
    let mut w = World::one(AuthKind::Default);
    up_with_a_held_restart(&mut w, Duration::from_secs(30));
    disconnect(&mut w.app, A);
    w.rig.new_helper();
    registry::connect(&mut w.app, A, Started::User);
    assert_eq!(w.state(A), Some(ConnState::Busy(Busy::Connecting)));

    crate::remote::shutdown(&mut w.app);
    assert!(w.lock_free(A), "{:?}", lines(&w.rig.log));
    for _ in 0..5 {
        w.tick();
    }
    assert_eq!(w.state(A), Some(ConnState::Idle));
    assert_eq!(w.rig.next_pid.load(Ordering::SeqCst), 102, "no new master");
    w.rig.release_restart.store(true, Ordering::SeqCst);
    wait_line(&w, "restart-stopped:");
}

/// A test (form) of a connection this window still ends is refused as in use here, not as
/// another window's.
#[test]
fn a_test_while_this_window_still_ends_the_connection_says_so() {
    let mut w = World::one(AuthKind::Default);
    up_with_a_held_restart(&mut w, Duration::from_secs(30));
    disconnect(&mut w.app, A);
    let entry = registry::list(&w.app)[0].entry.clone();
    registry::test(&mut w.app, 9, entry, None);
    w.tick();
    let ending = Some(crate::i18n::t(w.app.lang(), "ssh_attempt.ending").to_string());
    let done = (w.events.iter()).find_map(|e| match e {
        ConnEvent::TestDone { form: 9, result } => Some(result),
        _ => None,
    });
    assert_eq!(done, Some(&Err((Fail::OtherWindow, ending))));
    w.rig.release_restart.store(true, Ordering::SeqCst);
    w.until("the end let the lock go", |w| w.lock_free(A));
}

#[test]
fn closing_the_place_by_its_section_ends_the_connection_too() {
    let mut w = World::one(AuthKind::Default);
    let place = w.up(A);
    crate::remote::lifecycle::disconnect_place(&mut w.app, place);
    w.tick();
    assert_eq!(w.state(A), Some(ConnState::Idle));
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(
        lines(&w.rig.log)
            .iter()
            .filter(|l| l.starts_with("end:100"))
            .count(),
        1
    );
    assert!(w.lock_free(A));
}

#[test]
fn disconnect_of_a_running_attempt_stops_it_and_frees_the_lock() {
    let mut w = World::one(AuthKind::Default);
    w.rig.hold_login.store(true, Ordering::SeqCst);
    registry::connect(&mut w.app, A, Started::User);
    w.until("the master runs", |w| {
        !w.rig.registered.lock().unwrap().is_empty()
    });
    disconnect(&mut w.app, A);
    w.until("stopped", |w| w.state(A) == Some(ConnState::Idle));
    assert!(lines(&w.rig.log).iter().any(|l| l.starts_with("end:100")));
    assert!(w.lock_free(A));
    assert_eq!(w.notices(NoticeKind::Disconnected), 0, "nothing was up");
}

#[test]
fn disconnect_all_ends_every_connection_and_attempt() {
    let b = ConnId([8; 16]);
    let mut w = World::new(vec![
        entry_of(7, AuthKind::Default),
        entry_of(8, AuthKind::Default),
    ]);
    w.up(A);
    w.rig.hold_login.store(true, Ordering::SeqCst);
    registry::connect(&mut w.app, b, Started::User);
    w.until("b's master runs", |w| {
        w.rig.registered.lock().unwrap().len() == 2
    });

    disconnect_all(&mut w.app);
    let log = lines(&w.rig.log);
    assert!(log.iter().any(|l| l.starts_with("end:100")), "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("end:101")), "{log:?}");
    assert!(w.lock_free(A) && w.lock_free(b));
    assert!(w.app.places.all().is_empty());
    assert!(registry::list(&w.app).iter().all(|v| !v.busy()));
}

#[test]
fn remote_shutdown_ends_the_saved_connections_first() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    crate::remote::shutdown(&mut w.app);
    assert!(lines(&w.rig.log).iter().any(|l| l.starts_with("end:100")));
    assert!(w.lock_free(A));
}

// ---- master restarts ----

#[test]
fn each_restart_gets_a_fresh_askpass_server_and_token_and_admits_its_own_pid_first() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    let masters = w.masters(A);
    restart(&w.rig, &Stop::default()).expect("first restart");
    restart(&w.rig, &Stop::default()).expect("second restart");
    assert_eq!(
        w.rig.servers.load(Ordering::SeqCst),
        3,
        "the connect's and one per restart"
    );
    assert_eq!(*w.rig.tokens.lock().unwrap(), vec!["token-2", "token-3"]);
    let reg = w.rig.registered.lock().unwrap().clone();
    assert_eq!(
        reg[1..],
        [(101, 1, 2), (102, 2, 3)],
        "each new pid on its own server"
    );
    assert!(at(&w.rig.log, "register:101") < at(&w.rig.log, "login:101"));
    assert!(at(&w.rig.log, "register:102") < at(&w.rig.log, "login:102"));
    assert_eq!(pids(&masters), vec![100, 101, 102]);
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

#[test]
fn a_restart_lets_go_of_masters_that_are_gone() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    w.rig
        .outcomes
        .lock()
        .unwrap()
        .push_back(Err(FailReason::Connect(ConnectError::MasterGone)));
    assert!(restart(&w.rig, &Stop::default()).is_err());
    assert_eq!(
        pids(&w.masters(A)),
        vec![100],
        "a failed restart keeps nothing"
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

#[test]
fn a_restart_answers_the_stored_secret_once_and_never_asks_the_user() {
    let mut w = World::one(AuthKind::Password);
    w.up(A);
    w.put_secret(SecretKind::Password, "pw");
    w.rig
        .prompts
        .lock()
        .unwrap()
        .extend([PromptClass::Password, PromptClass::Password]);
    restart(&w.rig, &Stop::default()).expect("up");
    w.tick();
    let log = lines(&w.rig.log);
    assert!(log.contains(&"secret:101:pw".to_string()), "{log:?}");
    assert!(
        log.contains(&"refuse:101".to_string()),
        "one secret per restart"
    );
    assert!(
        !w.events.iter().any(|e| matches!(
            e,
            ConnEvent::AskSecret { .. } | ConnEvent::AskHostKey { .. }
        )),
        "no question to the user"
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

#[test]
fn a_restart_gives_the_held_secret_when_the_keyring_has_none() {
    let mut w = World::one(AuthKind::Password);
    w.app
        .ssh
        .registry
        .get_mut(&A)
        .unwrap()
        .hold(SecretKind::Password, Secret::new(b"held".to_vec()));
    w.up(A);
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    restart(&w.rig, &Stop::default()).expect("up");
    assert!(lines(&w.rig.log).contains(&"secret:101:held".to_string()));
    assert!(w.store.calls().iter().all(|(op, _, _)| *op != MemOp::Get));
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

#[test]
fn a_restart_refuses_a_host_key_question_and_stops_for_the_user() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::HostKey {
            key_type: "ED25519".into(),
            fingerprint: "SHA256:x".into(),
        });
    let exit = FailReason::Login(LoginStop::HostKeyUnknown);
    w.rig.outcomes.lock().unwrap().push_back(Err(exit.clone()));
    assert_eq!(restart(&w.rig, &Stop::default()), Err(exit));
    assert!(lines(&w.rig.log).contains(&"refuse:101".to_string()));
    w.tick();
    assert!(
        !w.events
            .iter()
            .any(|e| matches!(e, ConnEvent::AskHostKey { .. }))
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

/// D-SSH2-79: a restart refuses the host key question as always; when ssh's own lines then say
/// the SSHFP record does not match, that reason is the stop, not "host key unknown".
#[test]
fn a_restart_ended_by_an_sshfp_mismatch_stops_with_that_reason() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::HostKey {
            key_type: "ED25519".into(),
            fingerprint: "SHA256:x".into(),
        });
    let exit = FailReason::Login(LoginStop::HostKeyDnsMismatch);
    w.rig.outcomes.lock().unwrap().push_back(Err(exit.clone()));
    assert_eq!(restart(&w.rig, &Stop::default()), Err(exit));
    assert!(lines(&w.rig.log).contains(&"refuse:101".to_string()));
    w.tick();
    assert!(
        !w.events
            .iter()
            .any(|e| matches!(e, ConnEvent::AskHostKey { .. }))
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

#[test]
fn a_restart_without_a_secret_needs_the_user_whatever_ssh_said() {
    let mut w = World::one(AuthKind::Password);
    w.up(A);
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    let ssh = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(ssh));
    assert_eq!(
        restart(&w.rig, &Stop::default()),
        Err(FailReason::Login(LoginStop::NeedsInput { jump: false }))
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

/// D-SSH2-63: a jump host's prompt (its askpass client runs below the master) gets no secret, not
/// even the stored one, and the restart stops for the user with the jump flag, whatever ssh said.
#[test]
fn a_restart_meeting_a_jump_hosts_prompt_stops_with_the_jump_flag() {
    for auth in [AuthKind::Default, AuthKind::Password] {
        let mut w = World::one(auth.clone());
        w.up(A);
        w.put_secret(SecretKind::Password, "pw");
        w.rig
            .prompts
            .lock()
            .unwrap()
            .push_back(PromptClass::JumpHost);
        let ssh = FailReason::Login(LoginStop::Other);
        w.rig.outcomes.lock().unwrap().push_back(Err(ssh));
        assert_eq!(
            restart(&w.rig, &Stop::default()),
            Err(FailReason::Login(LoginStop::NeedsInput { jump: true })),
            "{auth:?}"
        );
        let log = lines(&w.rig.log);
        assert!(log.contains(&"refuse:101".to_string()), "{auth:?}: {log:?}");
        assert!(!log.iter().any(|l| l.starts_with("secret:")), "{log:?}");
        disconnect(&mut w.app, A);
        crate::remote::wait_closed(&mut w.app);
    }
}

/// As on the user's own Connect: a prompt of the master itself after a jump host's refused one
/// shows that the jump connection is up, so the master's own failure is the one the restart
/// stops with; the jump flag never comes from a prompt of the master.
#[test]
fn a_jump_refusal_gives_way_to_the_masters_own_failure_on_a_restart() {
    let rejected = FailReason::Login(LoginStop::AuthFailed);
    let cases = [
        (PromptClass::Password, rejected.clone(), rejected),
        (
            PromptClass::Other,
            FailReason::Login(LoginStop::Other),
            FailReason::Login(LoginStop::NeedsInput { jump: false }),
        ),
    ];
    for (own, ssh, want) in cases {
        let mut w = World::one(AuthKind::Password);
        w.up(A);
        w.put_secret(SecretKind::Password, "pw");
        w.rig
            .prompts
            .lock()
            .unwrap()
            .extend([PromptClass::JumpHost, own.clone()]);
        w.rig.outcomes.lock().unwrap().push_back(Err(ssh));
        assert_eq!(restart(&w.rig, &Stop::default()), Err(want), "{own:?}");
        disconnect(&mut w.app, A);
        crate::remote::wait_closed(&mut w.app);
    }
}

/// The master's own unknown question alone stops a restart without the jump flag.
#[test]
fn a_restart_whose_master_asks_an_unknown_question_needs_the_user_without_the_jump_text() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    w.rig.prompts.lock().unwrap().push_back(PromptClass::Other);
    let ssh = FailReason::Login(LoginStop::Other);
    w.rig.outcomes.lock().unwrap().push_back(Err(ssh));
    assert_eq!(
        restart(&w.rig, &Stop::default()),
        Err(FailReason::Login(LoginStop::NeedsInput { jump: false }))
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

#[test]
fn a_restart_after_the_stop_ends_its_master_at_once() {
    let mut w = World::one(AuthKind::Default);
    w.up(A);
    let stop = Stop::default();
    stop.set();
    assert_eq!(
        restart(&w.rig, &stop),
        Err(FailReason::Connect(ConnectError::Cancelled))
    );
    assert_eq!(
        w.rig.starts.load(Ordering::SeqCst),
        0,
        "no master starts after the stop"
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

#[test]
fn a_drop_whose_restart_is_refused_stops_after_one_try_and_stops_automation() {
    let mut w = World::one(AuthKind::Password);
    w.up(A);
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    w.put_secret(SecretKind::Password, "pw");
    let refused = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(refused));
    drop_and_agree(&mut w);
    until_stopped(&mut w);
    assert_eq!(
        w.state(A),
        Some(ConnState::Failed {
            fail: Fail::Rejected(Rejected::Password),
            details: None
        })
    );
    assert!(registry::list(&w.app)[0].automation_stopped());
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        w.rig.starts.load(Ordering::SeqCst),
        1,
        "no second try after an auth failure"
    );
    assert!(
        !w.events
            .iter()
            .any(|e| matches!(e, ConnEvent::AskSecret { .. }))
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
    assert!(w.lock_free(A));
}

#[test]
fn a_retry_after_a_login_stop_connects_again_into_the_same_place() {
    let mut w = World::one(AuthKind::Password);
    let place = w.up(A);
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    w.put_secret(SecretKind::Password, "pw");
    let refused = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(refused));
    drop_and_agree(&mut w);
    until_stopped(&mut w);

    w.rig.new_helper();
    registry::retry(&mut w.app, A);
    w.until("connected again", |w| {
        matches!(w.state(A), Some(ConnState::Connected { .. }))
    });
    assert_eq!(
        w.state(A),
        Some(ConnState::Connected { place }),
        "the same place"
    );
    assert!(!registry::list(&w.app)[0].automation_stopped());
    let end = Instant::now() + Duration::from_secs(5);
    while !lines(&w.rig.log).iter().any(|l| l.starts_with("end:100")) {
        assert!(
            Instant::now() < end,
            "the old master ends: {:?}",
            lines(&w.rig.log)
        );
        thread::sleep(Duration::from_millis(2));
    }
    assert!(
        !w.lock_free(A),
        "the lock stays with the connection across the retry"
    );
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
    assert!(w.lock_free(A));
}

/// D-FIX5-12: only a missing stored secret is told as one. The first prompt refused gives the
/// reason, and a refusal of an earlier restart that came up all the same does not count.
#[test]
fn only_a_missing_secret_is_reported_as_missing() {
    use PromptClass::{JumpHost, Other, Password};
    let cases = [
        (vec![Password], false, "no saved password"),
        (vec![Password, Other], false, "no saved password"),
        (vec![JumpHost, Password], false, "no saved password"),
        (vec![Other, Password], false, "server asked for input"),
        (vec![JumpHost], false, "server asked for input"),
        (vec![Other], true, "server asked for input"),
    ];
    for (prompts, refused_before, says) in cases {
        let mut w = World::one(AuthKind::Password);
        w.up(A);
        if refused_before {
            w.rig.prompts.lock().unwrap().push_back(Password);
            restart(&w.rig, &Stop::default()).expect("up without the password");
            w.rig.starts.store(0, Ordering::SeqCst);
        }
        w.rig.prompts.lock().unwrap().extend(prompts.clone());
        let ssh = FailReason::Login(LoginStop::AuthFailed);
        w.rig.outcomes.lock().unwrap().push_back(Err(ssh));
        drop_and_agree(&mut w);
        until_stopped(&mut w);
        let Some(ConnState::Failed { fail, .. }) = w.state(A) else {
            panic!("{prompts:?}: {:?}", w.state(A));
        };
        let text = crate::commands::ssh_form::fail_text(crate::i18n::Lang::En, &fail);
        assert_eq!(text, says, "{prompts:?} {refused_before}");
        disconnect(&mut w.app, A);
        crate::remote::wait_closed(&mut w.app);
    }
}

/// Each stop of the same restarter shows its own reason and its own host key command, nothing of
/// the stop before it.
#[test]
fn a_stop_shows_nothing_of_the_stop_before_it() {
    use PromptClass::{Other, Password};
    let auth = LoginStop::AuthFailed;
    let changed = LoginStop::HostKeyChanged;
    let old = (Some(Password), auth, "old.example");
    let cases = [
        (old.clone(), (None, changed, "new.example")),
        (
            (None, changed, "old.example"),
            (None, changed, "new.example"),
        ),
        (old, (Some(Other), auth, "new.example")),
        (
            (None, changed, "old.example"),
            (Some(Password), auth, "new.example"),
        ),
    ];
    for (before, now) in cases {
        let mut w = World::one(AuthKind::Password);
        w.up(A);
        let plan = |w: &World, (prompt, stop, host): (Option<PromptClass>, _, _)| {
            w.rig.prompts.lock().unwrap().extend(prompt);
            let end = Err(FailReason::Login(stop));
            w.rig.outcomes.lock().unwrap().push_back(end);
            *w.rig.hostname.lock().unwrap() = host;
        };
        plan(&w, before.clone());
        restart(&w.rig, &Stop::default()).expect_err("the stop before");
        w.rig.starts.store(0, Ordering::SeqCst);
        plan(&w, now.clone());
        drop_and_agree(&mut w);
        until_stopped(&mut w);
        let want = match now {
            (None, ..) => Fail::HostKeyChanged {
                hint: "ssh-keygen -R new.example".into(),
            },
            (Some(Password), ..) => Fail::NoSecret(SecretKind::Password),
            _ => Fail::NeedsInput { jump: false },
        };
        let shown = match w.state(A) {
            Some(ConnState::Failed { fail, .. }) => fail,
            other => panic!("{other:?}"),
        };
        assert_eq!(shown, want, "{before:?} then {now:?}");
        disconnect(&mut w.app, A);
        crate::remote::wait_closed(&mut w.app);
    }
}

// ---- the link state pass ----

#[test]
fn link_states_map_to_connection_states() {
    let e = entry_of(7, AuthKind::Password);
    let p = PlaceId::LOCAL;
    let failed = |fail| ConnState::Failed {
        fail,
        details: None,
    };
    let cases = [
        (
            Some(LinkState::Connected),
            ConnState::Connected { place: p },
            false,
        ),
        (Some(LinkState::Stalled), failed(Fail::Offline), false),
        (
            Some(LinkState::Reconnecting { n: 2 }),
            ConnState::Busy(Busy::Reconnecting { n: 2 }),
            false,
        ),
        (
            Some(LinkState::Failed(FailReason::Login(
                LoginStop::KeyringLocked,
            ))),
            failed(Fail::KeyringLocked),
            true,
        ),
        (
            Some(LinkState::Failed(FailReason::Login(
                LoginStop::NeedsInput { jump: false },
            ))),
            failed(Fail::NeedsInput { jump: false }),
            true,
        ),
        (
            Some(LinkState::Failed(FailReason::Login(
                LoginStop::NeedsInput { jump: true },
            ))),
            failed(Fail::NeedsInput { jump: true }),
            true,
        ),
        (
            Some(LinkState::Failed(FailReason::Login(
                LoginStop::HostKeyUnknown,
            ))),
            failed(Fail::HostKeyUnknown),
            true,
        ),
        (
            Some(LinkState::Failed(FailReason::Login(
                LoginStop::HostKeyDnsMismatch,
            ))),
            failed(Fail::HostKeyDnsMismatch),
            true,
        ),
        (
            Some(LinkState::Failed(FailReason::GaveUp)),
            failed(Fail::Offline),
            false,
        ),
        (
            Some(LinkState::Failed(FailReason::Version { server: 9 })),
            failed(Fail::ServerNotSupported { detail: None }),
            false,
        ),
        (
            Some(LinkState::Failed(FailReason::DifferentServer)),
            failed(Fail::Offline),
            false,
        ),
        (Some(LinkState::Closed), failed(Fail::Offline), false),
        (None, failed(Fail::Offline), false),
    ];
    for (link, want, stops) in cases {
        let got = state_of(&e, p, link.clone(), None);
        assert_eq!(got, (want, stops), "{link:?}");
    }
    let ssh = FailReason::Connect(ConnectError::Ssh {
        code: Some(255),
        tail: "Connection refused".into(),
    });
    assert_eq!(
        state_of(&e, p, Some(LinkState::Failed(ssh)), None),
        (
            ConnState::Failed {
                fail: Fail::Offline,
                details: Some("Connection refused".into())
            },
            false
        ),
        "ssh's own words only"
    );
}

// ---- Remove ----

#[test]
fn remove_ends_the_connection_removes_the_helper_with_its_own_folder_and_both_secrets() {
    let mut w = World::one(AuthKind::Password);
    w.put_secret(SecretKind::Password, "pw");
    w.put_secret(SecretKind::Passphrase, "pp");
    w.app
        .ssh
        .registry
        .get_mut(&A)
        .unwrap()
        .hold(SecretKind::Password, Secret::new(b"held".to_vec()));
    let own_dir = w.app.settings.remote.install_dir.clone();
    w.up(A);
    // A later change of the setting is not what this connection installed into (SEC-R1).
    w.app.settings.remote.install_dir = "~/elsewhere".into();
    let log = w.rig.log.clone();
    let rig = w.rig.clone();
    *w.remote_fake.on_uninstall.lock().unwrap() = Some(Arc::new(move || {
        push(&log, format!("uninstall:locked={}", rig.lock_held()));
    }));

    remove(&mut w.app, A).expect("removed");
    assert!(
        registry::list(&w.app).is_empty(),
        "the view and its held secret are gone"
    );
    w.until("the secrets are deleted", |w| {
        w.app.ssh.registry.life.deletes.is_empty()
    });
    crate::remote::wait_closed(&mut w.app);
    assert_eq!(w.notices(NoticeKind::Removed), 1);
    assert_eq!(w.notices(NoticeKind::SecretNotDeleted), 0);
    assert!(!w.store.holds(&A, SecretKind::Password));
    assert!(!w.store.holds(&A, SecretKind::Passphrase));
    let uninstalls = w.remote_fake.uninstalls.lock().unwrap().clone();
    let dir = vr_remote::ssh::scripts::InstallDir::parse(&own_dir).unwrap();
    assert_eq!(uninstalls.len(), 1);
    assert_eq!(uninstalls[0].0, dir.display());
    let l = &w.rig.log;
    assert!(
        at(l, "uninstall:locked=true") < at(l, "end:100"),
        "{:?}",
        lines(l)
    );
    assert!(w.lock_free(A));
    let list = Store::new(&w.rig.state).load().unwrap();
    assert!(
        list.pending_delete.is_empty(),
        "both secrets deleted: nothing pending"
    );
}

#[test]
fn a_secret_that_could_not_be_deleted_stays_pending_and_is_told() {
    let mut w = World::one(AuthKind::Password);
    w.put_secret(SecretKind::Password, "pw");
    w.store.fail(MemOp::Delete, Some(StoreError::Locked));
    remove(&mut w.app, A).expect("removed");
    w.until("told", |w| w.notices(NoticeKind::SecretNotDeleted) == 1);
    let list = Store::new(&w.rig.state).load().unwrap();
    assert_eq!(list.pending_delete, vec![A]);
}

#[test]
fn a_removal_the_store_refuses_changes_nothing() {
    let mut w = World::one(AuthKind::Default);
    let place = w.up(A);
    let file = Store::new(&w.rig.state).path().to_path_buf();
    std::fs::write(&file, b"\x00 not toml").unwrap();
    assert!(matches!(remove(&mut w.app, A), Err(RemoveError::Store(_))));
    w.tick();
    assert_eq!(w.state(A), Some(ConnState::Connected { place }));
    assert_eq!(w.notices(NoticeKind::Removed), 0);
    assert!(!w.lock_free(A));
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

// ---- the first pass ----

#[test]
fn the_first_pass_sweeps_only_folders_of_windows_that_are_gone_and_leaves_pending_deletes() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = World::one(AuthKind::Password);
    let cm = w.rig.state.join("cm");
    std::fs::create_dir(&cm).unwrap();
    let dead = {
        let mut c = std::process::Command::new("true").spawn().unwrap();
        let pid = c.id();
        c.wait().unwrap();
        pid
    };
    let own = cm.join(format!("{}-abcdef", std::process::id()));
    let other = cm.join(format!("{}-abcdef", std::os::unix::process::parent_id()));
    let gone = cm.join(format!("{dead}-abcdef"));
    for d in [&cm, &own, &other, &gone] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let old = ConnId([9; 16]);
    Store::new(&w.rig.state).remove(old, true).unwrap();
    w.store.put_raw(&old, SecretKind::Password, b"x");

    w.tick();
    wait_first_pass(&mut w.app);
    w.tick();
    assert!(own.is_dir(), "this window's folder stays");
    assert!(other.is_dir(), "a running window's folder stays");
    assert!(!gone.exists(), "a gone window's folder goes");
    // The pending deletion waits for the first user action (SEC-S2-23, D-SSH2-45).
    assert!(w.store.calls().is_empty(), "{:?}", w.store.calls());
    assert!(w.store.holds(&old, SecretKind::Password));
    let list = Store::new(&w.rig.state).load().unwrap();
    assert_eq!(list.pending_delete, vec![old]);

    retry_pending_deletes(&mut w.app);
    wait_pending_deletes(&mut w.app);
    assert!(!w.store.holds(&old, SecretKind::Password));
    let list = Store::new(&w.rig.state).load().unwrap();
    assert!(list.pending_delete.is_empty());
}

// ---- saved-entry copies: Edit, retry, held and stored secrets ----

/// A window whose one connection (`auth`) is saved in its store file, as the form saves it.
fn saved(auth: AuthKind) -> (World, SavedConnection) {
    let mut w = World::new(Vec::new());
    let draft = crate::ssh_conn::store::Draft::of(&entry_of(7, auth));
    let store = Store::new(&w.rig.state);
    let conn = store.save(None, &draft, w.rig.install.path()).unwrap().conn;
    *w.rig.lock_of.lock().unwrap() = Some(conn.id);
    w.app.ssh.registry.set_entries(vec![conn.clone()]);
    (w, conn)
}

/// Saves `conn` over its entry in the store file (an Edit in this window or in another).
fn save_edit(w: &World, conn: &SavedConnection) -> SavedConnection {
    let draft = crate::ssh_conn::store::Draft::of(conn);
    let store = Store::new(&w.rig.state);
    store
        .save(Some(conn.id), &draft, w.rig.install.path())
        .unwrap()
        .conn
}

/// Stores `text` as the password of `conn`, bound to `conn` as it is.
fn store_password(w: &World, conn: &SavedConnection, text: &str) {
    let stored = StoredSecret {
        binding: super::super::secret_store::binding(conn, SecretKind::Password),
        secret: Secret::new(text.as_bytes().to_vec()),
    };
    w.store
        .set(&conn.id, SecretKind::Password, &stored)
        .unwrap();
}

/// The connection's link drops and its master restart stops for a rejected password.
fn login_stop(w: &mut World) {
    let p = PromptClass::Password;
    w.rig.prompts.lock().unwrap().push_back(p);
    w.put_secret(SecretKind::Password, "pw");
    let refused = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(refused));
    drop_and_agree(w);
    until_stopped(w);
}

/// The places of the window that are connection `id`'s.
fn places_of(w: &World, id: ConnId) -> Vec<PlaceId> {
    let places = &w.app.places;
    (places.ids().into_iter())
        .filter(|p| places.ssh(*p).is_some_and(|s| s.conn == Some(id)))
        .collect()
}

/// A question of the running connect attempt of `id`, answered into the log as `tag`.
fn ask_connect(w: &World, class: PromptClass, tag: &str) {
    let attempt = (w.rig.registered.lock().unwrap().last()).map_or(0, |r| r.1);
    let inbox = w.rig.inbox.lock().unwrap().clone().expect("a server");
    inbox.lock().unwrap().push(Question {
        attempt,
        class,
        reply: Box::new(FakeReply {
            log: w.rig.log.clone(),
            tag: tag.into(),
        }),
    });
}

/// SEC-S2-9: a restart whose entry copy is older than the saved entry (an Edit while the
/// connection is up) neither gives nor deletes the secret bound to the saved entry.
#[test]
fn a_restart_neither_gives_nor_deletes_a_secret_bound_to_the_entry_saved_since() {
    let (mut w, conn) = saved(AuthKind::Password);
    let id = conn.id;
    w.up(id);
    let mut edited = conn.clone();
    edited.port = 2200;
    let edited = save_edit(&w, &edited);
    w.app.ssh.registry.set_entries(vec![edited.clone()]);
    store_password(&w, &edited, "new");
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    let ssh = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(ssh));
    assert_eq!(
        restart(&w.rig, &Stop::default()),
        Err(FailReason::Login(LoginStop::NeedsInput { jump: false }))
    );
    let log = lines(&w.rig.log);
    assert!(!log.iter().any(|l| l.starts_with("secret:")), "{log:?}");
    assert!(
        w.store.holds(&id, SecretKind::Password),
        "the secret of the saved entry is kept"
    );
    disconnect(&mut w.app, id);
    crate::remote::wait_closed(&mut w.app);
}

/// SEC-S2-9: a connect that meets a secret bound to the entry another window saved since (not
/// read here yet) gives it to nobody, keeps it and asks nobody.
#[test]
fn a_connect_keeps_a_secret_bound_to_an_entry_saved_by_another_window() {
    let (mut w, conn) = saved(AuthKind::Password);
    let id = conn.id;
    let mut edited = conn.clone();
    edited.port = 2200;
    let edited = save_edit(&w, &edited);
    store_password(&w, &edited, "new");
    w.rig.hold_login.store(true, Ordering::SeqCst);
    registry::connect(&mut w.app, id, Started::User);
    w.until("registered", |w| {
        !w.rig.registered.lock().unwrap().is_empty()
    });
    ask_connect(&w, PromptClass::Password, "c");
    w.until("refused", |w| {
        lines(&w.rig.log).contains(&"refuse:c".into())
    });
    let log = lines(&w.rig.log);
    assert!(!log.iter().any(|l| l.starts_with("secret:")), "{log:?}");
    assert!(w.store.holds(&id, SecretKind::Password), "kept");
    let asked = |e: &ConnEvent| matches!(e, ConnEvent::AskSecret { .. });
    assert!(!w.events.iter().any(asked));
    registry::stop(&mut w.app, id);
    w.until("stopped", |w| !registry::list(&w.app)[0].busy());
}

/// D-SSH2-5: the held secret a reconnect sent and ssh rejected is dropped; the user's Retry
/// asks instead of sending it again.
#[test]
fn a_held_secret_rejected_on_a_reconnect_is_dropped_and_never_sent_again() {
    let mut w = World::one(AuthKind::Password);
    w.app
        .ssh
        .registry
        .get_mut(&A)
        .unwrap()
        .hold(SecretKind::Password, Secret::new(b"held".to_vec()));
    w.up(A);
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    let refused = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(refused));
    drop_and_agree(&mut w);
    until_stopped(&mut w);
    assert!(lines(&w.rig.log).contains(&"secret:101:held".to_string()));
    assert!(!registry::list(&w.app)[0].holds_secret(), "dropped");

    w.rig.hold_login.store(true, Ordering::SeqCst);
    let before = w.rig.registered.lock().unwrap().len();
    registry::retry(&mut w.app, A);
    w.until("registered", |w| {
        w.rig.registered.lock().unwrap().len() > before
    });
    ask_connect(&w, PromptClass::Password, "u");
    let asked = |e: &ConnEvent| matches!(e, ConnEvent::AskSecret { .. });
    w.until("asked", |w| w.events.iter().any(asked));
    assert!(!lines(&w.rig.log).contains(&"secret:u:held".to_string()));
    registry::stop(&mut w.app, A);
    w.until("stopped", |w| !registry::list(&w.app)[0].busy());
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

/// D-SSH2-5: an Edit of a binding field drops the held secret for the connection's restarts too.
#[test]
fn an_edit_of_a_binding_field_drops_the_held_secret_from_the_restarts() {
    let mut w = World::one(AuthKind::Password);
    w.app
        .ssh
        .registry
        .get_mut(&A)
        .unwrap()
        .hold(SecretKind::Password, Secret::new(b"held".to_vec()));
    w.up(A);
    let mut edited = entry_of(7, AuthKind::Password);
    edited.port = 2200;
    w.app.ssh.registry.set_entries(vec![edited]);
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    let ssh = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(ssh));
    assert_eq!(
        restart(&w.rig, &Stop::default()),
        Err(FailReason::Login(LoginStop::NeedsInput { jump: false }))
    );
    let log = lines(&w.rig.log);
    assert!(!log.iter().any(|l| l.starts_with("secret:")), "{log:?}");
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

/// Spec edge case "editing a connection while it is connected (apply on next connect)": the
/// user's Connect after a login stop on a connection whose host was edited reaches the new
/// host, and the connection keeps one place (the old host's leaves).
#[test]
fn a_retry_after_a_login_stop_with_an_edited_host_connects_there_in_one_place() {
    let mut w = World::one(AuthKind::Password);
    let old = w.up(A);
    login_stop(&mut w);
    let mut moved = entry_of(7, AuthKind::Password);
    moved.host = "moved.example".into();
    w.app.ssh.registry.set_entries(vec![moved]);
    w.rig.new_helper();
    registry::retry(&mut w.app, A);
    w.until("connected", |w| {
        matches!(w.state(A), Some(ConnState::Connected { .. }))
    });
    let Some(ConnState::Connected { place }) = w.state(A) else {
        unreachable!()
    };
    assert!(w.app.places.ssh(old).is_none(), "the old host's place left");
    assert_eq!(places_of(&w, A), vec![place], "one place");
    let target = w.app.places.ssh(place).unwrap().target.clone();
    assert!(target.contains("moved.example"), "{target}");
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

/// An Edit of the host made while a dropped connection waits for the user counts for its Retry.
#[test]
fn a_retry_after_a_drop_with_an_edited_host_connects_there() {
    let mut w = World::one(AuthKind::Password);
    w.up(A);
    for h in w.rig.handles.lock().unwrap().iter() {
        h.kill();
    }
    w.until("the drop", |w| {
        matches!(
            w.state(A),
            Some(ConnState::Failed {
                fail: Fail::Offline,
                ..
            })
        )
    });
    let mut moved = entry_of(7, AuthKind::Password);
    moved.host = "moved.example".into();
    w.app.ssh.registry.set_entries(vec![moved]);
    w.rig.new_helper();
    registry::retry(&mut w.app, A);
    w.until("connected", |w| {
        matches!(w.state(A), Some(ConnState::Connected { .. }))
    });
    let Some(ConnState::Connected { place }) = w.state(A) else {
        unreachable!()
    };
    let target = w.app.places.ssh(place).unwrap().target.clone();
    assert!(target.contains("moved.example"), "{target}");
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

/// A reconnect connector whose every launch ends with the error `err` makes.
struct LaunchFails(fn() -> ConnectError);

impl Connector for LaunchFails {
    fn master_alive(&mut self) -> bool {
        true
    }

    fn launch(&mut self, _: bool, _: &Stop) -> Launch {
        Launch {
            result: Err((self.0)()),
            installed: false,
        }
    }
}

struct NoWait;

impl vr_remote::supervisor::Clock for NoWait {
    fn wait(&mut self, _: Duration, _: &Stop) {}
}

/// The link of `place` drops and its reconnects end with `err` (retried until they give up, or
/// at once when not worth retrying).
fn ends_with(w: &mut World, place: PlaceId, err: fn() -> ConnectError) {
    let crate::places::SshState::Live(live) = &mut w.app.places.ssh_mut(place).unwrap().state
    else {
        panic!("a live place");
    };
    // The connect's supervisor has ended before the drop, so this one alone writes the link
    // state after it (a halted supervisor whose thread starts after the drop would still mark
    // the link reconnecting, and this one would take that for a stale drop and start nothing).
    if let Some(old) = live.life.as_mut().and_then(|l| l.take_supervisor()) {
        old.stop();
    }
    let fs = vr_remote::fs::RemoteFs::new(live.remote.clone());
    let sup =
        vr_remote::supervisor::Supervisor::start(fs, Box::new(LaunchFails(err)), Box::new(NoWait));
    live.life = Some(crate::remote::lifecycle::life_with(&live.remote, Some(sup)));
    drop_and_agree(w);
    until_stopped(w);
}

/// Retry on a connection that kept its place after its reconnects ended: after an Edit of its
/// target, or after an end its reconnects cannot get past (the server's helper version), the
/// link is built again from the saved entry; a passing failure of an unedited entry only runs
/// its reconnects once more.
#[test]
fn a_retry_of_a_kept_place_rebuilds_the_link_after_an_edit_or_a_version_end() {
    let gave_up: fn() -> ConnectError = || ConnectError::HashMismatch;
    let version: fn() -> ConnectError = || ConnectError::Proto { server: 9 };
    for (end, edit, rebuilds) in [
        (gave_up, true, true),
        (version, false, true),
        (gave_up, false, false),
    ] {
        let mut w = World::one(AuthKind::Default);
        let old = w.up(A);
        ends_with(&mut w, old, end);
        if edit {
            let mut edited = entry_of(7, AuthKind::Default);
            edited.port = 2200;
            w.app.ssh.registry.set_entries(vec![edited]);
        }
        w.rig.new_helper();
        registry::retry(&mut w.app, A);
        let busy = registry::list(&w.app)[0].busy();
        assert_eq!(busy, rebuilds, "a new connect: edit {edit}");
        if rebuilds {
            w.until("connected again", |w| {
                matches!(w.state(A), Some(ConnState::Connected { .. }))
            });
            let Some(ConnState::Connected { place }) = w.state(A) else {
                unreachable!()
            };
            assert_eq!(places_of(&w, A), vec![place], "one place: edit {edit}");
            let target = w.app.places.ssh(place).unwrap().target.clone();
            assert_eq!(target.contains(":2200"), edit, "{target}");
            assert_eq!(place == old, !edit, "the same target takes its place again");
        }
        disconnect(&mut w.app, A);
        crate::remote::wait_closed(&mut w.app);
    }
}

/// The place a login-stop retry left behind, whose new connect failed, is closed by Disconnect
/// and by Remove.
#[test]
fn a_place_left_by_a_failed_login_stop_retry_is_closed_by_disconnect_and_remove() {
    for removing in [false, true] {
        let mut w = World::one(AuthKind::Password);
        let place = w.up(A);
        login_stop(&mut w);
        // No helper for the new connect: it fails after the login.
        registry::retry(&mut w.app, A);
        w.until("the retry failed", |w| {
            !registry::list(&w.app)[0].busy()
                && matches!(w.state(A), Some(ConnState::Failed { .. }))
        });
        assert!(
            w.app.places.ssh(place).is_some(),
            "kept for the next connect"
        );
        if removing {
            remove(&mut w.app, A).expect("removed");
        } else {
            disconnect(&mut w.app, A);
        }
        assert!(w.app.places.ssh(place).is_none(), "removing {removing}");
        crate::remote::wait_closed(&mut w.app);
    }
}

/// D-SSH2-5: Remove drops the held secret first, also the copy the connection's restarts read.
#[test]
fn remove_drops_the_held_secret_the_restarts_read() {
    let mut w = World::one(AuthKind::Password);
    w.app
        .ssh
        .registry
        .get_mut(&A)
        .unwrap()
        .hold(SecretKind::Password, Secret::new(b"held".to_vec()));
    w.up(A);
    let live = w.app.ssh.registry.get_mut(&A).unwrap().live.as_ref();
    let cell = live.expect("up").held.clone();
    assert!(crate::ssh_conn::connector::lock(&cell).is_some());
    remove(&mut w.app, A).expect("removed");
    assert!(
        crate::ssh_conn::connector::lock(&cell).is_none(),
        "the restarts' copy is gone"
    );
    crate::remote::wait_closed(&mut w.app);
}

/// FR-DISC: a failed retry leaves its place for the next connect with no live link; the row's
/// menu offers Disconnect after item 1 and Disconnect ends that place (no orphan).
#[test]
fn a_failed_retry_place_without_a_link_offers_disconnect_in_the_row_menu() {
    use crate::commands::explorer_menu::{MenuAction, open_ssh};
    use crate::ssh_conn::model::SshAction;
    let mut w = World::one(AuthKind::Password);
    let place = w.up(A);
    login_stop(&mut w);
    registry::retry(&mut w.app, A);
    w.until("the retry failed", |w| {
        !registry::list(&w.app)[0].busy() && matches!(w.state(A), Some(ConnState::Failed { .. }))
    });
    assert!(w.app.places.ssh(place).is_some(), "kept");
    assert!(
        registry::list(&w.app)[0].live.is_none(),
        "the kept place has no live link"
    );
    crate::ssh_conn::actions::show_section(&mut w.app);
    open_ssh(&mut w.app, A, false, 1, 1);
    let items = &w.app.explorer.menu.as_ref().expect("menu").items;
    assert_eq!(items[1].action, MenuAction::Ssh(SshAction::Disconnect, A));
    assert!(items[1].enabled);
    w.app.explorer.menu = None;
    crate::ssh_conn::actions::run(&mut w.app, SshAction::Disconnect, A);
    assert!(w.app.places.ssh(place).is_none(), "no orphan place");
    crate::remote::wait_closed(&mut w.app);
}

// ---- D-SSH2-88: the typed secret the keyring refused reaches the reconnects ----

/// The in-memory keyring whose writes wait at a gate the test holds (a keyring busy on its
/// unlock prompt) before the inner store answers them.
struct GatedSets {
    inner: Arc<MemoryStore>,
    gate: Mutex<()>,
}

impl SecretStore for GatedSets {
    fn kind(&self) -> StoreKind {
        self.inner.kind()
    }

    fn get(&self, id: &ConnId, kind: SecretKind) -> Result<Option<StoredSecret>, StoreError> {
        self.inner.get(id, kind)
    }

    fn set(&self, id: &ConnId, kind: SecretKind, secret: &StoredSecret) -> Result<(), StoreError> {
        drop(self.gate.lock().unwrap_or_else(|e| e.into_inner()));
        self.inner.set(id, kind, secret)
    }

    fn delete(&self, id: &ConnId, kind: SecretKind) -> Result<(), StoreError> {
        self.inner.delete(id, kind)
    }
}

/// A window with connection `A` (password sign-in on host.example) whose keyring refuses every
/// write, each one only after the test lets the returned gate go.
fn refusing_world() -> (World, Arc<GatedSets>) {
    let mut entry = entry_of(7, AuthKind::Password);
    entry.host = "host.example".into();
    let mut w = World::new(vec![entry]);
    w.store.fail(MemOp::Set, Some(StoreError::Locked));
    let sets = Arc::new(GatedSets {
        inner: w.store.clone(),
        gate: Mutex::new(()),
    });
    w.app.ssh.registry.set_secret_store(sets.clone());
    (w, sets)
}

/// The user connects `A` and types `typed` at its password prompt; with `helper` the connection
/// comes up, else it fails after the login.
fn connect_typed(w: &mut World, typed: &str, helper: bool) {
    if helper {
        w.rig.new_helper();
    }
    w.rig.hold_login.store(true, Ordering::SeqCst);
    registry::connect(&mut w.app, A, Started::User);
    w.until("registered", |w| {
        !w.rig.registered.lock().unwrap().is_empty()
    });
    ask_connect(w, PromptClass::Password, "c");
    let asked = |e: &ConnEvent| match e {
        ConnEvent::AskSecret { attempt, .. } => Some(*attempt),
        _ => None,
    };
    w.until("asked", |w| w.events.iter().any(|e| asked(e).is_some()));
    let n = w.events.iter().find_map(asked).unwrap();
    let secret = Secret::new(typed.as_bytes().to_vec());
    registry::answer_secret(&mut w.app, A, n, Some(secret));
    assert!(lines(&w.rig.log).contains(&format!("secret:c:{typed}")));
    w.rig.hold_login.store(false, Ordering::SeqCst);
    if helper {
        w.until("connected", |w| {
            matches!(w.state(A), Some(ConnState::Connected { .. }))
        });
    } else {
        w.until("failed after the login", |w| {
            !registry::list(&w.app)[0].busy()
                && matches!(w.state(A), Some(ConnState::Failed { .. }))
        });
    }
}

/// The held-secret cell the live connection's restarts read.
fn restarts_cell(w: &mut World) -> SharedHeld {
    let v = w.app.ssh.registry.get_mut(&A).unwrap();
    v.live.as_ref().expect("up").held.clone()
}

fn cell_text(cell: &SharedHeld) -> Option<String> {
    let held = crate::ssh_conn::connector::lock(cell);
    held.as_ref()
        .map(|h| String::from_utf8_lossy(h.secret.expose()).to_string())
}

fn holds(w: &World) -> bool {
    registry::list(&w.app)
        .first()
        .is_some_and(|v| v.holds_secret())
}

/// D-SSH2-88: a password the user typed, which the keyring refused only after the connection
/// became a place, is given by the connection's reconnects without asking anyone.
#[test]
fn a_typed_secret_the_keyring_refused_after_the_place_reaches_the_reconnects() {
    let (mut w, sets) = refusing_world();
    let gate = sets.gate.lock().unwrap();
    connect_typed(&mut w, "typed", true);
    let cell = restarts_cell(&mut w);
    assert_eq!(cell_text(&cell), None, "the place came before the refusal");
    drop(gate);
    w.until("held", holds);
    assert_eq!(cell_text(&cell).as_deref(), Some("typed"));
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    restart(&w.rig, &Stop::default()).expect("up");
    let log = lines(&w.rig.log);
    assert!(log.contains(&"secret:101:typed".to_string()), "{log:?}");
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

/// D-SSH2-88: the reconnects' copy goes as the held secret goes: when ssh rejects it on a
/// reconnect, on an Edit of a binding field, on Disconnect and on Remove; when the place
/// closes, the restarts of the ending connection get nothing either.
#[test]
fn the_reconnects_copy_goes_on_rejection_edit_disconnect_remove_and_place_close() {
    for how in ["rejected", "edit", "disconnect", "remove", "close"] {
        let (mut w, sets) = refusing_world();
        let gate = sets.gate.lock().unwrap();
        connect_typed(&mut w, "typed", true);
        let cell = restarts_cell(&mut w);
        drop(gate);
        w.until("held", holds);
        assert!(cell_text(&cell).is_some(), "{how}: the restarts' copy");
        match how {
            "rejected" => {
                let p = PromptClass::Password;
                w.rig.prompts.lock().unwrap().push_back(p);
                let refused = FailReason::Login(LoginStop::AuthFailed);
                w.rig.outcomes.lock().unwrap().push_back(Err(refused));
                drop_and_agree(&mut w);
                until_stopped(&mut w);
                assert!(lines(&w.rig.log).contains(&"secret:101:typed".to_string()));
            }
            "edit" => {
                let mut moved = registry::list(&w.app)[0].entry.clone();
                moved.host = "moved.example".into();
                w.app.ssh.registry.set_entries(vec![moved]);
            }
            "disconnect" => disconnect(&mut w.app, A),
            "remove" => remove(&mut w.app, A).expect("removed"),
            _ => {
                let Some(ConnState::Connected { place }) = w.state(A) else {
                    panic!("up");
                };
                crate::remote::lifecycle::disconnect_place(&mut w.app, place);
            }
        }
        assert_eq!(cell_text(&cell), None, "{how}: the restarts' copy is gone");
        if how != "close" {
            assert!(!holds(&w), "{how}: the held secret is gone");
        }
        if matches!(how, "rejected" | "edit") {
            disconnect(&mut w.app, A);
        }
        crate::remote::wait_closed(&mut w.app);
    }
}

/// SEC-S2-9: a password typed for one binding, refused by the keyring after a connection made
/// with another binding came up, is held for the saved entry it matches but never reaches that
/// connection's reconnects.
#[test]
fn a_late_held_secret_of_another_binding_never_reaches_the_reconnects() {
    let (mut w, sets) = refusing_world();
    let gate = sets.gate.lock().unwrap();
    connect_typed(&mut w, "typed", false);
    let saved = registry::list(&w.app)[0].entry.clone();
    let mut moved = saved.clone();
    moved.host = "moved.example".into();
    w.app.ssh.registry.set_entries(vec![moved]);
    w.up(A);
    w.app.ssh.registry.set_entries(vec![saved]);
    let cell = restarts_cell(&mut w);
    drop(gate);
    w.until("held", holds);
    assert_eq!(cell_text(&cell), None, "bound to another entry");
    w.rig
        .prompts
        .lock()
        .unwrap()
        .push_back(PromptClass::Password);
    let ssh = FailReason::Login(LoginStop::AuthFailed);
    w.rig.outcomes.lock().unwrap().push_back(Err(ssh));
    assert_eq!(
        restart(&w.rig, &Stop::default()),
        Err(FailReason::Login(LoginStop::NeedsInput { jump: false }))
    );
    let log = lines(&w.rig.log);
    let given: Vec<&String> = log.iter().filter(|l| l.starts_with("secret:")).collect();
    assert_eq!(given, vec!["secret:c:typed"], "only the connect's own");
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

/// AC-11: an Edit of a binding field saved while the keyring write runs leaves nothing held,
/// for the user's connects and for the reconnects.
#[test]
fn an_edit_while_the_keyring_write_runs_holds_nothing_for_the_reconnects() {
    let (mut w, sets) = refusing_world();
    let gate = sets.gate.lock().unwrap();
    connect_typed(&mut w, "typed", true);
    let cell = restarts_cell(&mut w);
    let mut moved = registry::list(&w.app)[0].entry.clone();
    moved.host = "moved.example".into();
    w.app.ssh.registry.set_entries(vec![moved]);
    drop(gate);
    w.until("the write ended", |w| !registry::list(&w.app)[0].storing());
    assert!(!holds(&w));
    assert_eq!(cell_text(&cell), None);
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}

// ---- D-SSH2-89: a held secret dropped while the keyring write runs stays dropped ----

fn asks(w: &World) -> usize {
    let asked = |e: &&ConnEvent| matches!(e, ConnEvent::AskSecret { .. });
    w.events.iter().filter(asked).count()
}

/// D-SSH2-89: Disconnect while the keyring write of the typed password still runs; the keyring
/// refuses it after: nothing is held, the restarts' cell stays empty and the next Connect asks.
#[test]
fn a_disconnect_while_the_keyring_write_runs_leaves_nothing_held_and_the_next_connect_asks() {
    let (mut w, sets) = refusing_world();
    let gate = sets.gate.lock().unwrap();
    connect_typed(&mut w, "typed", true);
    let cell = restarts_cell(&mut w);
    disconnect(&mut w.app, A);
    drop(gate);
    w.until("the write ended", |w| !registry::list(&w.app)[0].storing());
    assert!(!holds(&w), "dropped by the Disconnect");
    assert_eq!(cell_text(&cell), None);
    crate::remote::wait_closed(&mut w.app);

    w.rig.hold_login.store(true, Ordering::SeqCst);
    let before = w.rig.registered.lock().unwrap().len();
    let asked = asks(&w);
    registry::connect(&mut w.app, A, Started::User);
    w.until("registered", |w| {
        w.rig.registered.lock().unwrap().len() > before
    });
    ask_connect(&w, PromptClass::Password, "u");
    w.until("asked", |w| asks(w) > asked);
    assert!(!lines(&w.rig.log).contains(&"secret:u:typed".to_string()));
    registry::stop(&mut w.app, A);
    w.until("stopped", |w| !registry::list(&w.app)[0].busy());
}

/// SEC-S2-10: Remove while an attempt still runs keeps the view until that attempt ends; a
/// keyring write of a typed password refused meanwhile holds nothing.
#[test]
fn a_remove_whose_view_stays_for_an_attempt_holds_nothing_when_the_write_is_refused_later() {
    let (mut w, sets) = refusing_world();
    let gate = sets.gate.lock().unwrap();
    connect_typed(&mut w, "typed", false);
    let rig = w.rig.clone();
    let helper = rig.helper_gate.lock().unwrap();
    w.rig.new_helper();
    registry::connect(&mut w.app, A, Started::User);
    w.until("starting the helper", |w| {
        matches!(w.state(A), Some(ConnState::Busy(Busy::StartingHelper)))
    });
    remove(&mut w.app, A).expect("removed");
    assert_eq!(registry::list(&w.app).len(), 1, "kept for its attempt");
    drop(gate);
    w.until("the write ended", |w| !registry::list(&w.app)[0].storing());
    assert!(!holds(&w), "dropped by the Remove");
    drop(helper);
    w.until("the view is gone", |w| registry::list(&w.app).is_empty());
    crate::remote::wait_closed(&mut w.app);
}

/// A retry that builds the link again takes the old connection out: its restarts get no held
/// secret while it retires; the view keeps it for the new connect.
#[test]
fn a_retry_that_rebuilds_the_link_empties_the_old_restarts_cell() {
    let mut w = World::one(AuthKind::Password);
    w.app
        .ssh
        .registry
        .get_mut(&A)
        .unwrap()
        .hold(SecretKind::Password, Secret::new(b"held".to_vec()));
    let old = w.up(A);
    let cell = restarts_cell(&mut w);
    assert_eq!(cell_text(&cell).as_deref(), Some("held"));
    ends_with(&mut w, old, || ConnectError::Proto { server: 9 });
    w.rig.new_helper();
    registry::retry(&mut w.app, A);
    assert!(registry::list(&w.app)[0].busy(), "a new connect");
    assert_eq!(cell_text(&cell), None, "the old restarts' copy");
    assert!(holds(&w), "kept for the new connect");
    w.until("connected again", |w| {
        matches!(w.state(A), Some(ConnState::Connected { .. }))
    });
    disconnect(&mut w.app, A);
    crate::remote::wait_closed(&mut w.app);
}
