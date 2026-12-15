//! Flows F1 (Add), F2 (Edit), F3 (Test connection), F12 (Remove), F14 (Secret stores) and F15
//! (Store and binding errors) of the UI spec, plus the S8 answers' notice (F11), through the
//! explorer's requests, the form's keys and the window's own background pass, on a fake attempt
//! backend (fake masters, fake askpass questions) whose helper is an in-process server, an
//! in-memory keyring and a real store file and recovery folder in a private state folder.
//!
//! The rig has the shape of `flow_tab_tests.rs`'s `World` (that module's items are private to it).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_core::motion;
use vr_remote::error::{ConnectError, Step};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, Remote};
use vr_remote::ssh::argv::SshEndpoint;
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::master::{MasterError, MasterExit, MasterSpec, SshNamesError};
use vr_remote::supervisor::{Attempt as Launch, Connector, RestartFn, Stop};
use vr_remote::testkit::{self, ServerHandle};

use crate::app::App;
use crate::commands::dialog::DialogAction;
use crate::commands::explorer_ssh::{
    SshRequest, SshRowKind, pick_status, status_forms, store_refused_text,
};
use crate::commands::ssh_dialogs::{self, Note, SshAsk};
use crate::commands::ssh_form::{self, BTN_CANCEL, BTN_TEST, HOST, Mode, NAME, PASSWORD, USER};
use crate::i18n::Lang;
use crate::places::PlaceId;
use crate::remote::connect::{Link, PlanRequest};
use crate::session;
use crate::ssh_conn::askpass::{GHost, PromptClass};
use crate::ssh_conn::attempt::{self, Backend, MasterHandle, Question, Questions, Reply};
use crate::ssh_conn::connector::Connectors;
use crate::ssh_conn::model::{
    ConnId, ConnState, Fail, SavedConnection, Secret, SecretKind, SecretStore, SshAction,
    StoreError, StoreKind, StoredSecret,
};
use crate::ssh_conn::secret_store::{MemOp, MemoryStore, binding};
use crate::ssh_conn::store::{AuthChoice, Draft, Refused, Store};
use crate::ui::dialog::{DialogWidget, FormFocus, Outcome};

const WAIT: Duration = Duration::from_secs(30);

type Inbox = Arc<Mutex<Vec<Question>>>;

/// Shared by the test and every fake of one window.
struct Rig {
    log: Mutex<Vec<String>>,
    spawns: AtomicUsize,
    next_pid: AtomicI32,
    inbox: Mutex<Option<Inbox>>,
    attempts: Mutex<Vec<u64>>,
    /// The master's login waits while set (a question is asked meanwhile).
    hold: AtomicBool,
    /// How the next logins end (default: up once `hold` is clear).
    waits: Mutex<VecDeque<Result<(), MasterExit>>>,
    helpers: Mutex<Vec<(Remote, ServerHandle)>>,
    install: tempfile::TempDir,
}

