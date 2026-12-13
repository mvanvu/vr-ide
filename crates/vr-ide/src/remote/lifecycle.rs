//! The life of each SSH place after its connect (plan ssh-ws §2): its link's events become
//! notices named by that place's target and file re-checks of that place; a link whose
//! reconnects gave up leaves the place offline in its section. The status row segment shows the active
//! place's link state. The close of one place (its section's x) asks once when something of it
//! is still open, then ends only that place: its editors and terminals, its supervisor, its
//! helper and, when vr-ide owns it, its ssh master.
//!
//! Everything the user reads about a server here names it by the target the one validator
//! accepted at the connect (SEC-R10, SEC-R21, SEC-S8), never by what the helper or a remote
//! program reports. The reconnect itself is vr-remote's supervisor; this file starts it for
//! the place, reads its events on the UI thread ([`tick`]) and stops it with the place.

use std::sync::mpsc::Receiver;

use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, LinkState, RemoteEvent};
use vr_remote::supervisor::{Connector, Supervisor, SystemClock};

use crate::app::{App, NoticeLevel};
use crate::commands::dialog::DialogAction;
use crate::commands::file::{SaveOutcome, save_doc};
use crate::commands::ssh_dialogs::{self, LeaveFacts};
use crate::places::{PlaceId, SshState};
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use crate::ui::safe_text::sanitize;

/// The link of an SSH place: its events and the supervisor that reconnects it.
pub struct Life {
    events: Receiver<RemoteEvent>,
    /// `None`: nothing reconnects (a backend without a connector).
    supervisor: Option<Supervisor>,
    /// A drop was told and no reconnect since: the next drop state says nothing new.
    down: bool,
    /// The link-state notices of this place shown so far: a newer state replaces them, so a
    /// stale "lost" never stays behind "reconnected". Another place's notices stay.
    said: Vec<String>,
}

impl Life {
    /// Whether a reconnect supervisor runs for the place.
    pub fn supervised(&self) -> bool {
        self.supervisor.is_some()
    }

    /// The supervisor, taken out to be stopped (and waited for) by the place's close.
    pub(crate) fn take_supervisor(&mut self) -> Option<Supervisor> {
        self.supervisor.take()
    }
}

/// The link of an SSH place the connect just added (plan ssh-ws §2 Connect step 3): its
/// events are subscribed before the supervisor starts, and with a connector the supervisor
/// reconnects it after a drop (only the connect the user made, SEC-R17). The place keeps it
/// ([`crate::places::Live::life`]); the place's close stops it.
pub(crate) fn life_of(
    remote: &vr_remote::remote::Remote,
    fs: RemoteFs,
    connector: Option<Box<dyn Connector>>,
) -> Life {
    let events = remote.events();
    let supervisor = connector.map(|c| Supervisor::start(fs, c, Box::new(SystemClock)));
    Life {
        events,
        supervisor,
        down: false,
        said: Vec::new(),
    }
}

/// A place's [`Life`] with a supervisor the caller started (tests drive their own connector
/// and clock).
#[cfg(test)]
pub(crate) fn life_with(remote: &vr_remote::remote::Remote, sup: Option<Supervisor>) -> Life {
    Life {
        events: remote.events(),
        supervisor: sup,
        down: false,
        said: Vec::new(),
    }
}

/// The events that came since the last tick, applied in order (from `remote::tick`).
pub fn tick(app: &mut App) {
    drain_places(app);
    leave_when_saved(app);
}

/// Every SSH place's link events, each applied to its own place only.
fn drain_places(app: &mut App) {
    let events: Vec<(PlaceId, RemoteEvent)> = app
        .places
        .all()
        .iter()
        .filter_map(|s| s.live().and_then(|l| l.life.as_ref()).map(|l| (s.id(), l)))
        .flat_map(|(id, life)| life.events.try_iter().map(move |ev| (id, ev)))
        .collect();
    for (id, ev) in events {
        apply(app, id, ev);
    }
}

/// The server of place `id` as every notice here names it (its validated target).
fn host(app: &App, id: PlaceId) -> String {
    crate::remote::host(app, id)
}

fn life_mut(app: &mut App, id: PlaceId) -> Option<&mut Life> {
    match &mut app.places.ssh_mut(id)?.state {
        SshState::Live(l) => l.life.as_mut(),
        SshState::Disconnected { .. } => None,
    }
}

