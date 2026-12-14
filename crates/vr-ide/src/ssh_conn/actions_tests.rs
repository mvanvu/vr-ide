//! The actions owner on a fake attempt backend whose plan waits until the test lets it go, an
//! in-memory keyring and a real store file in a private state folder.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_core::motion;
use vr_remote::error::{ConnectError, Step};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::master::{MasterError, MasterSpec};
use vr_remote::testkit::{self, ServerHandle};

use super::*;
use crate::commands::dialog::DialogAction;
use crate::commands::explorer_ssh::{SshRequest, SshRowKind, store_refused_text};
use crate::commands::ssh_dialogs::{self, Note, SshAsk};
use crate::commands::ssh_form::{self, FormRequest};
use crate::remote::connect::{Link, PlanRequest};
use crate::ssh_conn::attempt::{Backend, MasterHandle, Questions};
use crate::ssh_conn::model::{AskWhy, ConnEvent, Fail, Secret, SecretKind, StoreKind};
use crate::ssh_conn::secret_store::MemoryStore;
use crate::ssh_conn::store::{AuthChoice, Store};
use crate::ssh_conn::{lifecycle, registry};
use crate::ui::dialog::{DialogWidget, FormFocus, Outcome, Tone};

const FP: &str = "SHA256:abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ";

/// The attempt backend: `plan` counts, waits while `hold` is set, then fails.
struct Fake {
    plans: AtomicUsize,
    hold: AtomicBool,
}

impl Backend for Fake {
    fn askpass_exe(&self) -> io::Result<PathBuf> {
        Ok(PathBuf::from("/usr/bin/vr-ide"))
    }

    fn plan(&self, _req: &PlanRequest) -> Result<Link, ConnectError> {
        self.plans.fetch_add(1, Ordering::SeqCst);
        let end = Instant::now() + Duration::from_secs(10);
        while self.hold.load(Ordering::SeqCst) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(ConnectError::Cancelled)
    }

    fn questions(&self, _cm_dir: &Path) -> io::Result<Box<dyn Questions>> {
        Err(io::Error::other("the plan fails first"))
    }

    fn spawn_master(
        &self,
        _link: &Link,
        _spec: &MasterSpec,
        _cancel: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        Err(MasterError::NoSsh)
    }

    fn start_helper(
        &self,
        _link: &Link,
        _opts: ConnectOptions,
        _steps: Sender<Step>,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        Err(ConnectError::Cancelled)
    }

    fn open_root(&self, _remote: &Remote, _folder: &Path) -> Result<PathBuf, String> {
        Err("no root".into())
    }
}

struct W {
    app: App,
    keyring: Arc<MemoryStore>,
    fake: Arc<Fake>,
    state: PathBuf,
    /// The in-process servers of [`W::server_place`]; they end after the window closed.
    servers: Vec<Server>,
    _dir: tempfile::TempDir,
}

/// An SSH place on an in-process server ([`W::server_place`]).
struct Server {
    place: PlaceId,
    handle: ServerHandle,
    /// The server folder on the "server" side.
    folder: PathBuf,
    _install: tempfile::TempDir,
}

impl Drop for W {
    fn drop(&mut self) {
        self.fake.hold.store(false, Ordering::SeqCst);
        if !self.servers.is_empty() {
            crate::remote::shutdown(&mut self.app);
        }
    }
}

impl W {
    fn new() -> W {
        let dir = tempfile::Builder::new().prefix("a-").tempdir().unwrap();
        let state = dir.path().join("state");
        crate::session::create_private_dir_for_tests(&state);
        let mut app = crate::app_tests::empty_app();
        app.state_dir = Some(state.clone());
        let keyring = Arc::new(MemoryStore::new(StoreKind::SecretService));
        let fake = Arc::new(Fake {
            plans: AtomicUsize::new(0),
            hold: AtomicBool::new(true),
        });
        app.ssh.registry.set_backend(fake.clone());
        app.ssh.registry.set_secret_store(keyring.clone());
        W {
            app,
            keyring,
            fake,
            state,
            servers: Vec::new(),
            _dir: dir,
        }
    }

    fn store(&self) -> Store {
        Store::new(&self.state)
    }

