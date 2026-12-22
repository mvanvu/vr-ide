//! The connection form S3: open, validation, Save with the secret binding rule (SEC-S2-9),
//! store line, Test requests and result, Discard, secrets kept out of text, and fit.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::ssh_form::{
    self, AUTH, BTN_TEST, FormRequest, HOST, KEY_FILE, Mode, NAME, PASSPHRASE, PASSWORD, PORT,
    START, USER,
};
use crate::i18n::{self, Lang};
use crate::ssh_conn::model::{
    ConnId, Fail, Rejected, SavedConnection, Secret, SecretKind, SecretStore, StoreError,
    StoreKind, StoredSecret, TestOk,
};
use crate::ssh_conn::secret_store::{MemOp, MemoryStore, binding};
use crate::ssh_conn::store::{AuthChoice, Draft, Store};
use crate::theme::Theme;
use crate::ui::dialog::{FormFocus, Tone};

/// A secret store that records, at each delete, what the connection file held at that moment.
/// Its `set` can wait for a gate, break the connection file, or store and then answer an error.
struct Spy {
    inner: MemoryStore,
    file: PathBuf,
    deletes: Mutex<Vec<(SecretKind, String)>>,
    /// `set` waits for a message (or the gate's end) before it does anything.
    gate: Mutex<Option<mpsc::Receiver<()>>>,
    /// `set` makes the connection file writable by others, so the store refuses it.
    break_file: AtomicBool,
    /// `set` stores the value, then answers this error (an answer that came too late).
    late: Mutex<Option<StoreError>>,
}

impl SecretStore for Spy {
    fn kind(&self) -> StoreKind {
        self.inner.kind()
    }
    fn get(&self, id: &ConnId, kind: SecretKind) -> Result<Option<StoredSecret>, StoreError> {
        self.inner.get(id, kind)
    }
    fn set(&self, id: &ConnId, kind: SecretKind, secret: &StoredSecret) -> Result<(), StoreError> {
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.recv_timeout(Duration::from_secs(20));
        }
        if self.break_file.load(Ordering::SeqCst) {
            let mode = std::fs::Permissions::from_mode(0o666);
            std::fs::set_permissions(&self.file, mode).unwrap();
        }
        let put = self.inner.set(id, kind, secret);
        match self.late.lock().unwrap().clone() {
            Some(e) if put.is_ok() => Err(e),
            _ => put,
        }
    }
    fn delete(&self, id: &ConnId, kind: SecretKind) -> Result<(), StoreError> {
        let file = std::fs::read_to_string(&self.file).unwrap_or_default();
        self.deletes.lock().unwrap().push((kind, file));
        self.inner.delete(id, kind)
    }
}

struct Fx {
    dir: tempfile::TempDir,
    app: App,
    spy: Arc<Spy>,
}

impl Fx {
    fn new(kind: StoreKind) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = test_app(dir.path());
        app.state_dir = Some(dir.path().to_path_buf());
        let spy = Arc::new(Spy {
            inner: MemoryStore::new(kind),
            file: Store::new(dir.path()).path().to_path_buf(),
            deletes: Mutex::new(Vec::new()),
            gate: Mutex::new(None),
            break_file: AtomicBool::new(false),
            late: Mutex::new(None),
        });
        Fx { dir, app, spy }
    }

    fn store(&self) -> Store {
        Store::new(self.dir.path())
    }

    fn key_file(&self) -> PathBuf {
        let p = self.dir.path().join("id_test");
        std::fs::write(&p, "k").unwrap();
        p
    }

    /// A saved entry with a stored secret of `kind` (or none for Default).
    fn seed(&self, auth: AuthChoice, identity: &Path) -> SavedConnection {
        let draft = Draft {
            name: "web-prod".into(),
            host: "host1.example".into(),
            port: "22".into(),
            user: "deploy".into(),
            auth,
            identity_file: identity.display().to_string(),
            ..Draft::default()
        };
        let conn = self
            .store()
            .save(None, &draft, Path::new("/"))
            .unwrap()
            .conn;
        let kind = match auth {
            AuthChoice::Password => SecretKind::Password,
            AuthChoice::Key => SecretKind::Passphrase,
            AuthChoice::Default => return conn,
        };
        let stored = StoredSecret {
            binding: binding(&conn, kind),
            secret: Secret::new(b"old-secret".to_vec()),
        };
        self.spy.inner.set(&conn.id, kind, &stored).unwrap();
        self.store().set_secret_flag(conn.id, kind, true).unwrap();
        let list = self.store().load().unwrap();
        list.get(&conn.id).unwrap().conn.clone().unwrap()
    }

    fn open(&mut self, mode: Mode) {
        let secrets: Arc<dyn SecretStore> = self.spy.clone();
        assert!(ssh_form::open_form(&mut self.app, mode, secrets));
    }

    fn form(&mut self) -> &mut ssh_form::Form {
        self.app.ssh.form.open.as_mut().expect("form open")
    }

    fn press(&mut self, code: KeyCode) {
        self.press_mod(code, KeyModifiers::NONE);
    }

    fn press_mod(&mut self, code: KeyCode, m: KeyModifiers) {
        self.app.handle_key(KeyEvent::new(code, m));
    }

    fn typed(&mut self, s: &str) {
        for c in s.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    /// Replaces the text of field `i` by keys.
    fn set(&mut self, i: usize, s: &str) {
        self.form().dialog.set_focus(FormFocus::Field(i));
        let n = self.form().dialog.text(i).unwrap().chars().count();
        self.press(KeyCode::End);
        for _ in 0..n {
            self.press(KeyCode::Backspace);
        }
        self.typed(s);
    }

    fn choose(&mut self, auth: usize) {
        self.form().dialog.set_focus(FormFocus::Field(AUTH));
        self.press(KeyCode::Left);
        self.press(KeyCode::Left);
        for _ in 0..auth {
            self.press(KeyCode::Right);
        }
    }

    fn type_secret(&mut self, i: usize, s: &str) {
        self.form().dialog.set_focus(FormFocus::Field(i));
        self.typed(s);
    }

    /// [Save] by Enter, then waits for its worker and applies the outcome.
    fn save(&mut self) {
        self.form().dialog.set_focus(FormFocus::Field(NAME));
        self.press(KeyCode::Enter);
        ssh_form::finish_save(&mut self.app);
    }

    /// The store's flag of `kind` for `id` (the file made private again first).
    fn flag(&self, id: &ConnId, kind: SecretKind) -> bool {
        let mode = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(self.store().path(), mode).unwrap();
        let list = self.store().load().unwrap();
        let conn = list.get(id).unwrap().conn.clone().unwrap();
        match kind {
            SecretKind::Password => conn.has_password,
            SecretKind::Passphrase => conn.has_passphrase,
        }
    }

    fn result(&mut self) -> Vec<(String, Tone)> {
        (self.form().dialog.result.iter())
            .map(|l| (l.text.clone(), l.tone))
            .collect()
    }

    fn requests(&mut self) -> Vec<FormRequest> {
        ssh_form::take_requests(&mut self.app)
    }

    fn deletes(&self) -> Vec<(SecretKind, String)> {
        self.spy.deletes.lock().unwrap().clone()
    }

    fn sets(&self) -> usize {
        (self.spy.inner.calls().iter())
            .filter(|(op, _, _)| *op == MemOp::Set)
            .count()
    }

    fn draw(&mut self, cols: u16, rows: u16) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(cols, rows)).unwrap();
        let app = &mut self.app;
        t.draw(|f| crate::ui::ssh_form::render(f, f.area(), app, &Theme::default()))
            .unwrap();
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect())
            .collect()
    }
}

