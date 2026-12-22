//! The owner of the saved connections' actions: the explorer's SSH requests, the form's
//! requests, the registry's events and the SSH dialogs' answers meet here once per pass, and
//! the explorer's SSH section follows the registry and the store file. Code decides every step
//! (USER-13); the screens only show and ask.

use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use super::lifecycle::{self, RemoveError};
use super::model::{
    AuthKind, ConnEvent, ConnId, ConnState, Fail, NoticeKind, SavedConnection, SecretStore,
    SshAction, Started, TestOk,
};
use super::store::{DEFAULT_PORT, Draft, Refused, SaveError, Store};
use super::{registry, secret_store};
use crate::app::App;
use crate::commands::explorer_ssh::{SshConn, SshRequest, SshRowKind, SshView, store_refused_text};
use crate::commands::ssh_dialogs::{self, Answer, Leave, LeaveFacts, Note, RemoveFacts};
use crate::commands::ssh_form::{self, FormRequest, Mode};
use crate::places::PlaceId;
use crate::remote::forget;
use crate::remote::lifecycle as rlife;
use crate::ui::dialog::{FormLine, Tone};
use crate::ui::safe_text::sanitize;

/// What the actions keep between passes (`App.ssh.actions`).
#[derive(Default)]
pub struct Work {
    /// The store file was read once in this window.
    loaded: bool,
    /// The store file as last read (`None`: no file).
    stamp: Option<Stamp>,
    /// When the store file was last looked at.
    checked: Option<Instant>,
    /// Why the store file was refused at the last read.
    refused: Option<Refused>,
    /// The entries that failed at the last read, with their text for the form.
    invalid: Vec<(ConnId, Draft)>,
    /// A form that waits for the keyring probe.
    opening: Option<(Mode, Receiver<Arc<dyn SecretStore>>)>,
    /// The tests that run, by form, with the entry each tests.
    tests: Vec<(u64, SavedConnection)>,
    /// Connections whose running attempt the user started.
    user: Vec<ConnId>,
    /// The host-key and secret questions shown, by connection and attempt.
    asked: Vec<(ConnId, u64)>,
    /// Connections whose host-key dialog told its refusal itself (Cancel, Esc, its timeout), so
    /// that the registry's notice of the same refusal is not told again.
    hk_told: Vec<ConnId>,
    /// The last state told of each connection.
    seen: Vec<(ConnId, ConnState)>,
    /// Entries removed in this run, so that their last notices can name them.
    gone: Vec<SavedConnection>,
    /// The removals that wait for the saves of their unsaved files, one per connection.
    removing: Vec<(ConnId, PlaceId)>,
    /// The S8 Save All disconnects that wait for the saves of their unsaved files, one per
    /// connection.
    leaving: Vec<(ConnId, PlaceId)>,
    /// The recovery copies S7 listed for a connection that is not up, with the recovery prefix
    /// they were found by: Remove deletes exactly these (one per connection, the newest S7).
    copies: Vec<(ConnId, String, Vec<PathBuf>)>,
    /// The row the cursor goes to once the section shows it.
    focus: Option<ConnId>,
    /// Connections that are up and got the SSH tab of their connect (one per connection that
    /// is up: a connection that ends leaves it, so its next connect opens its tab again).
    tabbed: Vec<ConnId>,
}

impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Work")
            .field("loaded", &self.loaded)
            .field("refused", &self.refused)
            .field("tests", &self.tests.len())
            .field("user", &self.user)
            .field("asked", &self.asked)
            .finish_non_exhaustive()
    }
}

/// The identity of the store file as read: a write by any window changes one of these, and so
/// does a change of its mode or owner (which may make the store refused).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: i64,
    mtime_nsec: i64,
    mode: u32,
    uid: u32,
    ctime: i64,
    ctime_nsec: i64,
}

/// How often the store file is looked at for a write by another window.
const STORE_CHECK: Duration = Duration::from_secs(1);

/// Removed entries kept for their last notices.
const GONE_KEPT: usize = 16;

/// Tests kept at most (one per form; a form that went without its cancel is dropped first).
const TESTS_KEPT: usize = 8;

/// Runs `action` on connection `id` (`Add` ignores the id). Every action has its own arm.
pub fn run(app: &mut App, action: SshAction, id: ConnId) {
    app.dirty = true;
    match action {
        SshAction::Add => open_form(app, Mode::Add),
        SshAction::Connect => {
            user_started(app, id);
            // A connection that keeps its place after a stopped reconnect (host key, input) is
            // tried again as a new user attempt that takes that place back.
            let stopped = matches!(state_of(app, id), Some(ConnState::Failed { .. }));
            if stopped && place_of(app, id).is_some() {
                registry::retry(app, id);
            } else {
                registry::connect(app, id, Started::User);
            }
        }
        SshAction::Retry => {
            user_started(app, id);
            registry::retry(app, id);
        }
        SshAction::Stop => registry::stop(app, id),
        SshAction::Disconnect => disconnect(app, id),
        // A refusal (not connected, too many tabs) tells itself.
        SshAction::NewTerminal => {
            let _ = crate::commands::terminal::open_ssh_tab(app, id);
        }
        SshAction::Edit => {
            let connected =
                (app.ssh.registry.list().iter()).any(|v| v.entry.id == id && v.live.is_some());
            open_form(app, Mode::Edit { id, connected });
        }
        SshAction::Details => details(app, id),
        SshAction::Remove => ask_remove(app, id),
    }
}

