//! The attempt machine on a fake backend: prompt policy, secrets, host keys, stop, failures,
//! the per-connection lock and the place from a connection that came up; and the real backend
//! against `fake-ssh` for the one `ssh -G` per connect.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use super::*;
use crate::app::App;
use crate::ssh_conn::model::{
    AskWhy, AuthKind, Busy, ConnEvent, ConnState, NoticeKind, SecretKind, SecretStore, Started,
    StoreError, StoreKind, StoredSecret, TestOk,
};
use crate::ssh_conn::registry::{self, HOST_KEY_WAIT};
use crate::ssh_conn::secret_store::{self, MemOp, MemoryStore};

type Log = Arc<Mutex<Vec<String>>>;

fn push(log: &Log, s: impl Into<String>) {
    log.lock().unwrap().push(s.into());
}

fn has(log: &Log, s: &str) -> bool {
    log.lock().unwrap().iter().any(|l| l == s)
}

fn count(log: &Log, s: &str) -> usize {
    log.lock().unwrap().iter().filter(|l| *l == s).count()
}

/// Records how each question was answered: `secret:<tag>:<text>`, `confirm:<tag>`,
/// `refuse:<tag>`.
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

/// Shared between the test and every fake of one backend.
#[derive(Default)]
struct Rig {
    log: Log,
    /// Questions waiting for the next poll.
    inbox: Mutex<Vec<Question>>,
    /// `(pid, attempt, entry, names)` of each registration.
    registered: Mutex<Vec<(i32, u64, SavedConnection, GHost)>>,
    /// What the master's config read gives as ssh's names (default: [`names`]).
    names: Mutex<Option<Result<GHost, SshNamesError>>>,
    /// What each `wait_up` returns, in order; it waits while the queue is empty.
    waits: Mutex<VecDeque<Result<(), MasterExit>>>,
    master_err: Mutex<Option<MasterError>>,
    exe_err: Mutex<Option<io::ErrorKind>>,
    /// What the master printed (its stderr, then ssh's own lines).
    tail: Mutex<Vec<u8>>,
    /// ssh's own lines while the master runs.
    own: Mutex<Vec<u8>>,
    keeps_host_keys: Mutex<bool>,
    helper: Mutex<Option<Result<Remote, ConnectError>>>,
    root: Mutex<Option<Result<PathBuf, String>>>,
    cm_dirs: Mutex<Vec<PathBuf>>,
}

impl Rig {
    fn new() -> Arc<Rig> {
        let rig = Rig::default();
        *rig.keeps_host_keys.lock().unwrap() = true;
        Arc::new(rig)
    }

    fn ask(&self, attempt: u64, class: PromptClass, tag: &str) {
        self.inbox.lock().unwrap().push(Question {
            attempt,
            class,
            reply: Box::new(FakeReply {
                log: self.log.clone(),
                tag: tag.into(),
            }),
        });
    }

    fn wait_result(&self, r: Result<(), MasterExit>) {
        self.waits.lock().unwrap().push_back(r);
    }

    fn attempts(&self) -> Vec<u64> {
        self.registered
            .lock()
            .unwrap()
            .iter()
            .map(|(_, a, _, _)| *a)
            .collect()
    }
}

struct FakeQuestions(Arc<Rig>);

impl Questions for FakeQuestions {
    fn master_env(&self, _exe: &Path) -> Vec<(OsString, OsString)> {
        Vec::new()
    }

    fn register(&mut self, pid: i32, attempt: u64, entry: &SavedConnection, names: &GHost) {
        self.0
            .registered
            .lock()
            .unwrap()
            .push((pid, attempt, entry.clone(), names.clone()));
    }

    fn poll(&mut self) -> Vec<Question> {
        std::mem::take(&mut *self.0.inbox.lock().unwrap())
    }
}

struct FakeMaster(Arc<Rig>);

impl MasterHandle for FakeMaster {
    fn pid(&self) -> i32 {
        4242
    }