    /// Saves an entry in the store file only.
    fn save(&self, name: &str) -> ConnId {
        let d = Draft {
            name: name.into(),
            host: "host.example".into(),
            port: "22".into(),
            user: "user".into(),
            auth: AuthChoice::Default,
            ..Draft::default()
        };
        self.store()
            .save(None, &d, Path::new("/home/user"))
            .unwrap()
            .conn
            .id
    }

    /// Saves an entry and reads the store as the window's start does.
    fn add(&mut self, name: &str) -> ConnId {
        let id = self.save(name);
        crate::session::load_saved_connections(&mut self.app);
        id
    }

    fn tick_at(&mut self, now: Instant) {
        crate::ssh_conn::tick(&mut self.app, now);
    }

    fn tick(&mut self) {
        self.tick_at(Instant::now());
    }

    fn until(&mut self, what: &str, done: impl Fn(&W) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            self.tick();
            if done(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn state_of(&self, id: ConnId) -> Option<ConnState> {
        let list = registry::list(&self.app);
        list.iter()
            .find(|v| v.entry.id == id)
            .map(|v| v.state.clone())
    }

    fn set_state(&mut self, id: ConnId, state: ConnState) {
        self.app.ssh.registry.get_mut(&id).expect("a view").state = state;
    }

    fn busy(&self, id: ConnId) -> bool {
        registry::list(&self.app)
            .iter()
            .any(|v| v.entry.id == id && v.busy())
    }

    fn entry(&self, id: ConnId) -> SavedConnection {
        let list = registry::list(&self.app);
        list.iter()
            .find(|v| v.entry.id == id)
            .unwrap()
            .entry
            .clone()
    }

    fn ask(&self) -> Option<&SshAsk> {
        match self.app.dialog.as_ref().map(|d| &d.action) {
            Some(DialogAction::Ssh(a)) => Some(a),
            _ => None,
        }
    }

    fn last_notice(&self) -> String {
        self.app
            .notices
            .iter()
            .last()
            .map(|n| n.text.clone())
            .unwrap_or_default()
    }

    fn note(&self, note: Note, id: ConnId) -> String {
        ssh_dialogs::note_text(self.app.lang(), &note, &self.entry(id)).1
    }

    /// Answers the open dialog with button `n`, as the dialog keys do.
    fn choose(&mut self, n: usize) {
        let d = self.app.dialog.take().expect("a dialog");
        crate::commands::dialog::answer(&mut self.app, d, Outcome::Chosen(n));
    }

    fn press(&mut self, code: KeyCode) {
        self.app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn form(&self) -> &ssh_form::Form {
        self.app.ssh.form.open.as_ref().expect("an open form")
    }

    fn testing(&self) -> bool {
        format!("{:?}", self.form()).contains("testing: true")
    }

    /// Opens the Edit form of `id` and presses Test.
    fn test_from_form(&mut self, id: ConnId) -> u64 {
        run(&mut self.app, SshAction::Edit, id);
        self.tick();
        let f = self.app.ssh.form.open.as_mut().expect("the form opened");
        f.dialog.set_focus(FormFocus::Button(ssh_form::BTN_TEST));
        self.press(KeyCode::Enter);
        self.tick();
        assert!(self.testing(), "the test runs");
        self.form().id
    }

    fn event(&mut self, e: ConnEvent) {
        self.app.ssh.registry.events.push(e);
    }

    fn host_key(&mut self, id: ConnId, attempt: u64) {
        self.event(ConnEvent::AskHostKey {
            id,
            attempt,
            key_type: "ED25519".into(),
            fingerprint: FP.into(),
        });
    }

    /// An SSH place `target` on an in-process server whose folder `project-a` holds `a.txt`,
    /// with `a.txt` open in it and edited (unsaved); the place's index in `servers`.
    fn server_place(&mut self, target: &str) -> usize {
        let base = self._dir.path().canonicalize().unwrap().join(target);
        let local = base.join("project-a");
        let prefix = base.join("srv");
        let folder = prefix.join(local.strip_prefix("/").unwrap());
        std::fs::create_dir_all(&local).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        let install = tempfile::tempdir().unwrap();
        let (r, handle) = testkit::remote_at(install.path(), &prefix);
        let rfs = RemoteFs::new(r.clone());
        assert_eq!(rfs.open_root(&local).unwrap(), local);
        let place = crate::app_tests::ssh_place(&mut self.app, target, r, rfs, vec![local.clone()]);
        let opened = crate::place_jobs::open_at(&mut self.app, place, local.join("a.txt"), false);
        assert!(!matches!(opened, Some(Err(_))), "{opened:?}");
        self.settle("the open", |w| crate::place_jobs::pending(&w.app) == 0);
        let doc = self.app.active_doc_mut().unwrap();
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("x\n");
        assert_eq!(self.app.views[self.app.active].place, place);
        self.servers.push(Server {
            place,
            handle,
            folder,
            _install: install,
        });
        self.servers.len() - 1
    }

    /// Runs the window's whole pass (place jobs included) until `done`.
    fn settle(&mut self, what: &str, done: impl Fn(&W) -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            self.app.tick(Instant::now());
            self.app.drain_ws_job();
            if done(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn stored(&self, id: ConnId) -> bool {
        self.store().load().unwrap().get(&id).is_some()
    }

    fn rows_of(&self, id: ConnId) -> usize {
        let rows = &self.app.explorer.rows;
        rows.iter()
            .filter(|r| r.ssh == Some(SshRowKind::Connection(id)))
            .count()
    }

    fn message(&self) -> String {
        match self.app.dialog.as_ref().map(|d| &d.widget) {
            Some(DialogWidget::Confirm(c)) => c.message.clone(),
            other => panic!("no confirm dialog: {other:?}"),
        }
    }
}

// ---- every action reaches its handler ----

#[test]
fn add_opens_the_add_form() {
    let mut w = W::new();
    run(&mut w.app, SshAction::Add, ConnId([0; 16]));
    w.tick();
    assert_eq!(w.form().mode, Mode::Add);
}

#[test]
fn connect_starts_a_user_attempt() {
    let mut w = W::new();
    let a = w.add("web-prod");
    run(&mut w.app, SshAction::Connect, a);
    assert!(w.busy(a));
    w.until("the plan", |w| w.fake.plans.load(Ordering::SeqCst) == 1);
}

#[test]
fn retry_connects_a_failed_connection_again() {
    let mut w = W::new();
    let a = w.add("web-prod");
    w.set_state(
        a,
        ConnState::Failed {
            fail: Fail::Offline,
            details: None,
        },
    );
    run(&mut w.app, SshAction::Retry, a);
    assert!(w.busy(a));
}

#[test]
fn stop_ends_the_attempt_as_idle() {
    let mut w = W::new();
    let a = w.add("web-prod");
    run(&mut w.app, SshAction::Connect, a);
    assert!(w.busy(a), "connecting");
    run(&mut w.app, SshAction::Stop, a);
    w.fake.hold.store(false, Ordering::SeqCst);
    w.until("idle", |w| !w.busy(a));
    assert_eq!(w.state_of(a), Some(ConnState::Idle));
}

#[test]
fn disconnect_of_a_connecting_entry_stops_it() {
    let mut w = W::new();
    let a = w.add("web-prod");
    run(&mut w.app, SshAction::Connect, a);
    assert!(w.busy(a), "connecting");
    run(&mut w.app, SshAction::Disconnect, a);
    w.fake.hold.store(false, Ordering::SeqCst);
    w.until("idle", |w| !w.busy(a));
    assert_eq!(w.state_of(a), Some(ConnState::Idle));
}

#[test]
fn new_terminal_of_an_idle_entry_says_not_connected() {
    let mut w = W::new();
    let a = w.add("web-prod");
    run(&mut w.app, SshAction::NewTerminal, a);
    w.tick();
    assert_eq!(w.last_notice(), w.note(Note::NotConnected, a));
}

#[test]
fn edit_opens_the_form_of_the_entry() {
    let mut w = W::new();
    let a = w.add("web-prod");
    run(&mut w.app, SshAction::Edit, a);
    w.tick();
    assert_eq!(
        w.form().mode,
        Mode::Edit {
            id: a,
            connected: false
        }
    );
}

#[test]
fn details_opens_s5_of_the_failure() {
    let mut w = W::new();
    let a = w.add("web-prod");
    w.set_state(
        a,
        ConnState::Failed {
            fail: Fail::Offline,
            details: None,
        },
    );
    run(&mut w.app, SshAction::Details, a);
    assert!(matches!(w.ask(), Some(SshAsk::Details { id, .. }) if *id == a));
}

#[test]
fn remove_asks_then_removes_the_entry_and_tells_it_by_name() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let entry = w.entry(a);
    run(&mut w.app, SshAction::Remove, a);
    assert!(matches!(w.ask(), Some(SshAsk::Remove { id, .. }) if *id == a));
    w.choose(0);
    w.tick();
    w.tick();
    let list = w.store().load().unwrap();
    assert!(list.entries.is_empty());
    let removed = ssh_dialogs::note_text(w.app.lang(), &Note::Removed, &entry).1;
    assert_eq!(w.last_notice(), removed);
    assert!(w.app.explorer.conn(a).is_none());
}

// ---- events, questions and SEC-S2-17 / SEC-S2-23 ----

#[test]
fn no_keyring_call_and_no_ssh_until_the_first_connect_then_pending_deletes_are_retried() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let old = ConnId([9; 16]);
    w.store().remove(old, true).unwrap();
    w.keyring.put_raw(&old, SecretKind::Password, b"x");
    for _ in 0..20 {
        w.tick();
    }
    lifecycle::wait_first_pass(&mut w.app);
    w.tick();
    assert!(w.keyring.calls().is_empty(), "{:?}", w.keyring.calls());
    assert_eq!(w.fake.plans.load(Ordering::SeqCst), 0);
    assert!(w.keyring.holds(&old, SecretKind::Password));
    assert!(w.app.explorer.conn(a).is_some(), "the row shows");

    run(&mut w.app, SshAction::Connect, a);
    lifecycle::wait_pending_deletes(&mut w.app);
    assert!(!w.keyring.holds(&old, SecretKind::Password));
    assert!(w.store().load().unwrap().pending_delete.is_empty());
}

#[test]
fn a_host_key_question_of_an_attempt_the_user_did_not_start_opens_no_dialog() {
    let mut w = W::new();
    let a = w.add("web-prod");
    w.host_key(a, 1);
    w.tick();
    assert!(w.app.dialog.is_none());
    assert!(!ssh_dialogs::is_asking(&w.app, a));
    assert!(
        ssh_dialogs::take_answers(&mut w.app).is_empty(),
        "the refusal went on"
    );
    run(&mut w.app, SshAction::Connect, a);
    w.host_key(a, 2);
    w.tick();
    assert!(
        matches!(w.ask(), Some(SshAsk::HostKey { id, .. }) if *id == a),
        "user-started: asked"
    );
}

#[test]
fn a_question_while_another_dialog_is_open_waits_and_opens_after() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let b = w.add("db-prod");
    w.set_state(
        b,
        ConnState::Failed {
            fail: Fail::Offline,
            details: None,
        },
    );
    run(&mut w.app, SshAction::Details, b);
    run(&mut w.app, SshAction::Connect, a);
    w.host_key(a, 1);
    w.tick();
    assert!(matches!(w.ask(), Some(SshAsk::Details { id, .. }) if *id == b));
    assert!(ssh_dialogs::is_asking(&w.app, a), "held, not dropped");
    w.app.dialog = None;
    crate::commands::dialog::tick(&mut w.app, Instant::now());
    assert!(matches!(w.ask(), Some(SshAsk::HostKey { id, .. }) if *id == a));
}

#[test]
fn a_question_whose_attempt_ended_is_withdrawn() {
    let mut w = W::new();
    let a = w.add("web-prod");
    run(&mut w.app, SshAction::Connect, a);
    w.host_key(a, 1);
    w.tick();
    assert!(matches!(w.ask(), Some(SshAsk::HostKey { .. })));
    w.fake.hold.store(false, Ordering::SeqCst);
    w.until("the attempt ended", |w| !w.busy(a));
    w.tick();
    assert!(w.app.dialog.is_none());
    assert!(!ssh_dialogs::is_asking(&w.app, a));
}

#[test]
fn a_failure_is_told_once_per_state() {
    let mut w = W::new();
    let a = w.add("web-prod");
    w.tick();
    w.set_state(
        a,
        ConnState::Failed {
            fail: Fail::KeyringLocked,
            details: None,
        },
    );
    w.event(ConnEvent::State(a));
    w.event(ConnEvent::State(a));
    w.tick();
    let text = w.note(Note::KeyringLocked, a);
    assert_eq!(w.app.notices.iter().filter(|n| n.text == text).count(), 1);
}

/// D-SSH2-82: an SSHFP mismatch (an automatic reconnect included) is told as a warning, like a
/// changed key, once per state.
#[test]
fn an_sshfp_mismatch_is_told_once_as_a_warning() {
    let mut w = W::new();
    let a = w.add("web-prod");
    w.tick();
    w.set_state(
        a,
        ConnState::Failed {
            fail: Fail::HostKeyDnsMismatch,
            details: None,
        },
    );
    w.event(ConnEvent::State(a));
    w.event(ConnEvent::State(a));
    w.tick();
    let text = w.note(Note::HostKeyDnsMismatch, a);
    let told: Vec<_> = w.app.notices.iter().filter(|n| n.text == text).collect();
    assert_eq!(told.len(), 1, "{:?}", w.app.notices);
    assert_eq!(told[0].level, crate::app::NoticeLevel::Warning);
}

// ---- store, rows, form ----

#[test]
fn a_refused_store_shows_its_reason_no_rows_and_refuses_add() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = W::new();
    w.save("web-prod");
    let file = w.store().path().to_path_buf();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    w.tick();
    let view = w.app.explorer.ssh.clone().expect("the section");
    assert_eq!(view.store_refused, Some(Refused::WritableByOthers));
    assert!(view.conns.is_empty());
    w.app
        .explorer
        .ssh_requests
        .push(SshRequest::StoreDetails(Refused::WritableByOthers));
    w.tick();
    let body = store_refused_text(w.app.lang(), Refused::WritableByOthers).1;
    assert_eq!(w.last_notice(), body);
    w.app.explorer.ssh_requests.push(SshRequest::Add);
    w.tick();
    assert!(w.app.ssh.form.open.is_none());
    assert_eq!(w.last_notice(), w.app.t("ssh_conn.row_store_refused_add"));
}

#[test]
fn an_invalid_entry_shows_failed_and_opens_in_the_form() {
    let mut w = W::new();
    let a = w.save("web-prod");
    let file = w.store().path().to_path_buf();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("port = 22", "port = 0")).unwrap();
    w.tick();
    let row = w.app.explorer.conn(a).expect("a row").clone();
    assert_eq!(row.name, "web-prod");
    assert_eq!(
        row.state,
        ConnState::Failed {
            fail: Fail::InvalidEntry,
            details: None
        }
    );
    run(&mut w.app, SshAction::Edit, a);
    w.tick();
    assert_eq!(
        w.form().mode,
        Mode::Edit {
            id: a,
            connected: false
        }
    );
}