/// One pass: the store file, the keyring probe of a waiting form, the explorer's and the form's
/// requests, the registry's events, then the dialogs' answers (a refused host-key question
/// answers at once, so answers come after events), a removal waiting for its saves, the
/// questions of ended attempts, the explorer's section, then the SSH tab of each connect that
/// came up.
pub fn tick(app: &mut App, now: Instant) {
    check_store(app, now);
    poll_opening(app);
    for r in app.explorer.take_ssh_requests() {
        match r {
            SshRequest::Add => open_form(app, Mode::Add),
            SshRequest::StoreDetails(why) => {
                let body = store_refused_text(app.lang(), why).1;
                app.warn(body);
            }
            SshRequest::Do(action, id) => run(app, action, id),
        }
    }
    for r in ssh_form::take_requests(app) {
        form_request(app, r);
    }
    // The answers given so far are marked before the events: an event may already carry the
    // registry's notice of a refusal whose dialog told it (its timeout ends with the registry's).
    let answers = ssh_dialogs::take_answers(app);
    mark_told(app, &answers);
    for e in registry::take_events(app) {
        route(app, e);
    }
    for a in answers.into_iter().chain(ssh_dialogs::take_answers(app)) {
        answered(app, a);
    }
    finish_removing(app);
    forget_ended(app);
    show_section(app);
    open_connect_tabs(app);
}

/// F4: a connection that came up gets one SSH tab in the editor strip (full screen, titled with
/// its name; a refusal such as `too_many_tabs` tells itself) and its row in view (A11), and the
/// recovery prefix of its server is saved with its entry (Remove finds its copies by it while
/// it is not up, D-SSH2-51). A reconnect after a drop keeps the connection, so it opens
/// nothing; a connection that ended is forgotten here, so its next connect opens its tab again.
fn open_connect_tabs(app: &mut App) {
    let up: Vec<(ConnId, PlaceId)> = (app.ssh.registry.list().iter())
        .filter_map(|v| match (&v.live, &v.state) {
            (Some(l), ConnState::Connected { place }) if l.place == *place => {
                Some((v.entry.id, *place))
            }
            _ => None,
        })
        .collect();
    let reg = &app.ssh.registry;
    (app.ssh.actions.tabbed)
        .retain(|id| (reg.list().iter()).any(|v| v.entry.id == *id && v.live.is_some()));
    for (id, place) in up {
        if app.ssh.actions.tabbed.contains(&id) {
            continue;
        }
        app.ssh.actions.tabbed.push(id);
        let _ = crate::commands::terminal::open_ssh_tab(app, id);
        crate::commands::explorer::reveal_section(app, place);
        save_recovery_prefix(app, id, place);
    }
}

/// Saves the recovery prefix of the server connection `id` reached (its place `place`) with its
/// entry. A failed write keeps the old one: Remove then keeps the copies it cannot match.
fn save_recovery_prefix(app: &App, id: ConnId, place: PlaceId) {
    let (Some(state), Some(s)) = (app.state_dir.as_ref(), app.places.ssh(place)) else {
        return;
    };
    let _ = Store::new(state).set_recovery_prefix(id, &s.recovery_prefix());
}

// ---- the store file and the section ----

fn stamp(app: &App) -> Option<Stamp> {
    let state = app.state_dir.as_ref()?;
    let m = std::fs::symlink_metadata(Store::new(state).path()).ok()?; // place: local-state
    Some(Stamp {
        dev: m.dev(),
        ino: m.ino(),
        len: m.len(),
        mtime: m.mtime(),
        mtime_nsec: m.mtime_nsec(),
        mode: m.mode(),
        uid: m.uid(),
        ctime: m.ctime(),
        ctime_nsec: m.ctime_nsec(),
    })
}

/// Reads the store at the first pass, then again whenever the file changed (looked at once per
/// [`STORE_CHECK`]): one metadata read, no keyring, no ssh (SEC-S2-23).
fn check_store(app: &mut App, now: Instant) {
    if app.state_dir.is_none() {
        return;
    }
    let w = &app.ssh.actions;
    let due = w
        .checked
        .is_none_or(|t| now.saturating_duration_since(t) >= STORE_CHECK);
    if w.loaded && !due {
        return;
    }
    app.ssh.actions.checked = Some(now);
    if !app.ssh.actions.loaded || stamp(app) != app.ssh.actions.stamp {
        reload_store(app);
    }
}