/// English text of a catalog key (the key is checked by the product code that names it).
fn en(key: &'static str) -> &'static str {
    let lookup = i18n::t;
    lookup(Lang::En, key)
}

fn messages(app: &mut App, i: usize) -> Vec<(String, Tone)> {
    let form = app.ssh.form.open.as_ref().unwrap();
    (form.dialog.fields[i].messages.iter())
        .map(|m| (m.text.clone(), m.tone))
        .collect()
}

#[test]
fn add_saves_entry_then_password_bound_to_it() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    assert_eq!(fx.form().dialog.text(PORT), Some("22"));
    assert_eq!(fx.form().dialog.chosen(AUTH), Some(0), "Default first");
    fx.set(HOST, "h.example");
    fx.choose(1);
    fx.type_secret(PASSWORD, "s3cret");
    fx.save();
    assert!(!ssh_form::is_open(&fx.app));
    let list = fx.store().load().unwrap();
    let conn = list.entries[0].conn.clone().unwrap();
    assert_eq!(conn.name, "h.example");
    assert!(conn.has_password);
    let got = crate::ssh_conn::secret_store::grant(&*fx.spy, &conn, SecretKind::Password)
        .unwrap()
        .unwrap();
    assert_eq!(got.expose(), b"s3cret");
    assert!(matches!(
        fx.requests()[..],
        [FormRequest::Saved {
            binding_changed: false,
            ..
        }]
    ));
}

#[test]
fn invalid_form_stores_nothing_and_marks_fields() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.set(HOST, "-oProxyCommand=x");
    fx.set(PORT, "99999");
    fx.choose(1);
    fx.type_secret(PASSWORD, "pw");
    fx.save();
    assert!(ssh_form::is_open(&fx.app));
    assert_eq!(fx.form().dialog.focus(), FormFocus::Field(HOST));
    assert!(fx.form().dialog.fields[HOST].invalid);
    assert!(fx.form().dialog.fields[PORT].invalid);
    assert_eq!(
        messages(&mut fx.app, HOST),
        vec![(en("ssh_conn.v_host_bad").to_owned(), Tone::Error)]
    );
    assert!(
        messages(&mut fx.app, PORT).is_empty(),
        "only the first gets text"
    );
    assert!(
        fx.spy.inner.calls().is_empty(),
        "no secret call before valid"
    );
    assert!(fx.store().load().unwrap().entries.is_empty());
    for bad in ["a b", "h%r", "$(id)", "ssh://h"] {
        fx.set(HOST, bad);
        fx.save();
        assert!(fx.form().dialog.fields[HOST].invalid, "{bad}");
    }
    fx.set(HOST, "ok.example");
    fx.set(PORT, "22");
    fx.set(USER, "u;id");
    fx.save();
    assert!(fx.form().dialog.fields[USER].invalid);
    assert!(fx.spy.inner.calls().is_empty());
}

#[test]
fn binding_change_deletes_secret_before_rewrite() {
    type Change = fn(&mut Fx, &Path);
    let cases: [(&str, AuthChoice, Change); 5] = [
        ("host", AuthChoice::Password, |fx, _| {
            fx.set(HOST, "host2.example")
        }),
        ("port", AuthChoice::Password, |fx, _| fx.set(PORT, "2222")),
        ("user", AuthChoice::Password, |fx, _| fx.set(USER, "admin")),
        ("auth", AuthChoice::Password, |fx, _| fx.choose(0)),
        ("key file", AuthChoice::Key, |fx, dir| {
            let other = dir.join("id_other");
            std::fs::write(&other, "k").unwrap();
            fx.set(KEY_FILE, &other.display().to_string());
        }),
    ];
    for (what, auth, change) in cases {
        let mut fx = Fx::new(StoreKind::SecretService);
        let key = fx.key_file();
        let conn = fx.seed(auth, &key);
        let kind = if auth == AuthChoice::Key {
            SecretKind::Passphrase
        } else {
            SecretKind::Password
        };
        fx.open(Mode::Edit {
            id: conn.id,
            connected: false,
        });
        let dir = fx.dir.path().to_path_buf();
        change(&mut fx, &dir);
        if what == "auth" {
            fx.save();
        } else {
            // A new secret is typed: still deleted first, then stored after the rewrite.
            fx.type_secret(ssh_form_field(kind), "new-secret");
            fx.save();
        }
        assert!(!ssh_form::is_open(&fx.app), "{what}: saved");
        let deletes = fx.deletes();
        assert_eq!(deletes.len(), 1, "{what}: one delete");
        assert_eq!(deletes[0].0, kind, "{what}");
        let before = &deletes[0].1;
        let after = std::fs::read_to_string(fx.store().path()).unwrap();
        assert_ne!(before, &after, "{what}: delete ran before the rewrite");
        assert!(before.contains("host1.example") && before.contains("deploy"));
        let list = fx.store().load().unwrap();
        let new = list.get(&conn.id).unwrap().conn.clone().unwrap();
        if what == "auth" {
            assert!(!fx.spy.inner.holds(&conn.id, kind));
            assert!(!new.has_password);
        } else {
            let got = crate::ssh_conn::secret_store::grant(&*fx.spy, &new, kind)
                .unwrap()
                .unwrap();
            assert_eq!(got.expose(), b"new-secret", "{what}");
        }
        assert!(
            matches!(
                fx.requests()[..],
                [FormRequest::Saved {
                    binding_changed: true,
                    ..
                }]
            ),
            "{what}: in-memory secret dropped"
        );
    }
}

fn ssh_form_field(kind: SecretKind) -> usize {
    match kind {
        SecretKind::Password => PASSWORD,
        SecretKind::Passphrase => PASSPHRASE,
    }
}

#[test]
fn unchanged_binding_keeps_secret() {
    let mut fx = Fx::new(StoreKind::SecretService);
    let conn = fx.seed(AuthChoice::Password, Path::new(""));
    fx.open(Mode::Edit {
        id: conn.id,
        connected: false,
    });
    assert!(fx.form().dialog.secret(PASSWORD).unwrap().is_saved());
    fx.set(NAME, "web-renamed");
    fx.set(START, "/srv/a");
    fx.save();
    assert!(!ssh_form::is_open(&fx.app));
    assert!(fx.deletes().is_empty());
    assert_eq!(fx.sets(), 1, "only the seed's set");
    let list = fx.store().load().unwrap();
    let new = list.get(&conn.id).unwrap().conn.clone().unwrap();
    assert!(new.has_password);
    assert!(
        crate::ssh_conn::secret_store::grant(&*fx.spy, &new, SecretKind::Password)
            .unwrap()
            .is_some()
    );
    assert!(matches!(
        fx.requests()[..],
        [FormRequest::Saved {
            binding_changed: false,
            ..
        }]
    ));
}

