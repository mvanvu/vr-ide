//! Flows F4 (Connect), F9 (New terminal), F10 (Close a tab), F11 (Disconnect) and F13 (Restart /
//! restore) of the UI spec, through the explorer's requests and the whole window pass, on a fake
//! attempt backend (fake masters, fake askpass questions) whose helper is an in-process server,
//! an in-memory keyring and a real store file in a private state folder.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_core::motion;
use vr_remote::error::{ConnectError, Step};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, LinkState, Remote};
use vr_remote::ssh::argv::SshEndpoint;
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::master::{MasterError, MasterExit, MasterSpec, SshNamesError};
use vr_remote::supervisor::{Attempt as Launch, Clock, Connector, RestartFn, Stop, Supervisor};
use vr_remote::testkit::{self, ServerHandle};
use vr_term::TermStatus;

use crate::app::App;
use crate::commands::dialog::DialogAction;
use crate::commands::explorer_ssh::{SshRequest, SshRowKind};
use crate::commands::ssh_dialogs::{self, Note};
use crate::commands::terminal as term;
use crate::places::PlaceId;
use crate::remote::connect::{Link, PlanRequest};
use crate::session;
use crate::ssh_conn::askpass::{GHost, PromptClass};
use crate::ssh_conn::attempt::{self, Backend, MasterHandle, Question, Questions, Reply};
use crate::ssh_conn::connector::Connectors;
use crate::ssh_conn::model::{ConnId, ConnState, Fail, SavedConnection, SshAction, StoreKind};
use crate::ssh_conn::secret_store::MemoryStore;
use crate::ssh_conn::store::{AuthChoice, Draft, Store};
use crate::ui::dialog::{DialogWidget, Outcome};

const WAIT: Duration = Duration::from_secs(30);

type Inbox = Arc<Mutex<Vec<Question>>>;

/// Shared by the test and every fake of one window.
struct Rig {
    log: Mutex<Vec<String>>,
    plans: AtomicUsize,
    spawns: AtomicUsize,
    next_pid: AtomicI32,
    /// The askpass inbox of the newest attempt.
    inbox: Mutex<Option<Inbox>>,
    /// Attempts registered with their master, in order.
    attempts: Mutex<Vec<u64>>,
    /// The master's login waits while set (a question is asked meanwhile).
    hold: AtomicBool,
    /// How the next logins end (default: up once `hold` is clear).
    waits: Mutex<VecDeque<Result<(), MasterExit>>>,
    /// Every helper started, with its server's handle.
    helpers: Mutex<Vec<(Remote, ServerHandle)>>,
    install: tempfile::TempDir,
}

impl Rig {
    fn push(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }

    fn has(&self, prefix: &str) -> bool {
        self.log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with(prefix))
    }

    /// Asks question `class` of the newest attempt as its master would.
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
            class,
            reply: Box::new(FakeReply {
                rig: self.clone(),
                tag: tag.into(),
            }),
        });
    }

    fn helper(&self, n: usize) -> Remote {
        self.helpers.lock().unwrap()[n].0.clone()
    }
}

struct FakeReply {
    rig: Arc<Rig>,
    tag: String,
}

impl Reply for FakeReply {
    fn secret(self: Box<Self>, _secret: crate::ssh_conn::model::Secret) -> io::Result<()> {
        self.rig.push(format!("secret:{}", self.tag));
        Ok(())
    }

    fn confirm(self: Box<Self>) -> io::Result<()> {
        self.rig.push(format!("confirm:{}", self.tag));
        Ok(())
    }

    fn refuse(self: Box<Self>) -> io::Result<()> {
        self.rig.push(format!("refuse:{}", self.tag));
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
}

impl MasterHandle for FakeMaster {
    fn pid(&self) -> i32 {
        self.pid
    }