#[test]
fn the_rows_follow_a_store_written_by_another_window() {
    let mut w = W::new();
    w.add("web-prod");
    let t0 = Instant::now();
    w.tick_at(t0);
    let b = w.save("db-prod");
    w.tick_at(t0 + Duration::from_millis(1100));
    assert!(w.app.explorer.conn(b).is_some());
    let names: Vec<String> = w
        .app
        .explorer
        .ssh
        .as_ref()
        .unwrap()
        .conns
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(names, ["db-prod", "web-prod"], "sorted by name");
}

#[test]
fn a_saved_entry_drops_its_held_secret_gets_the_cursor_and_is_told() {
    let mut w = W::new();
    let a = w.add("web-prod");
    w.tick();
    let v = w.app.ssh.registry.get_mut(&a).unwrap();
    v.hold(SecretKind::Password, Secret::new(b"pw".to_vec()));
    w.app.ssh.form.requests.push(FormRequest::Saved {
        id: a,
        binding_changed: true,
    });
    w.tick();
    assert!(!w.app.ssh.registry.get_mut(&a).unwrap().holds_secret());
    assert_eq!(w.last_notice(), w.note(Note::Saved, a));
    let ex = &w.app.explorer;
    assert_eq!(ex.rows[ex.cursor].ssh, Some(SshRowKind::Connection(a)));
}