impl Rig {
    fn new() -> Arc<Rig> {
        Arc::new(Rig {
            log: Mutex::default(),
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

    fn push(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }

    fn has(&self, line: &str) -> bool {
        self.log.lock().unwrap().iter().any(|l| l == line)
    }

    fn ended(&self) -> usize {
        let log = self.log.lock().unwrap();
        log.iter().filter(|l| l.starts_with("end:")).count()
    }

    /// Asks question `class` of the newest attempt as its master would.
    fn ask(self: &Arc<Self>, class: PromptClass, tag: &str) {
        let attempt = *self.attempts.lock().unwrap().last().expect("an attempt");
        let inbox = (self.inbox.lock().unwrap().clone()).expect("an askpass server");
        inbox.lock().unwrap().push(Question {
            attempt,
            class,
            reply: Box::new(FakeReply {
                rig: self.clone(),
                tag: tag.into(),
            }),
        });
    }
}

struct FakeReply {
    rig: Arc<Rig>,
    tag: String,
}

impl Reply for FakeReply {
    fn secret(self: Box<Self>, secret: Secret) -> io::Result<()> {
        let text = String::from_utf8_lossy(secret.expose()).into_owned();
        self.rig.push(format!("secret:{}={text}", self.tag));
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

    fn open_root_in(&self, fs: &RemoteFs, folder: &Path) -> Result<PathBuf, String> {
        fs.open_root(folder).map_err(|e| e.to_string())
    }
}

/// A reconnect connector whose launches fail (no drop happens in these flows).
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

/// How `web-prod` signs in, and what the keyring holds for it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Secrets {
    /// ssh's own choice: no secret.
    Default,
    /// Password sign-in, the password `pw-example` kept in the keyring, bound to the entry.
    Kept,
    /// Password sign-in flagged as saved, with nothing in the keyring (a new run).
    Gone,
}

/// A window with the saved connection `web-prod` (user@host.example, start folder `project-a`
/// holding `a.txt`) and a recovery folder.
struct World {
    app: App,
    rig: Arc<Rig>,
    keyring: Arc<MemoryStore>,
    state: PathBuf,
    folder: PathBuf,
    recovery: PathBuf,
    id: ConnId,
    _dir: tempfile::TempDir,
}

impl Drop for World {
    fn drop(&mut self) {
        self.rig.hold.store(false, Ordering::SeqCst);
        crate::remote::shutdown(&mut self.app);
        crate::commands::terminal::shutdown(&mut self.app);
        // A Remove's secret deletion writes the store last; the state folder goes after it.
        let hung = crate::ssh_conn::lifecycle::wait_workers(&mut self.app, Duration::from_secs(10));
        if !std::thread::panicking() {
            assert!(hung.is_empty(), "lifecycle workers still running: {hung:?}");
        }
    }
}

impl World {
    fn new() -> World {
        World::with(Secrets::Default)
    }

    fn with(secrets: Secrets) -> World {
        let dir = crate::tmp_tests::short_dir("ff-");
        let base = dir.path().canonicalize().unwrap();
        let state = base.join("state");
        let folder = base.join("project-a");
        let recovery = base.join("recovery");
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        std::fs::create_dir_all(&recovery).unwrap();
        session::create_private_dir_for_tests(&state);
        let keyring = Arc::new(MemoryStore::new(StoreKind::SecretService));
        let auth = match secrets {
            Secrets::Default => AuthChoice::Default,
            Secrets::Kept | Secrets::Gone => AuthChoice::Password,
        };
        let d = Draft {
            name: "web-prod".into(),
            host: "host.example".into(),
            port: "22".into(),
            user: "user".into(),
            auth,
            start_folder: folder.to_string_lossy().into_owned(),
            ..Draft::default()
        };
        let store = Store::new(&state);
        let conn = store.save(None, &d, Path::new("/home/user")).unwrap().conn;
        let id = conn.id;
        if secrets != Secrets::Default {
            (store.set_secret_flag(id, SecretKind::Password, true)).unwrap();
        }
        if secrets == Secrets::Kept {
            let entry = SavedConnection {
                has_password: true,
                ..conn
            };
            let kept = StoredSecret {
                binding: binding(&entry, SecretKind::Password),
                secret: Secret::new(b"pw-example".to_vec()),
            };
            keyring.set(&id, SecretKind::Password, &kept).unwrap();
        }
        let mut app = crate::app_tests::empty_app();
        app.terminal.shell = Some(PathBuf::from("/bin/sh"));
        app.state_dir = Some(state.clone());
        app.recovery_dir = Some(recovery.clone());
        app.explorer.visible = true;
        let rig = Rig::new();
        let reg = &mut app.ssh.registry;
        reg.set_backend(Arc::new(FakeBackend(rig.clone())));
        reg.set_connectors(Arc::new(FakeConnectors));
        reg.set_secret_store(keyring.clone());
        session::load_saved_connections(&mut app);
        World {
            app,
            rig,
            keyring,
            state,
            folder,
            recovery,
            id,
            _dir: dir,
        }
    }

    fn store(&self) -> Store {
        Store::new(&self.state)
    }

    /// One pass of the window's loop (its place jobs, the form's save and the SSH work).
    fn pass(&mut self) {
        crate::event_loop::background_pass(&mut self.app, Instant::now());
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

    fn passes(&mut self, n: usize) {
        for _ in 0..n {
            self.pass();
        }
    }

    /// What the row menu asks for, then one pass.
    fn menu(&mut self, action: SshAction) {
        let id = self.id;
        (self.app.explorer.ssh_requests).push(SshRequest::Do(action, id));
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

    fn connect(&mut self) -> PlaceId {
        self.menu(SshAction::Connect);
        self.until("connected", |w| w.place().is_some());
        self.pass();
        self.place().expect("connected")
    }

    fn notices(&self) -> Vec<String> {
        self.app.notices.iter().map(|n| n.text.clone()).collect()
    }

    fn named(&self, note: Note, name: &str) -> String {
        let entry = SavedConnection {
            id: self.id,
            name: name.into(),
            host: "host.example".into(),
            port: 22,
            user: Some("user".into()),
            auth: crate::ssh_conn::model::AuthKind::Default,
            start_folder: None,
            has_password: false,
            has_passphrase: false,
        };
        ssh_dialogs::note_text(self.app.lang(), &note, &entry).1
    }

    fn ask(&self) -> Option<&SshAsk> {
        match self.app.dialog.as_ref().map(|d| &d.action) {
            Some(DialogAction::Ssh(a)) => Some(a),
            _ => None,
        }
    }

    fn message(&self) -> String {
        match self.app.dialog.as_ref().map(|d| &d.widget) {
            Some(DialogWidget::Confirm(c)) => c.message.clone(),
            other => panic!("no confirm dialog: {other:?}"),
        }
    }

    fn buttons(&self) -> Vec<String> {
        match self.app.dialog.as_ref().map(|d| &d.widget) {
            Some(DialogWidget::Confirm(c)) => c.buttons.clone(),
            other => panic!("no confirm dialog: {other:?}"),
        }
    }

    /// Answers the open dialog with button `n`, as the dialog keys do, then one pass.
    fn choose(&mut self, n: usize) {
        let d = self.app.dialog.take().expect("a dialog");
        crate::commands::dialog::answer(&mut self.app, d, Outcome::Chosen(n));
        self.pass();
    }

    /// Answers S7 with its first button ([Remove] or [Save All]).
    fn remove(&mut self) {
        self.menu(SshAction::Remove);
        assert!(matches!(self.ask(), Some(SshAsk::Remove { .. })));
        self.choose(0);
        self.until("removed", |w| w.state().is_none());
    }

    fn key(&mut self, code: KeyCode) {
        self.app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn typed(&mut self, s: &str) {
        for c in s.chars() {
            self.key(KeyCode::Char(c));
        }
    }

    fn form(&self) -> &ssh_form::Form {
        self.app.ssh.form.open.as_ref().expect("an open form")
    }

    fn focus(&mut self, f: FormFocus) {
        let form = self.app.ssh.form.open.as_mut().expect("an open form");
        form.dialog.set_focus(f);
    }

    /// Replaces the text of form field `i` by keys.
    fn set(&mut self, i: usize, s: &str) {
        self.focus(FormFocus::Field(i));
        let n = self
            .form()
            .dialog
            .text(i)
            .unwrap_or_default()
            .chars()
            .count();
        self.key(KeyCode::End);
        for _ in 0..n {
            self.key(KeyCode::Backspace);
        }
        self.typed(s);
    }

    /// Picks sign-in method `n` (0 Default, 1 Password, 2 Key file) by keys.
    fn auth(&mut self, n: usize) {
        self.focus(FormFocus::Field(ssh_form::AUTH));
        self.key(KeyCode::Left);
        self.key(KeyCode::Left);
        for _ in 0..n {
            self.key(KeyCode::Right);
        }
    }

    /// [Save] (Enter in a field), until the form closed.
    fn save_form(&mut self) {
        self.focus(FormFocus::Field(NAME));
        self.key(KeyCode::Enter);
        self.until("the form's save", |w| !ssh_form::is_open(&w.app));
    }

    fn result(&self) -> Vec<String> {
        (self.form().dialog.result.iter())
            .map(|l| l.text.clone())
            .collect()
    }

    /// The window drawn at 80×24, line by line.
    fn screen(&mut self) -> Vec<String> {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        t.draw(|f| crate::ui::render(f, &mut self.app)).unwrap();
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect())
            .collect()
    }

    /// The status line of `web-prod` as the sidebar draws it at 80×24: the longest of its forms
    /// that fits the sidebar's width (UI spec, longest form first), from the i18n texts.
    fn status_line(&mut self) -> String {
        let state = self.state().expect("its row");
        self.screen();
        let room = usize::from(self.app.explorer.area.width.saturating_sub(1));
        let forms = status_forms(self.app.lang(), &state);
        let (text, _) = pick_status(&forms, 2, room).expect("a status line");
        text.trim().to_string()
    }

    /// The SSH section's connection rows, by name, in order.
    fn rows(&self) -> Vec<String> {
        let ex = &self.app.explorer;
        (ex.rows.iter())
            .filter_map(|r| match r.ssh {
                Some(SshRowKind::Connection(id)) => ex.conn(id).map(|c| c.name.clone()),
                _ => None,
            })
            .collect()
    }

    fn cursor_conn(&self) -> Option<ConnId> {
        let ex = &self.app.explorer;
        match ex.rows.get(ex.cursor).and_then(|r| r.ssh.as_ref()) {
            Some(SshRowKind::Connection(id)) => Some(*id),
            _ => None,
        }
    }

    /// The recovery prefix saved with `web-prod`.
    fn saved_prefix(&self) -> Option<String> {
        (self.store().recovery_prefixes().into_iter())
            .find(|(i, _)| *i == self.id)
            .map(|(_, p)| p)
    }

    /// A recovery copy named `<stamp>-<head>@<tail>`.
    fn copy(&self, head: &str, tail: &str) -> PathBuf {
        let p = self
            .recovery
            .join(format!("20261214T000000Z-{head}@{tail}"));
        std::fs::write(&p, "x\n").unwrap();
        p
    }

    /// Opens `a.txt` of place `place` and edits it (unsaved).
    fn edit_a(&mut self, place: PlaceId) {
        let path = self.folder.join("a.txt");
        let opened = crate::place_jobs::open_at(&mut self.app, place, path, false);
        assert!(!matches!(opened, Some(Err(_))), "{opened:?}");
        self.until("the open", |w| crate::place_jobs::pending(&w.app) == 0);
        let doc = self.app.active_doc_mut().expect("a.txt open");
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("x\n");
    }

    fn deletes(&self) -> Vec<SecretKind> {
        (self.keyring.calls().into_iter())
            .filter(|(op, id, _)| *op == MemOp::Delete && *id == self.id)
            .map(|(_, _, k)| k)
            .collect()
    }
}

// ---- F1 Add ----

/// F1 / AC-1 / AC-2: `+` on the SSH header opens S3 (Add); Save closes it, the new row shows
/// sorted by name with the cursor on it and `Saved db-prod`; the store file is 0600 and holds
/// no secret (the password went to the keyring); a restart reads the entry back.
#[test]
fn f1_add_saves_the_entry_shows_its_row_with_the_cursor_and_says_saved() {
    let mut w = World::new();
    w.pass();
    assert_eq!(w.rows(), ["web-prod"]);
    w.app.explorer.ssh_requests.push(SshRequest::Add);
    w.until("the form", |w| ssh_form::is_open(&w.app));
    assert_eq!(w.form().mode, Mode::Add);
    w.set(NAME, "db-prod");
    w.set(HOST, "192.0.2.10");
    w.set(USER, "user");
    w.auth(1);
    w.focus(FormFocus::Field(PASSWORD));
    w.typed("db-secret-example");
    w.save_form();
    w.passes(2);

    let list = w.store().load().unwrap();
    let db = (list.entries.iter())
        .find(|e| e.name() == "db-prod")
        .expect("db-prod saved");
    let conn = db.conn.clone().unwrap();
    assert_eq!(
        (conn.host.as_str(), conn.port, conn.user.as_deref()),
        ("192.0.2.10", 22, Some("user"))
    );
    assert!(conn.has_password);
    assert!(w.keyring.holds(&conn.id, SecretKind::Password));
    let file = w.store().path().to_path_buf();
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("db-secret-example"), "no secret in {text}");

    assert_eq!(w.rows(), ["db-prod", "web-prod"], "sorted by name");
    assert_eq!(w.cursor_conn(), Some(conn.id), "the cursor on the new row");
    assert!(
        w.notices().contains(&w.named(Note::Saved, "db-prod")),
        "{:?}",
        w.notices()
    );
    let screen = w.screen().join("\n");
    assert!(screen.contains("db-prod"), "{screen}");

    let mut app = crate::app_tests::empty_app();
    app.state_dir = Some(w.state.clone());
    session::load_saved_connections(&mut app);
    crate::event_loop::background_pass(&mut app, Instant::now());
    let names: Vec<String> = (crate::ssh_conn::registry::list(&app).iter())
        .map(|v| v.entry.name.clone())
        .collect();
    assert!(names.contains(&"db-prod".to_string()), "{names:?}");
}

// ---- F2 Edit ----

/// F2 / AC-11 / SEC-S2-9: Edit opens S3 prefilled, the saved password shown as `saved`; a host
/// change empties the secret field with its note; Cancel (Discard) keeps the stored secret; a
/// Save with the new host and a new password deletes the old secret before the new one is set,
/// rewrites the entry and says `Saved web-prod`.
#[test]
fn f2_edit_prefills_a_host_change_drops_the_secret_on_save_and_cancel_keeps_it() {
    let mut w = World::with(Secrets::Kept);
    w.pass();
    w.menu(SshAction::Edit);
    w.until("the form", |w| ssh_form::is_open(&w.app));
    assert_eq!(
        w.form().mode,
        Mode::Edit {
            id: w.id,
            connected: false
        }
    );
    assert_eq!(w.form().dialog.text(HOST), Some("host.example"));
    assert_eq!(w.form().dialog.text(NAME), Some("web-prod"));
    let saved = w.app.t("ssh_conn.ph_saved").to_string();
    let pw = &w.form().dialog.fields[PASSWORD];
    assert_eq!(pw.saved_note, saved);
    let screen = w.screen().join("\n");
    assert!(screen.contains(&saved), "{screen}");

    w.set(HOST, "192.0.2.10");
    let dropped = w
        .app
        .tf("ssh_conn.note_secret_dropped", &[("secret", &"password")]);
    let notes: Vec<String> = (w.form().dialog.fields.iter())
        .flat_map(|f| f.messages.iter().map(|m| m.text.clone()))
        .collect();
    assert!(notes.contains(&dropped), "{notes:?}");
    w.focus(FormFocus::Button(BTN_CANCEL));
    w.key(KeyCode::Enter);
    let discard = (w.app.ssh.form.open.as_ref()).and_then(|f| f.discard.clone());
    if let Some(DialogWidget::Confirm(c)) = discard {
        let k = (c.buttons.iter().position(|b| b.contains("Discard"))).expect("Discard");
        let f = w.app.ssh.form.open.as_mut().unwrap();
        if let Some(DialogWidget::Confirm(d)) = f.discard.as_mut() {
            d.selected = k;
        }
        w.key(KeyCode::Enter);
    }
    w.pass();
    assert!(!ssh_form::is_open(&w.app), "Cancel closed the form");
    assert!(
        w.keyring.holds(&w.id, SecretKind::Password),
        "Cancel keeps it"
    );
    assert!(w.deletes().is_empty());

    w.menu(SshAction::Edit);
    w.until("the form", |w| ssh_form::is_open(&w.app));
    w.set(HOST, "192.0.2.10");
    w.focus(FormFocus::Field(PASSWORD));
    w.typed("new-example");
    w.save_form();
    w.passes(2);
    let calls: Vec<MemOp> = (w.keyring.calls().into_iter())
        .filter(|(_, id, k)| *id == w.id && *k == SecretKind::Password)
        .map(|(op, _, _)| op)
        .collect();
    let del = calls.iter().rposition(|op| *op == MemOp::Delete);
    let set = calls.iter().rposition(|op| *op == MemOp::Set);
    assert!(
        matches!((del, set), (Some(d), Some(s)) if d < s),
        "delete before set: {calls:?}"
    );
    let conn = (w.store().load().unwrap().get(&w.id))
        .and_then(|e| e.conn.clone().ok())
        .unwrap();
    assert_eq!(conn.host, "192.0.2.10");
    let row = w.app.explorer.conn(w.id).expect("the row").clone();
    assert_eq!(row.host, "192.0.2.10");
    assert!(w.notices().contains(&w.named(Note::Saved, "web-prod")));
}

/// F2 while connected: the form says the changes apply at the next connect.
#[test]
fn f2_edit_of_a_connected_entry_says_changes_apply_at_the_next_connect() {
    let mut w = World::new();
    w.connect();
    w.menu(SshAction::Edit);
    w.until("the form", |w| ssh_form::is_open(&w.app));
    assert!(matches!(
        w.form().mode,
        Mode::Edit {
            connected: true,
            ..
        }
    ));
    let note = w.app.t("ssh_conn.note_connected").to_string();
    let shown = format!("{:?}", w.form().dialog);
    assert!(shown.contains(&note), "{shown}");
}

// ---- F3 Test connection ----

/// F3 / AC-4: [Test connection] shows `Testing…`, then `✓ Connected as user to host.example.`;
/// the test's own master ends; nothing is saved, no place or tab opens.
#[test]
fn f3_test_connection_shows_testing_then_connected_and_saves_nothing() {
    let mut w = World::new();
    w.pass();
    let before = std::fs::read(w.store().path()).unwrap();
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Edit);
    w.until("the form", |w| ssh_form::is_open(&w.app));
    w.focus(FormFocus::Button(BTN_TEST));
    w.key(KeyCode::Enter);
    w.pass();
    let testing = w.app.t("ssh_conn.test_running").to_string();
    assert!(
        w.result().iter().any(|l| l.contains(&testing)),
        "{:?}",
        w.result()
    );
    w.rig.hold.store(false, Ordering::SeqCst);
    w.until("the test result", |w| {
        w.result().first().is_some_and(|l| l.starts_with('✓'))
    });
    assert_eq!(w.result()[0], "✓ Connected as user to host.example.");
    w.until("the test master's end", |w| w.rig.ended() == 1);
    assert_eq!(std::fs::read(w.store().path()).unwrap(), before);
    assert!(w.app.places.all().is_empty(), "no place");
    assert!(w.app.terminal.editor.is_empty(), "no tab");
    assert_eq!(w.state(), Some(ConnState::Idle));
}

/// F3 with an unknown host key: S4 opens over the form; Accept lets the test go on to ✓,
/// Cancel ends it with `✗ … host key not accepted`.
#[test]
fn f3_unknown_host_key_asks_over_the_form_accept_tests_cancel_says_not_accepted() {
    for accept in [true, false] {
        let mut w = World::new();
        w.pass();
        w.rig.hold.store(true, Ordering::SeqCst);
        w.menu(SshAction::Edit);
        w.until("the form", |w| ssh_form::is_open(&w.app));
        w.focus(FormFocus::Button(BTN_TEST));
        w.key(KeyCode::Enter);
        w.until("the master registered", |w| {
            !w.rig.attempts.lock().unwrap().is_empty()
        });
        let fingerprint = format!("SHA256:{}", "A".repeat(43));
        w.rig.ask(
            PromptClass::HostKey {
                key_type: "ED25519".into(),
                fingerprint,
            },
            "h",
        );
        w.until("S4", |w| matches!(w.ask(), Some(SshAsk::HostKey { .. })));
        assert!(ssh_form::is_open(&w.app), "the form stays under S4");
        if accept {
            w.choose(0);
            assert!(w.rig.has("confirm:h"));
            w.rig.hold.store(false, Ordering::SeqCst);
            w.until("✓", |w| {
                w.result().first().is_some_and(|l| l.starts_with('✓'))
            });
        } else {
            w.choose(1);
            assert!(w.rig.has("refuse:h"));
            (w.rig.waits.lock().unwrap()).push_back(Err(MasterExit::HostKeyFailed));
            w.until("✗", |w| {
                w.result().first().is_some_and(|l| l.starts_with('✗'))
            });
            let why = ssh_form::fail_text(w.app.lang(), &Fail::HostKeyUnknown);
            assert!(w.result()[0].contains(&why), "{:?}", w.result());
        }
    }
}

/// F3 with a locked keyring: Esc on the test's S9 ends the test without a result line (no
/// `✗ keyring locked`), and the saved row stays Idle.
#[test]
fn f3_esc_on_the_tests_secret_question_ends_it_without_a_result() {
    let mut w = World::with(Secrets::Kept);
    w.keyring.fail(MemOp::Get, Some(StoreError::Locked));
    w.pass();
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Edit);
    w.until("the form", |w| ssh_form::is_open(&w.app));
    w.focus(FormFocus::Button(BTN_TEST));
    w.key(KeyCode::Enter);
    w.until("the master registered", |w| {
        !w.rig.attempts.lock().unwrap().is_empty()
    });
    w.rig.ask(PromptClass::Password, "p");
    w.until("S9", |w| matches!(w.ask(), Some(SshAsk::Secret { .. })));
    w.key(KeyCode::Esc);
    w.until("the refusal", |w| w.rig.has("refuse:p"));
    w.until("the test master's end", |w| w.rig.ended() == 1);
    w.passes(3);
    assert!(ssh_form::is_open(&w.app), "the form stays");
    assert!(
        !w.result().iter().any(|l| l.starts_with('✗')),
        "{:?}",
        w.result()
    );
    assert_eq!(w.state(), Some(ConnState::Idle));
}

/// F3 with a locked keyring, at the registry: the test whose S9 the client cancelled ends
/// without a `TestDone` (the cancel already told the form), not as `keyring locked`.
#[test]
fn f3_a_cancelled_test_secret_question_sends_no_test_result() {
    use crate::ssh_conn::model::ConnEvent;
    use crate::ssh_conn::registry;
    let mut w = World::with(Secrets::Kept);
    w.keyring.fail(MemOp::Get, Some(StoreError::Locked));
    w.pass();
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Edit);
    w.until("the form", |w| ssh_form::is_open(&w.app));
    w.focus(FormFocus::Button(BTN_TEST));
    w.key(KeyCode::Enter);
    w.until("the master registered", |w| {
        !w.rig.attempts.lock().unwrap().is_empty()
    });
    w.rig.ask(PromptClass::Password, "p");
    w.until("S9", |w| matches!(w.ask(), Some(SshAsk::Secret { .. })));
    let Some(&SshAsk::Secret { id, attempt }) = w.ask() else {
        unreachable!()
    };
    registry::answer_secret(&mut w.app, id, attempt, None);
    // The test run holds the id's lock until it ended: a free lock means it is done.
    let mut events = Vec::new();
    let end = Instant::now() + WAIT;
    loop {
        registry::tick(&mut w.app, Instant::now());
        events.extend(registry::take_events(&mut w.app));
        if crate::ssh_conn::attempt::lock_id(&w.state, &id).is_ok_and(|l| l.is_some()) {
            break;
        }
        assert!(Instant::now() < end, "the test never ended");
        std::thread::sleep(Duration::from_millis(5));
    }
    registry::tick(&mut w.app, Instant::now());
    events.extend(registry::take_events(&mut w.app));
    let results: Vec<&ConnEvent> = (events.iter())
        .filter(|e| matches!(e, ConnEvent::TestDone { .. }))
        .collect();
    assert!(results.is_empty(), "{results:?}");
}

// ---- F11 notice after the S8 answers (D-SSH2-52) ----

/// F11: Save All and Discard of S8 end with `Disconnected from web-prod`, as a Disconnect with
/// nothing unsaved does (not the SSH workspace closed notice).
#[test]
fn s8_save_all_and_discard_end_with_disconnected_from_the_name() {
    for (button, written) in [(0, "a\nx\n"), (1, "a\n")] {
        let mut w = World::new();
        let place = w.connect();
        w.edit_a(place);
        w.menu(SshAction::Disconnect);
        assert!(matches!(w.ask(), Some(SshAsk::Disconnect { .. })));
        w.choose(button);
        w.until("the place closed", |w| w.app.places.ssh(place).is_none());
        w.until("idle", |w| w.state() == Some(ConnState::Idle));
        w.passes(2);
        assert_eq!(
            std::fs::read_to_string(w.folder.join("a.txt")).unwrap(),
            written
        );
        let said = w.named(Note::Disconnected, "web-prod");
        assert!(w.notices().contains(&said), "{:?}", w.notices());
        let closed = (w.app).tf("rleave.closed", &[("target", &"web-prod")]);
        assert!(!w.notices().contains(&closed), "{:?}", w.notices());
    }
}

/// Makes a folder and a file writable again when dropped (a test that made them read-only).
struct Writable(Vec<PathBuf>);

impl Drop for Writable {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
        }
    }
}