#[test]
fn binding_note_follows_the_fields_and_cancel_keeps_the_secret() {
    let mut fx = Fx::new(StoreKind::SecretService);
    let conn = fx.seed(AuthChoice::Password, Path::new(""));
    fx.open(Mode::Edit {
        id: conn.id,
        connected: false,
    });
    fx.set(HOST, "host2.example");
    assert!(!fx.form().dialog.secret(PASSWORD).unwrap().is_saved());
    let note = i18n::tf(
        Lang::En,
        "ssh_conn.note_secret_dropped",
        &[("secret", &"password")],
    );
    assert_eq!(messages(&mut fx.app, PASSWORD), vec![(note, Tone::Warning)]);
    fx.set(HOST, "host1.example");
    assert!(fx.form().dialog.secret(PASSWORD).unwrap().is_saved());
    assert!(messages(&mut fx.app, PASSWORD).is_empty());
    // Nothing is deleted while the form is open, nor on Cancel.
    fx.set(HOST, "host2.example");
    fx.press(KeyCode::Esc);
    fx.press(KeyCode::Left);
    fx.press(KeyCode::Enter);
    assert!(!ssh_form::is_open(&fx.app));
    assert!(fx.deletes().is_empty());
    assert!(fx.spy.inner.holds(&conn.id, SecretKind::Password));
}

#[test]
fn delete_failure_saves_nothing() {
    let mut fx = Fx::new(StoreKind::SecretService);
    let conn = fx.seed(AuthChoice::Password, Path::new(""));
    let before = std::fs::read_to_string(fx.store().path()).unwrap();
    fx.spy.inner.fail(MemOp::Delete, Some(StoreError::Locked));
    fx.open(Mode::Edit {
        id: conn.id,
        connected: false,
    });
    fx.set(HOST, "host2.example");
    fx.type_secret(PASSWORD, "x");
    fx.save();
    assert!(ssh_form::is_open(&fx.app));
    assert_eq!(
        std::fs::read_to_string(fx.store().path()).unwrap(),
        before,
        "entry not rewritten"
    );
    let result = &fx.form().dialog.result;
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].tone, Tone::Error);
    assert!(result[0].text.contains("keyring locked"));
    assert!(fx.requests().is_empty());
}

#[test]
fn connected_edit_shows_note() {
    let mut fx = Fx::new(StoreKind::SecretService);
    let conn = fx.seed(AuthChoice::Default, Path::new(""));
    fx.open(Mode::Edit {
        id: conn.id,
        connected: true,
    });
    let rows = fx.draw(80, 24).join("\n");
    assert!(rows.contains(en("ssh_conn.note_connected")), "{rows}");
    assert!(rows.contains("Edit web-prod"));
    ssh_form::take_requests(&mut fx.app);
    let mut fx2 = Fx::new(StoreKind::SecretService);
    let conn = fx2.seed(AuthChoice::Default, Path::new(""));
    fx2.open(Mode::Edit {
        id: conn.id,
        connected: false,
    });
    let rows = fx2.draw(80, 24).join("\n");
    assert!(!rows.contains(en("ssh_conn.note_connected")));
}

#[test]
fn root_user_warns_when_left_and_saves() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.set(USER, "root");
    assert!(messages(&mut fx.app, USER).is_empty(), "not while typing");
    fx.press(KeyCode::Tab);
    let warn = vec![(en("ssh_conn.v_user_root").to_owned(), Tone::Warning)];
    assert_eq!(messages(&mut fx.app, USER), warn);
    fx.save();
    assert!(!ssh_form::is_open(&fx.app), "Save allowed");
    assert_eq!(
        fx.store().load().unwrap().entries[0]
            .conn
            .clone()
            .unwrap()
            .user
            .as_deref(),
        Some("root")
    );
}

#[test]
fn store_line_follows_store_kind() {
    let cases = [
        (
            StoreKind::SecretService,
            "ssh_conn.store_keyring",
            Tone::Dim,
        ),
        (
            StoreKind::SessionKeyring,
            "ssh_conn.store_session",
            Tone::Warning,
        ),
        (StoreKind::RunKeyring, "ssh_conn.store_run", Tone::Warning),
        (StoreKind::None, "ssh_conn.store_none", Tone::Error),
    ];
    for (kind, key, tone) in cases {
        let mut fx = Fx::new(kind);
        fx.open(Mode::Add);
        let footer = &fx.form().dialog.footer;
        assert_eq!(footer[0].text, en("ssh_conn.store_default"));
        assert_eq!(footer[0].tone, Tone::Dim);
        fx.choose(1);
        let footer = &fx.form().dialog.footer;
        assert_eq!((footer[0].text.as_str(), footer[0].tone), (en(key), tone));
        fx.choose(2);
        assert_eq!(fx.form().dialog.footer[0].text, en(key));
    }
}

#[test]
fn no_store_refuses_a_secret_but_saves_a_plain_key() {
    let mut fx = Fx::new(StoreKind::None);
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.choose(1);
    fx.type_secret(PASSWORD, "pw");
    fx.save();
    assert!(ssh_form::is_open(&fx.app));
    assert!(fx.form().dialog.fields[PASSWORD].invalid);
    assert_eq!(
        messages(&mut fx.app, PASSWORD),
        vec![(en("ssh_conn.store_none").to_owned(), Tone::Error)]
    );
    assert_eq!(fx.sets(), 0);
    assert!(fx.store().load().unwrap().entries.is_empty());
    let key = fx.key_file();
    fx.choose(2);
    fx.set(KEY_FILE, &key.display().to_string());
    fx.save();
    assert!(
        !ssh_form::is_open(&fx.app),
        "a key without a passphrase needs no store"
    );
}

#[test]
fn password_sign_in_needs_a_password() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.choose(1);
    fx.save();
    assert_eq!(fx.form().dialog.focus(), FormFocus::Field(PASSWORD));
    assert_eq!(
        messages(&mut fx.app, PASSWORD),
        vec![(en("ssh_conn.v_password_empty").to_owned(), Tone::Error)]
    );
}

#[test]
fn cleared_saved_passphrase_is_deleted_on_save() {
    let mut fx = Fx::new(StoreKind::SecretService);
    let key = fx.key_file();
    let conn = fx.seed(AuthChoice::Key, &key);
    fx.open(Mode::Edit {
        id: conn.id,
        connected: false,
    });
    fx.form().dialog.set_focus(FormFocus::Field(PASSPHRASE));
    fx.press(KeyCode::Backspace);
    fx.save();
    assert!(!ssh_form::is_open(&fx.app));
    assert_eq!(fx.deletes().len(), 1);
    assert!(!fx.spy.inner.holds(&conn.id, SecretKind::Passphrase));
    let list = fx.store().load().unwrap();
    assert!(
        !list
            .get(&conn.id)
            .unwrap()
            .conn
            .clone()
            .unwrap()
            .has_passphrase
    );
}

