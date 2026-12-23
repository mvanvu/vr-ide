//! The add / edit form of a saved SSH connection (UI spec S3): opening, keys, paste, clicks,
//! validation, Save with the secret binding rule (SEC-S2-9), Test connection requests and their
//! result line, and the Discard question.
//!
//! The form never talks to the connection registry: Test, a cancelled test and a finished Save
//! are queued as [`FormRequest`]s for the owner, which answers a test with
//! [`show_test_result`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;

use crossterm::event::{KeyEvent, MouseEvent};

use crate::app::App;
use crate::i18n::{self, Lang};
use crate::ssh_conn::model::{
    ConnId, Fail, Rejected, SavedConnection, Secret, SecretKind, SecretStore, StoreError,
    StoreKind, StoredSecret, TestOk,
};
use crate::ssh_conn::secret_store::{binding, take_back};
use crate::ssh_conn::store::{self, AuthChoice, Draft, Field, List, Problem, SaveError, Store};
use crate::ui::dialog::{
    ConfirmDialog, DialogWidget, FormDialog, FormEvent, FormField, FormFocus, FormLine, Outcome,
    Tone,
};

/// Field indexes of the form, in Tab order.
pub const NAME: usize = 0;
pub const HOST: usize = 1;
pub const PORT: usize = 2;
pub const USER: usize = 3;
pub const AUTH: usize = 4;
pub const PASSWORD: usize = 5;
pub const KEY_FILE: usize = 6;
pub const PASSPHRASE: usize = 7;
pub const START: usize = 8;

/// Button indexes.
pub const BTN_TEST: usize = 0;
pub const BTN_SAVE: usize = 1;
pub const BTN_CANCEL: usize = 2;

/// The port a new form starts with.
const DEFAULT_PORT: &str = "22";

/// Form ids, so that a late test result never reaches another form.
static NEXT_FORM: AtomicU64 = AtomicU64::new(1);

/// What the form opens for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Add,
    /// `connected`: the entry is connected now (the S3-b note).
    Edit {
        id: ConnId,
        connected: bool,
    },
}

impl Mode {
    fn id(self) -> Option<ConnId> {
        match self {
            Mode::Add => None,
            Mode::Edit { id, .. } => Some(id),
        }
    }
}

/// What the form asks its owner to do.
#[derive(Debug)]
pub enum FormRequest {
    /// Test the form's current values: `entry` is validated, `typed` is the typed secret of
    /// the chosen sign-in (a copy held in a zeroized [`Secret`]).
    Test {
        form: u64,
        entry: SavedConnection,
        typed: Option<Secret>,
    },
    /// The form closed while its test ran.
    CancelTest { form: u64 },
    /// The entry `id` was written. `binding_changed`: host, port, user, sign-in or key file
    /// changed, so a secret held in memory for it must go.
    Saved { id: ConnId, binding_changed: bool },
}

/// The window's form slot (`App.ssh.form`).
#[derive(Debug, Default)]
pub struct FormState {
    pub open: Option<Form>,
    /// Requests the owner has not taken yet ([`take_requests`]).
    pub requests: Vec<FormRequest>,
    /// The Save that runs now; it outlives a form that is replaced meanwhile.
    pub saving: Option<Saving>,
}

/// One open form.
pub struct Form {
    pub id: u64,
    pub mode: Mode,
    pub dialog: FormDialog,
    /// The Discard question (S3-f) over the form.
    pub discard: Option<DialogWidget>,
    /// The saved entry of an Edit form (`None`: Add, or an entry that failed at load).
    old: Option<SavedConnection>,
    /// The values the form opened with.
    initial: Draft,
    secrets: Arc<dyn SecretStore>,
    store: Store,
    list: List,
    home: PathBuf,
    /// The secret field was edited (typed, pasted or cleared): the saved mark stays off.
    touched_password: bool,
    touched_passphrase: bool,
    testing: bool,
    /// The id a new entry is tested under (stable over the form's tests).
    test_id: Option<ConnId>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form")
            .field("id", &self.id)
            .field("mode", &self.mode)
            .field("testing", &self.testing)
            .finish_non_exhaustive()
    }
}

/// True while a form is open (it takes every key).
pub fn is_open(app: &App) -> bool {
    app.ssh.form.open.is_some()
}

/// The requests queued since the last call.
pub fn take_requests(app: &mut App) -> Vec<FormRequest> {
    std::mem::take(&mut app.ssh.form.requests)
}

/// Opens the form. `secrets` is the window's secret store (its kind picks the store line).
/// False when nothing opened: no state folder, the store file is refused, or the entry is gone.
pub fn open_form(app: &mut App, mode: Mode, secrets: Arc<dyn SecretStore>) -> bool {
    let Some(state) = app.state_dir.clone() else {
        return false;
    };
    let store = Store::new(&state);
    let Ok(list) = store.load() else {
        return false;
    };
    let (initial, old, name) = match mode {
        Mode::Add => (
            Draft {
                port: DEFAULT_PORT.to_owned(),
                ..Draft::default()
            },
            None,
            None,
        ),
        Mode::Edit { id, .. } => {
            let Some(entry) = list.get(&id) else {
                return false;
            };
            let name = crate::ui::safe_text::sanitize(entry.name());
            (entry.draft.clone(), entry.conn.clone().ok(), Some(name))
        }
    };
    let lang = app.lang();
    let dialog = build_dialog(lang, mode, &initial, name.as_deref());
    let mut form = Form {
        id: NEXT_FORM.fetch_add(1, Ordering::Relaxed),
        mode,
        dialog,
        discard: None,
        old,
        initial,
        secrets,
        store,
        list,
        home: crate::session::home_dir().unwrap_or_default(),
        touched_password: false,
        touched_passphrase: false,
        testing: false,
        test_id: None,
    };
    form.sync(lang);
    app.explorer.menu = None;
    app.ssh.form.open = Some(form);
    app.dirty = true;
    true
}