    fn names(&self) -> Result<GHost, SshNamesError> {
        self.0
            .names
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Ok(names()))
    }

    fn keeps_host_keys(&self) -> bool {
        *self.0.keeps_host_keys.lock().unwrap()
    }

    fn wait_up(
        &self,
        _link: &Link,
        _deadline: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), MasterExit> {
        loop {
            // As the real master: a stop is seen before a result.
            if cancel.load(Ordering::SeqCst) {
                return Err(MasterExit::Other(None));
            }
            if let Some(r) = self.0.waits.lock().unwrap().pop_front() {
                return r;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn exited(&self) -> bool {
        true
    }

    fn stderr_tail(&self) -> Vec<u8> {
        self.0.tail.lock().unwrap().clone()
    }

    fn own_lines_now(&self) -> OwnLinesNow {
        let rig = self.0.clone();
        Arc::new(move || rig.own.lock().unwrap().clone())
    }

    fn end(self: Box<Self>, _link: &Link) {
        push(&self.0.log, "end");
    }
}

struct FakeBackend(Arc<Rig>);

impl Backend for FakeBackend {
    fn askpass_exe(&self) -> io::Result<PathBuf> {
        match *self.0.exe_err.lock().unwrap() {
            Some(kind) => Err(io::Error::from(kind)),
            None => Ok(PathBuf::from("/usr/bin/vr-ide")),
        }
    }

    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        push(&self.0.log, "plan");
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

    fn questions(&self, cm_dir: &Path) -> io::Result<Box<dyn Questions>> {
        self.0.cm_dirs.lock().unwrap().push(cm_dir.to_path_buf());
        Ok(Box::new(FakeQuestions(self.0.clone())))
    }

    fn spawn_master(
        &self,
        _link: &Link,
        _spec: &MasterSpec,
        _cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        push(&self.0.log, "spawn");
        if let Some(e) = self.0.master_err.lock().unwrap().clone() {
            return Err(e);
        }
        Ok(Box::new(FakeMaster(self.0.clone())))
    }

    fn start_helper(
        &self,
        _link: &Link,
        _opts: ConnectOptions,
        steps: Sender<Step>,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        push(&self.0.log, "helper");
        let _ = steps.send(Step::Uploading {
            sent: 50,
            total: 100,
        });
        self.0
            .helper
            .lock()
            .unwrap()
            .take()
            .unwrap_or(Err(ConnectError::MasterGone))
    }

    fn open_root(&self, _remote: &Remote, folder: &Path) -> Result<PathBuf, String> {
        let root = self
            .0
            .root
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| Ok(folder.to_path_buf()));
        push(&self.0.log, "root");
        root
    }
}

/// A window with one saved connection on the fake backend and an in-memory keyring.
struct World {
    app: App,
    rig: Arc<Rig>,
    /// The backend the registry runs on; each running attempt's worker holds a clone.
    backend: Arc<FakeBackend>,
    store: Arc<MemoryStore>,
    state: tempfile::TempDir,
    events: Vec<ConnEvent>,
}

/// ssh's names for [`entry`]: user `dev`, host name `box.example`, no alias, port 22.
fn names() -> GHost {
    GHost {
        user: "dev".into(),
        hostname: "box.example".into(),
        host_key_alias: None,
        port: 22,
    }
}

fn entry(auth: AuthKind) -> SavedConnection {
    SavedConnection {
        id: ConnId([7; 16]),
        name: "box".into(),
        host: "box.example".into(),
        port: 22,
        user: Some("dev".into()),
        auth,
        start_folder: Some(PathBuf::from("/srv/app")),
        has_password: false,
        has_passphrase: false,
    }
}

impl World {
    fn new(auth: AuthKind) -> World {
        World::with(vec![entry(auth)])
    }

    fn with(entries: Vec<SavedConnection>) -> World {
        let mut app = crate::app_tests::empty_app();
        let state = crate::tmp_tests::short_dir("a-");
        app.state_dir = Some(state.path().to_path_buf());
        let rig = Rig::new();
        let store = Arc::new(MemoryStore::new(StoreKind::SecretService));
        let reg = &mut app.ssh.registry;
        let backend = Arc::new(FakeBackend(rig.clone()));
        reg.set_backend(backend.clone());
        reg.set_secret_store(store.clone());
        reg.set_entries(entries);
        World {
            app,
            rig,
            backend,
            store,
            state,
            events: Vec::new(),
        }
    }

    fn id(&self) -> ConnId {
        ConnId([7; 16])
    }

    /// Writes `e` into the store file under its own id (`Store::save` makes a new one): a typed
    /// secret stays only for an entry the file lists.
    fn save_entry(&self, e: &SavedConnection) {
        use crate::ssh_conn::store::{Draft, Store};
        let store = Store::new(self.state.path());
        let saved = store.save(None, &Draft::of(e), self.state.path()).unwrap();
        let text = std::fs::read_to_string(store.path()).unwrap();
        let text = text.replace(&saved.conn.id.to_string(), &e.id.to_string());
        std::fs::write(store.path(), text).unwrap();
        assert!(store.load().unwrap().get(&e.id).is_some());
    }

    fn state(&self) -> ConnState {
        let id = self.id();
        registry::list(&self.app)
            .iter()
            .find(|v| v.entry.id == id)
            .unwrap()
            .state
            .clone()
    }

    fn view(&mut self) -> &mut registry::ConnView {
        let id = self.id();
        self.app.ssh.registry.get_mut(&id).unwrap()
    }

    fn tick_at(&mut self, now: Instant) {
        registry::tick(&mut self.app, now);
        self.events.extend(registry::take_events(&mut self.app));
    }

    /// Ticks until `done` holds (at most 5 s).
    fn until(&mut self, what: &str, done: impl Fn(&World) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            self.tick_at(Instant::now());
            if done(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Connects and waits until the master's questions are admitted; returns the attempt.
    fn connect(&mut self, started: Started) -> u64 {
        let before = self.rig.attempts().len();
        let id = self.id();
        registry::connect(&mut self.app, id, started);
        self.until("registration", |w| w.rig.attempts().len() > before);
        *self.rig.attempts().last().unwrap()
    }

    fn settle(&mut self, what: &str) {
        self.until(what, |w| !w.app.ssh.registry.list()[0].busy());
    }

    fn failed(&self) -> Option<Fail> {
        match self.state() {
            ConnState::Failed { fail, .. } => Some(fail),
            _ => None,
        }
    }

    fn lock_free(&self) -> bool {
        lock_id(self.state.path(), &self.id()).unwrap().is_some()
    }

    fn put_secret(&self, kind: SecretKind, text: &str, e: &SavedConnection) {
        let stored = StoredSecret {
            binding: secret_store::binding(e, kind),
            secret: Secret::new(text.as_bytes().to_vec()),
        };
        self.store.set(&e.id, kind, &stored).unwrap();
    }

    fn asked_secret(&self) -> Option<AskWhy> {
        self.events.iter().find_map(|e| match e {
            ConnEvent::AskSecret { why, .. } => Some(*why),
            _ => None,
        })
    }

    fn asked_host_key(&self) -> bool {
        self.events
            .iter()
            .any(|e| matches!(e, ConnEvent::AskHostKey { .. }))
    }
}

fn sets(store: &MemoryStore) -> usize {
    store
        .calls()
        .iter()
        .filter(|(op, _, _)| *op == MemOp::Set)
        .count()
}

// ---- (1) attempt state, connect and stop ----

#[test]
fn failed_attempt_ends_master_releases_lock_and_removes_its_folder() {
    let mut w = World::new(AuthKind::Default);
    w.connect(Started::User);
    assert_eq!(w.state(), ConnState::Busy(Busy::Connecting));
    assert!(!w.lock_free(), "the lock is held while the attempt runs");
    *w.rig.tail.lock().unwrap() = b"ssh: connect to host box.example port 22: refused\n".to_vec();
    w.rig.wait_result(Err(MasterExit::Refused));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::Unreachable));
    match w.state() {
        ConnState::Failed { details, .. } => {
            assert_eq!(
                details.as_deref(),
                Some("ssh: connect to host box.example port 22: refused")
            );
        }
        s => panic!("{s:?}"),
    }
    assert_eq!(count(&w.rig.log, "end"), 1, "the master was ended once");
    assert!(w.lock_free(), "the lock is released after the attempt");
    let dir = w.rig.cm_dirs.lock().unwrap()[0].clone();
    assert!(!dir.exists(), "the control socket folder is removed");
}

#[test]
fn every_failure_after_the_master_started_ends_it() {
    let exits = [
        MasterExit::HostKeyChanged,
        MasterExit::HostKeyFailed,
        MasterExit::AuthFailed,
        MasterExit::Timeout,
        MasterExit::ForkedAway,
        MasterExit::Other(Some(1)),
    ];
    for exit in exits {
        let mut w = World::new(AuthKind::Default);
        w.connect(Started::User);
        w.rig.wait_result(Err(exit));
        w.settle("failure");
        assert_eq!(count(&w.rig.log, "end"), 1, "{exit:?}");
        assert!(w.lock_free(), "{exit:?}");
    }
    // The helper fails after the login.
    let mut w = World::new(AuthKind::Default);
    w.connect(Started::User);
    w.rig.wait_result(Ok(()));
    w.settle("helper failure");
    assert!(has(&w.rig.log, "helper"));
    assert_eq!(w.failed(), Some(Fail::Offline));
    assert_eq!(count(&w.rig.log, "end"), 1);
    assert!(w.lock_free());
}

#[test]
fn master_start_errors_map_to_their_failures() {
    let cases = [
        (MasterError::NoSsh, Fail::SshTooOld { version: None }),
        (
            MasterError::TooOld {
                version: Some("8.2".into()),
            },
            Fail::SshTooOld {
                version: Some("8.2".into()),
            },
        ),
        (MasterError::BadWord("x"), Fail::InvalidEntry),
        (MasterError::Running, Fail::HelperFailed { detail: None }),
    ];
    for (err, fail) in cases {
        let mut w = World::new(AuthKind::Default);
        *w.rig.master_err.lock().unwrap() = Some(err);
        let id = w.id();
        registry::connect(&mut w.app, id, Started::User);
        w.settle("failure");
        assert_eq!(w.failed(), Some(fail));
        assert!(!has(&w.rig.log, "end"), "no master was started");
        assert!(w.lock_free());
    }
}

#[test]
fn stop_while_waiting_for_the_login_ends_idle_not_failed() {
    let mut w = World::new(AuthKind::Default);
    w.connect(Started::User);
    let id = w.id();
    registry::stop(&mut w.app, id);
    assert_eq!(
        w.state(),
        ConnState::Busy(Busy::Connecting),
        "busy until the worker is done"
    );
    w.settle("stop");
    assert_eq!(w.state(), ConnState::Idle);
    assert_eq!(count(&w.rig.log, "end"), 1);
    assert!(w.lock_free());
}

#[test]
fn connect_twice_or_while_another_window_holds_the_lock() {
    let mut w = World::new(AuthKind::Default);
    let n = w.connect(Started::User);
    let id = w.id();
    registry::connect(&mut w.app, id, Started::User);
    w.tick_at(Instant::now());
    assert_eq!(w.rig.attempts(), vec![n], "a second connect is a no-op");
    w.rig.wait_result(Err(MasterExit::Refused));
    w.settle("failure");

    let other = lock_id(w.state.path(), &id).unwrap().expect("free");
    registry::connect(&mut w.app, id, Started::User);
    assert_eq!(w.failed(), Some(Fail::OtherWindow));
    drop(other);
}

/// A child another thread forked, held between its fork and its exec until dropped: it holds a
/// copy of every fd of this process, close-on-exec ones too, as each ssh spawn does for a moment.
struct PausedFork {
    go: Option<std::io::PipeWriter>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl PausedFork {
    fn start() -> PausedFork {
        use std::io::Read;
        use std::os::unix::process::CommandExt;
        let (mut ready_r, ready_w) = std::io::pipe().unwrap();
        let (go_r, go_w) = std::io::pipe().unwrap();
        let thread = std::thread::spawn(move || {
            let mut cmd = std::process::Command::new("true");
            // SAFETY: the hook makes only async-signal-safe calls (one write, one read).
            unsafe {
                cmd.pre_exec(move || {
                    let _ = rustix::io::write(&ready_w, b"r");
                    let mut b = [0u8; 1];
                    let _ = rustix::io::read(&go_r, &mut b[..]);
                    Ok(())
                });
            }
            let mut child = cmd.spawn().unwrap();
            child.wait().unwrap();
        });
        let mut b = [0u8; 1];
        ready_r.read_exact(&mut b).unwrap();
        PausedFork {
            go: Some(go_w),
            thread: Some(thread),
        }
    }
}

impl Drop for PausedFork {
    fn drop(&mut self) {
        use std::io::Write;
        if let Some(mut go) = self.go.take() {
            let _ = go.write_all(b"g");
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[test]
fn a_dropped_lock_is_free_while_another_thread_forks() {
    let w = World::new(AuthKind::Default);
    let lock = lock_id(w.state.path(), &w.id()).unwrap().expect("free");
    let fork = PausedFork::start();
    assert!(!w.lock_free(), "a held lock is still refused");
    drop(lock);
    assert!(
        w.lock_free(),
        "a dropped lock is free while a forked child still holds its fd"
    );
    drop(fork);
}

#[test]
fn a_connect_is_not_refused_while_another_thread_forks() {
    let mut w = World::new(AuthKind::Default);
    w.connect(Started::User);
    // The child is forked while the attempt holds the lock, and execs only after the reconnect.
    let fork = PausedFork::start();
    w.rig.wait_result(Err(MasterExit::Refused));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::Unreachable));
    let id = w.id();
    registry::connect(&mut w.app, id, Started::User);
    assert_eq!(
        w.state(),
        ConnState::Busy(Busy::Connecting),
        "a new attempt, not OtherWindow"
    );
    w.rig.wait_result(Err(MasterExit::Refused));
    w.settle("second failure");
    assert_eq!(w.failed(), Some(Fail::Unreachable));
    drop(fork);
}

#[test]
fn a_retry_gets_a_new_attempt_number_and_its_own_questions() {
    let mut w = World::new(AuthKind::Password);
    let first = w.connect(Started::User);
    w.rig.wait_result(Err(MasterExit::Refused));
    w.settle("failure");
    let id = w.id();
    registry::retry(&mut w.app, id);
    w.until("second registration", |w| w.rig.attempts().len() == 2);
    let second = w.rig.attempts()[1];
    assert_ne!(first, second, "a retry never reuses the attempt number");
    let dirs = w.rig.cm_dirs.lock().unwrap().clone();
    assert_eq!(dirs.len(), 2, "each attempt opens its own askpass channel");
    assert_ne!(dirs[0], dirs[1]);
    w.rig.ask(first, PromptClass::Password, "old");
    w.until("stale refusal", |w| has(&w.rig.log, "refuse:old"));
    assert!(
        !w.rig
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("secret:")),
        "a question of the first attempt gets nothing"
    );
    registry::stop(&mut w.app, id);
    w.settle("stop");
}

#[test]
fn each_askpass_channel_has_its_own_token() {
    let token = |q: &AskpassQuestions| {
        q.master_env(Path::new("/usr/bin/vr-ide"))
            .last()
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    let (d1, d2) = (
        crate::tmp_tests::short_dir(".tmp"),
        crate::tmp_tests::short_dir(".tmp"),
    );
    let a = AskpassQuestions::start(d1.path()).unwrap();
    let b = AskpassQuestions::start(d2.path()).unwrap();
    assert_eq!(token(&a).len(), token(&b).len());
    assert_ne!(token(&a), token(&b), "a new attempt never reuses a token");
}

#[test]
fn the_master_is_registered_with_its_pid_entry_and_ssh_s_names() {
    let mut w = World::new(AuthKind::Password);
    let alias = GHost {
        host_key_alias: Some("box-key".into()),
        ..names()
    };
    *w.rig.names.lock().unwrap() = Some(Ok(alias.clone()));
    let n = w.connect(Started::User);
    let reg = w.rig.registered.lock().unwrap().clone();
    assert_eq!(reg.len(), 1);
    let (pid, attempt, e, got) = &reg[0];
    assert_eq!(
        (*pid, *attempt),
        (4242, n),
        "the master's own pid, this attempt"
    );
    assert_eq!(
        *e,
        entry(AuthKind::Password),
        "the entry the master was started for"
    );
    assert_eq!(*got, alias, "ssh's names from the master's config read");
    let id = w.id();
    registry::stop(&mut w.app, id);
    w.settle("stop");
}

#[test]
fn askpass_questions_classify_against_the_registered_entry_and_names() {
    use std::io::Write;
    let dir = crate::tmp_tests::short_dir(".tmp");
    let mut q = AskpassQuestions::start(dir.path()).unwrap();
    // The test process's parent stands in for the master: an in-process client is its child.
    let parent = rustix::process::getppid().map_or(0, |p| p.as_raw_nonzero().get());
    let e = entry(AuthKind::Password);
    q.register(parent, 5, &e, &names());
    let ask = |prompt: &str| {
        let mut s = std::os::unix::net::UnixStream::connect(q.server.socket_path()).unwrap();
        let token = q.token.hex();
        write!(s, "{}\n{}\n{prompt}", askpass::WIRE_VERSION, token.as_str()).unwrap();
        s.shutdown(std::net::Shutdown::Write).unwrap();
        s
    };
    let _a = ask("dev@box.example's password: ");
    let _b = ask("dev@other.example's password: ");
    let _c = ask("Verification code: ");
    let got: Vec<(u64, PromptClass)> = q.poll().into_iter().map(|x| (x.attempt, x.class)).collect();
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(
        got.iter()
            .filter(|(_, c)| *c == PromptClass::Password)
            .count(),
        1,
        "only the prompt for the entry's own user and host is a password prompt: {got:?}"
    );
    assert!(
        got.iter()
            .all(|(a, c)| *a == 5 && (*c == PromptClass::Password || *c == PromptClass::Other))
    );
}

#[test]
fn without_ssh_s_names_the_attempt_ends_and_no_prompt_is_answered() {
    for (err, key) in [
        (SshNamesError::Missing("hostname"), "hostname"),
        (SshNamesError::Malformed("hostkeyalias"), "hostkeyalias"),
    ] {
        let mut w = World::new(AuthKind::Password);
        let e = entry(AuthKind::Password);
        w.put_secret(SecretKind::Password, "pw", &e);
        *w.rig.names.lock().unwrap() = Some(Err(err));
        w.rig.ask(1, PromptClass::Password, "p");
        let id = w.id();
        registry::connect(&mut w.app, id, Started::User);
        w.settle("failure");
        let text = i18n::tf(w.app.lang(), "ssh_attempt.names", &[("key", &key)]);
        assert_eq!(
            w.state(),
            ConnState::Failed {
                fail: Fail::HelperFailed {
                    detail: text_details(&text)
                },
                details: None
            },
            "{key}"
        );
        assert!(w.rig.attempts().is_empty(), "nothing is registered");
        assert!(
            !w.rig
                .log
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.starts_with("secret:") || l.starts_with("confirm:")),
            "no prompt is answered"
        );
        assert!(
            !w.store.calls().iter().any(|(op, _, _)| *op == MemOp::Get),
            "no secret is read from the keyring"
        );
        assert_eq!(count(&w.rig.log, "end"), 1, "the master is ended");
        assert!(w.lock_free());
        let dir = w.rig.cm_dirs.lock().unwrap()[0].clone();
        assert!(!dir.exists(), "the control socket folder is removed");
    }
}

#[test]
fn the_seventeenth_live_connection_is_refused() {
    let entries: Vec<_> = (0..17u8)
        .map(|i| {
            let mut e = entry(AuthKind::Default);
            e.id = ConnId([i; 16]);
            e
        })
        .collect();
    let mut w = World::with(entries.clone());
    for e in &entries[..16] {
        registry::connect(&mut w.app, e.id, Started::User);
    }
    let last = entries[16].id;
    registry::connect(&mut w.app, last, Started::User);
    w.events.extend(registry::take_events(&mut w.app));
    assert!(
        w.events
            .contains(&ConnEvent::Notice(NoticeKind::TooManyConnections, last))
    );
    let view = registry::list(&w.app)
        .iter()
        .find(|v| v.entry.id == last)
        .unwrap();
    assert_eq!(view.state, ConnState::Idle);
    for e in &entries[..16] {
        registry::stop(&mut w.app, e.id);
    }
    w.until("all stopped", |w| {
        registry::list(&w.app).iter().all(|v| !v.busy())
    });
}

// ---- (2) prompt loop and grants ----

#[test]
fn one_secret_per_attempt_and_only_to_the_expected_prompt() {
    let e = entry(AuthKind::Password);
    let mut w = World::new(AuthKind::Password);
    w.put_secret(SecretKind::Password, "pw1", &e);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p1");
    w.until("grant", |w| has(&w.rig.log, "secret:p1:pw1"));
    w.rig.ask(n, PromptClass::Password, "p2");
    w.rig.ask(n, PromptClass::Passphrase, "pp");
    w.rig.ask(n + 100, PromptClass::Password, "stale");
    w.until("refusals", |w| {
        ["p2", "pp", "stale"]
            .iter()
            .all(|t| has(&w.rig.log, &format!("refuse:{t}")))
    });
    let granted = w
        .rig
        .log
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.starts_with("secret:"))
        .count();
    assert_eq!(granted, 1);
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("auth failure");
    assert_eq!(w.failed(), Some(Fail::Rejected(Rejected::Password)));
}

#[test]
fn default_sign_in_never_gets_a_secret() {
    let mut w = World::new(AuthKind::Default);
    w.put_secret(SecretKind::Password, "pw", &entry(AuthKind::Default));
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.rig.ask(n, PromptClass::Passphrase, "pp");
    w.until("refusals", |w| {
        has(&w.rig.log, "refuse:p") && has(&w.rig.log, "refuse:pp")
    });
    assert!(
        !w.store.calls().iter().any(|(op, _, _)| *op == MemOp::Get),
        "the keyring is not even read"
    );
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::NeedsInput { jump: false }));
}