#[test]
fn cancel_on_changed_form_asks_discard() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.press(KeyCode::Esc);
    assert!(!ssh_form::is_open(&fx.app), "unchanged: closes at once");
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.press(KeyCode::Esc);
    assert!(fx.form().discard.is_some());
    let rows = fx.draw(80, 24).join("\n");
    assert!(rows.contains(en("ssh_conn.discard_title")), "{rows}");
    fx.press(KeyCode::Enter);
    assert!(fx.form().discard.is_none(), "Enter starts on Keep editing");
    assert_eq!(fx.form().dialog.text(HOST), Some("h.example"));
    fx.form()
        .dialog
        .set_focus(FormFocus::Button(ssh_form::BTN_CANCEL));
    fx.press(KeyCode::Enter);
    assert!(fx.form().discard.is_some());
    fx.press(KeyCode::Left);
    fx.press(KeyCode::Enter);
    assert!(!ssh_form::is_open(&fx.app));
    assert!(fx.store().load().unwrap().entries.is_empty());
    // A typed secret alone is a change too.
    fx.open(Mode::Add);
    fx.choose(1);
    fx.choose(0);
    fx.press(KeyCode::Esc);
    assert!(!ssh_form::is_open(&fx.app));
    fx.open(Mode::Add);
    fx.choose(1);
    fx.type_secret(PASSWORD, "x");
    fx.choose(0);
    fx.press(KeyCode::Esc);
    assert!(fx.form().discard.is_some());
}

#[test]
fn test_request_validates_copies_the_secret_and_shows_the_result() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.form().dialog.set_focus(FormFocus::Button(BTN_TEST));
    fx.press(KeyCode::Enter);
    assert!(fx.requests().is_empty(), "validates first");
    assert!(fx.form().dialog.fields[HOST].invalid);
    fx.set(HOST, "h.example");
    fx.set(USER, "deploy");
    fx.choose(1);
    fx.type_secret(PASSWORD, "pw");
    fx.form().dialog.set_focus(FormFocus::Button(BTN_TEST));
    fx.press(KeyCode::Enter);
    let reqs = fx.requests();
    let [FormRequest::Test { form, entry, typed }] = &reqs[..] else {
        panic!("{reqs:?}");
    };
    assert_eq!(entry.host, "h.example");
    assert_eq!(typed.as_ref().unwrap().expose(), b"pw");
    assert!(
        !fx.form().dialog.secret(PASSWORD).unwrap().is_empty(),
        "kept"
    );
    assert_eq!(fx.form().dialog.disabled, vec![BTN_TEST]);
    assert_eq!(fx.form().dialog.result[0].text, en("ssh_conn.test_running"));
    let form = *form;
    // A second press while running asks nothing.
    fx.press(KeyCode::Enter);
    assert!(fx.requests().is_empty());
    // A stale answer is dropped.
    let ok = TestOk {
        user: "deploy".into(),
        host: "h.example".into(),
        root_warning: false,
    };
    ssh_form::show_test_result(&mut fx.app, form + 1000, Ok(ok.clone()));
    assert_eq!(fx.form().dialog.result[0].text, en("ssh_conn.test_running"));
    ssh_form::show_test_result(&mut fx.app, form, Ok(ok));
    assert_eq!(
        fx.form().dialog.result[0].text,
        "✓ Connected as deploy to h.example."
    );
    assert_eq!(fx.form().dialog.result[0].tone, Tone::Ok);
    assert!(fx.form().dialog.disabled.is_empty());
    // Failure: the fixed class text only, never ssh's words.
    fx.press(KeyCode::Enter);
    let form = match &fx.requests()[..] {
        [FormRequest::Test { form, .. }] => *form,
        other => panic!("{other:?}"),
    };
    ssh_form::show_test_result(
        &mut fx.app,
        form,
        Err((
            Fail::Rejected(Rejected::Password),
            Some("Permission denied (raw ssh text)".into()),
        )),
    );
    let line = fx.form().dialog.result[0].clone();
    assert_eq!(line.text, "✗ password rejected");
    assert_eq!(line.tone, Tone::Error);
    // Root warning on a root test.
    fx.press(KeyCode::Enter);
    let form = match &fx.requests()[..] {
        [FormRequest::Test { form, .. }] => *form,
        other => panic!("{other:?}"),
    };
    let root = TestOk {
        user: "root".into(),
        host: "h.example".into(),
        root_warning: true,
    };
    ssh_form::show_test_result(&mut fx.app, form, Ok(root));
    assert_eq!(fx.form().dialog.result.len(), 2);
    assert_eq!(fx.form().dialog.result[1].tone, Tone::Warning);
    // Closing while a test runs cancels it.
    fx.press(KeyCode::Enter);
    let form = match &fx.requests()[..] {
        [FormRequest::Test { form, .. }] => *form,
        other => panic!("{other:?}"),
    };
    fx.press(KeyCode::Esc);
    fx.press(KeyCode::Left);
    fx.press(KeyCode::Enter);
    assert!(!ssh_form::is_open(&fx.app));
    assert!(matches!(fx.requests()[..], [FormRequest::CancelTest { form: f }] if f == form));
}

#[test]
fn every_failure_has_a_fixed_text() {
    let fails = [
        Fail::Offline,
        Fail::Rejected(Rejected::Key),
        Fail::Rejected(Rejected::Passphrase),
        Fail::HostKeyUnknown,
        Fail::HostKeyChanged {
            hint: "ssh-keygen -R host.example".into(),
        },
        Fail::HostKeyCheckFailed,
        Fail::HostKeyDnsMismatch,
        Fail::KeyringLocked,
        Fail::SecretMismatch(SecretKind::Password),
        Fail::InvalidEntry,
        Fail::SshTooOld { version: None },
        Fail::OtherWindow,
        Fail::NeedsInput { jump: false },
        Fail::Edited,
        Fail::NoSecret(SecretKind::Password),
        Fail::Unreachable,
        Fail::NoKeyring,
        Fail::ServerNotSupported { detail: None },
        Fail::HelperFailed { detail: None },
    ];
    for lang in [Lang::En, Lang::Vi] {
        for f in &fails {
            let text = ssh_form::fail_text(lang, f);
            assert!(
                !text.is_empty() && !text.contains("ssh_conn."),
                "{f:?}: {text}"
            );
        }
    }
    assert_eq!(
        ssh_form::fail_text(
            Lang::En,
            &Fail::HostKeyChanged {
                hint: "ssh-keygen -R host.example".into()
            }
        ),
        "host key changed: ssh-keygen -R host.example"
    );
}