#[test]
fn cancelling_the_secret_question_of_a_test_clears_the_testing_line() {
    let mut w = W::new();
    let a = w.add("web-prod");
    w.test_from_form(a);
    w.event(ConnEvent::AskSecret {
        id: a,
        attempt: 1,
        kind: SecretKind::Password,
        why: AskWhy::Session,
    });
    w.tick();
    assert!(matches!(w.ask(), Some(SshAsk::Secret { id, .. }) if *id == a));
    w.press(KeyCode::Esc);
    w.tick();
    assert!(!w.testing());
    assert!(
        w.form().dialog.result.is_empty(),
        "{:?}",
        w.form().dialog.result
    );
}

#[test]
fn a_refusal_inside_this_window_shows_its_detail_on_the_second_line() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let form = w.test_from_form(a);
    w.event(ConnEvent::TestDone {
        form,
        result: Err((Fail::OtherWindow, Some("connecting in this window".into()))),
    });
    w.tick();
    let lines = &w.form().dialog.result;
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].text.starts_with('✗'));
    assert_eq!(lines[1].text, "  connecting in this window");
    assert_eq!(lines[1].tone, Tone::Dim);
}

#[test]
fn details_of_a_helper_failure_show_vr_ides_own_detail() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let fail = Fail::HelperFailed {
        detail: Some("the helper did not start".into()),
    };
    w.set_state(
        a,
        ConnState::Failed {
            fail,
            details: None,
        },
    );
    run(&mut w.app, SshAction::Details, a);
    let Some(d) = w.app.dialog.as_ref() else {
        panic!("no dialog");
    };
    let DialogWidget::Confirm(c) = &d.widget else {
        panic!("{:?}", d.widget);
    };
    assert!(
        c.message.contains("the helper did not start"),
        "{}",
        c.message
    );
}