/// Shows the link-state notice `text` of place `id`, in place of that place's earlier ones.
fn say(app: &mut App, id: PlaceId, level: NoticeLevel, text: String) {
    let old = life_mut(app, id)
        .map(|l| std::mem::take(&mut l.said))
        .unwrap_or_default();
    app.notices.retain(|n| !old.contains(&n.text));
    app.notify(level, text.clone());
    if let Some(life) = life_mut(app, id) {
        life.said.push(text);
    }
}

fn set_down(app: &mut App, id: PlaceId, down: bool) -> bool {
    life_mut(app, id).is_some_and(|l| std::mem::replace(&mut l.down, down))
}

/// Whether a link in `state` will not come back without the user (its supervisor gave up, the
/// reconnect was refused or stopped for the user, or it was closed): its section shows
/// the place disconnected, and Enter on its header retries ([`retry_place`]).
pub(crate) fn link_given_up(state: &LinkState) -> bool {
    matches!(state, LinkState::Failed(_) | LinkState::Closed)
}

/// Applies one link event of SSH place `id` to that place only (plan ssh-ws §2 Drop: only its
/// tabs, its section and its notices show it). An event of a place no longer live is dropped.
pub(crate) fn apply(app: &mut App, id: PlaceId, ev: RemoteEvent) {
    if !app.places.ssh(id).is_some_and(|s| s.is_live()) {
        return;
    }
    app.dirty = true;
    let target = host(app, id);
    match ev {
        RemoteEvent::StateChanged(LinkState::Stalled | LinkState::Reconnecting { .. }) => {
            if !set_down(app, id, true) {
                let text = app.tf("rlife.lost", &[("target", &target)]);
                say(app, id, NoticeLevel::Warning, text);
            }
        }
        RemoteEvent::StateChanged(LinkState::Failed(why)) => {
            set_down(app, id, true);
            let reason = fail_text(app, &why);
            let a: [(&str, &dyn std::fmt::Display); 2] = [("target", &target), ("reason", &reason)];
            let text = if retryable(&why) {
                app.tf("rleave.failed_retry", &a)
            } else {
                app.tf("rlife.failed", &a)
            };
            say(app, id, NoticeLevel::Error, text);
            // The supervisor gave up (or the reconnect was refused): the section shows the
            // place disconnected; its documents, held saves and link stay for a Retry.
            crate::commands::explorer::sync_places(app);
            if matches!(
                why,
                FailReason::DifferentServer | FailReason::DifferentFolder
            ) {
                ask_not_same(app, id, &why);
            }
        }
        RemoteEvent::StateChanged(LinkState::Connected | LinkState::Closed) => {}
        RemoteEvent::Reconnected => {
            set_down(app, id, false);
            let text = app.tf("rlife.reconnected", &[("target", &target)]);
            say(app, id, NoticeLevel::Info, text);
            // A place that had given up and was retried is live in its section again.
            crate::commands::explorer::sync_places(app);
        }
        // Open files of this place the server changed while the link was down (AC-R14):
        // reloaded when unmodified, marked changed when modified, one notice names them.
        RemoteEvent::FilesChanged(paths) => crate::place_jobs::files_changed(app, id, paths),
        RemoteEvent::PtysLost(0) => {}
        RemoteEvent::PtysLost(n) => {
            let a: [(&str, &dyn std::fmt::Display); 2] = [("n", &n), ("target", &target)];
            let text = crate::i18n::pick(
                n,
                app.tf("rlife.ptys_lost_one", &a),
                app.tf("rlife.ptys_lost", &a),
            );
            app.notify(NoticeLevel::Info, text);
        }
    }
}

/// Why the link failed, in the language in use.
pub fn fail_text(app: &App, why: &FailReason) -> String {
    match why {
        FailReason::Protocol(_) => app.t("rlife.why_protocol").to_string(),
        FailReason::Version { server } => app.tf("rlife.why_version", &[("server", server)]),
        FailReason::DifferentServer => app.t("rlife.why_different_server").to_string(),
        FailReason::DifferentFolder => app.t("rlife.why_different_folder").to_string(),
        FailReason::Connect(e) => sanitize(&super::connect::error_text(app.lang(), e)),
        FailReason::GaveUp => app.tf(
            "rlife.why_gave_up",
            &[("n", &vr_remote::supervisor::MAX_TRIES)],
        ),
        FailReason::Login(_) => app.t("rlife.st_login_short").to_string(),
    }
}