#[test]
fn a_prompt_of_the_other_secret_kind_gets_nothing() {
    for (auth, class, kind) in [
        (
            AuthKind::Key {
                identity: PathBuf::from("/home/dev/.ssh/id_ed25519"),
            },
            PromptClass::Password,
            SecretKind::Password,
        ),
        (
            AuthKind::Password,
            PromptClass::Passphrase,
            SecretKind::Passphrase,
        ),
    ] {
        let mut w = World::new(auth.clone());
        w.put_secret(kind, "wrong-kind", &entry(auth));
        let n = w.connect(Started::User);
        w.rig.ask(n, class.clone(), "w");
        w.until("refusal", |w| has(&w.rig.log, "refuse:w"));
        assert!(
            !w.store.calls().iter().any(|(op, _, _)| *op == MemOp::Get),
            "{class:?}: the keyring is not read"
        );
        w.rig.wait_result(Err(MasterExit::AuthFailed));
        w.settle("failure");
        assert_eq!(
            w.failed(),
            Some(Fail::NeedsInput { jump: false }),
            "{class:?}"
        );
        assert!(
            !w.rig
                .log
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.starts_with("secret:"))
        );
    }
}

#[test]
fn an_unknown_prompt_is_refused_and_needs_input() {
    let mut w = World::new(AuthKind::Password);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Other, "o");
    w.until("refusal", |w| has(&w.rig.log, "refuse:o"));
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::NeedsInput { jump: false }));
}

#[test]
fn a_jump_hosts_prompt_is_refused_unread_and_needs_input_for_the_jump_host() {
    for auth in [
        AuthKind::Default,
        AuthKind::Password,
        AuthKind::Key {
            identity: PathBuf::from("/home/dev/.ssh/id_ed25519"),
        },
    ] {
        let e = entry(auth.clone());
        let mut w = World::new(auth.clone());
        w.put_secret(SecretKind::Password, "pw", &e);
        w.put_secret(SecretKind::Passphrase, "pp", &e);
        let n = w.connect(Started::User);
        w.rig.ask(n, PromptClass::JumpHost, "j");
        w.until("refusal", |w| has(&w.rig.log, "refuse:j"));
        assert!(
            !w.store.calls().iter().any(|(op, _, _)| *op == MemOp::Get),
            "{auth:?}: the keyring is not read"
        );
        // ssh's ProxyJump connection closes, and the master with it.
        w.rig.wait_result(Err(MasterExit::Other(Some(255))));
        w.settle("failure");
        assert_eq!(
            w.failed(),
            Some(Fail::NeedsInput { jump: true }),
            "{auth:?}"
        );
        assert!(
            !w.rig
                .log
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.starts_with("secret:")),
            "{auth:?}"
        );
    }
}

#[test]
fn a_jump_refusal_gives_way_to_the_masters_own_failure() {
    // The jump host logged in another way (its prompt was refused): the master's own prompt
    // comes next, and the master's own failure is the one shown.
    let e = entry(AuthKind::Password);
    let mut w = World::new(AuthKind::Password);
    w.put_secret(SecretKind::Password, "stale", &e);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::JumpHost, "j");
    w.until("jump refusal", |w| has(&w.rig.log, "refuse:j"));
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("grant", |w| has(&w.rig.log, "secret:p:stale"));
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("auth failure");
    assert_eq!(w.failed(), Some(Fail::Rejected(Rejected::Password)));

    let mut w = World::new(AuthKind::Password);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::JumpHost, "j");
    w.until("jump refusal", |w| has(&w.rig.log, "refuse:j"));
    w.rig.ask(n, PromptClass::Other, "o");
    w.until("refusal", |w| has(&w.rig.log, "refuse:o"));
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::NeedsInput { jump: false }));
}

#[test]
fn the_masters_own_unknown_prompt_is_not_a_jump_hosts() {
    let mut w = World::new(AuthKind::Password);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Other, "o");
    w.until("refusal", |w| has(&w.rig.log, "refuse:o"));
    w.rig.wait_result(Err(MasterExit::Other(Some(255))));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::NeedsInput { jump: false }));
}