/// Reads the store into the registry (the session's own read, so its noted ids follow) and
/// keeps why it was refused and which entries failed.
fn reload_store(app: &mut App) {
    let before = stamp(app);
    let read = crate::session::load_saved_connections(app);
    let w = &mut app.ssh.actions;
    w.stamp = before;
    w.loaded = true;
    match read {
        None => {}
        Some(Err(why)) => {
            w.refused = Some(why);
            w.invalid.clear();
        }
        Some(Ok(list)) => {
            w.refused = None;
            w.invalid = (list.entries.into_iter())
                .filter(|e| e.conn.is_err())
                .map(|e| (e.id, e.draft))
                .collect();
        }
    }
}

/// The explorer's SSH section: every connection and every entry that failed at load (one row
/// per id), by name. While the store file is refused, its reason row, and of the connections
/// only those that are up or connecting, so they can still be reached (a refusal read during the
/// run). A window without a state folder has no store, so its section is left as it is.
pub(crate) fn show_section(app: &mut App) {
    if app.state_dir.is_none() {
        return;
    }
    let w = &app.ssh.actions;
    let refused = w.refused;
    let mut conns: Vec<SshConn> = (app.ssh.registry.list().iter())
        .filter(|v| {
            let up = v.live.is_some() || matches!(v.state, ConnState::Connected { .. });
            !v.gone && (refused.is_none() || up || v.busy())
        })
        .map(|v| {
            let e = v.shown().into_owned();
            SshConn {
                id: e.id,
                name: e.name,
                user: e.user,
                host: e.host,
                state: v.state.clone(),
                place: match v.state {
                    ConnState::Connected { place } => Some(place),
                    _ => registry::kept_place(app, e.id),
                },
            }
        })
        .collect();
    let invalid: Vec<SshConn> = (w.invalid.iter())
        .filter(|(id, _)| !conns.iter().any(|c| c.id == *id))
        .map(|(id, d)| {
            let e = draft_entry(*id, d);
            SshConn {
                id: e.id,
                name: e.name,
                user: e.user,
                host: e.host,
                state: ConnState::Failed {
                    fail: Fail::InvalidEntry,
                    details: None,
                },
                place: None,
            }
        })
        .collect();
    conns.extend(invalid);
    conns.sort_by(|a, b| (a.name.to_lowercase().cmp(&b.name.to_lowercase())).then(a.id.cmp(&b.id)));
    let view = SshView {
        store_refused: refused,
        conns,
    };
    app.explorer.set_ssh(Some(view));
    if let Some(id) = app.ssh.actions.focus.take() {
        let ex = &mut app.explorer;
        if let Some(i) = (ex.rows.iter()).position(|r| r.ssh == Some(SshRowKind::Connection(id))) {
            ex.cursor = i;
            ex.follow_cursor = true;
            app.dirty = true;
        }
    }
}

// ---- entries ----

/// An entry that failed at load as the dialogs name it: its own text, ssh's defaults.
fn draft_entry(id: ConnId, d: &Draft) -> SavedConnection {
    SavedConnection {
        id,
        name: if d.name.is_empty() {
            d.host.clone()
        } else {
            d.name.clone()
        },
        host: d.host.clone(),
        port: d.port.parse().unwrap_or(DEFAULT_PORT),
        user: (!d.user.is_empty()).then(|| d.user.clone()),
        auth: AuthKind::Default,
        start_folder: None,
        has_password: d.has_password,
        has_passphrase: d.has_passphrase,
    }
}

/// The entry a question of `attempt` names: the one that attempt contacts, not an Edit saved
/// while it runs (CWE-451).
fn asked_entry(app: &App, id: ConnId, attempt: u64) -> Option<SavedConnection> {
    registry::attempt_entry(app, id, attempt).or_else(|| entry_of(app, id))
}

/// The entry of `id`: a test's (newest first), the registry's, an entry that failed at load,
/// or one removed in this run.
fn entry_of(app: &App, id: ConnId) -> Option<SavedConnection> {
    let w = &app.ssh.actions;
    if let Some((_, e)) = w.tests.iter().rev().find(|(_, e)| e.id == id) {
        return Some(e.clone());
    }
    if let Some(v) = app.ssh.registry.list().iter().find(|v| v.entry.id == id) {
        return Some(v.entry.clone());
    }
    if let Some((_, d)) = w.invalid.iter().find(|(i, _)| *i == id) {
        return Some(draft_entry(id, d));
    }
    w.gone.iter().rev().find(|e| e.id == id).cloned()
}

/// The entry a text about `id` names: the one of the server it runs on or last tried
/// ([`registry::ConnView::shown`]), else [`entry_of`].
fn named_entry(app: &App, id: ConnId) -> Option<SavedConnection> {
    (app.ssh.registry.list().iter())
        .find(|v| v.entry.id == id)
        .map(|v| v.shown().into_owned())
        .or_else(|| entry_of(app, id))
}