    fn names(&self) -> Result<GHost, SshNamesError> {
        Ok(GHost {
            user: "user".into(),
            hostname: "host.example".into(),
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
        let end = Instant::now() + WAIT;
        loop {
            if cancel.load(Ordering::SeqCst) || Instant::now() > end {
                return Err(MasterExit::Other(None));
            }
            if let Some(r) = self.rig.waits.lock().unwrap().pop_front() {
                return r;
            }
            if !self.rig.hold.load(Ordering::SeqCst) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn exited(&self) -> bool {
        false
    }

    fn stderr_tail(&self) -> Vec<u8> {
        Vec::new()
    }

    /// Records the end, then removes the socket folder as a real master's end does.
    fn end(self: Box<Self>, link: &Link) {
        self.rig.push(format!("end:{}", self.pid));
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
        _link: &Link,
        _spec: &MasterSpec,
        _cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        self.0.spawns.fetch_add(1, Ordering::SeqCst);
        let pid = self.0.next_pid.fetch_add(1, Ordering::SeqCst);
        self.0.push(format!("spawn:{pid}"));
        Ok(Box::new(FakeMaster {
            rig: self.0.clone(),
            pid,
        }))
    }

    fn start_helper(
        &self,
        _link: &Link,
        _opts: ConnectOptions,
        _steps: Sender<Step>,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        let (r, h) = testkit::remote(self.0.install.path());
        self.0.helpers.lock().unwrap().push((r.clone(), h));
        Ok(r)
    }

    fn open_root(&self, remote: &Remote, folder: &Path) -> Result<PathBuf, String> {
        self.open_root_in(&RemoteFs::new(remote.clone()), folder)
    }

    /// Opens the folder on the helper in the place's file system, as the real backend does.
    fn open_root_in(&self, fs: &RemoteFs, folder: &Path) -> Result<PathBuf, String> {
        fs.open_root(folder).map_err(|e| e.to_string())
    }
}

/// A reconnect connector whose master is there and whose launches fail with an error worth
/// retrying: a link that drops reconnects until its supervisor gives up.
struct NeverBack;

impl Connector for NeverBack {
    fn master_alive(&mut self) -> bool {
        true
    }

    fn launch(&mut self, _: bool, _: &Stop) -> Launch {
        Launch {
            result: Err(ConnectError::HashMismatch),
            installed: false,
        }
    }
}

/// The supervisor's waits take no time.
struct NoWait;

impl Clock for NoWait {
    fn wait(&mut self, _: Duration, _: &Stop) {}
}

struct FakeConnectors;

impl Connectors for FakeConnectors {
    fn connector(
        &self,
        _link: &Link,
        _opts: ConnectOptions,
        _restart: Box<RestartFn>,
    ) -> Box<dyn Connector> {
        Box::new(NeverBack)
    }

    fn start_master(
        &self,
        _link: &Link,
        _spec: &MasterSpec,
        _stop: &Stop,
        _spawned: &mut dyn FnMut(&dyn MasterHandle),
    ) -> Result<Box<dyn MasterHandle>, FailReason> {
        Err(FailReason::Connect(ConnectError::Cancelled))
    }
}

/// A window with the saved connection `web-prod` (host.example, start folder `project-a` with
/// `a.txt`) in its store.
struct World {
    app: App,
    rig: Arc<Rig>,
    keyring: Arc<MemoryStore>,
    state: PathBuf,
    folder: PathBuf,
    id: ConnId,
    _dir: tempfile::TempDir,
}

impl Drop for World {
    fn drop(&mut self) {
        self.rig.hold.store(false, Ordering::SeqCst);
        crate::remote::shutdown(&mut self.app);
        term::shutdown(&mut self.app);
    }
}

/// The store entry `web-prod` in `state`, started in `folder`.
fn save_web(state: &Path, folder: &Path) -> ConnId {
    session::create_private_dir_for_tests(state);
    let d = Draft {
        name: "web-prod".into(),
        host: "host.example".into(),
        port: "22".into(),
        user: "user".into(),
        auth: AuthChoice::Default,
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
        helpers: Mutex::default(),
        install: tempfile::tempdir().unwrap(),
    })
}

/// The fakes of `rig` and the keyring set on `app`'s registry.
fn wire(app: &mut App, rig: &Arc<Rig>) -> Arc<MemoryStore> {
    let keyring = Arc::new(MemoryStore::new(StoreKind::SecretService));
    let reg = &mut app.ssh.registry;
    reg.set_backend(Arc::new(FakeBackend(rig.clone())));
    reg.set_connectors(Arc::new(FakeConnectors));
    reg.set_secret_store(keyring.clone());
    keyring
}

impl World {
    fn new() -> World {
        World::with_local(None)
    }

    /// [`World::new`] with `local` as the window's own folder.
    fn with_local(local: Option<&Path>) -> World {
        let dir = crate::tmp_tests::short_dir("f-");
        let base = dir.path().canonicalize().unwrap();
        let state = base.join("state");
        let folder = base.join("project-a");
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        let id = save_web(&state, &folder);
        let mut app = match local {
            Some(l) => crate::app_tests::test_app(l).0,
            None => crate::app_tests::empty_app(),
        };
        app.terminal.shell = Some(PathBuf::from("/bin/sh"));
        app.state_dir = Some(state.clone());
        let rig = new_rig();
        let keyring = wire(&mut app, &rig);
        session::load_saved_connections(&mut app);
        World {
            app,
            rig,
            keyring,
            state,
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

    fn until(&mut self, what: &str, done: impl Fn(&World) -> bool) {
        let end = Instant::now() + WAIT;
        loop {
            self.pass();
            if done(self) {
                return;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}; state {:?}; notices {:?}",
                self.state(),
                self.notices()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the row menu asks for (explorer_menu: `MenuAction::Ssh`), then one pass.
    fn menu(&mut self, action: SshAction) {
        let id = self.id;
        self.app
            .explorer
            .ssh_requests
            .push(SshRequest::Do(action, id));
        self.pass();
    }

    fn state(&self) -> Option<ConnState> {
        (crate::ssh_conn::registry::list(&self.app).iter())
            .find(|v| v.entry.id == self.id)
            .map(|v| v.state.clone())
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

    fn tabs(&self) -> Vec<crate::ssh_conn::model::TermId> {
        self.app.terminal.editor_ids(self.id)
    }

    fn notices(&self) -> Vec<String> {
        self.app.notices.iter().map(|n| n.text.clone()).collect()
    }

    fn note(&self, note: Note) -> String {
        let list = crate::ssh_conn::registry::list(&self.app);
        let entry = &list.iter().find(|v| v.entry.id == self.id).unwrap().entry;
        ssh_dialogs::note_text(self.app.lang(), &note, entry).1
    }

    fn lock_free(&self) -> bool {
        attempt::lock_id(&self.state, &self.id).unwrap().is_some()
    }

    fn masters_ended(&self) -> usize {
        let log = self.rig.log.lock().unwrap();
        log.iter().filter(|l| l.starts_with("end:")).count()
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

    /// Answers the open dialog with button `n`, as the dialog keys do.
    fn choose(&mut self, n: usize) {
        let d = self.app.dialog.take().expect("a dialog");
        crate::commands::dialog::answer(&mut self.app, d, Outcome::Chosen(n));
        self.pass();
    }

    fn ctrl(&mut self, c: char) {
        (self.app).handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
        self.pass();
    }

    /// Types `text` and Enter into the shown SSH tab.
    fn line(&mut self, text: &str) {
        for c in text.chars() {
            (self.app).handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        (self.app).handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }

    fn shown(&self) -> &term::TermTab {
        let k = term::shown_editor(&self.app).expect("an SSH tab is shown");
        &self.app.terminal.editor[k]
    }

    /// Waits until the shown SSH tab's screen holds `needle`.
    fn wait_screen(&mut self, needle: &str) {
        let end = Instant::now() + WAIT;
        while !self.shown().screen_text().contains(needle) {
            assert!(
                Instant::now() < end,
                "waiting for {needle}:\n{}",
                self.shown().screen_text()
            );
            self.pass();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Opens `a.txt` of the connection's place and edits it (unsaved).
    fn edit_a(&mut self, place: PlaceId) {
        let path = self.folder.join("a.txt");
        let opened = crate::place_jobs::open_at(&mut self.app, place, path, false);
        assert!(!matches!(opened, Some(Err(_))), "{opened:?}");
        self.until("the open", |w| crate::place_jobs::pending(&w.app) == 0);
        let doc = self.app.active_doc_mut().expect("a.txt open");
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("x\n");
    }

    /// Everything of connection `id` ended: its tabs, its place, its helper, its master, its lock.
    fn assert_all_ended(&mut self, place: PlaceId) {
        assert!(self.tabs().is_empty(), "every SSH tab closed");
        assert!(self.app.terminal.editor.is_empty());
        assert!(
            self.app.places.ssh(place).is_none(),
            "the place left the window"
        );
        self.until("the master's end and the lock", |w| {
            w.masters_ended() == 1 && w.lock_free()
        });
        crate::remote::wait_closed(&mut self.app);
        assert_eq!(
            self.rig.helper(0).state(),
            LinkState::Closed,
            "the helper ended"
        );
        assert_eq!(self.state(), Some(ConnState::Idle));
    }
}

// ---- F4 Connect ----

/// F4 / AC-8 / D-SSH2-39 d: a connect opens one SSH tab in the editor strip, full screen with the
/// keys, titled with the saved name, its shell in the start folder on the server; no panel server
/// shell starts, and later passes open nothing more.
#[test]
fn connect_opens_one_ssh_tab_full_screen_and_no_panel_shell() {
    let mut w = World::new();
    let place = w.connect();
    let tabs = w.tabs();
    assert_eq!(tabs.len(), 1, "one SSH tab");
    assert!(w.app.terminal.tabs.is_empty(), "no panel server shell");
    let t = w.shown();
    assert_eq!(t.id(), tabs[0]);
    assert_eq!(t.conn(), Some(w.id));
    assert_eq!(t.place(), place);
    assert_eq!(t.title(), "web-prod");
    assert!(t.is_remote());
    assert_eq!(t.cwd.as_deref(), Some(w.folder.as_path()));
    assert!(term::full_screen(&w.app));
    assert!(term::editor_has_keys(&w.app));
    let reg = crate::ssh_conn::registry::list(&w.app);
    assert_eq!(reg[0].tabs, tabs, "the tab is the connection's");
    let folder = w.folder.display().to_string();
    w.line("echo T-$PWD-$((3*3))");
    w.wait_screen(&format!("T-{folder}-9"));
    for _ in 0..20 {
        w.pass();
    }
    assert_eq!(w.tabs(), tabs, "one tab per connect, not per pass");
    assert!(w.app.terminal.tabs.is_empty());
}

/// D-SSH2-39 e (the S2-13 gap): the connection's owner brings its row into view below a long local
/// tree, cursor on it, the explorer shown.
#[test]
fn a_connect_brings_the_connection_row_into_view_below_a_long_tree() {
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().canonicalize().unwrap();
    for i in 0..60 {
        std::fs::write(local.join(format!("f{i:02}.txt")), "x\n").unwrap();
    }
    let mut w = World::with_local(Some(&local));
    crate::commands::explorer::ensure_loaded(&mut w.app);
    w.app.explorer.visible = false;
    w.app.explorer.area = ratatui::layout::Rect::new(0, 0, 30, 30);
    w.pass();
    let row = |w: &World| {
        (w.app.explorer.rows.iter()).position(|r| r.ssh == Some(SshRowKind::Connection(w.id)))
    };
    let before = row(&w).expect("the connection's row");
    assert!(before >= 30, "below the first screen: {before}");
    w.app.explorer.cursor = 0;
    w.app.explorer.top = 0;
    w.connect();
    let at = row(&w).expect("the connection's row");
    let ex = &w.app.explorer;
    assert!(ex.visible, "the explorer is shown");
    assert_eq!(ex.cursor, at, "the cursor is on the connection");
    assert!(
        ex.top <= at && at < ex.top + 30,
        "in view: top {} row {at}",
        ex.top
    );
    assert_eq!(w.tabs().len(), 1);
}

/// F4 with an unknown host key (AC-4): S4 asks; Accept lets the login go on and the tab opens.
/// Cancel refuses the key: nothing opens, the attempt is the only one (SEC-S2-19).
#[test]
fn an_unknown_host_key_asks_first_accept_opens_the_tab_cancel_opens_nothing() {
    for accept in [true, false] {
        let mut w = World::new();
        w.rig.hold.store(true, Ordering::SeqCst);
        w.menu(SshAction::Connect);
        w.until("the master registered", |w| {
            !w.rig.attempts.lock().unwrap().is_empty()
        });
        let fp = format!("SHA256:{}", "A".repeat(43));
        w.rig.ask(
            PromptClass::HostKey {
                key_type: "ED25519".into(),
                fingerprint: fp,
            },
            "h",
        );
        w.until("S4", |w| {
            matches!(
                w.app.dialog.as_ref().map(|d| &d.action),
                Some(DialogAction::Ssh(ssh_dialogs::SshAsk::HostKey { .. }))
            )
        });
        let (_, message, buttons, selected) = w.confirm();
        assert!(message.contains("host.example"), "{message}");
        assert_eq!(buttons.len(), 2, "{buttons:?}");
        assert_eq!(selected, 1, "starts on Cancel");
        assert!(w.tabs().is_empty(), "no tab before the answer");
        if accept {
            w.choose(0);
            assert!(w.rig.has("confirm:h"));
            w.rig.hold.store(false, Ordering::SeqCst);
            w.until("connected", |w| w.place().is_some());
            w.pass();
            assert_eq!(w.tabs().len(), 1, "the connect's tab");
        } else {
            w.choose(1);
            assert!(w.rig.has("refuse:h"));
            w.rig
                .waits
                .lock()
                .unwrap()
                .push_back(Err(MasterExit::HostKeyFailed));
            w.until("the attempt ended", |w| {
                !crate::ssh_conn::registry::list(&w.app)[0].busy()
            });
            for _ in 0..10 {
                w.pass();
            }
            assert!(w.tabs().is_empty(), "no tab");
            assert!(w.app.places.all().is_empty(), "no place");
            assert_eq!(
                w.rig.plans.load(Ordering::SeqCst),
                1,
                "one attempt, no retry"
            );
            assert_eq!(w.rig.spawns.load(Ordering::SeqCst), 1);
        }
    }
}

// ---- F9 New terminal ----

/// F9 / SEC-S2-30: New Terminal from the menu, or ctrl+n in an SSH tab, adds a tab of the same
/// connection; the connect's own tab counts, so the 17th is refused with one notice.
#[test]
fn new_terminals_count_the_connects_tab_and_the_17th_is_refused() {
    let mut w = World::new();
    let place = w.connect();
    w.ctrl('n');
    assert_eq!(w.tabs().len(), 2, "ctrl+n in the SSH tab");
    assert_eq!(w.shown().conn(), Some(w.id));
    assert_eq!(w.shown().place(), place);
    while w.tabs().len() < term::MAX_SSH_TABS {
        let n = w.tabs().len();
        w.menu(SshAction::NewTerminal);
        assert_eq!(w.tabs().len(), n + 1, "{:?}", w.notices());
    }
    let refused = w.note(Note::TooManyTabs);
    assert!(!w.notices().contains(&refused));
    w.menu(SshAction::NewTerminal);
    assert_eq!(w.tabs().len(), term::MAX_SSH_TABS, "nothing opens");
    assert!(w.app.terminal.tabs.is_empty(), "no panel shell either");
    let told = w.notices().iter().filter(|n| **n == refused).count();
    assert_eq!(told, 1, "{:?}", w.notices());
}

// ---- F10 Close a tab ----

/// F10 / AC-9: closing tabs never reaches the connection; closing its last tab says it stays
/// connected. A reconnect that comes back (Connected again) opens no second tab.
#[test]
fn closing_tabs_keeps_the_connection_and_the_last_says_so() {
    let mut w = World::new();
    let place = w.connect();
    w.menu(SshAction::NewTerminal);
    assert_eq!(w.tabs().len(), 2);
    w.ctrl('w');
    assert_eq!(w.tabs().len(), 1, "ctrl+w closed the tab");
    let last = w.note(Note::LastTabClosed);
    assert!(!w.notices().contains(&last), "not the last one yet");
    w.ctrl('w');
    assert!(w.tabs().is_empty());
    assert!(w.notices().contains(&last), "{:?}", w.notices());
    for _ in 0..10 {
        w.pass();
    }
    assert_eq!(
        w.state(),
        Some(ConnState::Connected { place }),
        "still connected"
    );
    assert!(w.app.places.ssh(place).is_some_and(|s| s.is_live()));
    assert_eq!(w.masters_ended(), 0, "the master runs on");
    assert!(!w.lock_free());
    // Connected again after a reconnect state: the connection stayed up, no tab opens.
    let v = w.app.ssh.registry.get_mut(&w.id).unwrap();
    v.state = ConnState::Busy(crate::ssh_conn::model::Busy::Reconnecting { n: 1 });
    w.pass();
    w.pass();
    assert_eq!(w.state(), Some(ConnState::Connected { place }));
    assert!(w.tabs().is_empty(), "a reconnect opens no tab");
    w.menu(SshAction::NewTerminal);
    assert_eq!(w.tabs().len(), 1, "New Terminal still works");
}

/// AC-8: closing the only SSH tab ends its shell and keeps the connection; opening again starts a
/// new shell over the same master and helper, with no second login.
#[test]
fn a_closed_tab_ends_its_shell_and_opening_again_reuses_the_connection() {
    let mut w = World::new();
    let place = w.connect();
    let once = |w: &World| {
        assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1, "one connect");
        assert_eq!(w.rig.spawns.load(Ordering::SeqCst), 1, "one master");
        assert_eq!(w.rig.attempts.lock().unwrap().len(), 1, "one login");
        assert_eq!(w.rig.helpers.lock().unwrap().len(), 1, "one helper");
        assert_eq!(w.masters_ended(), 0);
        assert_eq!(w.state(), Some(ConnState::Connected { place }));
    };
    let alive = |pid: u32| Path::new(&format!("/proc/{pid}")).exists();
    w.line("echo A-$((3*3))");
    w.wait_screen("A-9");
    let first = w.shown().pid().expect("the first shell");
    assert!(alive(first));

    w.ctrl('w');
    assert!(w.tabs().is_empty());
    w.until("the closed tab's shell to end", |_| !alive(first));
    once(&w);

    w.menu(SshAction::NewTerminal);
    assert_eq!(w.tabs().len(), 1);
    w.line("echo B-$((4*4))");
    w.wait_screen("B-16");
    let second = w.shown().pid().expect("the second shell");
    assert_ne!(second, first);
    assert!(alive(second) && !alive(first));
    once(&w);
}

// ---- F11 Disconnect ----

/// F11 / AC-9 / SEC-S2-21: with nothing unsaved and no program running, Disconnect asks nothing:
/// every SSH tab closes, then the helper, then the master; the lock goes; the row shows Idle.
#[test]
fn disconnect_with_nothing_unsaved_closes_every_tab_then_the_helper_then_the_master() {
    let mut w = World::new();
    let place = w.connect();
    w.menu(SshAction::NewTerminal);
    assert_eq!(w.tabs().len(), 2);
    w.menu(SshAction::Disconnect);
    assert!(w.app.dialog.is_none(), "no question");
    w.assert_all_ended(place);
    assert!(w.notices().contains(&w.note(Note::Disconnected)));
    // The next connect opens its tab again.
    w.connect();
    assert_eq!(w.tabs().len(), 1, "a new connect, a new tab");
}

/// F11 with an unsaved file of the connection: S8 lists it and starts on Cancel; Cancel keeps
/// everything; Save All saves it on the server and then ends the connection with its tabs.
#[test]
fn disconnect_with_an_unsaved_file_asks_cancel_keeps_save_all_saves_then_ends() {
    let mut w = World::new();
    let place = w.connect();
    w.edit_a(place);
    w.menu(SshAction::Disconnect);
    let (title, message, buttons, selected) = w.confirm();
    assert_eq!(title, "Disconnect from web-prod");
    assert!(message.contains("1 unsaved file (a.txt)"), "{message}");
    assert_eq!(buttons, ["Save All", "Discard", "Cancel"]);
    assert_eq!(selected, 2, "starts on Cancel");
    w.choose(2);
    for _ in 0..5 {
        w.pass();
    }
    assert_eq!(
        w.state(),
        Some(ConnState::Connected { place }),
        "Cancel keeps it"
    );
    assert_eq!(w.tabs().len(), 1);
    assert!(w.app.docs.iter().any(|d| d.is_modified()));
    w.menu(SshAction::Disconnect);
    w.choose(0);
    w.until("the place closed", |w| w.app.places.ssh(place).is_none());
    assert_eq!(
        std::fs::read_to_string(w.folder.join("a.txt")).unwrap(),
        "a\nx\n"
    );
    w.assert_all_ended(place);
}

/// F11 Discard: the file is not written, the connection ends with its tabs.
#[test]
fn disconnect_with_an_unsaved_file_discard_ends_without_writing() {
    let mut w = World::new();
    let place = w.connect();
    w.menu(SshAction::NewTerminal);
    w.edit_a(place);
    w.menu(SshAction::Disconnect);
    w.choose(1);
    w.until("the place closed", |w| w.app.places.ssh(place).is_none());
    assert_eq!(
        std::fs::read_to_string(w.folder.join("a.txt")).unwrap(),
        "a\n"
    );
    w.assert_all_ended(place);
}

/// AC-9 on the other ends: Remove of a connected entry and a Disconnect after the supervisor gave
/// up on a drop close every SSH tab of the connection too (end_place).
#[test]
fn remove_and_a_disconnect_after_a_give_up_close_every_tab() {
    // Remove.
    let mut w = World::new();
    let place = w.connect();
    w.menu(SshAction::NewTerminal);
    w.menu(SshAction::Remove);
    let (_, _, buttons, _) = w.confirm();
    let remove = buttons
        .iter()
        .position(|b| b.starts_with("Remove"))
        .expect("Remove");
    w.choose(remove);
    w.until("removed", |w| w.state().is_none());
    assert!(w.app.terminal.editor.is_empty(), "every SSH tab closed");
    assert!(w.app.places.ssh(place).is_none());
    w.until("the master's end", |w| {
        w.masters_ended() == 1 && w.lock_free()
    });
    drop(w);

    // A drop the supervisor gives up on: the tabs stay, showing the loss; Disconnect closes them.
    let mut w = World::new();
    let place = w.connect();
    w.menu(SshAction::NewTerminal);
    w.drop_link_for_good(place);
    assert_eq!(w.tabs().len(), 2, "the tabs stay");
    w.until("the tabs show the loss", |w| {
        (w.app.terminal.editor.iter()).all(|t| t.status() == TermStatus::ConnectionLost)
    });
    w.menu(SshAction::Disconnect);
    assert!(w.app.terminal.editor.is_empty(), "every SSH tab closed");
    assert!(w.app.places.ssh(place).is_none());
    w.until("Idle", |w| w.state() == Some(ConnState::Idle));
    w.until("the master's end", |w| {
        w.masters_ended() == 1 && w.lock_free()
    });
}

// ---- F13 Restart / restore ----

/// F13 / AC-12 / SEC-S2-23: a connection open before the restart shows disconnected; no SSH tab
/// is replayed, nothing runs on the ssh side and the keyring is not asked until the click; the
/// click connects and opens the one tab of that connect.
#[test]
fn a_restore_opens_nothing_until_the_click_which_opens_one_tab() {
    let dir = crate::tmp_tests::short_dir("f-");
    let base = dir.path().canonicalize().unwrap();
    let state = base.join("state");
    let folder = base.join("project-a");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    let id = save_web(&state, &folder);
    let src = folder.join("src");
    let body = format!(
        "roots = []\n[ssh_conn]\nopen = [\"{id}\"]\n[ssh_conn.expanded]\n\"{id}\" = [\"{}\"]\n",
        src.display()
    );
    let p = state.join(session::SESSION_FILE);
    std::fs::write(&p, body).unwrap();
    let private = std::os::unix::fs::PermissionsExt::from_mode(0o600);
    std::fs::set_permissions(&p, private).unwrap();
    let started = session::start(&state);
    let mut app = crate::app_tests::test_app(&base).0;
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    app.state_dir = Some(state.clone());
    let rig = new_rig();
    let keyring = wire(&mut app, &rig);
    session::restore(&mut app, started.restore);
    let mut w = World {
        app,
        rig,
        keyring,
        state,
        folder,
        id,
        _dir: dir,
    };
    let mut now = Instant::now();
    for _ in 0..20 {
        w.app.tick(now);
        now += Duration::from_millis(200);
    }
    assert_eq!(w.state(), Some(ConnState::Idle), "shown disconnected");
    assert!(w.app.terminal.editor.is_empty(), "no SSH tab replayed");
    assert!(w.app.terminal.tabs.is_empty(), "no panel shell");
    assert!(w.app.places.all().is_empty());
    assert_eq!(
        w.rig.plans.load(Ordering::SeqCst),
        0,
        "no ssh before the click"
    );
    assert_eq!(w.rig.spawns.load(Ordering::SeqCst), 0);
    assert!(
        w.keyring.calls().is_empty(),
        "no keyring call before the click"
    );
    let place = w.connect();
    assert_eq!(w.tabs().len(), 1, "the click's connect opens one tab");
    assert_eq!(w.rig.plans.load(Ordering::SeqCst), 1);
    w.until("the remembered folder open", |w| {
        (w.app.explorer.section(place)).is_some_and(|s| s.tree.expanded.contains(&src))
    });
}

/// S8: the programs running in two tabs are named as the strip names them (`>_ web-prod (2)`),
/// not by the bare connection name.
#[test]
fn the_disconnect_question_names_running_tabs_as_the_strip_does() {
    let mut w = World::new();
    let place = w.connect();
    for _ in 0..2 {
        let tab = crate::commands::terminal::TermTab::fake_editor(w.id, "web-prod", place);
        w.app.terminal.editor.push(tab);
    }
    w.menu(SshAction::Disconnect);
    let (_, message, _, _) = w.confirm();
    let message = message.replace('\u{a0}', " ");
    assert!(
        message.contains("programs running in >_ web-prod (2), >_ web-prod (3)"),
        "{message}"
    );
}

/// S1-a / AC-7: the status bar names a saved connection by its name, not its ssh target.
#[test]
fn the_status_bar_names_the_connection_not_its_target() {
    let mut w = World::new();
    w.connect();
    let seg = crate::remote::lifecycle::segment(&w.app).expect("an SSH segment");
    assert_eq!(seg.tiers[0], "SSH: web-prod");
}

/// FR-DISC: the menu of a kept Failed row offers Disconnect right after item 1; it ends the
/// kept place and its tabs and leaves the row Idle.
#[test]
fn a_kept_failed_row_menu_offers_disconnect_which_ends_the_place() {
    let mut w = World::new();
    let place = w.connect();
    w.menu(SshAction::NewTerminal);
    w.drop_link_for_good(place);
    let id = w.id;
    crate::commands::explorer_menu::open_ssh(&mut w.app, id, false, 1, 1);
    let items: Vec<_> = (w.app.explorer.menu.as_ref().unwrap().items.iter())
        .map(|i| (i.label, i.enabled))
        .collect();
    assert_eq!(items[0], ("Retry", true));
    assert_eq!(items[1], ("Disconnect", true));
    w.app.explorer.menu = None;
    w.menu(SshAction::Disconnect);
    assert!(w.app.terminal.editor.is_empty(), "every SSH tab closed");
    assert!(w.app.places.ssh(place).is_none(), "no orphan place");
    w.until("Idle", |w| w.state() == Some(ConnState::Idle));
    crate::commands::explorer_menu::open_ssh(&mut w.app, id, false, 1, 1);
    let items: Vec<_> = (w.app.explorer.menu.as_ref().unwrap().items.iter())
        .map(|i| i.label)
        .collect();
    assert!(!items.contains(&"Disconnect"), "{items:?}");
}

/// FR-FLAKE3: a drop reaches the row (link state) before each tab of the place has seen its
/// own end (`ConnectionLost` comes from later session watchers, then the tab's waiter thread).
/// A tab in that window still reads as running a program; Disconnect of the dropped
/// connection asks nothing about it and closes it, as the drop already ended it.
#[test]
fn a_disconnect_after_the_drop_asks_nothing_about_a_tab_whose_end_is_not_seen_yet() {
    let mut w = World::new();
    let place = w.connect();
    w.drop_link_for_good(place);
    let tab = crate::commands::terminal::TermTab::fake_editor(w.id, "web-prod", place);
    w.app.terminal.editor.push(tab);
    assert!(
        (w.app.terminal.editor.iter()).any(|t| t.running() && !t.shell_in_foreground()),
        "a tab still reads as running a program"
    );
    w.menu(SshAction::Disconnect);
    let dialog = w.app.dialog.as_ref().map(|d| format!("{:?}", d.widget));
    assert!(dialog.is_none(), "no S8 question: {dialog:?}");
    assert!(w.app.terminal.editor.is_empty(), "every SSH tab closed");
    assert!(w.app.places.ssh(place).is_none(), "no orphan place");
}

impl World {
    /// Puts a reconnect supervisor that never gets the link back on `place`, kills the helper,
    /// chooses Reconnect and waits for the give-up: the place is kept, its row is offline.
    fn drop_link_for_good(&mut self, place: PlaceId) {
        {
            let ws = self.app.places.ssh_mut(place).unwrap();
            let crate::places::SshState::Live(live) = &mut ws.state else {
                panic!("live");
            };
            // The connect's supervisor ends first: only the one below writes the link state
            // after the drop.
            if let Some(old) = live.life.as_mut().and_then(|l| l.take_supervisor()) {
                old.stop();
            }
            let fs = RemoteFs::new(live.remote.clone());
            let sup = Supervisor::start(fs, Box::new(NeverBack), Box::new(NoWait));
            live.life = Some(crate::remote::lifecycle::life_with(&live.remote, Some(sup)));
        }
        self.rig.helpers.lock().unwrap()[0].1.kill();
        self.until("the question", |w| {
            matches!(
                w.app.dialog.as_ref().map(|d| &d.action),
                Some(DialogAction::Reconnect(id)) if *id == place
            )
        });
        self.choose(0);
        self.until("the give-up", |w| {
            let gave_up = LinkState::Failed(FailReason::GaveUp);
            let link = crate::remote::remote_of(&w.app, place).map(Remote::state);
            link == Some(gave_up)
        });
        self.pass();
        assert!(matches!(
            self.state(),
            Some(ConnState::Failed {
                fail: Fail::Offline,
                ..
            })
        ));
    }
}