#[test]
fn secret_never_in_debug_messages_or_requests_text() {
    const SECRET: &str = "Zq9secretXY";
    let mut fx = Fx::new(StoreKind::None);
    fx.open(Mode::Add);
    fx.set(HOST, "-bad");
    fx.choose(1);
    fx.type_secret(PASSWORD, SECRET);
    fx.save();
    fx.form().dialog.set_focus(FormFocus::Button(BTN_TEST));
    fx.press(KeyCode::Enter);
    fx.set(HOST, "h.example");
    fx.form().dialog.set_focus(FormFocus::Button(BTN_TEST));
    fx.press(KeyCode::Enter);
    let reqs = fx.requests();
    assert_eq!(reqs.len(), 1);
    let mut text = format!("{reqs:?}{:?}", fx.app.ssh.form);
    let form = fx.form();
    for f in &form.dialog.fields {
        for m in &f.messages {
            text.push_str(&m.text);
        }
    }
    for l in form.dialog.result.iter().chain(&form.dialog.footer) {
        text.push_str(&l.text);
    }
    text.push_str(&fx.draw(80, 24).join("\n"));
    assert!(!text.contains(SECRET), "{text}");
    for n in fx.app.notices.iter() {
        assert!(!n.text.contains(SECRET));
    }
}

#[test]
fn copy_is_refused_with_a_notice_and_paste_types() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.choose(1);
    fx.form().dialog.set_focus(FormFocus::Field(PASSWORD));
    fx.app.handle_paste("pasted");
    assert!(!fx.form().dialog.secret(PASSWORD).unwrap().is_empty());
    fx.press_mod(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(
        fx.app
            .notices
            .iter()
            .any(|n| n.text == en("ssh_conn.secret_no_copy"))
    );
}

#[test]
fn mask_is_the_same_for_short_and_long_secrets() {
    let mut draws = Vec::new();
    for s in ["abc", "a-much-longer-secret-of-forty-chars-xyz!"] {
        let mut fx = Fx::new(StoreKind::SecretService);
        fx.open(Mode::Add);
        fx.choose(1);
        fx.type_secret(PASSWORD, s);
        draws.push(fx.draw(80, 24));
    }
    assert_eq!(draws[0], draws[1]);
}

/// The longest form (key sign-in, connected note, messages) fits 80x24 and 60 columns: the
/// focus row and the buttons stay on screen.
#[test]
fn fits_80x24_and_60_cols() {
    for lang in [Lang::En, Lang::Vi] {
        for (cols, rows) in [(80, 24), (60, 24), (160, 48)] {
            let mut fx = Fx::new(StoreKind::SessionKeyring);
            fx.app.settings.language = lang;
            let conn = fx.seed(AuthChoice::Default, Path::new(""));
            fx.open(Mode::Edit {
                id: conn.id,
                connected: true,
            });
            fx.choose(2);
            fx.set(HOST, "-bad");
            fx.save();
            let screen = fx.draw(cols, rows);
            let all = screen.join("\n");
            let host = i18n::t(lang, "ssh_conn.f_host");
            assert!(
                all.contains(&format!("›{host} !")),
                "{lang:?} {cols}: {all}"
            );
            fx.form()
                .dialog
                .set_focus(FormFocus::Button(ssh_form::BTN_SAVE));
            let all = fx.draw(cols, rows).join("\n");
            assert!(all.contains(i18n::t(lang, "dialog.save")), "{cols}: {all}");
            assert!(all.contains(i18n::t(lang, "ssh_conn.btn_test")), "{cols}");
            let keys = i18n::t(lang, "ssh_conn.form_keys");
            let first = keys.split(" · ").next().unwrap();
            assert!(
                all.contains(first),
                "{lang:?} {cols}: keys hint shown: {all}"
            );
            // Every row of the form is cut at its frame: the right border is never drawn over.
            let top = screen.iter().position(|r| r.contains('┌')).unwrap();
            let bottom = screen.iter().position(|r| r.contains('└')).unwrap();
            let right = screen[top].chars().position(|c| c == '┐').unwrap();
            assert_eq!(screen[bottom].chars().nth(right), Some('┘'));
            for row in &screen[top + 1..bottom] {
                let edge = row.chars().nth(right);
                assert_eq!(
                    edge,
                    Some('│'),
                    "{lang:?} {cols}: text past the frame: {row}"
                );
            }
        }
    }
}

/// Review note of S2-12: the `!` mark shows after every S3 label, en and vi, with one blank
/// cell between it and the input (a label too long for both is cut with `…`).
#[test]
fn invalid_mark_on_every_label_en_vi() {
    for lang in [Lang::En, Lang::Vi] {
        let mut fx = Fx::new(StoreKind::SecretService);
        fx.app.settings.language = lang;
        fx.open(Mode::Add);
        let labels: Vec<String> = {
            let form = fx.form();
            for f in &mut form.dialog.fields {
                f.hidden = false;
                f.invalid = true;
            }
            form.dialog.fields.iter().map(|f| f.label.clone()).collect()
        };
        assert_eq!(labels.len(), 9);
        let all = fx.draw(80, 40).join("\n");
        // The 14-cell label column: 11 cells of label, " !", one gap cell.
        for label in labels {
            let marked = format!("{} ! ", crate::ui::explorer::fit(&label, 11));
            assert!(all.contains(&marked), "{lang:?} {marked:?}: {all}");
        }
    }
}

/// SEC-S2-9: a new secret typed over a saved one (binding unchanged) whose `set` fails leaves
/// neither the old nor the new secret under a flag that says none is stored, whatever the
/// store answered; the form stays open as the Edit of the written entry and says so.
#[test]
fn replaced_secret_never_outlives_its_flag_when_set_fails() {
    for (what, error, late) in [
        ("refused", StoreError::Locked, false),
        ("no answer", StoreError::Timeout, false),
        ("stored, then too late", StoreError::Timeout, true),
    ] {
        let mut fx = Fx::new(StoreKind::SecretService);
        let conn = fx.seed(AuthChoice::Password, Path::new(""));
        if late {
            *fx.spy.late.lock().unwrap() = Some(error.clone());
        } else {
            fx.spy.inner.fail(MemOp::Set, Some(error.clone()));
        }
        fx.open(Mode::Edit {
            id: conn.id,
            connected: false,
        });
        fx.type_secret(PASSWORD, "new-secret");
        fx.save();
        let held = fx.spy.inner.holds(&conn.id, SecretKind::Password);
        let flag = fx.flag(&conn.id, SecretKind::Password);
        assert!(!held, "{what}: neither secret is left in the store");
        assert_eq!(held, flag, "{what}: the flag says what the store holds");
        assert!(ssh_form::is_open(&fx.app), "{what}");
        let text = fx.result();
        assert_eq!(text.len(), 1, "{what}");
        assert!(
            text[0].0.starts_with("Saved without the password"),
            "{what}: {text:?}"
        );
        assert_eq!(text[0].1, Tone::Error);
        assert!(
            fx.form().dialog.secret(PASSWORD).unwrap().is_empty(),
            "{what}"
        );
        assert!(
            !fx.form().dialog.secret(PASSWORD).unwrap().is_saved(),
            "{what}"
        );
        assert!(
            fx.form().dialog.disabled.is_empty(),
            "{what}: buttons back on"
        );
        assert!(
            matches!(fx.requests()[..], [FormRequest::Saved { id, .. }] if id == conn.id),
            "{what}"
        );
    }
}