#[test]
fn askpass_questions_report_a_prompt_from_below_the_masters_child_as_a_jump_hosts() {
    use std::io::{Read, Write};
    let dir = crate::tmp_tests::short_dir(".tmp");
    let mut q = AskpassQuestions::start(dir.path()).unwrap();
    // The test process's grandparent stands in for the master: an in-process client is then
    // below the master's child, as a ProxyJump ssh's askpass child is.
    let parent = rustix::process::getppid().map_or(0, |p| p.as_raw_nonzero().get());
    let stat = std::fs::read(format!("/proc/{parent}/stat")).unwrap();
    let grandparent = askpass::parse_stat_ppid(&stat).unwrap();
    assert!(grandparent > 0);
    let e = entry(AuthKind::Password);
    q.register(grandparent, 5, &e, &names());
    let mut s = std::os::unix::net::UnixStream::connect(q.server.socket_path()).unwrap();
    let token = q.token.hex();
    write!(
        s,
        "{}\n{}\ndev@box.example's password: ",
        askpass::WIRE_VERSION,
        token.as_str()
    )
    .unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let mut got = q.poll();
    assert_eq!(got.len(), 1);
    let x = got.pop().unwrap();
    assert_eq!((x.attempt, x.class), (5, PromptClass::JumpHost));
    assert!(x.reply.secret(Secret::new(b"pw".to_vec())).is_err());
    let mut out = Vec::new();
    s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let _ = s.read_to_end(&mut out);
    assert_eq!(out, b"", "closed without a reply");
}

#[test]
fn an_otp_prompt_after_a_granted_password_needs_input() {
    let e = entry(AuthKind::Password);
    let mut w = World::new(AuthKind::Password);
    w.put_secret(SecretKind::Password, "pw", &e);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("grant", |w| has(&w.rig.log, "secret:p:pw"));
    w.rig.ask(n, PromptClass::Other, "otp");
    w.until("refusal", |w| has(&w.rig.log, "refuse:otp"));
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    assert_eq!(
        w.failed(),
        Some(Fail::NeedsInput { jump: false }),
        "a second factor needs the user's terminal, the password was not rejected"
    );
}

#[test]
fn other_build_fails_with_the_restart_text() {
    let mut w = World::new(AuthKind::Password);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::OtherBuild, "ob");
    w.until("refusal", |w| has(&w.rig.log, "refuse:ob"));
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    let restart = i18n::t(w.app.lang(), "ssh_attempt.restart");
    assert_eq!(
        w.state(),
        ConnState::Failed {
            fail: Fail::HelperFailed {
                detail: Some(restart.to_string())
            },
            details: None
        }
    );
}

#[test]
fn mismatched_keyring_secret_asks_the_user_or_stops_automation() {
    let mut other = entry(AuthKind::Password);
    other.host = "elsewhere.example".into();
    let mut w = World::new(AuthKind::Password);
    w.put_secret(SecretKind::Password, "old", &other);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    assert_eq!(w.asked_secret(), Some(AskWhy::KeyringAfterMismatch));
    assert!(
        !w.rig
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("secret:"))
    );
    assert!(!w.store.holds(&w.id(), SecretKind::Password), "deleted");
    let id = w.id();
    registry::answer_secret(&mut w.app, id, n, None);
    w.settle("dismissed");
    assert!(has(&w.rig.log, "refuse:p"));
    assert_eq!(
        w.state(),
        ConnState::Failed {
            fail: Fail::SecretMismatch(SecretKind::Password),
            details: None
        }
    );

    let mut w = World::new(AuthKind::Password);
    w.put_secret(SecretKind::Password, "old", &other);
    let n = w.connect(Started::Automatic);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("refusal", |w| has(&w.rig.log, "refuse:p"));
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::SecretMismatch(SecretKind::Password)));
    assert!(
        w.asked_secret().is_none(),
        "automatic connects open no dialog"
    );
    assert!(w.view().automation_stopped());
}

#[test]
fn locked_keyring_asks_the_user_or_stops_automation() {
    let mut w = World::new(AuthKind::Password);
    w.store.fail(MemOp::Get, Some(StoreError::Locked));
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    assert_eq!(w.asked_secret(), Some(AskWhy::Locked));

    let mut w = World::new(AuthKind::Password);
    w.store.fail(MemOp::Get, Some(StoreError::Locked));
    let n = w.connect(Started::Automatic);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("refusal", |w| has(&w.rig.log, "refuse:p"));
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::KeyringLocked));
    assert!(w.asked_secret().is_none());
    assert!(w.view().automation_stopped());
    let id = w.id();
    registry::connect(&mut w.app, id, Started::Automatic);
    assert!(!w.view().busy(), "automatic connects stay stopped");
    registry::connect(&mut w.app, id, Started::User);
    assert!(w.view().busy(), "the user's connect clears it");
    registry::stop(&mut w.app, id);
    w.settle("stop");
}

#[test]
fn typed_secret_is_stored_only_after_the_login_succeeded() {
    let mut w = World::new(AuthKind::Password);
    w.save_entry(&entry(AuthKind::Password));
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    assert_eq!(w.asked_secret(), Some(AskWhy::Session));
    let id = w.id();
    registry::answer_secret(&mut w.app, id, n, Some(Secret::new(b"typed".to_vec())));
    assert!(has(&w.rig.log, "secret:p:typed"));
    for _ in 0..20 {
        w.tick_at(Instant::now());
    }
    assert_eq!(sets(&w.store), 0, "nothing stored before the login");
    w.rig.wait_result(Ok(()));
    w.settle("helper failure");
    w.until("stored", |w| {
        sets(&w.store) == 1 && !w.app.ssh.registry.list()[0].storing()
    });
    assert!(w.store.holds(&id, SecretKind::Password));
}

#[test]
fn typed_secret_is_not_stored_after_a_failed_login() {
    let mut w = World::new(AuthKind::Password);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    let id = w.id();
    registry::answer_secret(&mut w.app, id, n, Some(Secret::new(b"typed".to_vec())));
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::Rejected(Rejected::Password)));
    assert_eq!(sets(&w.store), 0);
    assert!(!w.view().holds_secret());
}

#[test]
fn secret_the_keyring_refused_is_held_reused_and_dropped_on_rejection() {
    for refused in [StoreError::Locked, StoreError::Timeout] {
        a_refused_secret_is_held(refused);
    }
}

fn a_refused_secret_is_held(refused: StoreError) {
    let mut w = World::new(AuthKind::Password);
    w.save_entry(&entry(AuthKind::Password));
    w.store.fail(MemOp::Set, Some(refused));
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    let id = w.id();
    registry::answer_secret(&mut w.app, id, n, Some(Secret::new(b"typed".to_vec())));
    w.rig.wait_result(Ok(()));
    w.settle("helper failure");
    w.until("held", |w| w.app.ssh.registry.list()[0].holds_secret());
    assert!(w.lock_free());

    // The next attempt gets the held copy without reading the keyring.
    let gets_before = w.store.calls().len();
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p2");
    w.until("grant", |w| has(&w.rig.log, "secret:p2:typed"));
    assert_eq!(w.store.calls().len(), gets_before);
    w.rig.wait_result(Err(MasterExit::AuthFailed));
    w.settle("failure");
    assert!(!w.view().holds_secret(), "dropped when ssh rejected it");
}

#[test]
fn held_secret_is_not_given_after_the_entry_changed() {
    let mut w = World::new(AuthKind::Password);
    w.store.fail(MemOp::Set, Some(StoreError::Locked));
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    let id = w.id();
    registry::answer_secret(&mut w.app, id, n, Some(Secret::new(b"typed".to_vec())));
    w.rig.wait_result(Ok(()));
    w.settle("helper failure");
    w.until("held", |w| w.app.ssh.registry.list()[0].holds_secret());
    let mut changed = entry(AuthKind::Password);
    changed.host = "moved.example".into();
    w.app.ssh.registry.set_entries(vec![changed]);
    assert!(!w.view().holds_secret());
}

// ---- (3) host keys ----

#[test]
fn host_key_question_one_at_a_time_and_accepted() {
    let mut w = World::new(AuthKind::Default);
    let n = w.connect(Started::User);
    let fp = format!("SHA256:{}", "A".repeat(43));
    let ask = PromptClass::HostKey {
        key_type: "ED25519".into(),
        fingerprint: fp.clone(),
    };
    w.rig.ask(n, ask.clone(), "h1");
    w.until("question", |w| w.asked_host_key());
    assert_eq!(w.state(), ConnState::Busy(Busy::HostKey));
    w.rig.ask(n, ask, "h2");
    w.until("second refused", |w| has(&w.rig.log, "refuse:h2"));
    let asks = w
        .events
        .iter()
        .filter(|e| matches!(e, ConnEvent::AskHostKey { .. }))
        .count();
    assert_eq!(asks, 1);
    let id = w.id();
    registry::answer_host_key(&mut w.app, id, n, true);
    assert!(has(&w.rig.log, "confirm:h1"));
    registry::stop(&mut w.app, id);
    w.settle("stop");
}

#[test]
fn host_key_refused_by_the_user_ends_idle_with_a_notice() {
    let mut w = World::new(AuthKind::Default);
    let n = w.connect(Started::User);
    w.rig.ask(
        n,
        PromptClass::HostKey {
            key_type: "ED25519".into(),
            fingerprint: "SHA256:x".into(),
        },
        "h",
    );
    w.until("question", |w| w.asked_host_key());
    let id = w.id();
    registry::answer_host_key(&mut w.app, id, n, false);
    assert!(has(&w.rig.log, "refuse:h"));
    w.rig.wait_result(Err(MasterExit::HostKeyFailed));
    w.settle("end");
    assert_eq!(w.state(), ConnState::Idle);
    assert!(
        w.events
            .contains(&ConnEvent::Notice(NoticeKind::HostKeyCancelled, id))
    );
}

#[test]
fn host_key_question_times_out() {
    let mut w = World::new(AuthKind::Default);
    let n = w.connect(Started::User);
    w.rig.ask(
        n,
        PromptClass::HostKey {
            key_type: "RSA".into(),
            fingerprint: "SHA256:x".into(),
        },
        "h",
    );
    w.until("question", |w| w.asked_host_key());
    w.tick_at(Instant::now() + HOST_KEY_WAIT + Duration::from_secs(1));
    assert!(has(&w.rig.log, "refuse:h"));
    w.rig.wait_result(Err(MasterExit::HostKeyFailed));
    w.settle("end");
    assert_eq!(w.state(), ConnState::Idle);
    let id = w.id();
    assert!(
        w.events
            .contains(&ConnEvent::Notice(NoticeKind::HostKeyTimeout, id))
    );
}