fn build_dialog(lang: Lang, mode: Mode, d: &Draft, name: Option<&str>) -> FormDialog {
    let auth = match d.auth {
        AuthChoice::Default => 0,
        AuthChoice::Password => 1,
        AuthChoice::Key => 2,
    };
    let fields = vec![
        FormField::text(
            i18n::t(lang, "ssh_conn.f_name"),
            &d.name,
            i18n::t(lang, "ssh_conn.ph_name"),
        ),
        FormField::text(i18n::t(lang, "ssh_conn.f_host"), &d.host, ""),
        FormField::number(i18n::t(lang, "ssh_conn.f_port"), &d.port, 6),
        FormField::text(
            i18n::t(lang, "ssh_conn.f_user"),
            &d.user,
            i18n::t(lang, "ssh_conn.ph_user"),
        ),
        FormField::radio(
            i18n::t(lang, "ssh_conn.f_auth"),
            &[
                i18n::t(lang, "ssh_conn.auth_default"),
                i18n::t(lang, "ssh_conn.auth_password"),
                i18n::t(lang, "ssh_conn.auth_key"),
            ],
            auth,
        ),
        FormField::secret(
            i18n::t(lang, "ssh_conn.f_password"),
            d.has_password && d.auth == AuthChoice::Password,
            "",
            i18n::t(lang, "ssh_conn.ph_saved"),
        ),
        FormField::text(
            i18n::t(lang, "ssh_conn.f_key_file"),
            &d.identity_file,
            i18n::t(lang, "ssh_conn.ph_key"),
        ),
        FormField::secret(
            i18n::t(lang, "ssh_conn.f_passphrase"),
            d.has_passphrase && d.auth == AuthChoice::Key,
            i18n::t(lang, "ssh_conn.ph_passphrase"),
            i18n::t(lang, "ssh_conn.ph_saved"),
        ),
        FormField::text(
            i18n::t(lang, "ssh_conn.f_start"),
            &d.start_folder,
            i18n::t(lang, "ssh_conn.ph_start"),
        ),
    ];
    let title = match (mode, name) {
        (Mode::Edit { .. }, Some(name)) => {
            i18n::tf(lang, "ssh_conn.form_edit_title", &[("name", &name)])
        }
        _ => i18n::t(lang, "ssh_conn.form_add_title").to_owned(),
    };
    let mut dialog = FormDialog::new(
        title,
        fields,
        &[
            i18n::t(lang, "ssh_conn.btn_test"),
            i18n::t(lang, "dialog.save"),
            i18n::t(lang, "dialog.cancel"),
        ],
        BTN_SAVE,
    );
    dialog.left_buttons = 1;
    dialog.keys_hint = i18n::t(lang, "ssh_conn.form_keys").to_owned();
    if let Mode::Edit {
        connected: true, ..
    } = mode
    {
        dialog.top = vec![FormLine::new(
            i18n::t(lang, "ssh_conn.note_connected"),
            Tone::Plain,
        )];
    }
    dialog
}

/// The key file path named in the missing / public key messages: the typed text with `~/`
/// shown as the home folder. Text only; what is saved and compared comes from
/// [`store::resolve`].
fn shown_key_path(text: &str, home: &Path) -> String {
    match text.strip_prefix("~/") {
        Some(rest) => home.join(rest).display().to_string(),
        None => text.to_owned(),
    }
}

fn secret_field(kind: SecretKind) -> usize {
    match kind {
        SecretKind::Password => PASSWORD,
        SecretKind::Passphrase => PASSPHRASE,
    }
}

fn secret_word(lang: Lang, kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::Password => i18n::t(lang, "ssh_conn.secret_password"),
        SecretKind::Passphrase => i18n::t(lang, "ssh_conn.secret_passphrase"),
    }
}

impl Form {
    /// The form's values as text.
    pub fn draft(&self) -> Draft {
        let text = |i| self.dialog.text(i).unwrap_or_default().to_owned();
        Draft {
            name: text(NAME),
            host: text(HOST),
            port: text(PORT),
            user: text(USER),
            auth: self.auth(),
            identity_file: text(KEY_FILE),
            start_folder: text(START),
            has_password: false,
            has_passphrase: false,
        }
    }

    fn auth(&self) -> AuthChoice {
        match self.dialog.chosen(AUTH) {
            Some(1) => AuthChoice::Password,
            Some(2) => AuthChoice::Key,
            _ => AuthChoice::Default,
        }
    }

    /// The sign-in that uses a secret of `kind`.
    fn uses(&self, kind: SecretKind) -> bool {
        match kind {
            SecretKind::Password => self.auth() == AuthChoice::Password,
            SecretKind::Passphrase => self.auth() == AuthChoice::Key,
        }
    }