/// SEC-S2-9: when the store's late answer may have stored the secret and the delete that
/// follows fails too, the entry keeps its flag: a stored secret never sits under a false flag.
#[test]
fn unsure_set_whose_delete_fails_keeps_the_flag() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.choose(1);
    fx.type_secret(PASSWORD, "pw");
    *fx.spy.late.lock().unwrap() = Some(StoreError::Timeout);
    fx.spy.inner.fail(MemOp::Delete, Some(StoreError::Timeout));
    fx.save();
    let id = match fx.requests()[..] {
        [FormRequest::Saved { id, .. }] => id,
        ref other => panic!("{other:?}"),
    };
    assert!(fx.spy.inner.holds(&id, SecretKind::Password));
    assert!(
        fx.flag(&id, SecretKind::Password),
        "flag kept with the secret"
    );
    assert!(ssh_form::is_open(&fx.app));
    // The form knows a secret may be stored: a new one typed later deletes it first.
    fx.spy.inner.fail(MemOp::Delete, None);
    *fx.spy.late.lock().unwrap() = None;
    fx.type_secret(PASSWORD, "pw2");
    fx.save();
    assert!(!ssh_form::is_open(&fx.app));
    assert_eq!(
        fx.deletes().len(),
        2,
        "the failed delete, then the one before the rewrite"
    );
    let list = fx.store().load().unwrap();
    let conn = list.get(&id).unwrap().conn.clone().unwrap();
    let got = crate::ssh_conn::secret_store::grant(&*fx.spy, &conn, SecretKind::Password)
        .unwrap()
        .unwrap();
    assert_eq!(got.expose(), b"pw2");
}

/// The entry is removed by another window while the keyring takes the typed secret: no secret
/// stays behind an entry nobody lists; one that cannot be deleted is on the pending list.
#[test]
fn a_secret_of_an_entry_removed_during_the_save_is_not_kept() {
    let cases = [(true, false), (true, true), (false, false), (false, true)];
    for (edit, stuck) in cases {
        let what = format!("edit {edit}, delete fails {stuck}");
        let mut fx = Fx::new(StoreKind::SecretService);
        if edit {
            let conn = fx.seed(AuthChoice::Password, Path::new(""));
            fx.open(Mode::Edit {
                id: conn.id,
                connected: false,
            });
        } else {
            fx.open(Mode::Add);
            fx.set(HOST, "h.example");
            fx.choose(1);
        }
        fx.type_secret(PASSWORD, "new-secret");
        let (release, gate) = mpsc::channel();
        *fx.spy.gate.lock().unwrap() = Some(gate);
        fx.form().dialog.set_focus(FormFocus::Field(NAME));
        fx.press(KeyCode::Enter);
        let end = std::time::Instant::now() + Duration::from_secs(20);
        // The worker takes the gate once the entry is written.
        while fx.spy.gate.lock().unwrap().is_some() {
            assert!(std::time::Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
        let id = fx.store().load().unwrap().entries[0]
            .conn
            .clone()
            .unwrap()
            .id;
        fx.store().remove(id, false).unwrap();
        if stuck {
            fx.spy.inner.fail(MemOp::Delete, Some(StoreError::Locked));
        }
        release.send(()).unwrap();
        ssh_form::finish_save(&mut fx.app);
        assert_eq!(
            fx.spy.inner.holds(&id, SecretKind::Password),
            stuck,
            "{what}"
        );
        let pending = fx.store().load().unwrap().pending_delete;
        assert_eq!(pending, if stuck { vec![id] } else { vec![] }, "{what}");
        assert!(ssh_form::is_open(&fx.app), "{what}");
        let gone = "Not saved: this connection was removed in another window.";
        assert_eq!(fx.result(), [(gone.to_string(), Tone::Error)], "{what}");
    }
}

/// SEC-S2-9: the flag is written with the entry, before the secret: a store file that cannot
/// be written after `set` leaves the secret stored and flagged, and the form closes.
#[test]
fn stored_secret_is_flagged_even_when_the_file_breaks_after_set() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.choose(1);
    fx.type_secret(PASSWORD, "pw");
    fx.spy.break_file.store(true, Ordering::SeqCst);
    fx.save();
    let id = match fx.requests()[..] {
        [FormRequest::Saved { id, .. }] => id,
        ref other => panic!("{other:?}"),
    };
    assert!(fx.spy.inner.holds(&id, SecretKind::Password));
    assert!(fx.flag(&id, SecretKind::Password));
    assert!(!ssh_form::is_open(&fx.app), "nothing failed");
}

/// SEC-S2-9: `set` refused and the flag cannot be turned off: the flag stays on with nothing
/// stored (the safe side), and the form does not claim a saved secret.
#[test]
fn refused_set_with_an_unwritable_file_leaves_no_secret() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.choose(1);
    fx.type_secret(PASSWORD, "pw");
    fx.spy.break_file.store(true, Ordering::SeqCst);
    fx.spy.inner.fail(MemOp::Set, Some(StoreError::Locked));
    fx.save();
    let id = match fx.requests()[..] {
        [FormRequest::Saved { id, .. }] => id,
        ref other => panic!("{other:?}"),
    };
    assert!(!fx.spy.inner.holds(&id, SecretKind::Password));
    assert!(ssh_form::is_open(&fx.app));
    assert!(!fx.form().dialog.secret(PASSWORD).unwrap().is_saved());
    assert!(fx.result()[0].0.contains("keyring locked"));
}

/// After a partial Save the form is the Edit form of the written entry, titled with its name.
#[test]
fn partial_save_retitles_the_form_as_edit() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    assert_eq!(fx.form().dialog.title, en("ssh_conn.form_add_title"));
    fx.set(NAME, "web-prod");
    fx.set(HOST, "h.example");
    fx.choose(1);
    fx.type_secret(PASSWORD, "pw");
    fx.spy.inner.fail(MemOp::Set, Some(StoreError::Locked));
    fx.save();
    assert!(matches!(fx.form().mode, Mode::Edit { .. }));
    assert_eq!(fx.form().dialog.title, "Edit web-prod");
    assert!(fx.draw(80, 24).join("\n").contains("Edit web-prod"));
}