fn state_of(app: &App, id: ConnId) -> Option<ConnState> {
    (app.ssh.registry.list().iter())
        .find(|v| v.entry.id == id)
        .map(|v| v.state.clone())
}

/// The place of connection `id` while it is up, or while a retry keeps it for its next connect
/// ([`registry::kept_place`]).
fn place_of(app: &App, id: ConnId) -> Option<PlaceId> {
    registry::kept_place(app, id)
}

/// An S10 notice about `id`; an entry no list knows any more is named by nothing rather than
/// the notice dropped.
fn notice(app: &mut App, note: Note, id: ConnId) {
    let entry = named_entry(app, id).unwrap_or_else(|| SavedConnection {
        id,
        name: String::new(),
        host: String::new(),
        port: DEFAULT_PORT,
        user: None,
        auth: AuthKind::Default,
        start_folder: None,
        has_password: false,
        has_passphrase: false,
    });
    ssh_dialogs::notice(app, note, &entry);
}

/// The user acted on a saved connection: the pending secret deletions are retried (once per
/// window, D-SSH2-45) and the connection's questions may open.
fn user_started(app: &mut App, id: ConnId) {
    lifecycle::retry_pending_deletes(app);
    let w = &mut app.ssh.actions;
    if !w.user.contains(&id) {
        w.user.push(id);
    }
    // A new attempt: a refusal mark whose notice never came goes.
    w.hk_told.retain(|i| *i != id);
}

/// The running attempt or test of `id` was started by the user (SEC-S2-17).
fn asked_by_user(app: &App, id: ConnId) -> bool {
    let w = &app.ssh.actions;
    w.tests.iter().any(|(_, e)| e.id == id) || w.user.contains(&id)
}

// ---- the form ----

/// Opens the form with the window's keyring; the first form waits for the keyring probe.
fn open_form(app: &mut App, mode: Mode) {
    match app.ssh.registry.secrets.get().cloned() {
        Some(store) => show_form(app, mode, store),
        // A second request while the probe runs takes the first one's place.
        None => app.ssh.actions.opening = Some((mode, secret_store::open_in_background())),
    }
}

/// A refused store file opens no form (it is never rewritten, S1-k): Add says Add is off, Edit
/// of a connection still listed says why the file was not read.
fn show_form(app: &mut App, mode: Mode, store: Arc<dyn SecretStore>) {
    if ssh_form::open_form(app, mode, store) {
        return;
    }
    let Some(why) = app.ssh.actions.refused else {
        return;
    };
    match mode {
        Mode::Add => app.warn(app.t("ssh_conn.row_store_refused_add")),
        Mode::Edit { .. } => {
            let body = store_refused_text(app.lang(), why).1;
            app.warn(body);
        }
    }
}

fn poll_opening(app: &mut App) {
    let Some((mode, rx)) = &app.ssh.actions.opening else {
        return;
    };
    let mode = *mode;
    let store = match rx.try_recv() {
        Ok(store) => app.ssh.registry.secrets.get_or_init(|| store).clone(),
        Err(TryRecvError::Empty) => return,
        // The probe could not start: the form opens without a keyring (its own S3 note).
        Err(TryRecvError::Disconnected) => Arc::new(secret_store::NoStore),
    };
    app.ssh.actions.opening = None;
    show_form(app, mode, store);
}

fn form_request(app: &mut App, r: FormRequest) {
    match r {
        FormRequest::Test { form, entry, typed } => {
            lifecycle::retry_pending_deletes(app);
            let w = &mut app.ssh.actions;
            w.tests.retain(|(f, _)| *f != form);
            if w.tests.len() >= TESTS_KEPT {
                w.tests.remove(0);
            }
            w.tests.push((form, entry.clone()));
            registry::test(app, form, entry, typed);
        }
        FormRequest::CancelTest { form } => {
            registry::cancel_test(app, form);
            app.ssh.actions.tests.retain(|(f, _)| *f != form);
        }
        FormRequest::Saved {
            id,
            binding_changed,
        } => {
            lifecycle::retry_pending_deletes(app);
            if binding_changed && let Some(v) = app.ssh.registry.get_mut(&id) {
                v.drop_held();
            }
            reload_store(app);
            app.ssh.actions.focus = Some(id);
            notice(app, Note::Saved, id);
        }
    }
}

/// vr-ide's own text of a failure inside this window (D-SSH2-29), sanitized; never ssh's words.
fn own_detail(fail: &Fail, details: Option<&str>) -> Option<String> {
    let raw = match fail {
        Fail::HelperFailed { detail } | Fail::ServerNotSupported { detail } => detail.as_deref(),
        Fail::OtherWindow => details,
        Fail::Offline
        | Fail::Rejected(_)
        | Fail::HostKeyUnknown
        | Fail::HostKeyChanged { .. }
        | Fail::HostKeyDnsMismatch
        | Fail::HostKeyCheckFailed
        | Fail::KeyringLocked
        | Fail::SecretMismatch(_)
        | Fail::InvalidEntry
        | Fail::SshTooOld { .. }
        | Fail::NeedsInput { .. }
        | Fail::Edited
        | Fail::NoSecret(_)
        | Fail::Unreachable
        | Fail::NoKeyring => None,
    }?;
    let text = sanitize(raw);
    (!text.trim().is_empty()).then_some(text)
}