/// How the status segment is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Warning,
    Error,
}

/// The status row segment of the active SSH place: its texts from the longest to the shortest
/// (the bar keeps the longest that fits) and its tone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub tiers: [String; 3],
    pub tone: Tone,
}

/// The status segment of the active place while it is an SSH place with a live link: its
/// validated target (`root@host` when the helper runs as root and the target names no user,
/// the spec's `SSH: root@host`), made safe to show, and its link state. `None` while LOCAL is
/// active, and for a place made without the connect flow.
pub fn segment(app: &App) -> Option<Segment> {
    let place = app.active_place();
    let s = app.places.ssh(place)?;
    if s.target == crate::places::NO_TARGET {
        return None;
    }
    let remote = &s.live()?.remote;
    let shown = if remote.info().uid == 0 && !s.target.contains('@') {
        format!("root@{}", s.target)
    } else {
        s.target.clone()
    };
    Some(segment_for(app, &sanitize(&shown), &remote.state()))
}

/// The segment for `state` (also used by the tests for every state).
pub fn segment_for(app: &App, target: &str, state: &LinkState) -> Segment {
    let a: [(&str, &dyn std::fmt::Display); 1] = [("target", &target)];
    let (tiers, tone) = match state {
        LinkState::Connected => (
            [
                app.tf("rlife.st_connected", &a),
                app.t("rlife.st_tiny").to_string(),
                app.t("rlife.st_tiny").to_string(),
            ],
            Tone::Normal,
        ),
        LinkState::Stalled => (
            [
                app.tf("rlife.st_stalled", &a),
                app.t("rlife.st_stalled_short").to_string(),
                app.t("rlife.st_alert_tiny").to_string(),
            ],
            Tone::Warning,
        ),
        LinkState::Reconnecting { n } => {
            let b: [(&str, &dyn std::fmt::Display); 2] = [("target", &target), ("n", n)];
            (
                [
                    app.tf("rlife.st_reconnecting", &b),
                    app.tf("rlife.st_reconnecting_short", &b),
                    app.tf("rlife.st_reconnecting_tiny", &b),
                ],
                Tone::Warning,
            )
        }
        LinkState::Failed(_) => (
            [
                app.tf("rlife.st_failed", &a),
                app.t("rlife.st_failed_short").to_string(),
                app.t("rlife.st_alert_tiny").to_string(),
            ],
            Tone::Error,
        ),
        LinkState::Closed => (
            [
                app.tf("rlife.st_closed", &a),
                app.t("rlife.st_closed_short").to_string(),
                app.t("rlife.st_tiny").to_string(),
            ],
            Tone::Normal,
        ),
    };
    Segment { tiers, tone }
}

/// The deleted-file question of a modified tab of SSH place `place`: the server is named by
/// its target, the file name made safe (SEC-R10). `None` for LOCAL.
pub fn deleted_wording(app: &App, place: PlaceId, name: &str) -> Option<(String, String)> {
    if place.is_local() {
        return None;
    }
    let host = host(app, place);
    let name = sanitize(name);
    Some((
        app.tf("rlife.deleted_title", &[("host", &host)]),
        app.tf("rlife.deleted_ask", &[("name", &name), ("host", &host)]),
    ))
}

/// The notice after a disk check that kept a modified buffer (`deleted`, else changed),
/// worded for the server of SSH place `place`. `name` is already safe to show.
pub fn kept_notice(app: &App, place: PlaceId, name: &str, deleted: bool) -> String {
    if place.is_local() {
        return if deleted {
            app.tf("rlife.deleted_kept", &[("name", &name)])
        } else {
            app.tf("rlife.changed_kept", &[("name", &name)])
        };
    }
    let host = host(app, place);
    let a: [(&str, &dyn std::fmt::Display); 2] = [("name", &name), ("host", &host)];
    if deleted {
        app.tf("rlife.deleted_kept_remote", &a)
    } else {
        app.tf("rlife.changed_kept_remote", &a)
    }
}

// ---- R29b: retry, the fence question, the close question, disconnect -------------------------

/// Whether the supervisor takes a Retry after this failure (a fence refusal, a protocol break
/// or another helper version is final for the link).
fn retryable(why: &FailReason) -> bool {
    matches!(why, FailReason::GaveUp | FailReason::Connect(_))
}