    /// The saved entry holds a secret of `kind` (by the store's flags).
    fn had(&self, kind: SecretKind) -> bool {
        match kind {
            SecretKind::Password => self.initial.has_password,
            SecretKind::Passphrase => self.initial.has_passphrase,
        }
    }

    fn touched(&self, kind: SecretKind) -> bool {
        match kind {
            SecretKind::Password => self.touched_password,
            SecretKind::Passphrase => self.touched_passphrase,
        }
    }

    fn typed(&self, kind: SecretKind) -> bool {
        self.dialog
            .secret(secret_field(kind))
            .is_some_and(|s| !s.is_empty())
    }

    /// The values the secret of `kind` is bound to differ from the saved entry (SEC-S2-9): the
    /// binding digest of the form's values, read as the store saves them, is not the saved
    /// entry's (host, port, user, sign-in, and for a passphrase the key file). An entry that
    /// failed at load has no binding to keep; bound values that are not valid differ too.
    pub fn binding_differs(&self, kind: SecretKind) -> bool {
        let Some(old) = &self.old else {
            return true;
        };
        // Name and start folder are not bound: left out, their problems do not count.
        let bound = |d: Draft| Draft {
            name: String::new(),
            start_folder: String::new(),
            has_password: false,
            has_passphrase: false,
            ..d
        };
        let draft = bound(self.draft());
        // The saved text unchanged keeps the binding, even when its key file is gone now.
        if draft == bound(self.initial.clone()) {
            return false;
        }
        match store::resolve(&draft, old.id, &self.home) {
            Ok(new) => binding(&new, kind) != binding(old, kind),
            Err(_) => true,
        }
    }

    /// The stored secret of `kind` stays as it is on Save: it exists, its sign-in is chosen,
    /// its binding is unchanged and its field was not edited.
    fn kept(&self, kind: SecretKind) -> bool {
        self.had(kind) && self.uses(kind) && !self.touched(kind) && !self.binding_differs(kind)
    }

    fn changed(&self) -> bool {
        let (a, b) = (self.draft(), &self.initial);
        (
            a.name,
            a.host,
            a.port,
            a.user,
            a.auth,
            a.identity_file,
            a.start_folder,
        ) != (
            b.name.clone(),
            b.host.clone(),
            b.port.clone(),
            b.user.clone(),
            b.auth,
            b.identity_file.clone(),
            b.start_folder.clone(),
        ) || self.touched_password
            || self.touched_passphrase
            || self.typed(SecretKind::Password)
            || self.typed(SecretKind::Passphrase)
    }

    /// Brings the derived parts up to date: rows of the chosen sign-in, the store line, the
    /// saved marks and binding notes, and the root warning of a User field that has no focus.
    fn sync(&mut self, lang: Lang) {
        let auth = self.auth();
        self.dialog.fields[PASSWORD].hidden = auth != AuthChoice::Password;
        self.dialog.fields[KEY_FILE].hidden = auth != AuthChoice::Key;
        self.dialog.fields[PASSPHRASE].hidden = auth != AuthChoice::Key;
        self.dialog.footer = vec![self.store_line(lang)];
        for kind in [SecretKind::Password, SecretKind::Passphrase] {
            let i = secret_field(kind);
            let saved = self.had(kind) && !self.binding_differs(kind);
            if !self.touched(kind)
                && let Some(s) = self.dialog.secret_mut(i)
            {
                s.set_saved(saved);
            }
            let note = self.had(kind) && !saved && !self.typed(kind) && !self.touched(kind);
            let field = &mut self.dialog.fields[i];
            field.messages.retain(|m| m.tone != Tone::Warning);
            if note {
                let text = i18n::tf(
                    lang,
                    "ssh_conn.note_secret_dropped",
                    &[("secret", &secret_word(lang, kind))],
                );
                field.messages.push(FormLine::new(text, Tone::Warning));
            }
        }
        if self.dialog.focus() != FormFocus::Field(USER) {
            self.root_warning(lang);
        }
    }

    /// The A9 warning under User when it is `root`.
    fn root_warning(&mut self, lang: Lang) {
        let root = self.dialog.text(USER) == Some("root");
        let field = &mut self.dialog.fields[USER];
        field.messages.retain(|m| m.tone != Tone::Warning);
        if root {
            field.messages.push(FormLine::new(
                i18n::t(lang, "ssh_conn.v_user_root"),
                Tone::Warning,
            ));
        }
    }

    /// Where a secret of the chosen sign-in is kept (SEC-S2-6/7), from the store probe.
    fn store_line(&self, lang: Lang) -> FormLine {
        if self.auth() == AuthChoice::Default {
            return FormLine::new(i18n::t(lang, "ssh_conn.store_default"), Tone::Dim);
        }
        match self.secrets.kind() {
            StoreKind::SecretService => {
                FormLine::new(i18n::t(lang, "ssh_conn.store_keyring"), Tone::Dim)
            }
            StoreKind::SessionKeyring => {
                FormLine::new(i18n::t(lang, "ssh_conn.store_session"), Tone::Warning)
            }
            StoreKind::RunKeyring => {
                FormLine::new(i18n::t(lang, "ssh_conn.store_run"), Tone::Warning)
            }
            StoreKind::None => FormLine::new(i18n::t(lang, "ssh_conn.store_none"), Tone::Error),
        }
    }