#[test]
fn automatic_connect_never_opens_a_host_key_dialog() {
    let mut w = World::new(AuthKind::Default);
    *w.rig.keeps_host_keys.lock().unwrap() = false;
    let n = w.connect(Started::Automatic);
    w.rig.ask(
        n,
        PromptClass::HostKey {
            key_type: "ED25519".into(),
            fingerprint: "SHA256:x".into(),
        },
        "h",
    );
    w.until("refusal", |w| has(&w.rig.log, "refuse:h"));
    w.rig.wait_result(Err(MasterExit::HostKeyFailed));
    w.settle("end");
    assert!(!w.asked_host_key());
    let reason = i18n::t(w.app.lang(), "ssh_attempt.no_known_hosts");
    assert_eq!(
        w.state(),
        ConnState::Failed {
            fail: Fail::HostKeyUnknown,
            details: Some(reason.to_string())
        }
    );
    assert!(w.view().automation_stopped());
}

#[test]
fn host_key_question_after_a_secret_is_refused() {
    let e = entry(AuthKind::Password);
    let mut w = World::new(AuthKind::Password);
    w.put_secret(SecretKind::Password, "pw", &e);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("grant", |w| has(&w.rig.log, "secret:p:pw"));
    w.rig.ask(
        n,
        PromptClass::HostKey {
            key_type: "ED25519".into(),
            fingerprint: "SHA256:x".into(),
        },
        "h",
    );
    w.until("refusal", |w| has(&w.rig.log, "refuse:h"));
    w.rig.wait_result(Err(MasterExit::HostKeyFailed));
    w.settle("end");
    assert!(!w.asked_host_key());
    assert_eq!(w.failed(), Some(Fail::HostKeyCheckFailed));
}

/// OpenSSH 10.2p1's stderr (`LogLevel=ERROR`) when the host's SSHFP record in DNS does not match
/// the key it sent, written before its unknown-host-key question; the fingerprint is a
/// placeholder.
const SSHFP_MISMATCH_LINES: &str = "\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n\
@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n\
IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\r\n\
Someone could be eavesdropping on you right now (man-in-the-middle attack)!\r\n\
It is also possible that a host key has just been changed.\r\n\
The fingerprint for the ED25519 key sent by the remote host is\n\
SHA256:YcNnzUl2F6WWQ+melgy8XGiXMZxUtUAAw6oUJVtzdT0.\r\n\
Please contact your system administrator.\r\n\
Update the SSHFP RR in DNS with the new host key to get rid of this message.\r\n";

/// D-SSH2-79: the question ssh asks after a non-matching SSHFP record is the same as with no
/// record; only ssh's own lines before it differ. They are read when the question arrives: no dialog,
/// the question refused, and the attempt ends blocking with its own reason, both when the
/// master's end is read as a plain refusal and when it is read as the SSHFP mismatch.
#[test]
fn host_key_question_after_ssh_s_sshfp_mismatch_warning_is_refused() {
    for exit in [MasterExit::HostKeyFailed, MasterExit::HostKeyDnsMismatch] {
        let mut w = World::new(AuthKind::Default);
        let n = w.connect(Started::User);
        *w.rig.own.lock().unwrap() = SSHFP_MISMATCH_LINES.as_bytes().to_vec();
        w.rig.ask(
            n,
            PromptClass::HostKey {
                key_type: "ED25519".into(),
                fingerprint: format!("SHA256:{}", "A".repeat(43)),
            },
            "h",
        );
        w.until("refusal", |w| has(&w.rig.log, "refuse:h"));
        assert!(!w.asked_host_key(), "{exit:?}");
        assert_ne!(w.state(), ConnState::Busy(Busy::HostKey), "{exit:?}");
        w.rig.wait_result(Err(exit));
        w.settle("end");
        assert_eq!(w.failed(), Some(Fail::HostKeyDnsMismatch), "{exit:?}");
        let id = w.id();
        assert!(
            !w.events
                .iter()
                .any(|e| matches!(e, ConnEvent::Notice(_, i) if *i == id)),
            "{exit:?}: {:?}",
            w.events
        );
    }
}

/// With no warning in ssh's own lines (no SSHFP record, VerifyHostKeyDNS off) the question opens
/// the dialog (AC-4). An automatic connect refuses every host key question; a master that then
/// ended with ssh's SSHFP line ends blocking with that reason, not "host key unknown".
#[test]
fn host_key_question_without_ssh_s_warning_opens_the_dialog() {
    let mut w = World::new(AuthKind::Default);
    let n = w.connect(Started::User);
    *w.rig.own.lock().unwrap() = b"Warning: something else\r\n".to_vec();
    w.rig.ask(
        n,
        PromptClass::HostKey {
            key_type: "ED25519".into(),
            fingerprint: format!("SHA256:{}", "A".repeat(43)),
        },
        "h",
    );
    w.until("question", |w| w.asked_host_key());
    let id = w.id();
    registry::stop(&mut w.app, id);
    w.settle("stop");

    let mut w = World::new(AuthKind::Default);
    let n = w.connect(Started::Automatic);
    w.rig.ask(
        n,
        PromptClass::HostKey {
            key_type: "ED25519".into(),
            fingerprint: format!("SHA256:{}", "A".repeat(43)),
        },
        "h",
    );
    w.until("refusal", |w| has(&w.rig.log, "refuse:h"));
    w.rig.wait_result(Err(MasterExit::HostKeyDnsMismatch));
    w.settle("end");
    assert!(!w.asked_host_key());
    assert_eq!(w.failed(), Some(Fail::HostKeyDnsMismatch));
    assert!(w.view().automation_stopped());
}

/// FR-BANNER: a jump host's banner on the master's stderr holding ssh's SSHFP line and its
/// changed-key line is not read when the question arrives: the dialog opens. ssh's own warning
/// beside the same banner still refuses.
#[test]
fn host_key_question_after_a_jump_banner_with_ssh_s_warning_lines_opens_the_dialog() {
    let banner = "Welcome to jump.example\r\n\
        @    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
        Update the SSHFP RR in DNS with the new host key to get rid of this message.\r\n";
    let question = || PromptClass::HostKey {
        key_type: "ED25519".into(),
        fingerprint: format!("SHA256:{}", "A".repeat(43)),
    };
    let mut w = World::new(AuthKind::Default);
    let n = w.connect(Started::User);
    *w.rig.tail.lock().unwrap() = banner.as_bytes().to_vec();
    w.rig.ask(n, question(), "h");
    w.until("question", |w| w.asked_host_key());
    assert!(!has(&w.rig.log, "refuse:h"));
    let id = w.id();
    registry::stop(&mut w.app, id);
    w.settle("stop");

    let mut w = World::new(AuthKind::Default);
    let n = w.connect(Started::User);
    *w.rig.tail.lock().unwrap() = banner.as_bytes().to_vec();
    *w.rig.own.lock().unwrap() = SSHFP_MISMATCH_LINES.as_bytes().to_vec();
    w.rig.ask(n, question(), "h");
    w.until("refusal", |w| has(&w.rig.log, "refuse:h"));
    assert!(!w.asked_host_key());
    w.rig.wait_result(Err(MasterExit::HostKeyDnsMismatch));
    w.settle("end");
    assert_eq!(w.failed(), Some(Fail::HostKeyDnsMismatch));
}

#[test]
fn changed_host_key_shows_the_hint_of_the_saved_host() {
    let mut w = World::new(AuthKind::Default);
    w.connect(Started::User);
    w.rig.wait_result(Err(MasterExit::HostKeyChanged));
    w.settle("end");
    assert_eq!(
        w.failed(),
        Some(Fail::HostKeyChanged {
            hint: "ssh-keygen -R box.example".into()
        })
    );
}

// ---- (4) details and hints ----

#[test]
fn details_are_one_sanitized_line_of_at_most_512_bytes() {
    let mut raw = Vec::new();
    raw.extend_from_slice(b"first\r\nsecond\tline \x1b[31mred\x1b[0m \xe2\x80\xae bidi\n");
    assert_eq!(details(b"   \n\t "), None);
    let d = details(&raw).unwrap();
    assert!(!d.chars().any(|c| c.is_control()), "{d:?}");
    assert!(!d.contains('\u{202e}'), "{d:?}");
    assert!(d.starts_with("first  second line"), "{d:?}");

    let mut long = "é".repeat(1500).into_bytes();
    long.extend_from_slice(b" the end");
    let d = details(&long).unwrap();
    assert!(d.len() <= DETAILS_MAX, "{}", d.len());
    assert!(d.ends_with("the end"));
}

#[test]
fn changed_key_hint_names_the_host_as_ssh_stores_it() {
    let n = |alias: Option<&str>, hostname: &str, port: u16| GHost {
        user: "dev".into(),
        hostname: hostname.into(),
        host_key_alias: alias.map(String::from),
        port,
    };
    assert_eq!(
        changed_key_hint(Some(&n(None, "real.example", 22))),
        "ssh-keygen -R real.example"
    );
    assert_eq!(
        changed_key_hint(Some(&n(None, "real.example", 2222))),
        "ssh-keygen -R '[real.example]:2222'"
    );
    // ssh stores the key under a HostKeyAlias as it is, whatever the port.
    for port in [22, 2222] {
        assert_eq!(
            changed_key_hint(Some(&n(Some("box-key"), "real.example", port))),
            "ssh-keygen -R box-key",
            "{port}"
        );
    }
    assert_eq!(
        changed_key_hint(Some(&n(None, "::1", 22))),
        "ssh-keygen -R ::1"
    );
    assert_eq!(
        changed_key_hint(Some(&n(None, "::1", 2222))),
        "ssh-keygen -R '[::1]:2222'"
    );
    // A hashed known_hosts is found only by the lower-case name ssh stored.
    let out = b"user dev\nhostname 2001:DB8::1\nport 22\n";
    let read = master::parse_master_config(out).names.unwrap();
    assert_eq!(changed_key_hint(Some(&read)), "ssh-keygen -R 2001:db8::1");
    // No name, or one that fails the host rules: no command, never one with another name.
    assert_eq!(changed_key_hint(None), "");
    for bad in ["-oProxyCommand=x", "a\x1bb", "h;rm", "a b", "", "a'b"] {
        assert_eq!(
            changed_key_hint(Some(&n(None, bad, 2222))),
            "",
            "hostname {bad:?}"
        );
        assert_eq!(
            changed_key_hint(Some(&n(Some(bad), "real.example", 22))),
            "",
            "alias {bad:?}"
        );
    }
}