/// AC-R18, SEC-R16: the reconnect of place `id` reached another server or folder. Nothing was
/// sent; the question says so and offers Disconnect (that place), Keep open selected (its tabs
/// and their unsaved text stay). With another question open, the notice already shown stands
/// alone.
fn ask_not_same(app: &mut App, id: PlaceId, why: &FailReason) {
    if app.dialog.is_some() {
        return;
    }
    let target = host(app, id);
    let a: [(&str, &dyn std::fmt::Display); 1] = [("target", &target)];
    let (title, message) = if *why == FailReason::DifferentServer {
        (
            app.t("rleave.not_same_server_title"),
            app.tf("rleave.not_same_server", &a),
        )
    } else {
        (
            app.t("rleave.not_same_folder_title"),
            app.tf("rleave.not_same_folder", &a),
        )
    };
    let mut dialog = ConfirmDialog::new(
        title,
        message,
        &[app.t("rleave.disconnect"), app.t("rleave.keep_open")],
    );
    dialog.selected = 1;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::RemoteNotSame(id),
    );
}

/// SSH place `id` is retried (plan ssh-ws §2 Drop: Enter on its header, or the Retry action),
/// decided by code: one more reconnect cycle of its own link after the tries ran out or a
/// launch failed, while that link can take one. Another server or folder keeps its question
/// ([`ask_not_same`]); a link that ended for good (a protocol break, another helper version, no
/// supervisor to retry) says why again; a link that is
/// up or already trying says so; a place not in the window, without a connection or with a
/// closed link, says it is not connected. Nothing here starts a new connect.
pub fn retry_place(app: &mut App, id: PlaceId) {
    let target = host(app, id);
    let a: [(&str, &dyn std::fmt::Display); 1] = [("target", &target)];
    let link = app.places.ssh(id).and_then(|s| s.live()).map(|l| {
        let supervised = l.life.as_ref().is_some_and(|l| l.supervisor.is_some());
        (l.remote.state(), supervised)
    });
    let (level, text) = match link {
        None | Some((LinkState::Closed, _)) => {
            (NoticeLevel::Warning, app.t("rleave.not_remote").to_string())
        }
        Some((LinkState::Failed(why), true)) if retryable(&why) => {
            if let Some(sup) = life_mut(app, id).and_then(|l| l.supervisor.as_ref()) {
                sup.retry();
            }
            (NoticeLevel::Info, app.tf("rleave.retrying", &a))
        }
        Some((LinkState::Failed(why), _))
            if matches!(
                why,
                FailReason::DifferentServer | FailReason::DifferentFolder
            ) =>
        {
            ask_not_same(app, id, &why);
            return;
        }
        Some((LinkState::Failed(why), _)) => {
            let reason = fail_text(app, &why);
            let b: [(&str, &dyn std::fmt::Display); 2] = [("target", &target), ("reason", &reason)];
            (NoticeLevel::Error, app.tf("rlife.failed", &b))
        }
        Some((LinkState::Connected, _)) => {
            (NoticeLevel::Info, app.tf("rleave.retry_connected", &a))
        }
        Some((LinkState::Stalled | LinkState::Reconnecting { .. }, _)) => {
            (NoticeLevel::Info, app.tf("rleave.retry_busy", &a))
        }
    };
    app.notify(level, text);
}

/// What a close question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// The window closes (ctrl+q, the close button, SIGTERM): every place.
    Quit,
    /// SSH place `.0` closes (its section's x); the window,
    /// LOCAL and every other place stay.
    Place(PlaceId),
}

/// What a close ends, for its one question (AC-R16).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    /// The modified tabs, as their tab names them.
    pub unsaved: Vec<String>,
    /// Running terminals on a server.
    pub remote_terminals: usize,
    /// Running terminals on this machine.
    pub local_terminals: usize,
}

impl Counts {
    pub fn is_empty(&self) -> bool {
        *self == Counts::default()
    }
}