// ---- review round 1 ----

/// A store file refused while the window runs keeps the connections that are up or connecting
/// listed (with their actions) under the refused row; idle ones go as at a refused load.
#[test]
fn a_store_refused_mid_run_keeps_live_connections_listed_with_the_refused_row() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = W::new();
    let a = w.add("web-prod");
    let b = w.add("db-prod");
    let t0 = Instant::now();
    w.tick_at(t0);
    run(&mut w.app, SshAction::Connect, a);
    assert!(w.busy(a), "connecting");
    let file = w.store().path().to_path_buf();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    w.tick_at(t0 + Duration::from_millis(1100));
    let view = w.app.explorer.ssh.clone().expect("the section");
    assert_eq!(view.store_refused, Some(Refused::WritableByOthers));
    let ids: Vec<ConnId> = view.conns.iter().map(|c| c.id).collect();
    assert_eq!(ids, [a], "the connecting one stays, the idle one goes");
    assert!(
        (w.app.explorer.rows.iter()).any(|r| r.ssh == Some(SshRowKind::StoreError)),
        "the refused row shows"
    );
    assert_eq!(w.rows_of(a), 1);
    assert!(w.app.explorer.conn(b).is_none());

    // Edit is answered with why the file was not read (it is never rewritten).
    w.app
        .explorer
        .ssh_requests
        .push(SshRequest::Do(SshAction::Edit, a));
    w.tick_at(t0 + Duration::from_millis(1200));
    assert!(w.app.ssh.form.open.is_none());
    let body = store_refused_text(w.app.lang(), Refused::WritableByOthers).1;
    assert_eq!(w.last_notice(), body);

    // Disconnect still reaches the connection.
    w.app
        .explorer
        .ssh_requests
        .push(SshRequest::Do(SshAction::Disconnect, a));
    w.tick_at(t0 + Duration::from_millis(1300));
    w.fake.hold.store(false, Ordering::SeqCst);
    w.until("idle", |w| !w.busy(a));
    assert_eq!(w.state_of(a), Some(ConnState::Idle));
}