fn test_done(app: &mut App, form: u64, result: Result<TestOk, (Fail, Option<String>)>) {
    app.ssh.actions.tests.retain(|(f, _)| *f != form);
    let detail = match &result {
        Err((fail, details)) => own_detail(fail, details.as_deref()),
        Ok(_) => None,
    };
    ssh_form::show_test_result(app, form, result);
    let Some(detail) = detail else {
        return;
    };
    if ssh_form::is_saving(app) {
        return;
    }
    if let Some(f) = app.ssh.form.open.as_mut()
        && f.id == form
    {
        f.dialog.result.truncate(1);
        (f.dialog.result).push(FormLine::new(format!("  {detail}"), Tone::Dim));
    }
}

/// The secret question of a test was cancelled: the test ends without a result (D-SSH2-28), so
/// the form leaves Testing with no result line.
fn clear_testing(app: &mut App, id: ConnId) {
    let forms: Vec<u64> = (app.ssh.actions.tests.iter())
        .filter(|(_, e)| e.id == id)
        .map(|(f, _)| *f)
        .collect();
    for form in forms {
        app.ssh.actions.tests.retain(|(f, _)| *f != form);
        let cancelled = Err((Fail::NeedsInput { jump: false }, None));
        ssh_form::show_test_result(app, form, cancelled);
        if !ssh_form::is_saving(app)
            && let Some(f) = app.ssh.form.open.as_mut()
            && f.id == form
        {
            f.dialog.result.clear();
        }
    }
}

// ---- events and answers ----

fn route(app: &mut App, e: ConnEvent) {
    match e {
        ConnEvent::State(id) => state_changed(app, id),
        ConnEvent::AskHostKey {
            id,
            attempt,
            key_type,
            fingerprint,
        } => {
            let user = asked_by_user(app, id);
            let Some(entry) = asked_entry(app, id, attempt) else {
                return registry::answer_host_key(app, id, attempt, false);
            };
            // A refusal (automatic attempt, unparsed prompt) answers through the dialogs.
            if ssh_dialogs::ask_host_key(app, &entry, attempt, &key_type, &fingerprint, user)
                .is_ok()
            {
                app.ssh.actions.asked.push((id, attempt));
            }
        }
        ConnEvent::AskSecret {
            id,
            attempt,
            kind,
            why,
        } => {
            let entry = asked_entry(app, id, attempt).filter(|_| asked_by_user(app, id));
            let Some(entry) = entry else {
                return registry::answer_secret(app, id, attempt, None);
            };
            ssh_dialogs::ask_secret(app, &entry, attempt, kind, why);
            app.ssh.actions.asked.push((id, attempt));
        }
        ConnEvent::TestDone { form, result } => test_done(app, form, result),
        ConnEvent::Notice(NoticeKind::HostKeyCancelled | NoticeKind::HostKeyTimeout, id)
            if app.ssh.actions.hk_told.contains(&id) =>
        {
            app.ssh.actions.hk_told.retain(|i| *i != id);
        }
        ConnEvent::Notice(kind, id) => notice(app, Note::from(kind), id),
    }
}

/// A state is told once: the failures the user must act on get their S10 notice.
fn state_changed(app: &mut App, id: ConnId) {
    let Some(state) = state_of(app, id) else {
        return;
    };
    let w = &mut app.ssh.actions;
    if w.seen.iter().any(|(i, s)| *i == id && *s == state) {
        return;
    }
    w.seen.retain(|(i, _)| *i != id);
    w.seen.push((id, state.clone()));
    let ConnState::Failed { fail, .. } = state else {
        return;
    };
    let note = match fail {
        Fail::HostKeyUnknown => Note::HostKeyUnknown,
        Fail::HostKeyChanged { .. } => Note::HostKeyChanged,
        Fail::HostKeyDnsMismatch => Note::HostKeyDnsMismatch,
        Fail::Rejected(r) => Note::Rejected(r),
        Fail::KeyringLocked => Note::KeyringLocked,
        Fail::SecretMismatch(k) => Note::Mismatch(k),
        Fail::Offline
        | Fail::HostKeyCheckFailed
        | Fail::InvalidEntry
        | Fail::SshTooOld { .. }
        | Fail::OtherWindow
        | Fail::NeedsInput { .. }
        | Fail::Edited
        | Fail::NoSecret(_)
        | Fail::Unreachable
        | Fail::NoKeyring
        | Fail::ServerNotSupported { .. }
        | Fail::HelperFailed { .. } => return,
    };
    notice(app, note, id);
}