/// D-SSH2-25: Save runs its keyring calls off the UI thread: the form shows "Saving…" with its
/// buttons off and takes no input until the outcome is applied by the background pass.
#[test]
fn save_runs_off_the_ui_thread_with_a_saving_line() {
    for lang in [Lang::En, Lang::Vi] {
        let mut fx = Fx::new(StoreKind::SecretService);
        fx.app.settings.language = lang;
        fx.open(Mode::Add);
        fx.set(HOST, "h.example");
        fx.choose(1);
        fx.type_secret(PASSWORD, "pw");
        let (release, gate) = mpsc::channel();
        *fx.spy.gate.lock().unwrap() = Some(gate);
        fx.form().dialog.set_focus(FormFocus::Field(NAME));
        fx.press(KeyCode::Enter);
        // The key returned while the store still waits.
        assert!(ssh_form::is_saving(&fx.app));
        let saving = i18n::t(lang, "ssh_conn.saving");
        assert_eq!(fx.result(), vec![(saving.to_owned(), Tone::Dim)]);
        assert!(fx.draw(80, 24).join("\n").contains(saving), "{lang:?}");
        assert_eq!(
            fx.form().dialog.disabled,
            vec![BTN_TEST, ssh_form::BTN_SAVE, ssh_form::BTN_CANCEL]
        );
        // Keys, paste and Esc do nothing meanwhile.
        fx.typed("x");
        fx.app.handle_paste("y");
        fx.press(KeyCode::Esc);
        assert!(ssh_form::is_open(&fx.app));
        assert!(fx.form().discard.is_none());
        assert_eq!(fx.form().dialog.text(NAME), Some(""));
        ssh_form::poll(&mut fx.app);
        assert!(ssh_form::is_saving(&fx.app), "nothing to apply yet");
        assert!(fx.requests().is_empty());
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while ssh_form::is_saving(&fx.app) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            crate::event_loop::background_pass(&mut fx.app, std::time::Instant::now());
        }
        assert!(
            !ssh_form::is_open(&fx.app),
            "{lang:?}: applied by the background pass"
        );
        assert!(matches!(fx.requests()[..], [FormRequest::Saved { .. }]));
        let list = fx.store().load().unwrap();
        let conn = list.entries[0].conn.clone().unwrap();
        assert!(conn.has_password && fx.spy.inner.holds(&conn.id, SecretKind::Password));
    }
}

/// A test answer that arrives while a Save runs ends the test but leaves the "Saving…" line:
/// the form never shows a test result with every button off and no sign of the Save.
#[test]
fn test_answer_during_a_save_keeps_the_saving_line() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.choose(1);
    fx.type_secret(PASSWORD, "pw");
    fx.form().dialog.set_focus(FormFocus::Button(BTN_TEST));
    fx.press(KeyCode::Enter);
    let form = match &fx.requests()[..] {
        [FormRequest::Test { form, .. }] => *form,
        other => panic!("{other:?}"),
    };
    let (release, gate) = mpsc::channel();
    *fx.spy.gate.lock().unwrap() = Some(gate);
    fx.form().dialog.set_focus(FormFocus::Field(NAME));
    fx.press(KeyCode::Enter);
    assert!(ssh_form::is_saving(&fx.app));
    let ok = TestOk {
        user: "deploy".into(),
        host: "h.example".into(),
        root_warning: false,
    };
    ssh_form::show_test_result(&mut fx.app, form, Ok(ok));
    let saving = i18n::t(Lang::En, "ssh_conn.saving");
    assert_eq!(fx.result(), vec![(saving.to_owned(), Tone::Dim)]);
    assert!(fx.draw(80, 24).join("\n").contains(saving));
    assert_eq!(
        fx.form().dialog.disabled,
        vec![BTN_TEST, ssh_form::BTN_SAVE, ssh_form::BTN_CANCEL]
    );
    release.send(()).unwrap();
    ssh_form::finish_save(&mut fx.app);
    assert!(!ssh_form::is_open(&fx.app), "the Save closes the form");
    assert!(matches!(fx.requests()[..], [FormRequest::Saved { .. }]));
}

/// The user and host of a test result are screen text: control sequences never reach it.
#[test]
fn test_result_user_and_host_are_sanitized() {
    let mut fx = Fx::new(StoreKind::SecretService);
    fx.open(Mode::Add);
    fx.set(HOST, "h.example");
    fx.form().dialog.set_focus(FormFocus::Button(BTN_TEST));
    fx.press(KeyCode::Enter);
    let form = match &fx.requests()[..] {
        [FormRequest::Test { form, .. }] => *form,
        other => panic!("{other:?}"),
    };
    let ok = TestOk {
        user: "dep\u{1b}]0;owned\u{7}loy".into(),
        host: "h\u{1b}[2J.example\u{202e}".into(),
        root_warning: false,
    };
    ssh_form::show_test_result(&mut fx.app, form, Ok(ok));
    let line = &fx.result()[0].0;
    assert!(line.starts_with("✓ Connected as dep"), "{line:?}");
    assert!(
        !line.chars().any(|c| c.is_control() || c == '\u{202e}'),
        "{line:?}"
    );
}

// ---- Snapshots (UI spec S3, AC-2, AC-11, SEC-S2-8, SEC-S2-27) -----------------------------

/// A canary secret of 3 characters and one of 40: never a real value (SEC-S2-27).
const SECRET_3: &str = "cn3";
const SECRET_40: &str = "canary-secret-of-forty-chars-0123456789!";

impl Fx {
    /// The drawn form at `cols`×`rows`, as a terminal whose backend is the snapshot subject.
    fn shot(&mut self, cols: u16, rows: u16) -> Terminal<TestBackend> {
        let mut t = Terminal::new(TestBackend::new(cols, rows)).unwrap();
        let app = &mut self.app;
        t.draw(|f| crate::ui::ssh_form::render(f, f.area(), app, &Theme::default()))
            .unwrap();
        t
    }

    fn lang(mut self, lang: Lang) -> Fx {
        self.app.settings.language = lang;
        self
    }
}

fn tag(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::Vi => "vi",
    }
}

/// Snapshots `fx` at each size as `<name>_<lang>_<cols>x<rows>`.
fn snap(fx: &mut Fx, name: &str, lang: Lang, sizes: &[(u16, u16)]) {
    for &(w, h) in sizes {
        let t = fx.shot(w, h);
        insta::assert_snapshot!(format!("{name}_{}_{w}x{h}", tag(lang)), t.backend());
    }
}

const S80: &[(u16, u16)] = &[(80, 24)];
const S80_160: &[(u16, u16)] = &[(80, 24), (160, 48)];

/// S3-a / S3-e: the add form with the default sign-in, with Password chosen, and with Key file.
#[test]
fn snapshot_add_forms() {
    for lang in [Lang::En, Lang::Vi] {
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        snap(&mut fx, "s3a_add_default", lang, S80_160);
        fx.choose(1);
        snap(&mut fx, "s3a_add_password", lang, S80_160);
        fx.choose(2);
        snap(&mut fx, "s3a_add_key", lang, S80);
    }
}

/// S3: the store line follows the store found (SEC-S2-6/7).
#[test]
fn snapshot_store_lines() {
    for lang in [Lang::En, Lang::Vi] {
        for (kind, name) in [
            (StoreKind::SessionKeyring, "session"),
            (StoreKind::RunKeyring, "run"),
            (StoreKind::None, "none"),
        ] {
            let mut fx = Fx::new(kind).lang(lang);
            fx.open(Mode::Add);
            fx.choose(1);
            snap(&mut fx, &format!("s3_store_{name}"), lang, S80);
        }
    }
}