/// F11 / S8: a Save All whose server save is refused (the file and its folder read-only on the
/// server) disconnects nothing: the connection stays up, the place open, the document modified,
/// and no `Disconnected from web-prod`. A save refused at once tells its own failure; a save
/// that waited behind another job of that file (D-SSH2-52's waiting queue) tells
/// `rleave.not_saved` once it ended.
#[test]
fn s8_a_save_all_whose_server_save_fails_keeps_the_connection() {
    for waits in [false, true] {
        let mut w = World::new();
        let place = w.connect();
        w.edit_a(place);
        let file = w.folder.join("a.txt");
        let _writable = Writable(vec![w.folder.clone(), file.clone()]);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        std::fs::set_permissions(&w.folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        if waits {
            let at = vr_core::place::At::new(place, file.clone());
            crate::place_jobs::hold(&mut w.app, vec![at]);
        }
        w.menu(SshAction::Disconnect);
        assert!(matches!(w.ask(), Some(SshAsk::Disconnect { .. })));
        w.choose(0);
        let told = if waits {
            w.app.t("rleave.not_saved").to_string()
        } else {
            let name = file.display().to_string();
            let failed = w.notices().into_iter().find(|n| n.contains(&name));
            failed.expect("the save's failure told")
        };
        w.until("the refused save told", |w| w.notices().contains(&told));
        w.passes(3);
        check_still_up(&w, place, &file);
    }
}

/// The S8 Save All left everything up: the connection, its place, the unsaved edit.
fn check_still_up(w: &World, place: PlaceId, file: &Path) {
    assert_eq!(w.state(), Some(ConnState::Connected { place }));
    assert!(w.app.places.ssh(place).is_some(), "the place stays open");
    assert!(
        w.app.active_doc().is_some_and(|d| d.is_modified()),
        "the edit is still unsaved"
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), "a\n");
    let said = w.named(Note::Disconnected, "web-prod");
    assert!(!w.notices().contains(&said), "{:?}", w.notices());
}