    /// Checks the form the way Save does: the store's rules, then the secret rules. Marks every
    /// invalid field, gives the first one the focus and its message. True when valid.
    fn validate(&mut self, lang: Lang, draft: &Draft, need_store: bool) -> bool {
        for f in &mut self.dialog.fields {
            f.invalid = false;
            f.messages.retain(|m| m.tone != Tone::Error);
        }
        let mut found: Vec<(usize, String)> =
            match store::check(draft, self.mode.id(), &self.list, &self.home) {
                Ok(()) => Vec::new(),
                Err(problems) => problems
                    .iter()
                    .map(|p| (field_index(p.field()), self.message(lang, *p, draft)))
                    .collect(),
            };
        if draft.auth == AuthChoice::Password
            && !self.typed(SecretKind::Password)
            && !self.kept(SecretKind::Password)
        {
            found.push((
                PASSWORD,
                i18n::t(lang, "ssh_conn.v_password_empty").to_owned(),
            ));
        } else if need_store && self.secrets.kind() == StoreKind::None {
            let kind = match draft.auth {
                AuthChoice::Password => Some(SecretKind::Password),
                AuthChoice::Key
                    if self.typed(SecretKind::Passphrase) || self.kept(SecretKind::Passphrase) =>
                {
                    Some(SecretKind::Passphrase)
                }
                _ => None,
            };
            if let Some(kind) = kind {
                found.push((
                    secret_field(kind),
                    i18n::t(lang, "ssh_conn.store_none").to_owned(),
                ));
            }
        }
        found.sort_by_key(|(i, _)| *i);
        let Some((first, text)) = found.first().cloned() else {
            return true;
        };
        for (i, _) in &found {
            self.dialog.fields[*i].invalid = true;
        }
        self.dialog.fields[first]
            .messages
            .push(FormLine::new(text, Tone::Error));
        self.dialog.set_focus(FormFocus::Field(first));
        false
    }

    fn message(&self, lang: Lang, p: Problem, draft: &Draft) -> String {
        let path = || shown_key_path(&draft.identity_file, &self.home);
        match p {
            Problem::NameBad => i18n::t(lang, "ssh_conn.v_name_bad").to_owned(),
            Problem::NameTaken => {
                let name = crate::ui::safe_text::sanitize(&draft.name);
                i18n::tf(lang, "ssh_conn.v_name_taken", &[("name", &name)])
            }
            Problem::HostMissing => i18n::t(lang, "ssh_conn.v_host_empty").to_owned(),
            Problem::HostBad => i18n::t(lang, "ssh_conn.v_host_bad").to_owned(),
            Problem::HostV6 => i18n::t(lang, "ssh_conn.v_host_ipv6").to_owned(),
            Problem::PortBad => i18n::t(lang, "ssh_conn.v_port").to_owned(),
            Problem::UserBad => i18n::t(lang, "ssh_conn.v_user_bad").to_owned(),
            Problem::KeyFileBad | Problem::AuthBad => {
                i18n::t(lang, "ssh_conn.v_key_path").to_owned()
            }
            Problem::KeyFileMissing => {
                i18n::tf(lang, "ssh_conn.v_key_missing", &[("path", &path())])
            }
            Problem::KeyFilePublic => i18n::tf(lang, "ssh_conn.v_key_public", &[("path", &path())]),
            Problem::StartFolderBad => i18n::t(lang, "ssh_conn.v_start_bad").to_owned(),
        }
    }

    /// Error text in the result row (Save failures); the test result row is replaced too.
    fn result_error(&mut self, text: String) {
        self.dialog.result = vec![FormLine::new(text, Tone::Error)];
    }
}

fn field_index(f: Field) -> usize {
    match f {
        Field::Name => NAME,
        Field::Host => HOST,
        Field::Port => PORT,
        Field::User => USER,
        Field::Auth => AUTH,
        Field::KeyFile => KEY_FILE,
        Field::StartFolder => START,
    }
}

/// A key for the open form (or its Discard question). False when no form is open.
pub fn handle_key(app: &mut App, key: &KeyEvent, now: Instant) -> bool {
    let Some(form) = app.ssh.form.open.as_mut() else {
        return false;
    };
    // While a Save runs the form takes no input (its buttons are off, "Saving…" shows).
    if app.ssh.form.saving.is_some() {
        return true;
    }
    if let Some(d) = form.discard.as_mut() {
        let outcome = d.handle_key_at(key, now);
        answer_discard(app, outcome);
        return true;
    }
    let event = form.dialog.handle_key(key);
    on_event(app, event);
    true
}

/// A paste into the open form. False when no form is open.
pub fn handle_paste(app: &mut App, text: &str) -> bool {
    let Some(form) = app.ssh.form.open.as_mut() else {
        return false;
    };
    if form.discard.is_some() || app.ssh.form.saving.is_some() {
        return true;
    }
    let event = form.dialog.handle_paste(text);
    on_event(app, event);
    true
}

/// A left click at the cell would act on the open form or its discard question.
pub(crate) fn click_target(app: &App, x: u16, y: u16, now: Instant) -> bool {
    let Some(form) = app.ssh.form.open.as_ref() else {
        return false;
    };
    if app.ssh.form.saving.is_some() {
        return false;
    }
    match &form.discard {
        Some(d) => d.click_target(x, y, now),
        None => form.dialog.click_target(x, y),
    }
}