/// The name of document `i` in a question: its path relative to its own place's folders, made
/// safe to show (a server path is never named after a LOCAL folder of the same path); an SSH
/// place's file is prefixed with that place's target when `with_place`.
pub(crate) fn doc_name(app: &App, i: usize, with_place: bool) -> String {
    let Some(doc) = app.docs.get(i) else {
        return String::new();
    };
    let place = app.views.get(i).map_or(PlaceId::LOCAL, |v| v.place);
    let Some(p) = doc.path.as_deref() else {
        return app.t("file.untitled").to_string();
    };
    if place.is_local() {
        return sanitize(&app.display_path(p));
    }
    let name = match crate::place_jobs::workspace_of(app, place) {
        Some(ws) => sanitize(&ws.display_path(p)),
        None => sanitize(&p.display().to_string()),
    };
    if with_place {
        format!("{}: {name}", host(app, place))
    } else {
        name
    }
}

/// Whether document `i` is one that `leave` closes.
fn in_leave(app: &App, i: usize, leave: Leave) -> bool {
    match leave {
        Leave::Quit => true,
        Leave::Place(id) => app.views.get(i).is_some_and(|v| v.place == id),
    }
}

/// What `leave` would end now.
pub fn counts(app: &App, leave: Leave) -> Counts {
    // One pass: a tab's status is set by its reader thread and may change between reads.
    let (mut remote_terminals, mut local_terminals) = (0, 0);
    for t in app.terminal.tabs.iter().filter(|t| t.running()) {
        match leave {
            Leave::Quit if t.is_remote() => remote_terminals += 1,
            Leave::Quit => local_terminals += 1,
            Leave::Place(id) if t.place() == id => remote_terminals += 1,
            Leave::Place(_) => {}
        }
    }
    Counts {
        unsaved: (0..app.docs.len())
            .filter(|&i| in_leave(app, i, leave) && app.docs[i].is_modified())
            .map(|i| doc_name(app, i, leave == Leave::Quit))
            .collect(),
        remote_terminals,
        local_terminals,
    }
}

/// "1 unsaved file (a.txt), 2 remote terminals".
pub fn counts_text(app: &App, c: &Counts) -> String {
    let mut parts = Vec::new();
    let n = c.unsaved.len();
    if n > 0 {
        let a: [(&str, &dyn std::fmt::Display); 2] = [("n", &n), ("files", &c.unsaved.join(", "))];
        parts.push(crate::i18n::pick(
            n,
            app.tf("rleave.unsaved_one", &a),
            app.tf("rleave.unsaved_many", &a),
        ));
    }
    let (r, l) = (c.remote_terminals, c.local_terminals);
    if r > 0 {
        let a: [(&str, &dyn std::fmt::Display); 1] = [("n", &r)];
        parts.push(crate::i18n::pick(
            r,
            app.tf("rleave.remote_terminal_one", &a),
            app.tf("rleave.remote_terminals", &a),
        ));
    }
    if l > 0 {
        let a: [(&str, &dyn std::fmt::Display); 1] = [("n", &l)];
        parts.push(crate::i18n::pick(
            l,
            app.tf("rleave.local_terminal_one", &a),
            app.tf("rleave.local_terminals", &a),
        ));
    }
    parts.join(", ")
}

/// What disconnecting place `id` ends (UI spec S8): its unsaved files, its running terminals
/// and, when `programs`, the names of its running tabs whose foreground is not the shell (or
/// cannot be told).
fn leave_facts(app: &App, id: PlaceId, programs: bool) -> LeaveFacts {
    let c = counts(app, Leave::Place(id));
    let running = if programs {
        (app.terminal.tabs.iter())
            .filter(|t| t.place() == id && t.running() && !t.shell_in_foreground())
            .map(|t| t.title())
            .collect()
    } else {
        Vec::new()
    };
    LeaveFacts {
        unsaved: c.unsaved,
        running,
        terminals: c.remote_terminals,
    }
}

/// The Disconnect question of place `id` (UI spec F11, S8): asked only when a file of it is
/// unsaved or, when `programs`, one of its tabs runs a program other than the shell. `true`:
/// nothing to ask, the caller disconnects at once.
fn ask_disconnect_place(app: &mut App, id: PlaceId, programs: bool) -> bool {
    let facts = leave_facts(app, id, programs);
    if !facts.needs_dialog() {
        return true;
    }
    let dialog = ssh_dialogs::disconnect_dialog(app, &host(app, id), &facts);
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::RemoteLeave(Leave::Place(id)),
    );
    false
}