// ---- F12 Remove ----

/// F12 / AC-11 / D-SSH2-51 on a disconnected entry: the connect saved its server's recovery
/// prefix with the entry; a Discard at the disconnect kept a recovery copy. S7 lists that copy;
/// Remove takes the entry out, deletes both secrets and that copy only (another server's copy
/// and a local copy stay), and says `Removed web-prod`.
#[test]
fn f12_remove_of_a_disconnected_entry_deletes_its_secrets_and_its_own_copies_only() {
    let mut w = World::with(Secrets::Kept);
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Connect);
    w.until("the master registered", |w| {
        !w.rig.attempts.lock().unwrap().is_empty()
    });
    w.rig.ask(PromptClass::Password, "p");
    w.until("the password given", |w| w.rig.has("secret:p=pw-example"));
    w.rig.hold.store(false, Ordering::SeqCst);
    w.until("connected", |w| w.place().is_some());
    w.pass();
    let place = w.place().unwrap();
    let prefix = w.app.places.ssh(place).unwrap().recovery_prefix();
    assert_eq!(w.saved_prefix().as_deref(), Some(prefix.as_str()));
    w.edit_a(place);
    w.menu(SshAction::Disconnect);
    w.choose(1);
    w.until("idle", |w| w.state() == Some(ConnState::Idle));
    crate::remote::wait_closed(&mut w.app);
    let own: Vec<PathBuf> = (std::fs::read_dir(&w.recovery).unwrap().flatten())
        .map(|e| e.path())
        .collect();
    assert_eq!(own.len(), 1, "Discard kept one copy: {own:?}");
    assert!(own[0].to_string_lossy().contains(&prefix), "{own:?}");
    let other = w.copy("ssh-host.example-0123456789abcdef", "b.txt");
    let local = (w.recovery).join("20261214T000000Z-project-a+notes.txt");
    std::fs::write(&local, "x\n").unwrap();

    w.menu(SshAction::Remove);
    let message = w.message();
    assert!(message.contains("1 recovery copy"), "{message}");
    assert!(message.contains("a.txt"), "{message}");
    assert_eq!(w.buttons()[0], w.app.t("ssh_conn.rm_button"));
    w.choose(0);
    w.until("removed", |w| w.state().is_none());
    w.until("the secrets' delete", |w| w.deletes().len() == 2);
    assert!(w.deletes().contains(&SecretKind::Password));
    assert!(w.deletes().contains(&SecretKind::Passphrase));
    assert!(!w.keyring.holds(&w.id, SecretKind::Password));
    assert!(w.store().load().unwrap().get(&w.id).is_none());
    assert!(w.saved_prefix().is_none());
    let text = std::fs::read_to_string(w.store().path()).unwrap();
    assert!(
        !text.contains(&prefix),
        "the prefix left with the entry: {text}"
    );
    assert!(!own[0].exists(), "its own copy deleted");
    assert!(other.exists(), "another server's copy kept");
    assert!(local.exists(), "a local copy kept");
    assert!(w.notices().contains(&w.named(Note::Removed, "web-prod")));
    assert!(!w.rows().contains(&"web-prod".to_string()));
}