/// A mouse event while the form is open; the form is modal, so a click outside does nothing.
pub fn handle_mouse(app: &mut App, ev: &MouseEvent, now: Instant) -> bool {
    let Some(form) = app.ssh.form.open.as_mut() else {
        return false;
    };
    if app.ssh.form.saving.is_some() {
        return true;
    }
    if let Some(d) = form.discard.as_mut() {
        let outcome = d.handle_mouse_at(ev, now);
        answer_discard(app, outcome);
        return true;
    }
    let event = form.dialog.handle_mouse(ev);
    on_event(app, event);
    true
}

fn on_event(app: &mut App, event: FormEvent) {
    let lang = app.lang();
    app.dirty = true;
    match event {
        FormEvent::Pressed(BTN_TEST) => test(app),
        FormEvent::Pressed(BTN_SAVE) => save(app),
        FormEvent::Pressed(_) | FormEvent::Cancelled => cancel(app),
        FormEvent::CopyRefused => app.info(app.t("ssh_conn.secret_no_copy")),
        FormEvent::Changed(i) => {
            if let Some(form) = app.ssh.form.open.as_mut() {
                if i == PASSWORD {
                    form.touched_password = true;
                } else if i == PASSPHRASE {
                    form.touched_passphrase = true;
                }
                form.sync(lang);
            }
        }
        FormEvent::None => {
            if let Some(form) = app.ssh.form.open.as_mut() {
                form.sync(lang);
            }
        }
    }
}

fn answer_discard(app: &mut App, outcome: Outcome) {
    match outcome {
        Outcome::Chosen(0) => close(app),
        Outcome::Pending => {}
        _ => {
            if let Some(form) = app.ssh.form.open.as_mut() {
                form.discard = None;
            }
        }
    }
    app.dirty = true;
}

/// Esc or [Cancel]: closes an unchanged form, asks S3-f first on a changed one.
fn cancel(app: &mut App) {
    let lang = app.lang();
    let Some(form) = app.ssh.form.open.as_mut() else {
        return;
    };
    if !form.changed() {
        close(app);
        return;
    }
    let ask = ConfirmDialog::new(
        i18n::t(lang, "ssh_conn.discard_title"),
        i18n::t(lang, "ssh_conn.discard_ask"),
        &[
            i18n::t(lang, "dialog.discard"),
            i18n::t(lang, "ssh_conn.keep_editing"),
        ],
    )
    .starting_on(1);
    form.discard = Some(DialogWidget::Confirm(ask));
}

/// Closes the form: secret buffers wiped, a running test cancelled.
fn close(app: &mut App) {
    if let Some(mut form) = app.ssh.form.open.take() {
        form.dialog.clear_secrets();
        if form.testing {
            app.ssh
                .form
                .requests
                .push(FormRequest::CancelTest { form: form.id });
        }
    }
    app.dirty = true;
}

/// [Test connection]: validates, then queues a test of the current values (S3-d).
fn test(app: &mut App) {
    let lang = app.lang();
    let Some(form) = app.ssh.form.open.as_mut() else {
        return;
    };
    if form.testing {
        return;
    }
    let mut draft = form.draft();
    draft.has_password = form.kept(SecretKind::Password);
    draft.has_passphrase = form.kept(SecretKind::Passphrase);
    if !form.validate(lang, &draft, false) {
        return;
    }
    let id = match form.mode.id().or(form.test_id) {
        Some(id) => id,
        None => match ConnId::random() {
            Ok(id) => {
                form.test_id = Some(id);
                id
            }
            Err(_) => return,
        },
    };
    let entry = match store::resolve(&draft, id, &form.home) {
        Ok(entry) => entry,
        // `validate` passed the same draft just now: only a key file removed since then.
        Err(_) => {
            form.validate(lang, &draft, false);
            return;
        }
    };
    let typed = match draft.auth {
        AuthChoice::Password => copy_secret(&mut form.dialog, PASSWORD),
        AuthChoice::Key => copy_secret(&mut form.dialog, PASSPHRASE),
        AuthChoice::Default => None,
    };
    form.testing = true;
    form.dialog.disabled = vec![BTN_TEST];
    form.dialog.result = vec![FormLine::new(
        i18n::t(lang, "ssh_conn.test_running"),
        Tone::Dim,
    )];
    let request = FormRequest::Test {
        form: form.id,
        entry,
        typed,
    };
    app.ssh.form.requests.push(request);
}

/// A copy of field `i`'s typed secret for a test; the field keeps its value. The bytes move
/// out and back without passing through any buffer that is not zeroized.
fn copy_secret(dialog: &mut FormDialog, i: usize) -> Option<Secret> {
    let value = dialog.take_secret(i)?;
    let copy = Secret::new(value.expose().to_vec());
    if let (Ok(text), Some(field)) = (std::str::from_utf8(value.expose()), dialog.secret_mut(i)) {
        field.insert_str(text);
    }
    Some(copy)
}