/// The one question before `leave`, naming what ends (AC-R16, SEC-R20): Save all / Discard /
/// Cancel with unsaved files, else Close (Disconnect) / Cancel; Cancel selected. A place's
/// Disconnect asks as [`ask_disconnect_place`] says. `true`: nothing to ask, the caller goes on
/// at once.
pub fn ask_leave(app: &mut App, leave: Leave) -> bool {
    if let Leave::Place(id) = leave {
        return ask_disconnect_place(app, id, true);
    }
    let c = counts(app, leave);
    if c.is_empty() {
        return true;
    }
    let ids: Vec<PlaceId> = app.places.all().iter().map(|s| s.id()).collect();
    let names: Vec<String> = ids.into_iter().map(|id| host(app, id)).collect();
    let target = names.join(", ");
    let what = counts_text(app, &c);
    let a: [(&str, &dyn std::fmt::Display); 2] = [("target", &target), ("what", &what)];
    let title = app.tf("rleave.close_title", &a);
    let mut message = app.tf("rleave.close_ask", &a);
    let buttons: Vec<&str> = if c.unsaved.is_empty() {
        vec![app.t("rleave.close"), app.t("dialog.cancel")]
    } else {
        message.push(' ');
        message.push_str(app.t("rleave.discard_note"));
        vec![
            app.t("quit.save_all"),
            app.t("dialog.discard"),
            app.t("dialog.cancel"),
        ]
    };
    let mut dialog = ConfirmDialog::new(title, message, &buttons);
    dialog.selected = buttons.len() - 1;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::RemoteLeave(leave),
    );
    false
}

/// The answer to [`ask_leave`]. With unsaved files of `leave`: Save all saves them (a server
/// file through its server) and goes on once every save landed (a failed or refused one stops
/// it with a notice); Discard keeps them in the recovery folder first (nothing is discarded
/// when that write fails). Without: button 0 goes on. A place closed meanwhile asks nothing
/// more.
pub fn answer_leave(app: &mut App, leave: Leave, button: usize) {
    if let Leave::Place(id) = leave
        && app.places.ssh(id).is_none()
    {
        return;
    }
    let mine: Vec<usize> = (0..app.docs.len())
        .filter(|&i| in_leave(app, i, leave))
        .collect();
    let unsaved = mine.iter().any(|&i| app.docs[i].is_modified());
    match (unsaved, button) {
        (false, 0) => go(app, leave),
        (true, 0) => match save_unsaved(app, &mine) {
            Saving::Saved => go(app, leave),
            Saving::Pending => app.remote_ui.leaving = Some(leave),
            Saving::Stopped => {}
        },
        (true, 1) => match app.keep_discarded(&mine) {
            Ok(files) => {
                if !files.is_empty() {
                    let list: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
                    let text = app.tf("quit.kept", &[("files", &list.join(", "))]);
                    match leave {
                        Leave::Quit => app.exit_messages.push(text),
                        Leave::Place(_) => app.info(text),
                    }
                }
                go(app, leave);
            }
            Err(e) => app.error(e),
        },
        _ => {}
    }
}

/// How a Save All of some documents went ([`save_unsaved`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saving {
    /// Every unsaved one was saved.
    Saved,
    /// A server save still runs on a place job; its answer comes later.
    Pending,
    /// A save failed or opened the external-change prompt: the rest were not tried.
    Stopped,
}

/// Saves the unsaved documents among `docs` in order, a server file through its server; the
/// first save that fails or asks stops the run.
pub fn save_unsaved(app: &mut App, docs: &[usize]) -> Saving {
    let mut pending = false;
    for &i in docs {
        if !app.docs.get(i).is_some_and(|d| d.is_modified()) {
            continue;
        }
        match save_doc(app, i) {
            SaveOutcome::Saved => {}
            SaveOutcome::Pending => pending = true,
            SaveOutcome::Prompted | SaveOutcome::Failed => return Saving::Stopped,
        }
    }
    if pending {
        Saving::Pending
    } else {
        Saving::Saved
    }
}

/// A Save all of the close question waits for its server saves; once none is out, the close
/// goes on, or stops with a notice when a file of it is still unsaved (a refused or failed
/// save).
fn leave_when_saved(app: &mut App) {
    let Some(leave) = app.remote_ui.leaving else {
        return;
    };
    if crate::place_jobs::pending(app) > 0 {
        return;
    }
    app.remote_ui.leaving = None;
    let unsaved = (0..app.docs.len()).any(|i| in_leave(app, i, leave) && app.docs[i].is_modified());
    if unsaved {
        let text = app.t("rleave.not_saved").to_string();
        app.warn(text);
        return;
    }
    go(app, leave);
}