#[test]
fn a_changed_host_key_hint_uses_ssh_s_names_of_the_attempt() {
    let mut w = World::new(AuthKind::Default);
    *w.rig.names.lock().unwrap() = Some(Ok(GHost {
        user: "dev".into(),
        hostname: "10.0.0.5".into(),
        host_key_alias: None,
        port: 2222,
    }));
    w.connect(Started::User);
    w.rig.wait_result(Err(MasterExit::HostKeyChanged));
    w.settle("end");
    assert_eq!(
        w.failed(),
        Some(Fail::HostKeyChanged {
            hint: "ssh-keygen -R '[10.0.0.5]:2222'".into()
        })
    );
}

#[test]
fn askpass_program_refusals_name_the_quoted_path() {
    let lang = crate::i18n::Lang::En;
    let refused = |problem| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            ExeRefused {
                path: PathBuf::from("/opt/it's\x1b[2Jdir"),
                problem,
            },
        )
    };
    let t = exe_refusal(lang, &refused(ExeProblem::GroupWritable));
    assert!(t.contains("chmod g-w '/opt/it'\\''s"), "{t}");
    assert!(!t.contains('\x1b'), "{t}");
    for p in [
        ExeProblem::NotAFile,
        ExeProblem::NotAFolder,
        ExeProblem::OtherOwner,
        ExeProblem::OtherWritable,
    ] {
        assert!(exe_refusal(lang, &refused(p)).contains("/opt/it"), "{p:?}");
    }
    let gone = io::Error::from(io::ErrorKind::NotFound);
    assert_eq!(
        exe_refusal(lang, &gone),
        i18n::t(lang, "ssh_attempt.restart")
    );
}

#[test]
fn a_refused_askpass_program_fails_before_ssh_runs() {
    let mut w = World::new(AuthKind::Default);
    *w.rig.exe_err.lock().unwrap() = Some(io::ErrorKind::NotFound);
    let id = w.id();
    registry::connect(&mut w.app, id, Started::User);
    w.settle("failure");
    let restart = i18n::t(w.app.lang(), "ssh_attempt.restart");
    assert_eq!(
        w.state(),
        ConnState::Failed {
            fail: Fail::HelperFailed {
                detail: Some(restart.to_string())
            },
            details: None
        }
    );
    assert!(!has(&w.rig.log, "plan"));
}

#[test]
fn a_bad_install_dir_setting_starts_nothing() {
    let mut w = World::new(AuthKind::Default);
    w.app.settings.remote.install_dir = "/tmp/x".into();
    let id = w.id();
    registry::connect(&mut w.app, id, Started::User);
    w.tick_at(Instant::now());
    let lang = w.app.lang();
    let text = crate::remote::connect::error_text(lang, &ConnectError::BadInstallDir);
    assert_eq!(
        w.state(),
        ConnState::Failed {
            fail: Fail::HelperFailed {
                detail: text_details(&text)
            },
            details: None
        }
    );
    assert!(!has(&w.rig.log, "plan"), "ssh is never planned");
    assert!(!has(&w.rig.log, "spawn"), "no master is started");
    assert!(w.rig.cm_dirs.lock().unwrap().is_empty());
    assert!(w.lock_free(), "the lock is released");
}

#[test]
fn server_and_helper_errors_carry_vr_ide_s_text_as_their_detail() {
    let lang = crate::i18n::Lang::En;
    let text = |e: &ConnectError| text_details(&crate::remote::connect::error_text(lang, e));
    for (err, not_supported) in [
        (ConnectError::NoHelperBuild, true),
        (ConnectError::DownloadOff, false),
    ] {
        let mut w = World::new(AuthKind::Default);
        let detail = text(&err);
        assert!(detail.is_some());
        *w.rig.helper.lock().unwrap() = Some(Err(err));
        w.connect(Started::User);
        w.rig.wait_result(Ok(()));
        w.settle("helper failure");
        let fail = if not_supported {
            Fail::ServerNotSupported { detail }
        } else {
            Fail::HelperFailed { detail }
        };
        assert_eq!(
            w.state(),
            ConnState::Failed {
                fail,
                details: None
            },
            "ssh's output line stays empty: the text is vr-ide's own"
        );
        assert_eq!(count(&w.rig.log, "end"), 1);
        assert!(w.lock_free());
    }
}

#[test]
fn helper_end_after_the_login_keeps_only_ssh_s_words() {
    let step = Step::Uploading { sent: 1, total: 2 };
    let reset = "Connection reset by peer";
    for (err, details) in [
        (ConnectError::MasterGone, None),
        (ConnectError::Timeout(step), None),
        (
            ConnectError::Ssh {
                code: Some(255),
                tail: format!("{reset}\n"),
            },
            Some(reset.to_string()),
        ),
        (
            ConnectError::Ssh {
                code: None,
                tail: String::new(),
            },
            None,
        ),
    ] {
        let what = format!("{err:?}");
        let mut w = World::new(AuthKind::Default);
        *w.rig.helper.lock().unwrap() = Some(Err(err));
        w.connect(Started::User);
        w.rig.wait_result(Ok(()));
        w.settle("helper failure");
        assert_eq!(
            w.state(),
            ConnState::Failed {
                fail: Fail::Offline,
                details
            },
            "{what}: \"ssh said:\" holds ssh's stderr tail or nothing, never vr-ide's text"
        );
        assert!(w.lock_free(), "{what}");
    }
}

#[test]
fn attempt_texts_exist_in_both_languages() {
    let en = i18n::keys(crate::i18n::Lang::En);
    let vi = i18n::keys(crate::i18n::Lang::Vi);
    let keys = [
        "ssh_attempt.restart",
        "ssh_attempt.no_known_hosts",
        "ssh_attempt.askpass_failed",
        "ssh_attempt.exe_not_file",
        "ssh_attempt.exe_not_folder",
        "ssh_attempt.exe_other_owner",
        "ssh_attempt.exe_group_writable",
        "ssh_attempt.exe_other_writable",
        "ssh_attempt.too_many",
        "ssh_attempt.in_use",
        "ssh_attempt.ending",
        "ssh_attempt.testing",
        "ssh_attempt.names",
    ];
    for k in keys {
        assert!(en.contains(&k), "en {k}");
        assert!(vi.contains(&k), "vi {k}");
    }
}

// ---- (5) place from Connected, tests ----

#[test]
fn a_connection_that_came_up_becomes_a_place_and_keeps_its_lock() {
    let mut w = World::new(AuthKind::Default);
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    *w.rig.helper.lock().unwrap() = Some(Ok(remote));
    w.connect(Started::User);
    w.rig.wait_result(Ok(()));
    w.settle("connected");
    let ConnState::Connected { place } = w.state() else {
        panic!("{:?}", w.state());
    };
    let id = w.id();
    let ws = w.app.places.ssh(place).expect("place");
    assert_eq!(ws.conn, Some(id));
    assert_eq!(ws.target, "dev@box.example:22");
    assert!(
        w.events.contains(&ConnEvent::State(id)),
        "the state change is announced"
    );
    assert!(!has(&w.rig.log, "end"), "the master stays up");
    assert!(!w.lock_free(), "the lock stays with the live connection");
    let live = w.view().take_live().expect("live");
    live.end();
    assert!(w.lock_free());
}

#[test]
fn a_folder_that_does_not_open_ends_helper_and_master() {
    let mut w = World::new(AuthKind::Default);
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    *w.rig.helper.lock().unwrap() = Some(Ok(remote));
    *w.rig.root.lock().unwrap() = Some(Err("no such folder".into()));
    w.connect(Started::User);
    w.rig.wait_result(Ok(()));
    w.settle("failure");
    assert_eq!(
        w.failed(),
        Some(Fail::HelperFailed {
            detail: Some("no such folder".into())
        })
    );
    assert_eq!(count(&w.rig.log, "end"), 1);
    assert!(w.lock_free());
}

fn test_done(w: &World) -> Option<&Result<TestOk, (Fail, Option<String>)>> {
    w.events.iter().find_map(|e| match e {
        ConnEvent::TestDone { form: 9, result } => Some(result),
        _ => None,
    })
}

#[test]
fn a_test_gives_the_typed_secret_first_and_ends_its_master() {
    let e = entry(AuthKind::Password);
    let mut w = World::new(AuthKind::Password);
    w.put_secret(SecretKind::Password, "stored", &e);
    let calls_before = w.store.calls().len();
    registry::test(&mut w.app, 9, e, Some(Secret::new(b"form".to_vec())));
    w.until("registration", |w| !w.rig.attempts().is_empty());
    let n = w.rig.attempts()[0];
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("grant", |w| has(&w.rig.log, "secret:p:form"));
    assert_eq!(w.store.calls().len(), calls_before, "keyring untouched");
    w.rig.wait_result(Ok(()));
    w.until("done", |w| test_done(w).is_some());
    assert_eq!(
        test_done(&w),
        Some(&Ok(TestOk {
            user: "dev".into(),
            host: "box.example".into(),
            root_warning: false
        }))
    );
    assert_eq!(count(&w.rig.log, "end"), 1);
    assert!(!has(&w.rig.log, "helper"));
    assert_eq!(sets(&w.store), 1, "only the setup's own set");
}