/// S3-b: connected edit, host changed, so the saved password is dropped and asked again.
#[test]
fn snapshot_edit_connected_host_changed() {
    for lang in [Lang::En, Lang::Vi] {
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        let conn = fx.seed(AuthChoice::Password, Path::new(""));
        fx.open(Mode::Edit {
            id: conn.id,
            connected: true,
        });
        snap(&mut fx, "s3b_edit_saved", lang, S80);
        fx.set(HOST, "host2.example");
        fx.form().dialog.set_focus(FormFocus::Field(PASSWORD));
        snap(&mut fx, "s3b_edit_host_changed", lang, S80);
    }
}

/// S3-c: Save with an invalid host and port: the first invalid field has the focus and its
/// message, the other gets `!`.
#[test]
fn snapshot_validation() {
    for lang in [Lang::En, Lang::Vi] {
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(NAME, "web-prod");
        fx.set(HOST, "-oProxyCommand=x");
        fx.set(PORT, "99999");
        fx.save();
        snap(&mut fx, "s3c_invalid_host_port", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.save();
        snap(&mut fx, "s3c_host_required", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(HOST, "host1.example");
        fx.choose(1);
        fx.save();
        snap(&mut fx, "s3c_password_required", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(NAME, &"n".repeat(65));
        fx.set(HOST, "host1.example");
        fx.save();
        snap(&mut fx, "s3c_name_too_long", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.seed(AuthChoice::Default, Path::new(""));
        fx.open(Mode::Add);
        fx.set(NAME, "web-prod");
        fx.set(HOST, "host2.example");
        fx.save();
        snap(&mut fx, "s3c_name_taken", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(HOST, "host1.example");
        fx.set(USER, "root");
        fx.press(KeyCode::Tab);
        snap(&mut fx, "s3c_root_user_warning", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(HOST, "host1.example");
        fx.choose(2);
        fx.set(KEY_FILE, "/home/user/.ssh/id_missing");
        fx.save();
        snap(&mut fx, "s3c_key_missing", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(HOST, "host1.example");
        fx.choose(2);
        fx.set(KEY_FILE, "/home/user/.ssh/id_test.pub");
        fx.save();
        // A `.pub` name is refused before the disk is read, so no file and no temp path is involved.
        snap(&mut fx, "s3c_key_public", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(HOST, "host1.example");
        fx.set(START, "relative/dir");
        fx.save();
        snap(&mut fx, "s3c_start_folder", lang, S80);
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(HOST, "2001:db8::1");
        fx.save();
        snap(&mut fx, "s3c_ipv6", lang, S80);
    }
}

/// S3-d: the test result line in each state (running, ok, root warning, rejected, key changed).
#[test]
fn snapshot_test_results() {
    for lang in [Lang::En, Lang::Vi] {
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(HOST, "host1.example");
        fx.set(USER, "deploy");
        let shot = |fx: &mut Fx, name: &str, show: &dyn Fn(&mut Fx, u64)| {
            fx.form().dialog.set_focus(FormFocus::Button(BTN_TEST));
            fx.press(KeyCode::Enter);
            let form = match &fx.requests()[..] {
                [FormRequest::Test { form, .. }] => *form,
                other => panic!("{other:?}"),
            };
            show(fx, form);
            snap(fx, name, lang, S80);
        };
        shot(&mut fx, "s3d_testing", &|_, _| {});
        // The running test ends before the next one starts.
        let running = fx.form().dialog.result.len();
        assert_eq!(running, 1);
        let id = fx.form().id;
        ssh_form::show_test_result(&mut fx.app, id, Err((Fail::Offline, None)));
        let ok = |root: bool| TestOk {
            user: if root { "root" } else { "deploy" }.into(),
            host: "host1.example".into(),
            root_warning: root,
        };
        shot(&mut fx, "s3d_ok", &|fx, f| {
            ssh_form::show_test_result(&mut fx.app, f, Ok(ok(false)))
        });
        shot(&mut fx, "s3d_ok_root", &|fx, f| {
            ssh_form::show_test_result(&mut fx.app, f, Ok(ok(true)))
        });
        shot(&mut fx, "s3d_rejected", &|fx, f| {
            ssh_form::show_test_result(
                &mut fx.app,
                f,
                Err((Fail::Rejected(Rejected::Password), Some("raw ssh".into()))),
            )
        });
        shot(&mut fx, "s3d_key_changed", &|fx, f| {
            let hint = "ssh-keygen -R host1.example".to_string();
            ssh_form::show_test_result(&mut fx.app, f, Err((Fail::HostKeyChanged { hint }, None)))
        });
    }
}

/// S3-f: Discard changes? over the form.
#[test]
fn snapshot_discard_changes() {
    for lang in [Lang::En, Lang::Vi] {
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        fx.open(Mode::Add);
        fx.set(HOST, "host1.example");
        fx.press(KeyCode::Esc);
        assert!(fx.form().discard.is_some());
        snap(&mut fx, "s3f_discard", lang, S80_160);
    }
}

/// SEC-S2-8: a 3-character and a 40-character secret draw the same cells (8 bullets); the
/// typed text never shows. A saved value draws the mask with its suffix.
#[test]
fn snapshot_secret_mask_is_length_blind() {
    for lang in [Lang::En, Lang::Vi] {
        for (kind, auth, field, name) in [
            (SecretKind::Password, 1, PASSWORD, "password"),
            (SecretKind::Passphrase, 2, PASSPHRASE, "passphrase"),
        ] {
            let mut cells = Vec::new();
            let mut cursors = Vec::new();
            for s in [SECRET_3, SECRET_40] {
                let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
                fx.open(Mode::Add);
                fx.choose(auth);
                fx.type_secret(field, s);
                let mut t = fx.shot(80, 24);
                let text = t.backend().to_string();
                assert!(!text.contains(s), "the typed secret is on screen");
                assert_eq!(text.matches("••••••••").count(), 1, "{text}");
                assert!(!text.contains("•••••••••"), "more than 8 bullets: {text}");
                if s == SECRET_3 {
                    insta::assert_snapshot!(
                        format!("s3_mask_{name}_{}_80x24", tag(lang)),
                        t.backend()
                    );
                }
                cells.push(text);
                cursors.push(t.get_cursor_position().unwrap());
            }
            assert_eq!(cells[0], cells[1], "{lang:?} {kind:?}");
            assert_eq!(cursors[0], cursors[1], "cursor moved with the length");
        }
        let mut fx = Fx::new(StoreKind::SecretService).lang(lang);
        let conn = fx.seed(AuthChoice::Password, Path::new(""));
        fx.open(Mode::Edit {
            id: conn.id,
            connected: false,
        });
        let t = fx.shot(80, 24);
        let text = t.backend().to_string();
        assert!(!text.contains("old-secret"));
        insta::assert_snapshot!(format!("s3_mask_saved_{}_80x24", tag(lang)), t.backend());
    }
}