fn go(app: &mut App, leave: Leave) {
    match leave {
        Leave::Quit => app.quit = true,
        Leave::Place(id) => disconnect_place(app, id),
    }
}

/// Closes SSH place `id` (plan ssh-ws §2 Close: its section's x), asking first only when a
/// file of it is unsaved or one of its tabs runs a program other than the shell (F11).
pub fn close_place_asking(app: &mut App, id: PlaceId) {
    if app.places.ssh(id).is_none() {
        return;
    }
    if ask_leave(app, Leave::Place(id)) {
        disconnect_place(app, id);
    }
}

/// Disconnect chosen in the Not the Same Server / Folder question: the user already chose to
/// end the place, so only its unsaved files are asked about.
pub fn close_place_after_not_same(app: &mut App, id: PlaceId) {
    if app.places.ssh(id).is_none() {
        return;
    }
    if ask_disconnect_place(app, id, false) {
        disconnect_place(app, id);
    }
}

/// Ends SSH place `id` and only it (plan ssh-ws §2 Close, AC-S3, SEC-S4): (1) the place leaves
/// the window first, so nothing closed after it reaches its watches on the server from the UI
/// thread; a handover to its target in progress ends too (it would bring the place back); its
/// editors (unsaved text was saved or kept in the recovery folder by the question), terminals
/// and pickers close; (2-4) on a worker its supervisor stops, its helper ends every process of
/// the place, its watches and git let go, and its ssh master gets `-O exit` when vr-ide owns it
/// (never the user's own ControlPath); (5) its section goes. LOCAL and every other place are
/// untouched.
pub fn disconnect_place(app: &mut App, id: PlaceId) {
    // Named before the place leaves the window: its target goes with it.
    let target = host(app, id);
    if end_place(app, id, None) {
        let text = app.tf("rleave.closed", &[("target", &target)]);
        app.info(text);
    }
}

/// [`disconnect_place`] for the clean-up of a removed connection ([`super::forget::cleanup`]):
/// the same close of the place, its helper removed over its link after it ended (`then`), and
/// no notice of its own (the clean-up says what it did). `false`: the place was not in the
/// window.
pub(crate) fn disconnect_place_then(
    app: &mut App,
    id: PlaceId,
    then: Option<super::forget::Uninstall>,
) -> bool {
    end_place(app, id, then)
}

/// The close of [`disconnect_place`]; `false` when place `id` was not in the window.
fn end_place(app: &mut App, id: PlaceId, then: Option<super::forget::Uninstall>) -> bool {
    let Some(raw_target) = app.places.ssh(id).map(|s| s.target.clone()) else {
        return false;
    };
    let Some(ws) = app.places.remove(id) else {
        return false;
    };
    if app
        .remote_ui
        .handover
        .as_ref()
        .is_some_and(|h| h.target == raw_target)
    {
        super::end_handover(app);
    }
    for i in (0..app.docs.len()).rev() {
        if app.views.get(i).is_some_and(|v| v.place == id) {
            app.close_doc(i);
        }
    }
    // The editor-strip terminals of the saved connection the place was close with it.
    if let Some(conn) = ws.conn {
        for t in app.terminal.editor_ids(conn) {
            crate::commands::terminal::close_by_id(app, t);
        }
    }
    for i in (0..app.terminal.tabs.len()).rev() {
        if app.terminal.tabs[i].place() == id {
            crate::commands::terminal::close_tab(app, i);
        }
    }
    if app.remote_ui.leaving == Some(Leave::Place(id)) {
        app.remote_ui.leaving = None;
    }
    crate::commands::explorer::forget_section_watches(app, id);
    app.remote_ui.helper_dirs.retain(|(p, _)| *p != id);
    // That connection's masters, link and lock end last, after the place's helper.
    let owned = ws
        .conn
        .and_then(|c| crate::ssh_conn::lifecycle::take_owned(app, c, id));
    super::end_place_then(app, ws, then, owned);
    crate::commands::explorer::sync_places(app);
    crate::git::roots_changed(app);
    app.dirty = true;
    true
}