/// Marks the host-key refusals among `answers` whose dialog was shown (Cancel, Esc, its
/// timeout): that dialog told the refusal, so the registry's notice of it is skipped once.
fn mark_told(app: &mut App, answers: &[Answer]) {
    let w = &mut app.ssh.actions;
    for a in answers {
        if let Answer::HostKey {
            id,
            attempt,
            accept: false,
        } = a
            && w.asked.contains(&(*id, *attempt))
            && !w.hk_told.contains(id)
        {
            w.hk_told.push(*id);
        }
    }
}

fn answered(app: &mut App, a: Answer) {
    match a {
        Answer::HostKey {
            id,
            attempt,
            accept,
        } => registry::answer_host_key(app, id, attempt, accept),
        Answer::Secret {
            id,
            attempt,
            secret,
        } => {
            let cancelled = secret.is_none();
            registry::answer_secret(app, id, attempt, secret);
            if cancelled {
                clear_testing(app, id);
            }
        }
        Answer::Disconnect { id, choice } => leave(app, id, choice),
        Answer::Remove { id, save_all: true } => save_then_remove(app, id),
        Answer::Remove {
            id,
            save_all: false,
        } => remove(app, id),
    }
}

// ---- disconnect ----

/// What disconnecting `id` (up as `place`) ends: its unsaved files, its tabs running a program
/// other than the shell, its terminals. A place whose link is not up runs no program: the drop
/// already ended every PTY of it (D32), even when a tab has not seen its own end yet (the link
/// state changes first, each tab's status after it).
fn leave_facts(app: &App, id: ConnId, place: PlaceId) -> LeaveFacts {
    let unsaved = rlife::counts(app, place).unsaved;
    let up = crate::place_jobs::connected(app, place);
    let t = &app.terminal;
    let live =
        |t: &crate::commands::terminal::TermTab| up && t.running() && !t.shell_in_foreground();
    // An editor tab is named as the strip shows it (`>_ web-prod (2)`), a panel tab by its title.
    let editor = (t.editor.iter().enumerate())
        .filter(|(_, t)| t.conn() == Some(id) && live(t))
        .map(|(k, _)| crate::ui::tabs::term_text(app, k));
    let panel = (t.tabs.iter())
        .filter(|t| t.place() == place && live(t))
        .map(|t| t.title());
    let running = editor.chain(panel).collect();
    let terminals = (app.ssh.registry.list().iter())
        .find(|v| v.entry.id == id)
        .map_or(0, |v| v.tabs.len());
    LeaveFacts {
        unsaved,
        running,
        terminals,
    }
}

/// Disconnect: S8 first when a file is unsaved or a program runs.
fn disconnect(app: &mut App, id: ConnId) {
    let (Some(place), Some(entry)) = (place_of(app, id), entry_of(app, id)) else {
        return lifecycle::disconnect(app, id);
    };
    let facts = leave_facts(app, id, place);
    if ssh_dialogs::ask_disconnect(app, &entry, &facts) {
        lifecycle::disconnect(app, id);
    }
}

/// The S8 answer: Save All saves the place's unsaved files first (a save that fails or asks
/// disconnects nothing; a server save on a place job is waited for, [`finish_waiting`]),
/// Discard keeps their text in the recovery folder; then the connection disconnects as F11
/// says, with `Disconnected from <name>`.
fn leave(app: &mut App, id: ConnId, choice: Leave) {
    let Some(place) = place_of(app, id) else {
        return lifecycle::disconnect(app, id);
    };
    let docs = place_docs(app, place);
    let unsaved = docs.iter().any(|&i| app.docs[i].is_modified());
    match choice {
        Leave::SaveAll if unsaved => match rlife::save_unsaved(app, &docs) {
            rlife::Saving::Saved => lifecycle::disconnect(app, id),
            rlife::Saving::Pending => {
                let w = &mut app.ssh.actions;
                w.leaving.retain(|(i, _)| *i != id);
                w.leaving.push((id, place));
            }
            rlife::Saving::Stopped => {}
        },
        Leave::Discard if unsaved => match keep_and_tell(app, &docs) {
            Ok(()) => lifecycle::disconnect(app, id),
            Err(e) => app.error(e),
        },
        Leave::SaveAll | Leave::Discard | Leave::Disconnect => lifecycle::disconnect(app, id),
    }
}

/// Keeps the unsaved text of documents `docs` in the recovery folder and names the copies in
/// the `quit.kept` notice (no notice when nothing was kept); the error when it could not be kept.
pub(super) fn keep_and_tell(app: &mut App, docs: &[usize]) -> Result<(), String> {
    let files = app.keep_discarded(docs)?;
    if !files.is_empty() {
        let list: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        let text = app.tf("quit.kept", &[("files", &list.join(", "))]);
        app.info(text);
    }
    Ok(())
}

/// The open documents of place `place`.
pub(super) fn place_docs(app: &App, place: PlaceId) -> Vec<usize> {
    (0..app.docs.len())
        .filter(|&i| app.views.get(i).is_some_and(|v| v.place == place))
        .collect()
}

// ---- details and remove ----