/// SEC-S2-10 / D-SSH2-51: a saved prefix never deletes another entry's copies. Another saved
/// entry with the same prefix (the same server), no prefix saved, or a prefix of another shape
/// (a wrong text, a number) in the file: S7 says the copies are kept, and Remove keeps them;
/// the file and the entry still load.
#[test]
fn f12_copies_another_entry_may_own_or_no_valid_prefix_names_are_kept() {
    for case in ["shared", "none", "bad", "number"] {
        let mut w = World::new();
        let prefix = crate::recovery::place_prefix("host.example", &[7; 16]);
        let copy = w.copy(&prefix, "a.txt");
        match case {
            "shared" => {
                w.store().set_recovery_prefix(w.id, &prefix).unwrap();
                let d = Draft {
                    name: "db-prod".into(),
                    host: "host.example".into(),
                    port: "22".into(),
                    ..Draft::default()
                };
                let db = w.store().save(None, &d, Path::new("/home/user")).unwrap();
                w.store().set_recovery_prefix(db.conn.id, &prefix).unwrap();
            }
            "bad" | "number" => {
                let file = w.store().path().to_path_buf();
                let mut text = std::fs::read_to_string(&file).unwrap();
                let value = if case == "bad" { "\"ssh-\"" } else { "5" };
                text.push_str(&format!("\n[recovery]\n\"{}\" = {value}\n", w.id));
                std::fs::write(&file, text).unwrap();
                assert!(w.store().load().is_ok(), "{case}: the file loads");
                assert!(w.saved_prefix().is_none(), "{case}: reads as no prefix");
            }
            _ => {}
        }
        w.passes(2);
        let kept = w.app.tf("ssh_conn.rm_unmatched", &[("name", &"web-prod")]);
        w.menu(SshAction::Remove);
        assert!(w.message().contains(&kept), "{case}: {}", w.message());
        assert!(!w.message().contains("recovery copy"), "{case}");
        w.choose(0);
        w.until("removed", |w| w.state().is_none());
        assert!(copy.exists(), "{case}: kept, as S7 said");
    }
}