/// The owner's answer to a [`FormRequest::Test`] of form `form`: the S3-d result line. An
/// answer for a form that is closed or replaced is dropped. While a Save runs the answer only
/// ends the test: the result line keeps saying "Saving…" until the Save's outcome replaces it.
pub fn show_test_result(app: &mut App, form: u64, result: Result<TestOk, (Fail, Option<String>)>) {
    let lang = app.lang();
    let Some(f) = app.ssh.form.open.as_mut() else {
        return;
    };
    if f.id != form || !f.testing {
        return;
    }
    f.testing = false;
    app.dirty = true;
    if app.ssh.form.saving.is_some() {
        return;
    }
    f.dialog.disabled = buttons_off(f.testing, false);
    f.dialog.result = match result {
        Ok(ok) => {
            // The user can come from the ssh_config `User`: never trusted as screen text.
            let user = crate::ui::safe_text::sanitize(&ok.user);
            let host = crate::ui::safe_text::sanitize(&ok.host);
            let mut lines = vec![FormLine::new(
                format!(
                    "✓ {}",
                    i18n::tf(
                        lang,
                        "ssh_conn.test_ok",
                        &[("user", &user), ("host", &host)]
                    )
                ),
                Tone::Ok,
            )];
            if ok.root_warning {
                lines.push(FormLine::new(
                    format!("  {}", i18n::t(lang, "ssh_conn.v_user_root")),
                    Tone::Warning,
                ));
            }
            lines
        }
        // Only the fixed class text: never ssh's own words (SEC-S2-20).
        Err((fail, _details)) => {
            let reason = fail_text(lang, &fail);
            vec![FormLine::new(
                format!(
                    "✗ {}",
                    i18n::tf(lang, "ssh_conn.test_failed", &[("reason", &reason)])
                ),
                Tone::Error,
            )]
        }
    };
}

/// The fixed long text of a failure (S1's long form without its action), plus the changed-key
/// hint built from validated fields.
pub fn fail_text(lang: Lang, fail: &Fail) -> String {
    let text = match fail {
        Fail::Offline => i18n::t(lang, "ssh_conn.st_offline"),
        Fail::Rejected(Rejected::Password) => i18n::t(lang, "ssh_conn.st_password_rejected"),
        Fail::Rejected(Rejected::Key) => i18n::t(lang, "ssh_conn.st_key_rejected"),
        Fail::Rejected(Rejected::Passphrase) => i18n::t(lang, "ssh_conn.st_passphrase_wrong"),
        Fail::HostKeyUnknown => i18n::t(lang, "ssh_conn.test_hk_cancelled"),
        Fail::HostKeyChanged { hint } => {
            let changed = i18n::t(lang, "ssh_conn.st_host_key_changed");
            if hint.is_empty() {
                changed
            } else {
                return format!("{changed}: {}", crate::ui::safe_text::sanitize(hint));
            }
        }
        Fail::HostKeyCheckFailed => i18n::t(lang, "ssh_conn.st_hk_check_failed"),
        Fail::HostKeyDnsMismatch => i18n::t(lang, "ssh_conn.st_hk_dns_mismatch"),
        Fail::KeyringLocked => i18n::t(lang, "ssh_conn.st_keyring_locked"),
        Fail::SecretMismatch(kind) => {
            return i18n::tf(
                lang,
                "ssh_conn.st_mismatch",
                &[("secret", &secret_word(lang, *kind))],
            );
        }
        Fail::InvalidEntry => i18n::t(lang, "ssh_conn.st_invalid"),
        Fail::SshTooOld { .. } => i18n::t(lang, "ssh_conn.st_ssh_old"),
        Fail::OtherWindow => i18n::t(lang, "ssh_conn.st_other_window"),
        Fail::NeedsInput { .. } => i18n::t(lang, "ssh_conn.st_needs_input"),
        Fail::Edited => i18n::t(lang, "ssh_conn.st_edited"),
        Fail::NoSecret(kind) => {
            return i18n::tf(
                lang,
                "ssh_conn.st_no_secret",
                &[("secret", &secret_word(lang, *kind))],
            );
        }
        Fail::Unreachable => i18n::t(lang, "ssh_conn.st_unreachable"),
        Fail::NoKeyring => i18n::t(lang, "ssh_conn.st_no_keyring"),
        Fail::ServerNotSupported { .. } => i18n::t(lang, "ssh_conn.st_unsupported"),
        Fail::HelperFailed { .. } => i18n::t(lang, "ssh_conn.st_helper_failed"),
    };
    text.to_owned()
}

/// Why the secret store refused, as a fixed text.
fn store_error_text(lang: Lang, e: &StoreError) -> &'static str {
    match e {
        StoreError::Locked => i18n::t(lang, "ssh_conn.st_keyring_locked"),
        StoreError::Absent => i18n::t(lang, "ssh_conn.st_no_keyring"),
        StoreError::Denied | StoreError::Timeout | StoreError::Other(_) => {
            i18n::t(lang, "ssh_conn.store_no_answer")
        }
    }
}

/// The buttons that are off: all of them while a Save runs, [Test connection] while a test runs.
fn buttons_off(testing: bool, saving: bool) -> Vec<usize> {
    if saving {
        vec![BTN_TEST, BTN_SAVE, BTN_CANCEL]
    } else if testing {
        vec![BTN_TEST]
    } else {
        Vec::new()
    }
}

/// A Save running on its worker thread (keyring and store calls can wait for an unlock prompt
/// or a busy lock); [`poll`] applies its outcome.
#[derive(Debug)]
pub struct Saving {
    /// The form that asked for it.
    form: u64,
    binding_changed: bool,
    done: Receiver<SaveOutcome>,
}