/// A connection shown as up stays listed while the store is refused.
#[test]
fn a_store_refused_mid_run_keeps_a_connected_row() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = W::new();
    let a = w.add("web-prod");
    let t0 = Instant::now();
    w.tick_at(t0);
    let place = w.app.places.last;
    w.set_state(a, ConnState::Connected { place });
    let file = w.store().path().to_path_buf();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    w.tick_at(t0 + Duration::from_millis(1100));
    let view = w.app.explorer.ssh.clone().expect("the section");
    assert_eq!(view.store_refused, Some(Refused::WritableByOthers));
    assert_eq!(view.conns.len(), 1);
    assert_eq!(view.conns[0].id, a);
}

/// S7 of an entry that is not up: SSH recovery copies cannot be matched to it, so the dialog
/// says they are kept, and Remove keeps them.
#[test]
fn remove_of_a_disconnected_entry_says_its_recovery_copies_are_kept() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let recovery = w._dir.path().join("recovery");
    std::fs::create_dir_all(&recovery).unwrap();
    w.app.recovery_dir = Some(recovery.clone());
    let kept = w.app.tf("ssh_conn.rm_unmatched", &[("name", &"web-prod")]);

    run(&mut w.app, SshAction::Remove, a);
    assert!(!w.message().contains(&kept), "no copies: {}", w.message());
    w.app.dialog = None;

    let copy = recovery.join("20261213-ssh-host.example-0123456789abcdef@a.txt");
    std::fs::write(&copy, "x\n").unwrap();
    run(&mut w.app, SshAction::Remove, a);
    assert!(w.message().contains(&kept), "{}", w.message());
    w.choose(0);
    w.tick();
    assert!(!w.stored(a));
    assert!(copy.exists(), "kept, as S7 said");
}