/// SEC-S2-10 / S7: an entry connected in another vr-ide window (that window holds its
/// connection lock) is not up here, but its place there may use the copies: S7 says they are
/// kept and Remove keeps them. A lock taken after S7 listed them (the other window connected
/// meanwhile) keeps them too.
#[test]
fn f12_copies_of_an_entry_up_in_another_window_are_kept() {
    for taken in ["before S7", "after S7"] {
        let mut w = World::new();
        let prefix = crate::recovery::place_prefix("host.example", &[7; 16]);
        let copy = w.copy(&prefix, "a.txt");
        w.store().set_recovery_prefix(w.id, &prefix).unwrap();
        w.passes(2);
        let mut other_window = None;
        let mut lock = |w: &World| {
            let held = attempt::lock_id(&w.state, &w.id).unwrap();
            other_window = Some(held.expect("the lock is free"));
        };
        if taken == "before S7" {
            lock(&w);
        }
        w.menu(SshAction::Remove);
        let kept = w.app.tf("ssh_conn.rm_unmatched", &[("name", &"web-prod")]);
        if taken == "before S7" {
            assert!(w.message().contains(&kept), "{taken}: {}", w.message());
            assert!(!w.message().contains("recovery copy"), "{taken}");
        } else {
            assert!(w.message().contains("1 recovery copy"), "{}", w.message());
            lock(&w);
        }
        w.choose(0);
        w.until("removed", |w| w.state().is_none());
        assert!(copy.exists(), "{taken}: kept while another window holds it");
        if taken == "after S7" {
            assert!(w.notices().contains(&kept), "{:?}", w.notices());
        }
        drop(other_window);
    }
}