/// What the worker of a Save did.
#[derive(Debug)]
enum SaveOutcome {
    /// A stored secret could not be deleted: nothing was written.
    DeleteFailed(SecretKind, StoreError),
    /// The entry was not written.
    NotWritten(SaveError),
    /// The entry and its typed secret, if any, are written.
    Written { conn: SavedConnection },
    /// The entry is written, its typed secret is not. `held`: the store may still hold it (its
    /// answer was unsure and the delete that followed failed too), so the entry's flag stays on.
    SecretFailed {
        conn: SavedConnection,
        list: List,
        kind: SecretKind,
        error: StoreError,
        held: bool,
    },
}

/// The work of one Save, moved to its worker.
struct SaveJob {
    id: Option<ConnId>,
    draft: Draft,
    /// Stored secrets that will not stay valid, deleted before the entry is rewritten.
    delete: Vec<SecretKind>,
    /// The typed secret of the chosen sign-in.
    typed: Option<(SecretKind, Secret)>,
    store: Store,
    secrets: Arc<dyn SecretStore>,
    home: PathBuf,
}

/// The Save itself, in the S3-b order: delete each secret that will not stay valid, write the
/// entry, store the typed secret. The written entry already flags the typed secret, so no
/// failure after the rewrite can leave a stored secret under a flag that says there is none
/// (SEC-S2-9): a refused `set` turns the flag off, and an unsure one (no answer in time) first
/// deletes what may have been stored, keeping the flag on when that fails too.
fn run_save(job: SaveJob) -> SaveOutcome {
    if let Some(id) = job.id {
        for kind in job.delete {
            if let Err(e) = job.secrets.delete(&id, kind) {
                return SaveOutcome::DeleteFailed(kind, e);
            }
        }
    }
    let saved = match job.store.save(job.id, &job.draft, &job.home) {
        Ok(saved) => saved,
        Err(e) => return SaveOutcome::NotWritten(e),
    };
    let (conn, list) = (saved.conn, saved.list);
    let Some((kind, secret)) = job.typed else {
        return SaveOutcome::Written { conn };
    };
    let stored = StoredSecret {
        binding: binding(&conn, kind),
        secret,
    };
    let put = job.secrets.set(&conn.id, kind, &stored);
    drop(stored);
    // Another window may remove the entry while the keyring waits for its unlock.
    if (job.store.load()).is_ok_and(|now| now.get(&conn.id).is_none()) {
        take_back(&*job.secrets, &job.store, &conn.id, kind);
        return SaveOutcome::NotWritten(SaveError::Gone);
    }
    let Err(error) = put else {
        return SaveOutcome::Written { conn };
    };
    let unsure = matches!(error, StoreError::Timeout | StoreError::Other(_));
    let gone = !unsure || job.secrets.delete(&conn.id, kind).is_ok();
    let (held, list) = if gone {
        match job.store.set_secret_flag(conn.id, kind, false) {
            Ok(list) => (false, list),
            // The flag stays on with no secret behind it: the safe side (a later Save or a
            // connect finds nothing stored).
            Err(_) => (false, job.store.load().unwrap_or(list)),
        }
    } else {
        (true, list)
    };
    SaveOutcome::SecretFailed {
        conn,
        list,
        kind,
        error,
        held,
    }
}

/// [Save]: validates, then hands the deletes, the rewrite and the secret to a worker; the form
/// shows "Saving…" with its buttons off and takes no input until [`poll`] applies the outcome.
fn save(app: &mut App) {
    let lang = app.lang();
    if app.ssh.form.saving.is_some() {
        return;
    }
    let Some(form) = app.ssh.form.open.as_mut() else {
        return;
    };
    let typed_kind = [SecretKind::Password, SecretKind::Passphrase]
        .into_iter()
        .find(|k| form.uses(*k) && form.typed(*k));
    let mut draft = form.draft();
    draft.has_password =
        form.kept(SecretKind::Password) || typed_kind == Some(SecretKind::Password);
    draft.has_passphrase =
        form.kept(SecretKind::Passphrase) || typed_kind == Some(SecretKind::Passphrase);
    form.root_warning(lang);
    if !form.validate(lang, &draft, true) {
        return;
    }
    let id = form.mode.id();
    let binding_changed = id.is_some()
        && (form.binding_differs(SecretKind::Password)
            || (draft.auth == AuthChoice::Key && form.binding_differs(SecretKind::Passphrase)));
    let delete = [SecretKind::Password, SecretKind::Passphrase]
        .into_iter()
        .filter(|k| id.is_some() && form.had(*k) && !form.kept(*k))
        .collect();
    // A copy: the field keeps the typed secret until the outcome says it is stored.
    let typed =
        typed_kind.and_then(|k| copy_secret(&mut form.dialog, secret_field(k)).map(|s| (k, s)));
    let job = SaveJob {
        id,
        draft,
        delete,
        typed,
        store: form.store.clone(),
        secrets: form.secrets.clone(),
        home: form.home.clone(),
    };
    let (tx, done) = mpsc::channel();
    let started = std::thread::Builder::new()
        .name("ssh-form-save".into())
        .spawn(move || {
            let _ = tx.send(run_save(job));
        });
    if started.is_err() {
        form.result_error(i18n::t(lang, "ssh_conn.save_failed").to_owned());
        return;
    }
    form.dialog.disabled = buttons_off(form.testing, true);
    form.dialog.result = vec![FormLine::new(i18n::t(lang, "ssh_conn.saving"), Tone::Dim)];
    app.ssh.form.saving = Some(Saving {
        form: form.id,
        binding_changed,
        done,
    });
}