/// S5 of a failed connection (an entry that failed at load: its invalid-entry text). ssh's
/// words go to the `ssh said:` line; vr-ide's own detail follows the body.
fn details(app: &mut App, id: ConnId) {
    let Some(entry) = named_entry(app, id) else {
        return;
    };
    let (fail, words) = match state_of(app, id) {
        Some(ConnState::Failed { fail, details }) => (fail, details),
        Some(ConnState::Idle | ConnState::Busy(_) | ConnState::Connected { .. }) => return,
        None => (Fail::InvalidEntry, None),
    };
    let said = if fail == Fail::OtherWindow {
        None
    } else {
        words.as_deref()
    };
    let own = own_detail(&fail, words.as_deref());
    ssh_dialogs::show_details_with(app, &entry, &fail, said, own.as_deref());
}

/// S7: what Remove deletes, and while connected what its disconnect ends.
fn ask_remove(app: &mut App, id: ConnId) {
    let Some(entry) = entry_of(app, id) else {
        return;
    };
    let place = place_of(app, id);
    let connected = place.map(|place| leave_facts(app, id, place));
    let shared_with = same_server(app, &entry, place);
    // Up: the place's own clean-up matches its copies. Not up: the recovery prefix saved with
    // the entry at its last connect names them; they are kept when none is saved or another
    // may use them.
    app.ssh.actions.copies.retain(|(i, _, _)| *i != id);
    let (mut recovery, mut unmatched, mut shared_with) = (Vec::new(), false, shared_with);
    if connected.is_none() {
        let (prefix, others) = saved_prefixes(app, id);
        match forget::saved_copies(app, id, prefix.as_deref(), &others) {
            forget::SavedCopies::None => {}
            forget::SavedCopies::Kept => unmatched = true,
            forget::SavedCopies::Shared(other) => shared_with = shared_with.or(Some(other)),
            forget::SavedCopies::Delete(files) => {
                recovery = shown_copies(&files);
                let w = &mut app.ssh.actions;
                if w.copies.len() >= GONE_KEPT {
                    w.copies.remove(0);
                }
                (w.copies).push((id, prefix.unwrap_or_default(), files));
            }
        }
    }
    let facts = RemoveFacts {
        connected,
        recovery,
        unmatched,
        shared_with,
    };
    ssh_dialogs::ask_remove(app, &entry, &facts);
}

/// The name of an open connection on the server Remove of `entry` cleans up. A `place` kept after
/// its connection ended is matched by the server it was on: the entry may be edited since, or
/// have failed on another server.
fn same_server(app: &App, entry: &SavedConnection, place: Option<PlaceId>) -> Option<String> {
    let views = app.ssh.registry.list();
    let live = (views.iter()).find(|v| v.entry.id == entry.id && v.live.is_some());
    if live.is_none()
        && let Some(s) = place.and_then(|p| app.places.ssh(p))
    {
        let found = forget::shared_with(app, s.id(), &s.install_id)?;
        let conn = app.places.ssh(found).and_then(|s| s.conn);
        return Some(match conn.and_then(|c| entry_of(app, c)) {
            Some(e) => e.name,
            None => crate::remote::host(app, found),
        });
    }
    let here = live.map_or_else(|| entry.clone(), |v| v.shown().into_owned());
    (views.iter())
        .filter(|v| v.entry.id != entry.id && v.live.is_some())
        .find(|v| {
            let there = v.shown();
            there.host == here.host && there.port == here.port && there.user == here.user
        })
        .map(|v| v.entry.name.clone())
}

/// The recovery prefix saved with entry `id`, and those saved with every other entry.
fn saved_prefixes(app: &App, id: ConnId) -> (Option<String>, Vec<String>) {
    let Some(state) = app.state_dir.as_ref() else {
        return (None, Vec::new());
    };
    let (mine, others): (Vec<_>, Vec<_>) =
        (Store::new(state).recovery_prefixes().into_iter()).partition(|(i, _)| *i == id);
    let mine = mine.into_iter().next().map(|(_, p)| p);
    (mine, others.into_iter().map(|(_, p)| p).collect())
}

/// Copies S7 names at most.
const COPIES_SHOWN: usize = 3;

/// The names S7 lists for `files`: the first [`COPIES_SHOWN`], then `…` (the count is said in
/// full), so the dialog keeps its height.
fn shown_copies(files: &[PathBuf]) -> Vec<String> {
    let mut names = forget::copy_names(files);
    if names.len() > COPIES_SHOWN {
        names.truncate(COPIES_SHOWN);
        names.push("…".into());
    }
    names
}

/// S7 Save All: the connection's unsaved files are saved first; a save that fails or asks
/// removes nothing. A remote save that runs on a place job is waited for ([`finish_removing`]).
fn save_then_remove(app: &mut App, id: ConnId) {
    match place_of(app, id) {
        Some(place) => save_place_then_remove(app, id, place),
        None => remove(app, id),
    }
}