/// F12 while connected: Remove ends the connection and its place's clean-up deletes the
/// place's recovery copies; the entry and its secrets go.
#[test]
fn f12_remove_of_a_connected_entry_ends_it_and_deletes_its_copies() {
    let mut w = World::new();
    let place = w.connect();
    let prefix = w.app.places.ssh(place).unwrap().recovery_prefix();
    let copy = w.copy(&prefix, "a.txt");
    w.remove();
    assert!(w.app.places.ssh(place).is_none());
    assert!(w.store().load().unwrap().get(&w.id).is_none());
    assert!(!copy.exists(), "the place's copy deleted");
    w.until("the secrets' delete", |w| w.deletes().len() == 2);
    assert!(w.notices().contains(&w.named(Note::Removed, "web-prod")));
}

/// S7 of a disconnected entry whose copies are kept fits 80×24 in Vietnamese: the whole kept
/// line shows and nothing scrolls.
#[test]
fn s7_kept_copies_line_fits_80x24_in_vietnamese() {
    let mut w = World::with(Secrets::Kept);
    w.app.settings.language = Lang::Vi;
    w.copy("ssh-host.example-0123456789abcdef", "a.txt");
    w.pass();
    w.menu(SshAction::Remove);
    let kept = w.app.tf("ssh_conn.rm_unmatched", &[("name", &"web-prod")]);
    assert!(w.message().contains(&kept));
    // Only the dialog is read: what the welcome draws right of its border is not part of it.
    let dialog: Vec<String> = w
        .screen()
        .into_iter()
        .map(|row| match row.rmatch_indices('│').next() {
            Some((i, _)) if row.matches('│').count() >= 2 => {
                row[..i + '│'.len_utf8()].to_string()
            }
            _ => row,
        })
        .collect();
    let screen = dialog.concat();
    assert!(!screen.contains("↑↓"), "scrolls");
    let squeezed: String = (screen.split_whitespace())
        .flat_map(|w| w.chars().filter(|c| *c != '│'))
        .collect();
    let all: String = kept.split_whitespace().collect();
    let tail: String = (all
        .chars()
        .rev()
        .take(20)
        .collect::<Vec<_>>()
        .into_iter()
        .rev())
    .collect();
    assert!(
        squeezed.contains(&tail),
        "{tail} not shown:\n{}",
        w.screen().join("\n")
    );
}

/// A store file without `[recovery]` loads every entry; a prefix survives an Edit of the entry
/// and is never written for an id the file lacks or in another shape.
#[test]
fn a_store_file_without_prefixes_loads_and_a_prefix_survives_an_edit() {
    let w = World::new();
    let text = std::fs::read_to_string(w.store().path()).unwrap();
    assert!(
        !text.contains("[recovery]"),
        "an entry without a prefix: {text}"
    );
    assert_eq!(w.store().load().unwrap().entries.len(), 1);
    let prefix = crate::recovery::place_prefix("host.example", &[9; 16]);
    w.store().set_recovery_prefix(w.id, &prefix).unwrap();
    let d = Draft {
        name: "web-prod".into(),
        host: "192.0.2.10".into(),
        port: "22".into(),
        ..Draft::default()
    };
    (w.store().save(Some(w.id), &d, Path::new("/home/user"))).unwrap();
    assert_eq!(w.saved_prefix(), Some(prefix.clone()));
    let gone = ConnId([1; 16]);
    assert!(w.store().set_recovery_prefix(gone, &prefix).is_err());
    assert!(w.store().set_recovery_prefix(w.id, "ssh-").is_err());
    assert_eq!(w.store().recovery_prefixes(), [(w.id, prefix)]);
}

// ---- F14 Secret stores ----

/// F14 / AC-3: a password the keyring does not hold (a new run) is asked once by S9 for a
/// user-started connect; the answer reaches the master and the connection comes up.
#[test]
fn f14_a_secret_the_keyring_lacks_is_asked_once_and_reaches_the_master() {
    let mut w = World::with(Secrets::Gone);
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Connect);
    w.until("the master registered", |w| {
        !w.rig.attempts.lock().unwrap().is_empty()
    });
    w.rig.ask(PromptClass::Password, "p");
    w.until("S9", |w| matches!(w.ask(), Some(SshAsk::Secret { .. })));
    w.typed("typed-example");
    w.key(KeyCode::Enter);
    w.until("the answer", |w| w.rig.has("secret:p=typed-example"));
    w.rig.hold.store(false, Ordering::SeqCst);
    w.until("connected", |w| w.place().is_some());
    let gets = (w.keyring.calls().iter())
        .filter(|(op, _, _)| *op == MemOp::Get)
        .count();
    assert_eq!(gets, 1, "the keyring read once");
}

/// F14: a locked keyring on a user-started connect asks S9 with the locked text; Esc leaves the
/// row at `! keyring locked · Retry`.
#[test]
fn f14_a_locked_keyring_asks_and_esc_shows_keyring_locked() {
    let mut w = World::with(Secrets::Kept);
    w.keyring.fail(MemOp::Get, Some(StoreError::Locked));
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Connect);
    w.until("the master registered", |w| {
        !w.rig.attempts.lock().unwrap().is_empty()
    });
    w.rig.ask(PromptClass::Password, "p");
    w.until("S9", |w| matches!(w.ask(), Some(SshAsk::Secret { .. })));
    let locked = w.app.tf("ssh_conn.ask_locked", &[("secret", &"password")]);
    let shown = format!("{:?}", w.app.dialog.as_ref().map(|d| &d.widget));
    assert!(shown.contains(&locked), "{shown}");
    w.key(KeyCode::Esc);
    w.until("the attempt ended", |w| {
        !crate::ssh_conn::registry::list(&w.app)[0].busy()
    });
    w.passes(3);
    assert!(
        matches!(
            w.state(),
            Some(ConnState::Failed {
                fail: Fail::KeyringLocked,
                ..
            })
        ),
        "{:?}",
        w.state()
    );
    let line = w.status_line();
    let locked = w.app.t("ssh_conn.row_keyring_locked").to_string();
    assert!(line.starts_with(&locked), "{line}");
    let screen = w.screen().join("\n");
    assert!(screen.contains(&line), "{line} not in\n{screen}");
}