#[test]
fn a_test_never_deletes_a_mismatched_secret() {
    let mut other = entry(AuthKind::Password);
    other.port = 2200;
    let e = entry(AuthKind::Password);
    let mut w = World::new(AuthKind::Password);
    w.put_secret(SecretKind::Password, "old", &other);
    registry::test(&mut w.app, 9, e, None);
    w.until("registration", |w| !w.rig.attempts().is_empty());
    let n = w.rig.attempts()[0];
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    assert!(w.store.holds(&w.id(), SecretKind::Password));
    assert!(
        !w.store
            .calls()
            .iter()
            .any(|(op, _, _)| *op == MemOp::Delete)
    );
    registry::cancel_test(&mut w.app, 9);
    w.until("cancelled", |w| {
        w.app.ssh.registry.list()[0].state == ConnState::Idle
    });
    assert!(has(&w.rig.log, "refuse:p"));
}

fn test_dones(w: &World) -> usize {
    w.events
        .iter()
        .filter(|e| matches!(e, ConnEvent::TestDone { form: 9, .. }))
        .count()
}

#[test]
fn a_test_and_a_connect_of_one_id_exclude_each_other() {
    let e = entry(AuthKind::Default);
    let id = e.id;

    // A connect runs: the test is refused at once and starts no master.
    let mut w = World::new(AuthKind::Default);
    w.connect(Started::User);
    registry::test(&mut w.app, 9, e.clone(), None);
    w.tick_at(Instant::now());
    let in_use = Some(i18n::t(w.app.lang(), "ssh_attempt.in_use").to_string());
    assert_eq!(
        test_done(&w),
        Some(&Err((Fail::OtherWindow, in_use.clone())))
    );
    assert_eq!(count(&w.rig.log, "spawn"), 1, "one master for the id");
    registry::stop(&mut w.app, id);
    w.settle("stop");

    // A test runs: the connect is refused at once and starts no master.
    let mut w = World::new(AuthKind::Default);
    registry::test(&mut w.app, 9, e.clone(), None);
    w.until("test registration", |w| !w.rig.attempts().is_empty());
    registry::connect(&mut w.app, id, Started::User);
    let testing = Some(i18n::t(w.app.lang(), "ssh_attempt.testing").to_string());
    assert_eq!(
        w.state(),
        ConnState::Failed {
            fail: Fail::OtherWindow,
            details: testing
        }
    );
    assert_eq!(count(&w.rig.log, "spawn"), 1, "one master for the id");
    assert!(!w.lock_free(), "the test holds the connection's lock");
    registry::cancel_test(&mut w.app, 9);
    w.until("test end", |w| has(&w.rig.log, "end"));
    w.until("lock free", |w| w.lock_free());

    // A connect or a test in another window holds the lock: the test is refused.
    let mut w = World::new(AuthKind::Default);
    let other = lock_id(w.state.path(), &id).unwrap().expect("free");
    registry::test(&mut w.app, 9, e.clone(), None);
    w.tick_at(Instant::now());
    assert_eq!(test_done(&w), Some(&Err((Fail::OtherWindow, None))));
    assert!(!has(&w.rig.log, "spawn"));
    drop(other);

    // Connected in this window: the test is refused too.
    let mut w = World::new(AuthKind::Default);
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    *w.rig.helper.lock().unwrap() = Some(Ok(remote));
    w.connect(Started::User);
    w.rig.wait_result(Ok(()));
    w.settle("connected");
    registry::test(&mut w.app, 9, e, None);
    w.tick_at(Instant::now());
    assert_eq!(test_done(&w), Some(&Err((Fail::OtherWindow, in_use))));
    assert_eq!(count(&w.rig.log, "spawn"), 1);
    let live = w.view().take_live().expect("live");
    live.end();
}

#[test]
fn a_test_refused_at_the_connection_cap_ends_with_one_result() {
    let entries: Vec<_> = (0..16u8)
        .map(|i| {
            let mut e = entry(AuthKind::Default);
            e.id = ConnId([i + 100; 16]);
            e
        })
        .collect();
    let mut w = World::with(entries.clone());
    for e in &entries {
        registry::connect(&mut w.app, e.id, Started::User);
    }
    let new_form = entry(AuthKind::Default);
    registry::test(&mut w.app, 9, new_form.clone(), None);
    w.tick_at(Instant::now());
    let too_many = Some(i18n::t(w.app.lang(), "ssh_attempt.too_many").to_string());
    assert_eq!(test_dones(&w), 1);
    assert_eq!(
        test_done(&w),
        Some(&Err((Fail::HelperFailed { detail: too_many }, None)))
    );
    assert!(w.events.contains(&ConnEvent::Notice(
        NoticeKind::TooManyConnections,
        new_form.id
    )));
    for e in &entries {
        registry::stop(&mut w.app, e.id);
    }
    w.until("all stopped", |w| {
        registry::list(&w.app).iter().all(|v| !v.busy())
    });
}

#[test]
fn a_test_whose_host_key_was_not_accepted_ends_with_one_result() {
    let fp = format!("SHA256:{}", "A".repeat(43));
    for refuse in [true, false] {
        let mut w = World::new(AuthKind::Default);
        registry::test(&mut w.app, 9, entry(AuthKind::Default), None);
        w.until("registration", |w| !w.rig.attempts().is_empty());
        let n = w.rig.attempts()[0];
        w.rig.ask(
            n,
            PromptClass::HostKey {
                key_type: "ED25519".into(),
                fingerprint: fp.clone(),
            },
            "h",
        );
        w.until("question", |w| w.asked_host_key());
        if refuse {
            let id = w.id();
            registry::answer_host_key(&mut w.app, id, n, false);
        } else {
            w.tick_at(Instant::now() + HOST_KEY_WAIT + Duration::from_secs(1));
        }
        assert!(has(&w.rig.log, "refuse:h"));
        w.rig.wait_result(Err(MasterExit::HostKeyFailed));
        w.until("result", |w| test_done(w).is_some());
        assert_eq!(
            test_done(&w),
            Some(&Err((Fail::HostKeyUnknown, None))),
            "refused: {refuse}"
        );
        assert_eq!(test_dones(&w), 1);
        assert_eq!(count(&w.rig.log, "end"), 1);
    }
}

#[test]
fn a_stop_after_the_login_came_up_ends_the_master_and_opens_no_place() {
    let mut w = World::new(AuthKind::Default);
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    *w.rig.helper.lock().unwrap() = Some(Ok(remote));
    w.connect(Started::User);
    w.rig.wait_result(Ok(()));
    // No tick until the worker has sent Connected: the worker drops its clone of the backend
    // only after its last message, so the stop lands after it.
    let end = Instant::now() + Duration::from_secs(5);
    while Arc::strong_count(&w.backend) > 2 {
        assert!(
            Instant::now() < end,
            "timed out waiting for the worker's end"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        has(&w.rig.log, "root"),
        "the worker reached the first folder"
    );
    let id = w.id();
    registry::stop(&mut w.app, id);
    w.settle("stop");
    assert_eq!(w.state(), ConnState::Idle);
    assert!(w.view().take_live().is_none(), "no live connection is kept");
    assert!(w.app.places.all().is_empty(), "no place was opened");
    w.until("master ended", |w| count(&w.rig.log, "end") == 1);
    w.until("lock free", |w| w.lock_free());
}

// ---- the real backend: one `ssh -G` per connect ----

const FAKE_SSH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../vr-remote/tests/bin/fake-ssh"
);

/// Puts the fake ssh in `bin` as `ssh`, with an `ssh -G` answer that names the target as ssh
/// resolves `dev@box.example`.
fn link_fake_ssh(bin: &Path) {
    std::os::unix::fs::symlink(FAKE_SSH, bin.join("ssh")).unwrap();
    std::fs::write(
        bin.join("ssh-g"),
        "user dev\nhostname box.example\nport 22\ncontrolpath none\nforwardagent no\n",
    )
    .unwrap();
}

/// The real backend with the askpass program of the fake.
struct RealButExe(PathBuf);

impl Backend for RealButExe {
    fn askpass_exe(&self) -> io::Result<PathBuf> {
        Ok(self.0.clone())
    }
    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        MasterBackend.plan(req)
    }
    fn questions(&self, cm_dir: &Path) -> io::Result<Box<dyn Questions>> {
        MasterBackend.questions(cm_dir)
    }
    fn spawn_master(
        &self,
        link: &Link,
        spec: &MasterSpec,
        cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        MasterBackend.spawn_master(link, spec, cancel)
    }
    fn start_helper(
        &self,
        link: &Link,
        opts: ConnectOptions,
        steps: Sender<Step>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        MasterBackend.start_helper(link, opts, steps, cancel)
    }
    fn open_root(&self, remote: &Remote, folder: &Path) -> Result<PathBuf, String> {
        MasterBackend.open_root(remote, folder)
    }
    fn open_root_in(&self, fs: &RemoteFs, folder: &Path) -> Result<PathBuf, String> {
        MasterBackend.open_root_in(fs, folder)
    }
}

/// The real backend opens the start folder in the place's own file system (AC-7): afterwards
/// that `RemoteFs` holds the resolved folder as its root, so the place's reads, watches and
/// saves under it pass its root check. A throwaway file system would leave it with no root.
#[test]
fn the_real_backend_opens_the_start_folder_in_the_places_own_file_system() {
    let install = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs = RemoteFs::new(remote);
    assert!(fs.roots().is_empty(), "a new file system has no root");
    let resolved = MasterBackend
        .open_root_in(&fs, folder.path())
        .expect("the folder opens");
    assert_eq!(resolved, folder.path().canonicalize().unwrap());
    let roots: Vec<PathBuf> = fs.roots().into_iter().map(|r| r.path).collect();
    assert_eq!(
        roots,
        vec![resolved],
        "the place's own file system holds the root"
    );
}

fn drain(rx: &Receiver<Msg>) -> Vec<String> {
    let mut out = Vec::new();
    while let Ok(m) = rx.recv_timeout(Duration::from_secs(20)) {
        let last = matches!(
            m,
            Msg::Tested | Msg::Failed(_) | Msg::Stopped | Msg::Connected(_)
        );
        out.push(format!("{m:?}"));
        if last {
            break;
        }
    }
    out
}