fn save_place_then_remove(app: &mut App, id: ConnId, place: PlaceId) {
    let docs = place_docs(app, place);
    match rlife::save_unsaved(app, &docs) {
        rlife::Saving::Saved => remove(app, id),
        rlife::Saving::Pending => {
            let w = &mut app.ssh.actions;
            w.removing.retain(|(i, _)| *i != id);
            w.removing.push((id, place));
        }
        rlife::Saving::Stopped => notice(app, Note::NotRemoved, id),
    }
}

/// The removals and S8 disconnects that waited for their saves ([`finish_waiting`]).
fn finish_removing(app: &mut App) {
    let waiting = std::mem::take(&mut app.ssh.actions.removing);
    let kept = finish_waiting(app, waiting, remove, |app, id| {
        notice(app, Note::NotRemoved, id)
    });
    app.ssh.actions.removing.extend(kept);
    let waiting = std::mem::take(&mut app.ssh.actions.leaving);
    let kept = finish_waiting(app, waiting, lifecycle::disconnect, |app, _| {
        let text = app.t("rleave.not_saved").to_string();
        app.warn(text);
    });
    app.ssh.actions.leaving.extend(kept);
}

/// Of `waiting` (a connection and its place, waiting for the saves of its files): `done` runs
/// once nothing of the place is unsaved; `stopped` once the saves ended and left a file unsaved.
/// Returns those that still wait.
fn finish_waiting(
    app: &mut App,
    waiting: Vec<(ConnId, PlaceId)>,
    done: fn(&mut App, ConnId),
    stopped: fn(&mut App, ConnId),
) -> Vec<(ConnId, PlaceId)> {
    if waiting.is_empty() {
        return waiting;
    }
    let jobs = crate::place_jobs::pending(app);
    let mut kept = Vec::new();
    for (id, place) in waiting {
        let unsaved = !rlife::counts(app, place).unsaved.is_empty();
        if !unsaved {
            done(app, id);
        } else if jobs == 0 {
            stopped(app, id);
        } else {
            kept.push((id, place));
        }
    }
    kept
}

/// Remove: the entry, its secrets and, while up, its place's clean-up (lifecycle); then the
/// recovery copies S7 listed for it while it was not up, checked again now.
fn remove(app: &mut App, id: ConnId) {
    lifecycle::retry_pending_deletes(app);
    let entry = entry_of(app, id);
    let listed = (app.ssh.actions.copies.iter().position(|(i, _, _)| *i == id))
        .map(|k| app.ssh.actions.copies.remove(k))
        .filter(|_| place_of(app, id).is_none());
    match lifecycle::remove(app, id) {
        Ok(()) => {
            if let Some((_, prefix, files)) = listed {
                let others = saved_prefixes(app, id).1;
                let name = entry.as_ref().map(|e| e.name.clone()).unwrap_or_default();
                forget::delete_saved_copies(app, id, &name, &prefix, &files, &others);
            }
            if let Some(e) = entry {
                let gone = &mut app.ssh.actions.gone;
                if gone.len() >= GONE_KEPT {
                    gone.remove(0);
                }
                gone.push(e);
            }
            reload_store(app);
        }
        Err(RemoveError::NoState) => {}
        // Another window removed it first: the list follows.
        Err(RemoveError::Store(SaveError::Gone)) => reload_store(app),
        Err(RemoveError::Store(e)) => {
            let why = match e {
                SaveError::Busy => app.t("ssh_conn.save_busy"),
                _ => app.t("ssh_conn.save_failed"),
            };
            let name = sanitize(&entry.map(|e| e.name).unwrap_or_default());
            app.warn(format!("{name}: {why}"));
        }
    }
}

// ---- ended attempts ----

/// Questions of attempts that ended are withdrawn; answered ones are forgotten; a connection's
/// user mark lasts as long as its attempt.
fn forget_ended(app: &mut App) {
    let running = |app: &App, id: ConnId| {
        app.ssh.actions.tests.iter().any(|(_, e)| e.id == id)
            || (app.ssh.registry.list().iter())
                .any(|v| v.entry.id == id && (v.busy() || matches!(v.state, ConnState::Busy(_))))
    };
    let mut kept = Vec::new();
    for (id, attempt) in std::mem::take(&mut app.ssh.actions.asked) {
        if !ssh_dialogs::is_asking(app, id) {
            continue;
        }
        if running(app, id) {
            kept.push((id, attempt));
        } else {
            ssh_dialogs::withdraw(app, id, attempt);
        }
    }
    let user: Vec<ConnId> = (app.ssh.actions.user.iter().copied())
        .filter(|id| running(app, *id))
        .collect();
    let w = &mut app.ssh.actions;
    w.asked = kept;
    w.user = user;
    let reg = &app.ssh.registry;
    (w.seen).retain(|(id, _)| reg.list().iter().any(|v| v.entry.id == *id));
    (w.hk_told).retain(|id| reg.list().iter().any(|v| v.entry.id == *id));
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