/// S5 of vr-ide's own failure opened behind another dialog still carries vr-ide's detail
/// when it opens.
#[test]
fn details_held_behind_another_dialog_keep_vr_ides_own_detail() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let b = w.add("db-prod");
    w.set_state(
        b,
        ConnState::Failed {
            fail: Fail::Offline,
            details: None,
        },
    );
    w.set_state(
        a,
        ConnState::Failed {
            fail: Fail::HelperFailed {
                detail: Some("the helper did not start".into()),
            },
            details: None,
        },
    );
    run(&mut w.app, SshAction::Details, b);
    run(&mut w.app, SshAction::Details, a);
    assert!(matches!(w.ask(), Some(SshAsk::Details { id, .. }) if *id == b));
    w.app.dialog = None;
    crate::commands::dialog::tick(&mut w.app, Instant::now());
    assert!(matches!(w.ask(), Some(SshAsk::Details { id, .. }) if *id == a));
    assert!(
        w.message().contains("the helper did not start"),
        "{}",
        w.message()
    );
}

/// A connection still connecting whose store line turns invalid shows once.
#[test]
fn a_connected_entry_whose_line_turns_invalid_shows_once() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let t0 = Instant::now();
    w.tick_at(t0);
    run(&mut w.app, SshAction::Connect, a);
    assert!(w.busy(a), "connecting");
    let file = w.store().path().to_path_buf();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("port = 22", "port = 0")).unwrap();
    w.tick_at(t0 + Duration::from_millis(1100));
    let view = w.app.explorer.ssh.clone().expect("the section");
    assert!(
        w.app.ssh.actions.invalid.iter().any(|(id, _)| *id == a),
        "the line failed"
    );
    assert_eq!(view.conns.iter().filter(|c| c.id == a).count(), 1);
    assert_eq!(w.rows_of(a), 1);
}

/// S7 Save All with a server save out: the entry goes once the save landed, with the text on
/// the server.
#[test]
fn a_save_all_removal_waits_for_its_save_then_removes() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let s = w.server_place("web-prod");
    let place = w.servers[s].place;
    w.servers[s].handle.cut();
    save_place_then_remove(&mut w.app, a, place);
    assert!(crate::place_jobs::pending(&w.app) > 0, "the save is out");
    assert!(w.stored(a), "waits for its save");
    assert_eq!(w.app.ssh.actions.removing, [(a, place)]);
    w.servers[s].handle.heal();
    w.settle("the removal", |w| !w.stored(a));
    let folder = &w.servers[s].folder;
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "a\nx\n"
    );
    assert!(w.app.ssh.actions.removing.is_empty());
}