#[test]
fn one_ssh_g_per_connect_through_the_real_backend() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = crate::tmp_tests::short_dir("g-");
    let (bin, state) = (root.path().join("bin"), root.path().join("state"));
    for d in [&bin, &state] {
        std::fs::create_dir(d).unwrap();
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    link_fake_ssh(&bin);
    symlink(FAKE_SSH, bin.join("askpass")).unwrap();
    let mut path = OsString::from(bin.as_os_str());
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let job = Job {
        attempt: 1,
        req: PlanRequest {
            words: vec!["dev@box.example".into()],
            state_dir: state.clone(),
            runtime_dir: None,
            path_env: path,
            env_remove: Vec::new(),
        },
        auth: master::MasterAuth::Default,
        opts: None,
        folder: None,
    };
    let (tx, rx) = channel();
    let (steps, _steps_rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let backend = RealButExe(bin.join("askpass"));
    run(&backend, job, &cancel, &tx, steps);
    let msgs = drain(&rx);
    assert_eq!(msgs.last().map(String::as_str), Some("Tested"), "{msgs:?}");
    let argv = std::fs::read_to_string(bin.join("argv.log")).unwrap();
    let g = argv
        .lines()
        .filter(|l| l.split('\x1f').any(|w| w == "-G"))
        .count();
    assert_eq!(g, 1, "{argv}");
}

/// Writes an executable script that can be started at once. `install` writes it in its own
/// process, so no child another test thread forks inherits a write descriptor of it, which
/// would make starting it fail with ETXTBSY.
fn write_executable(path: &Path, contents: &str) {
    let src = path.with_extension("src");
    std::fs::write(&src, contents).unwrap();
    let st = std::process::Command::new("install")
        .arg("-m")
        .arg("0700")
        .arg(&src)
        .arg(path)
        .status()
        .unwrap();
    assert!(st.success(), "install {}", path.display());
    std::fs::remove_file(&src).unwrap();
}

#[test]
fn stop_during_the_real_login_reports_stopped() {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let root = crate::tmp_tests::short_dir("s-");
    let (bin, state) = (root.path().join("bin"), root.path().join("state"));
    for d in [&bin, &state] {
        std::fs::create_dir(d).unwrap();
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    link_fake_ssh(&bin);
    // The askpass program reads its answer from a pipe nobody writes: the login waits for it
    // until the stop.
    write_executable(
        &bin.join("askpass"),
        "#!/bin/sh\nhere=$(dirname \"$0\")\nprintf '%s\\n' \"$1\" >> \"$here/askpass.log\"\nexec cat \"$here/reply\"\n",
    );
    std::fs::write(bin.join("mode"), "askpass-password").unwrap();
    let fifo = bin.join("reply");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    let asked = bin.join("askpass.log");
    let mut path = OsString::from(bin.as_os_str());
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let job = Job {
        attempt: 1,
        req: PlanRequest {
            words: vec!["dev@box.example".into()],
            state_dir: state.clone(),
            runtime_dir: None,
            path_env: path,
            env_remove: Vec::new(),
        },
        auth: master::MasterAuth::Password,
        opts: None,
        folder: None,
    };
    let (tx, rx) = channel();
    let (steps, _steps_rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let worker = std::thread::spawn(move || {
        run(&RealButExe(bin.join("askpass")), job, &flag, &tx, steps);
    });
    // Keep the askpass server alive (it is the registry's once sent) until the stop.
    let mut questions = None;
    loop {
        match rx.recv_timeout(Duration::from_secs(20)).expect("msg") {
            Msg::Questions(q) => questions = Some(q),
            Msg::Spawned { .. } => break,
            _ => {}
        }
    }
    let end = Instant::now() + Duration::from_secs(20);
    while !asked.exists() {
        assert!(Instant::now() < end, "the master never asked");
        std::thread::sleep(Duration::from_millis(5));
    }
    cancel.store(true, Ordering::SeqCst);
    let rest = drain(&rx);
    worker.join().unwrap();
    drop(questions);
    // Lets a reader left on the pipe finish, so no process outlives the test.
    if let Ok(mut w) = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
    {
        use std::io::Write;
        let _ = w.write_all(b"no\n");
    }
    assert_eq!(rest.last().map(String::as_str), Some("Stopped"), "{rest:?}");
}

// ---- an Edit or a Remove while the attempt runs ----

/// Spec edge case "editing a connection while it is connected (apply on next connect)": an Edit
/// saved while an attempt runs is what the next Retry connects with; the running attempt gives
/// no secret for a binding the saved entry does not have.
#[test]
fn an_edit_saved_while_connecting_is_used_by_the_next_retry() {
    let mut w = World::new(AuthKind::Password);
    let n = w.connect(Started::User);
    let mut moved = entry(AuthKind::Password);
    moved.host = "moved.example".into();
    w.app.ssh.registry.set_entries(vec![moved]);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("refusal", |w| has(&w.rig.log, "refuse:p"));
    assert!(w.asked_secret().is_none(), "nobody is asked");
    w.rig.wait_result(Err(MasterExit::Refused));
    w.settle("failure");

    let id = w.id();
    registry::retry(&mut w.app, id);
    w.until("registration", |w| w.rig.attempts().len() == 2);
    let hosts: Vec<String> = (w.rig.registered.lock().unwrap().iter())
        .map(|(_, _, e, _)| e.host.clone())
        .collect();
    assert_eq!(hosts, ["box.example", "moved.example"]);
    registry::stop(&mut w.app, id);
    w.settle("stop");
}

/// SEC-S2-10: Remove while the login of a typed secret succeeds stores nothing for the removed
/// id, and its secret deletion stays pending for the next start.
#[test]
fn a_remove_during_the_login_stores_no_typed_secret_and_keeps_the_id_pending() {
    let mut w = World::new(AuthKind::Password);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    let id = w.id();
    registry::answer_secret(&mut w.app, id, n, Some(Secret::new(b"typed".to_vec())));
    w.rig.wait_result(Ok(()));
    // The worker sends Up before it starts the helper: Up waits for the next pass.
    let end = Instant::now() + Duration::from_secs(5);
    while !has(&w.rig.log, "helper") {
        assert!(Instant::now() < end, "the login never succeeded");
        std::thread::sleep(Duration::from_millis(2));
    }
    crate::ssh_conn::lifecycle::remove(&mut w.app, id).expect("removed");
    w.until("ended", |w| {
        let v = &w.app.ssh.registry.list()[0];
        !v.busy() && !v.storing()
    });
    let hung = crate::ssh_conn::lifecycle::wait_workers(&mut w.app, Duration::from_secs(10));
    assert!(hung.is_empty(), "{hung:?}");
    assert_eq!(sets(&w.store), 0, "nothing stored for the removed id");
    assert!(!w.store.holds(&id, SecretKind::Password));
    let list = super::super::store::Store::new(w.state.path())
        .load()
        .unwrap();
    assert_eq!(list.pending_delete, vec![id]);
}

/// The entry of [`entry`] with its host edited to `moved.example`.
fn moved(auth: AuthKind) -> SavedConnection {
    let mut moved = entry(auth);
    moved.host = "moved.example".into();
    moved
}

/// CWE-451, SEC-S2-9: an Edit of the host saved while the keyring still answers (an unlock
/// prompt) neither asks the user for a password nor gives one to the old host's login.
#[test]
fn an_edit_saved_while_the_keyring_answers_asks_nobody_and_gives_nothing() {
    let mut w = World::new(AuthKind::Password);
    w.store.fail(MemOp::Get, Some(StoreError::Locked));
    let store = w.store.clone();
    let gate = store.hold_gets();
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("the keyring asked", |w| {
        w.store.calls().iter().any(|c| c.0 == MemOp::Get)
    });
    w.app
        .ssh
        .registry
        .set_entries(vec![moved(AuthKind::Password)]);
    drop(gate);
    w.until("refusal", |w| has(&w.rig.log, "refuse:p"));
    assert!(w.asked_secret().is_none(), "nobody is asked");
    w.rig.wait_result(Err(MasterExit::Refused));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::Edited));
}

/// CWE-451, SEC-S2-9: a password typed into the dialog of the old host after an Edit of the
/// host was saved is not given to the old host's login, and nothing is stored.
#[test]
fn a_password_typed_after_an_edit_of_the_host_is_not_given() {
    let mut w = World::new(AuthKind::Password);
    w.store.fail(MemOp::Get, Some(StoreError::Locked));
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    w.app
        .ssh
        .registry
        .set_entries(vec![moved(AuthKind::Password)]);
    let id = w.id();
    registry::answer_secret(&mut w.app, id, n, Some(Secret::new(b"typed".to_vec())));
    w.until("refusal", |w| has(&w.rig.log, "refuse:p"));
    assert!(!has(&w.rig.log, "secret:p:typed"), "not given");
    w.rig.wait_result(Err(MasterExit::Refused));
    w.settle("failure");
    assert_eq!(w.failed(), Some(Fail::Edited));
    assert_eq!(sets(&w.store), 0);
}

/// S3: a Stop that comes after the login succeeded, while the helper starts, wins at once: the
/// row never shows the helper starting and the typed secret goes nowhere.
#[test]
fn a_stop_after_the_login_neither_starts_the_helper_on_screen_nor_stores_the_secret() {
    let mut w = World::new(AuthKind::Password);
    let n = w.connect(Started::User);
    w.rig.ask(n, PromptClass::Password, "p");
    w.until("ask", |w| w.asked_secret().is_some());
    let id = w.id();
    registry::answer_secret(&mut w.app, id, n, Some(Secret::new(b"typed".to_vec())));
    let rig = w.rig.clone();
    let helper = rig.helper.lock().unwrap();
    w.rig.wait_result(Ok(()));
    // The worker sends Up, then waits in the helper start until `helper` drops.
    let end = Instant::now() + Duration::from_secs(5);
    while !has(&w.rig.log, "helper") {
        assert!(Instant::now() < end, "the login never succeeded");
        std::thread::sleep(Duration::from_millis(2));
    }
    registry::stop(&mut w.app, id);
    w.tick_at(Instant::now());
    assert_ne!(w.state(), ConnState::Busy(Busy::StartingHelper));
    drop(helper);
    w.settle("stop");
    let hung = crate::ssh_conn::lifecycle::wait_workers(&mut w.app, Duration::from_secs(10));
    assert!(hung.is_empty(), "{hung:?}");
    assert_eq!(sets(&w.store), 0);
}