/// One pass of the background loop for the form: applies the outcome of a finished Save.
pub fn poll(app: &mut App) {
    let Some(saving) = &app.ssh.form.saving else {
        return;
    };
    let outcome = match saving.done.try_recv() {
        Ok(outcome) => outcome,
        Err(TryRecvError::Empty) => return,
        // The worker ended without an answer: what it wrote is unknown, so the form says the
        // Save failed and stays open for another try.
        Err(TryRecvError::Disconnected) => SaveOutcome::NotWritten(SaveError::Io(
            std::io::Error::other("the save worker stopped"),
        )),
    };
    if let Some(saving) = app.ssh.form.saving.take() {
        apply_save(app, saving.form, saving.binding_changed, outcome);
    }
}

/// Waits for a running Save and applies its outcome (tests).
#[cfg(test)]
pub(crate) fn finish_save(app: &mut App) {
    let Some(saving) = app.ssh.form.saving.take() else {
        return;
    };
    let outcome = saving
        .done
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the save worker answers");
    apply_save(app, saving.form, saving.binding_changed, outcome);
}

/// True while a Save runs.
pub fn is_saving(app: &App) -> bool {
    app.ssh.form.saving.is_some()
}

/// Applies the outcome of the Save of form `form_id`. A written entry is always reported to
/// the owner; the form itself is updated only when it is still the one that saved.
fn apply_save(app: &mut App, form_id: u64, binding_changed: bool, outcome: SaveOutcome) {
    let lang = app.lang();
    app.dirty = true;
    let written = match &outcome {
        SaveOutcome::Written { conn, .. } | SaveOutcome::SecretFailed { conn, .. } => Some(conn.id),
        SaveOutcome::DeleteFailed(..) | SaveOutcome::NotWritten(_) => None,
    };
    if let Some(id) = written {
        app.ssh.form.requests.push(FormRequest::Saved {
            id,
            binding_changed,
        });
    }
    if app.ssh.form.open.as_ref().map(|f| f.id) != Some(form_id) {
        return;
    }
    if let SaveOutcome::Written { .. } = outcome {
        close(app);
        return;
    }
    let Some(form) = app.ssh.form.open.as_mut() else {
        return;
    };
    form.dialog.disabled = buttons_off(form.testing, false);
    form.dialog.result.clear();
    match outcome {
        SaveOutcome::Written { .. } => {}
        SaveOutcome::DeleteFailed(kind, e) => {
            let text = i18n::tf(
                lang,
                "ssh_conn.save_delete_failed",
                &[
                    ("secret", &secret_word(lang, kind)),
                    ("reason", &store_error_text(lang, &e)),
                ],
            );
            form.result_error(text);
        }
        SaveOutcome::NotWritten(SaveError::Invalid(problems)) => {
            form.list = form.store.load().unwrap_or_default();
            let draft = form.draft();
            if let Some(&p) = problems.first() {
                let text = form.message(lang, p, &draft);
                let i = field_index(p.field());
                for p in &problems {
                    form.dialog.fields[field_index(p.field())].invalid = true;
                }
                form.dialog.fields[i]
                    .messages
                    .push(FormLine::new(text, Tone::Error));
                form.dialog.set_focus(FormFocus::Field(i));
            }
        }
        SaveOutcome::NotWritten(e) => {
            let text = match e {
                SaveError::Busy => i18n::t(lang, "ssh_conn.save_busy"),
                SaveError::Gone => i18n::t(lang, "ssh_conn.save_gone"),
                SaveError::Full => i18n::t(lang, "ssh_conn.save_full"),
                _ => i18n::t(lang, "ssh_conn.save_failed"),
            };
            form.result_error(text.to_owned());
        }
        SaveOutcome::SecretFailed {
            conn,
            list,
            kind,
            error,
            held,
        } => {
            // The entry is written without the secret: the form stays open on it as an Edit,
            // its secret field emptied for the secret to be typed again.
            let text = i18n::tf(
                lang,
                "ssh_conn.save_secret_failed",
                &[
                    ("secret", &secret_word(lang, kind)),
                    ("reason", &store_error_text(lang, &error)),
                ],
            );
            reopen_as_edit(form, &conn, list, lang);
            match kind {
                SecretKind::Password => form.initial.has_password = held,
                SecretKind::Passphrase => form.initial.has_passphrase = held,
            }
            if let Some(s) = form.dialog.secret_mut(secret_field(kind)) {
                s.clear();
            }
            form.result_error(text);
            form.sync(lang);
        }
    }
}

/// After a partial Save: the form becomes the Edit form of the written entry, titled with its
/// saved name.
fn reopen_as_edit(form: &mut Form, conn: &SavedConnection, list: List, lang: Lang) {
    let connected = matches!(
        form.mode,
        Mode::Edit {
            connected: true,
            ..
        }
    );
    form.mode = Mode::Edit {
        id: conn.id,
        connected,
    };
    form.initial = list
        .get(&conn.id)
        .map_or_else(|| Draft::of(conn), |e| e.draft.clone());
    form.old = Some(conn.clone());
    form.list = list;
    form.touched_password = false;
    form.touched_passphrase = false;
    let name = crate::ui::safe_text::sanitize(&conn.name);
    form.dialog.title = i18n::tf(lang, "ssh_conn.form_edit_title", &[("name", &name)]);
}