/// F14: a Stop while S9 asks because the keyring is locked ends as Idle, not as a failure.
#[test]
fn f14_a_stop_while_the_locked_keyring_asks_ends_as_idle() {
    let mut w = World::with(Secrets::Kept);
    w.keyring.fail(MemOp::Get, Some(StoreError::Locked));
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Connect);
    w.until("the master registered", |w| {
        !w.rig.attempts.lock().unwrap().is_empty()
    });
    w.rig.ask(PromptClass::Password, "p");
    w.until("S9", |w| matches!(w.ask(), Some(SshAsk::Secret { .. })));
    crate::ssh_conn::registry::stop(&mut w.app, w.id);
    w.until("the attempt ended", |w| {
        !crate::ssh_conn::registry::list(&w.app)[0].busy()
    });
    w.passes(3);
    assert_eq!(w.state(), Some(ConnState::Idle));
}

// ---- F15 Store and binding errors ----

/// F15 / S1-k: a store file refused at load shows one row `! connection list not read` (its
/// short form `! list not read` in a narrow sidebar) and its Details; Add is off; the file is
/// left as it is.
#[test]
fn f15_a_refused_store_shows_one_row_its_details_and_add_is_off() {
    let mut w = World::new();
    let file = w.store().path().to_path_buf();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    w.passes(2);
    assert!(w.rows().is_empty(), "no connection row");
    let row = w.app.t("ssh_conn.store_err_row").to_string();
    let short = w.app.t("ssh_conn.store_err_short").to_string();
    let screen = w.screen().join("\n");
    assert!(screen.contains(&row) || screen.contains(&short), "{screen}");
    (w.app.explorer.ssh_requests).push(SshRequest::StoreDetails(Refused::WritableByOthers));
    w.pass();
    let body = store_refused_text(w.app.lang(), Refused::WritableByOthers).1;
    assert!(w.notices().contains(&body));
    w.app.explorer.ssh_requests.push(SshRequest::Add);
    w.passes(2);
    assert!(!ssh_form::is_open(&w.app), "Add is off");
    let off = w.app.t("ssh_conn.row_store_refused_add").to_string();
    assert!(w.notices().contains(&off));
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o666, "the file is left as it is");
}

/// F15 / S1-j: an entry that fails validation at load shows `! invalid entry · Edit`; Edit opens
/// the form with the entry's fields as loaded.
#[test]
fn f15_an_invalid_entry_shows_its_row_and_opens_in_the_form() {
    let mut w = World::new();
    let file = w.store().path().to_path_buf();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("port = 22", "port = 0")).unwrap();
    w.passes(2);
    let row = w.app.explorer.conn(w.id).expect("its row").clone();
    assert_eq!(
        row.state,
        ConnState::Failed {
            fail: Fail::InvalidEntry,
            details: None
        }
    );
    let invalid = w.app.t("ssh_conn.row_invalid").to_string();
    let screen = w.screen().join("\n");
    assert!(screen.contains(&invalid), "{screen}");
    w.menu(SshAction::Edit);
    w.until("the form", |w| ssh_form::is_open(&w.app));
    assert_eq!(w.form().dialog.text(ssh_form::PORT), Some("0"));
    assert_eq!(w.form().dialog.text(HOST), Some("host.example"));
}

/// F15 / SEC-S2-9: a stored password whose binding does not match the entry is deleted at the
/// connect, never given to ssh; S9 asks once; Esc leaves the row at
/// `! saved password does not match · Edit`.
#[test]
fn f15_a_secret_bound_to_another_entry_is_deleted_and_the_row_says_so() {
    let mut w = World::with(Secrets::Gone);
    let entry = (crate::ssh_conn::registry::list(&w.app)[0].entry).clone();
    let other = SavedConnection {
        host: "192.0.2.10".into(),
        ..entry
    };
    let stale = StoredSecret {
        binding: binding(&other, SecretKind::Password),
        secret: Secret::new(b"pw-example".to_vec()),
    };
    w.keyring.set(&w.id, SecretKind::Password, &stale).unwrap();
    w.rig.hold.store(true, Ordering::SeqCst);
    w.menu(SshAction::Connect);
    w.until("the master registered", |w| {
        !w.rig.attempts.lock().unwrap().is_empty()
    });
    w.rig.ask(PromptClass::Password, "p");
    w.until("S9", |w| matches!(w.ask(), Some(SshAsk::Secret { .. })));
    assert_eq!(
        w.deletes(),
        [SecretKind::Password],
        "the stale secret deleted"
    );
    assert!(!w.keyring.holds(&w.id, SecretKind::Password));
    assert!(!w.rig.has("secret:p=pw-example"), "never given to ssh");
    w.key(KeyCode::Esc);
    w.until("the attempt ended", |w| {
        !crate::ssh_conn::registry::list(&w.app)[0].busy()
    });
    w.passes(3);
    assert_eq!(
        w.state(),
        Some(ConnState::Failed {
            fail: Fail::SecretMismatch(SecretKind::Password),
            details: None
        })
    );
    let line = w.status_line();
    let password = w.app.t("ssh_conn.row_secret_password").to_string();
    let long = (w.app).tf("ssh_conn.row_mismatch", &[("secret", &password)]);
    let short = w.app.t("ssh_conn.row_mismatch_short").to_string();
    assert!(
        line.starts_with(&long) || line.starts_with(&short),
        "{line}"
    );
    let screen = w.screen().join("\n");
    assert!(screen.contains(&line), "{line} not in\n{screen}");
}