/// Two S7 Save All removals in a row, both with a save out: both entries go, neither is told
/// as not removed.
#[test]
fn two_save_all_removals_in_a_row_both_complete() {
    let mut w = W::new();
    let a = w.add("web-prod");
    let b = w.add("db-prod");
    let sa = w.server_place("web-prod");
    let sb = w.server_place("db-prod");
    let (pa, pb) = (w.servers[sa].place, w.servers[sb].place);
    assert_ne!(pa, pb);
    w.servers[sa].handle.cut();
    w.servers[sb].handle.cut();
    save_place_then_remove(&mut w.app, a, pa);
    save_place_then_remove(&mut w.app, b, pb);
    assert!(w.stored(a) && w.stored(b), "both wait for their saves");
    w.servers[sa].handle.heal();
    w.servers[sb].handle.heal();
    w.settle("both removals", |w| !w.stored(a) && !w.stored(b));
    let not_removed = |w: &W, id: ConnId| -> String {
        let e = w.app.ssh.actions.gone.iter().find(|e| e.id == id).cloned();
        let e = e.expect("named for its last notice");
        ssh_dialogs::note_text(w.app.lang(), &Note::NotRemoved, &e).1
    };
    let texts: Vec<String> = w.app.notices.iter().map(|n| n.text.clone()).collect();
    assert!(!texts.contains(&not_removed(&w, a)), "{texts:?}");
    assert!(!texts.contains(&not_removed(&w, b)), "{texts:?}");
    assert!(w.app.ssh.actions.removing.is_empty());
}

/// S7 Save All whose server save fails after it went out: nothing is removed and
/// `rm_not_saved` says so.
#[test]
fn a_save_all_removal_whose_save_fails_removes_nothing_and_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = W::new();
    let a = w.add("web-prod");
    let s = w.server_place("web-prod");
    let place = w.servers[s].place;
    let folder = w.servers[s].folder.clone();
    let entry = w.entry(a);
    w.servers[s].handle.cut();
    save_place_then_remove(&mut w.app, a, place);
    assert!(crate::place_jobs::pending(&w.app) > 0, "the save is out");
    let mode = |m| std::fs::Permissions::from_mode(m);
    std::fs::set_permissions(folder.join("a.txt"), mode(0o444)).unwrap();
    std::fs::set_permissions(&folder, mode(0o555)).unwrap();
    w.servers[s].handle.heal();
    w.settle("the save's end", |w| {
        w.app.ssh.actions.removing.is_empty() && crate::place_jobs::pending(&w.app) == 0
    });
    std::fs::set_permissions(&folder, mode(0o755)).unwrap();
    assert!(w.stored(a), "nothing removed");
    let text = ssh_dialogs::note_text(w.app.lang(), &Note::NotRemoved, &entry).1;
    let texts: Vec<String> = w.app.notices.iter().map(|n| n.text.clone()).collect();
    assert!(texts.contains(&text), "{texts:?}");
}

/// CWE-451: the host key question of an attempt whose entry was edited since it started names
/// the host that attempt contacts, not the edited one.
#[test]
fn a_host_key_question_names_the_host_its_attempt_contacts_after_an_edit() {
    let mut w = W::new();
    let a = w.add("web-prod");
    run(&mut w.app, SshAction::Connect, a);
    let mut d = Draft::of(&w.entry(a));
    d.host = "moved.example".into();
    let saved = w
        .store()
        .save(Some(a), &d, Path::new("/home/user"))
        .unwrap();
    w.app.ssh.registry.set_entries(vec![saved.conn]);
    assert_eq!(w.entry(a).host, "moved.example", "the row has the edit");
    w.host_key(a, 1);
    w.tick();
    assert!(matches!(w.ask(), Some(SshAsk::HostKey { id, .. }) if *id == a));
    let m = w.message();
    assert!(
        m.contains("host.example") && !m.contains("moved.example"),
        "{m}"
    );
}
