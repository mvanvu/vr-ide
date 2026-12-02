//! A remote window after the connect (R29a): the link's events become notices and file
//! re-checks, the status row segment shows every link state, and the title names the server.
//! R29b: the login tab opens again when ssh needs a login, a fence refusal asks whether to
//! disconnect, `remote.retry` / `remote.disconnect`, the one close question with counts, and the
//! server folders the window lets go are closed on the helper.
//!
//! Everything the user reads about the server here names it by the target the one validator
//! accepted at the connect (SEC-R10, SEC-R21), never by what the helper or a remote program
//! reports. The reconnect itself is vr-remote's supervisor; this file starts it for the window,
//! reads its events on the UI thread ([`tick`]) and stops it with the window.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, LinkState, RemoteEvent};
use vr_remote::supervisor::{Connector, Supervisor, SystemClock};

use crate::app::{App, NoticeLevel};
use crate::commands::dialog::DialogAction;
use crate::commands::file::{SaveOutcome, save_doc};
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use crate::ui::safe_text::sanitize;

/// The link of a remote window: its events and the supervisor that reconnects it.
pub struct Life {
    events: Receiver<RemoteEvent>,
    /// `None`: nothing reconnects (a backend without a connector).
    supervisor: Option<Supervisor>,
    /// A drop was told and no reconnect since: the next drop state says nothing new.
    down: bool,
    /// The link-state notices shown so far: a newer state replaces them, so a stale "lost"
    /// never stays behind "reconnected".
    said: Vec<String>,
}

impl Life {
    /// Whether a reconnect supervisor runs for the window.
    pub fn supervised(&self) -> bool {
        self.supervisor.is_some()
    }

    /// The supervisor, taken out to be stopped (and waited for) by the window's close.
    pub(crate) fn take_supervisor(&mut self) -> Option<Supervisor> {
        self.supervisor.take()
    }
}

/// The link of an SSH place the connect just added (plan ssh-ws §2 Connect step 3): its
/// events are subscribed before the supervisor starts, and with a connector the supervisor
/// reconnects it after a drop (only the connect the user made, SEC-R17). The place keeps it
/// ([`crate::places::Live::life`]); the window's close stops it.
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

#[cfg(test)]
impl Life {
    /// Takes the events still queued and counts them.
    pub(crate) fn queued(&self) -> usize {
        self.events.try_iter().count()
    }
}

/// The events that came since the last tick, applied in order (from `remote::tick`).
pub fn tick(app: &mut App) {
    drain_places(app);
    leave_when_saved(app);
    let Some(life) = app.remote_ui.life.as_ref() else {
        return;
    };
    let events: Vec<RemoteEvent> = life.events.try_iter().collect();
    for ev in events {
        apply(app, ev);
    }
}

/// Empties the event queue of every SSH place's link so it cannot grow for the window's life.
/// Nothing reads them yet: the connect refusal reads the link's state itself
/// (`remote::live_place_of`); S10b turns these events into per-place notices.
fn drain_places(app: &App) {
    for s in app.places.all().iter() {
        if let Some(life) = s.live().and_then(|l| l.life.as_ref()) {
            life.events.try_iter().for_each(drop);
        }
    }
}

/// Shows the link-state notice `text`, in place of the earlier ones of this window.
fn say(app: &mut App, level: NoticeLevel, text: String) {
    if let Some(life) = app.remote_ui.life.as_mut() {
        let old = std::mem::take(&mut life.said);
        app.notices.retain(|n| !old.contains(&n.text));
    }
    app.notify(level, text.clone());
    if let Some(life) = app.remote_ui.life.as_mut() {
        life.said.push(text);
    }
}

fn set_down(app: &mut App, down: bool) -> bool {
    let Some(life) = app.remote_ui.life.as_mut() else {
        return false;
    };
    std::mem::replace(&mut life.down, down)
}

pub(crate) fn apply(app: &mut App, ev: RemoteEvent) {
    app.dirty = true;
    let target = target_text(app);
    match ev {
        RemoteEvent::StateChanged(
            state @ (LinkState::Stalled | LinkState::Reconnecting { .. }),
        ) => {
            // A Reconnecting after a login means the master answers again.
            if matches!(state, LinkState::Reconnecting { .. }) {
                super::hide_login(app);
            }
            if !set_down(app, true) {
                let text = app.tf("rlife.lost", &[("target", &target)]);
                say(app, NoticeLevel::Warning, text);
            }
        }
        RemoteEvent::StateChanged(LinkState::LoginNeeded) => {
            set_down(app, true);
            // The supervisor asks once per cycle; the tab opens once with it (AC-R13).
            let text = if super::reopen_login(app) {
                app.tf("rleave.login_opened", &[("target", &target)])
            } else {
                app.tf("rlife.login_needed", &[("target", &target)])
            };
            say(app, NoticeLevel::Warning, text);
        }
        RemoteEvent::StateChanged(LinkState::Failed(why)) => {
            set_down(app, true);
            let reason = fail_text(app, &why);
            let a: [(&str, &dyn std::fmt::Display); 2] = [("target", &target), ("reason", &reason)];
            let text = if retryable(&why) {
                app.tf("rleave.failed_retry", &a)
            } else {
                app.tf("rlife.failed", &a)
            };
            say(app, NoticeLevel::Error, text);
            if matches!(
                why,
                FailReason::DifferentServer | FailReason::DifferentFolder
            ) {
                ask_not_same(app, &why);
            }
        }
        RemoteEvent::StateChanged(LinkState::Connected | LinkState::Closed) => {}
        RemoteEvent::Reconnected => {
            super::hide_login(app);
            set_down(app, false);
            let text = app.tf("rlife.reconnected", &[("target", &target)]);
            say(app, NoticeLevel::Info, text);
        }
        // Open files the server changed while the link was down (AC-R14): reloaded when
        // unmodified, marked changed when modified, one notice names them.
        // The window-level link names no place, so its list matches no tab (S10b reads each
        // place's own link and calls `place_jobs::files_changed` with that place).
        RemoteEvent::FilesChanged(_) => {}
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
    }
}

/// The server as the window-level link's notices name it: that link names no place (S10b
/// moves these notices per place, named by the place's target).
fn target_text(app: &App) -> String {
    app.t("rlife.the_server").to_string()
}

/// How the status segment is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Warning,
    Error,
}

/// The status row segment of a remote window: its texts from the longest to the shortest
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
        LinkState::LoginNeeded => (
            [
                app.tf("rlife.st_login", &a),
                app.t("rlife.st_login_short").to_string(),
                app.t("rlife.st_alert_tiny").to_string(),
            ],
            Tone::Warning,
        ),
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
pub fn deleted_wording(
    app: &App,
    place: crate::places::PlaceId,
    name: &str,
) -> Option<(String, String)> {
    if place.is_local() {
        return None;
    }
    let host = crate::ai::remote::host(app, place);
    let name = sanitize(name);
    Some((
        app.tf("rlife.deleted_title", &[("host", &host)]),
        app.tf("rlife.deleted_ask", &[("name", &name), ("host", &host)]),
    ))
}

/// The notice after a disk check that kept a modified buffer (`deleted`, else changed),
/// worded for the server of SSH place `place`. `name` is already safe to show.
pub fn kept_notice(app: &App, place: crate::places::PlaceId, name: &str, deleted: bool) -> String {
    if place.is_local() {
        return if deleted {
            app.tf("rlife.deleted_kept", &[("name", &name)])
        } else {
            app.tf("rlife.changed_kept", &[("name", &name)])
        };
    }
    let host = crate::ai::remote::host(app, place);
    let a: [(&str, &dyn std::fmt::Display); 2] = [("name", &name), ("host", &host)];
    if deleted {
        app.tf("rlife.deleted_kept_remote", &a)
    } else {
        app.tf("rlife.changed_kept_remote", &a)
    }
}

// ---- R29b: retry, the fence question, the close question, disconnect -------------------------

/// Whether the supervisor takes a Retry after this failure (a fence refusal, a protocol break
/// or another helper version is final for the window).
fn retryable(why: &FailReason) -> bool {
    matches!(why, FailReason::GaveUp | FailReason::Connect(_))
}

/// AC-R18, SEC-R16: the reconnect reached another server or folder. Nothing was sent; the
/// question says so and offers Disconnect, Keep open selected (the tabs and their unsaved text
/// stay). With another question open, the notice already shown stands alone.
fn ask_not_same(app: &mut App, why: &FailReason) {
    if app.dialog.is_some() {
        return;
    }
    // A server folder picker lists the server that is no longer the same: it closes, and an
    // AI add waiting for its pick is dropped (nothing may be picked from it afterwards).
    if let Some((_, why_open)) = app.folder_picker.take() {
        if matches!(why_open, crate::folder_picker::PickFor::AiAddFolder { .. }) {
            app.ai.pending_add = None;
        }
        app.dirty = true;
    }
    let target = target_text(app);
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
    app.open_dialog(DialogWidget::Confirm(dialog), DialogAction::RemoteNotSame);
}

/// `remote.retry` (the Retry of the "failed" state) on the active place: see [`retry_place`].
pub fn retry(app: &mut App) {
    retry_place(app, app.active_place());
}

/// One more reconnect cycle of SSH place `id` after the tries ran out or a launch failed. Any
/// other state says why nothing is done; LOCAL, or a place without a live link, says it is not
/// connected.
pub fn retry_place(app: &mut App, id: crate::places::PlaceId) {
    let target = crate::ai::remote::host(app, id);
    let a: [(&str, &dyn std::fmt::Display); 1] = [("target", &target)];
    let Some(live) = app.places.ssh(id).and_then(|s| s.live()) else {
        let text = app.t("rleave.not_remote").to_string();
        app.warn(text);
        return;
    };
    let state = live.remote.state();
    let supervised = live.life.as_ref().and_then(|l| l.supervisor.as_ref());
    let (level, text) = match state {
        LinkState::Failed(why) if retryable(&why) => match supervised {
            Some(sup) => {
                sup.retry();
                (NoticeLevel::Info, app.tf("rleave.retrying", &a))
            }
            None => (NoticeLevel::Warning, app.tf("rleave.retry_none", &a)),
        },
        LinkState::Failed(why) => {
            let reason = fail_text(app, &why);
            (
                NoticeLevel::Warning,
                app.tf(
                    "rleave.retry_final",
                    &[("target", &target), ("reason", &reason)],
                ),
            )
        }
        LinkState::Connected => (NoticeLevel::Info, app.tf("rleave.retry_connected", &a)),
        LinkState::Closed => (NoticeLevel::Warning, app.tf("rleave.retry_none", &a)),
        LinkState::Stalled | LinkState::Reconnecting { .. } | LinkState::LoginNeeded => {
            (NoticeLevel::Info, app.tf("rleave.retry_busy", &a))
        }
    };
    app.notify(level, text);
}

/// What a close question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// The window closes (ctrl+q, the close button, SIGTERM).
    Quit,
    /// `remote.disconnect`: the window goes back to the empty welcome state.
    Disconnect,
}

/// What the close of a remote window ends, for its one question (AC-R16).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    /// The modified tabs, as their tab names them.
    pub unsaved: Vec<String>,
    /// Running terminals on the server.
    pub remote_terminals: usize,
    /// Running local terminals left from before the window turned remote.
    pub local_terminals: usize,
    /// Running AI sessions (agents on the server PTYs).
    pub agents: usize,
}

impl Counts {
    pub fn is_empty(&self) -> bool {
        *self == Counts::default()
    }
}

/// What a close of the window would end now.
pub fn counts(app: &App) -> Counts {
    // One pass: a tab's status is set by its reader thread and may change between reads.
    let (mut remote_terminals, mut local_terminals) = (0, 0);
    for t in app.terminal.tabs.iter().filter(|t| t.running()) {
        if t.is_remote() {
            remote_terminals += 1;
        } else if t.connect_login.is_none() {
            // The link's own login is not a terminal of the workspace.
            local_terminals += 1;
        }
    }
    Counts {
        unsaved: app
            .docs
            .iter()
            .filter(|d| d.is_modified())
            .map(|d| {
                d.path.as_deref().map_or_else(
                    || app.t("file.untitled").to_string(),
                    |p| sanitize(&app.display_path(p)),
                )
            })
            .collect(),
        remote_terminals,
        local_terminals,
        agents: app.ai.running(),
    }
}

/// "1 unsaved file (a.txt), 2 remote terminals, 1 agent".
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
    let (r, l, g) = (c.remote_terminals, c.local_terminals, c.agents);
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
    if g > 0 {
        let a: [(&str, &dyn std::fmt::Display); 1] = [("n", &g)];
        parts.push(crate::i18n::pick(
            g,
            app.tf("rleave.agent_one", &a),
            app.tf("rleave.agents", &a),
        ));
    }
    parts.join(", ")
}

/// The one question before a remote window closes or disconnects, naming what ends (AC-R16,
/// SEC-R20): Save all / Discard / Cancel with unsaved files, else Close (Disconnect) / Cancel;
/// Cancel selected. `true`: nothing to ask, the caller goes on at once.
pub fn ask_leave(app: &mut App, leave: Leave) -> bool {
    let c = counts(app);
    if c.is_empty() {
        return true;
    }
    let target = target_text(app);
    let what = counts_text(app, &c);
    let a: [(&str, &dyn std::fmt::Display); 2] = [("target", &target), ("what", &what)];
    let (title, mut message, go) = match leave {
        Leave::Quit => (
            app.tf("rleave.close_title", &a),
            app.tf("rleave.close_ask", &a),
            app.t("rleave.close"),
        ),
        Leave::Disconnect => (
            app.tf("rleave.disconnect_title", &a),
            app.tf("rleave.disconnect_ask", &a),
            app.t("rleave.disconnect"),
        ),
    };
    let buttons: Vec<&str> = if c.unsaved.is_empty() {
        vec![go, app.t("dialog.cancel")]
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

/// The answer to [`ask_leave`]. With unsaved files: Save all saves them through the server and
/// goes on once every save landed (a failed or refused one stops it with a notice); Discard
/// keeps them in the recovery folder first (nothing is discarded when that write fails).
/// Without: button 0 goes on.
pub fn answer_leave(app: &mut App, leave: Leave, button: usize) {
    let unsaved = app.docs.iter().any(|d| d.is_modified());
    match (unsaved, button) {
        (false, 0) => go(app, leave),
        (true, 0) => {
            let mut pending = false;
            for i in 0..app.docs.len() {
                if !app.docs[i].is_modified() {
                    continue;
                }
                match save_doc(app, i) {
                    SaveOutcome::Saved => {}
                    SaveOutcome::Pending => pending = true,
                    SaveOutcome::Prompted | SaveOutcome::Failed => return,
                }
            }
            if pending {
                app.remote_ui.leaving = Some(leave);
            } else {
                go(app, leave);
            }
        }
        (true, 1) => {
            let all: Vec<usize> = (0..app.docs.len()).collect();
            match app.keep_discarded(&all) {
                Ok(files) => {
                    if !files.is_empty() {
                        let list: Vec<String> =
                            files.iter().map(|f| f.display().to_string()).collect();
                        let text = app.tf("quit.kept", &[("files", &list.join(", "))]);
                        match leave {
                            Leave::Quit => app.exit_messages.push(text),
                            Leave::Disconnect => app.info(text),
                        }
                    }
                    go(app, leave);
                }
                Err(e) => app.error(e),
            }
        }
        _ => {}
    }
}

/// A Save all of the close question waits for its server saves; once none is out, the close
/// goes on, or stops with a notice when a file is still unsaved (a refused or failed save).
fn leave_when_saved(app: &mut App) {
    let Some(leave) = app.remote_ui.leaving else {
        return;
    };
    if crate::place_jobs::pending(app) > 0 {
        return;
    }
    app.remote_ui.leaving = None;
    if app.docs.iter().any(|d| d.is_modified()) {
        let text = app.t("rleave.not_saved").to_string();
        app.warn(text);
        return;
    }
    go(app, leave);
}

fn go(app: &mut App, leave: Leave) {
    match leave {
        Leave::Quit => app.quit = true,
        Leave::Disconnect => disconnect_now(app),
    }
}

/// `remote.disconnect`: the window-level disconnect of the old single-place window is gone
/// (the window stays local); closing an SSH place is per place (S10b, `close_place_asking`).
/// Until then it names the place it would close (the active one when it is an SSH place, else
/// every SSH place) and says closing arrives later; with no SSH place, that there is none.
pub fn disconnect(app: &mut App) {
    let active = app.active_place();
    let ids: Vec<_> = if active.is_local() {
        app.places.all().iter().map(|s| s.id()).collect()
    } else {
        vec![active]
    };
    if ids.is_empty() {
        let text = app.t("rleave.not_remote").to_string();
        app.warn(text);
        return;
    }
    let names: Vec<String> = ids
        .into_iter()
        .map(|id| crate::ai::remote::host(app, id))
        .collect();
    close_later(app, &names.join(", "));
}

/// Closing SSH place(s) `target` from this window arrives with S10b: said, nothing is closed.
fn close_later(app: &mut App, target: &str) {
    let text = app.tf("rleave.close_later", &[("target", &target)]);
    app.warn(text);
}

/// The close question's go-ahead for a disconnect: the window-level link (none since the
/// window stays local) ends; nothing of the window is emptied.
pub fn disconnect_now(app: &mut App) {
    super::disconnect(app);
}

/// Closes SSH place `id`, asking first when something of it is still open (plan ssh-ws §2
/// Close). S10b builds the per-place close; until then the place is told not closable here.
pub fn close_place_asking(app: &mut App, id: crate::places::PlaceId) {
    let target = crate::ai::remote::host(app, id);
    close_later(app, &target);
}

/// Reconnects SSH place `id` (plan ssh-ws §2 Drop, Restore: click or Enter on its header):
/// one more reconnect cycle of its own link ([`retry_place`]) while it has one, else a new
/// connect with the visible login that fills the same place ([`super::reconnect`]).
pub fn reconnect_place(app: &mut App, id: crate::places::PlaceId) {
    if app.places.ssh(id).is_some_and(|s| !s.is_live()) {
        super::reconnect(app, id);
        return;
    }
    retry_place(app, id);
}

/// Server folders SSH place `place` no longer has (an Open that replaced them) are closed on
/// its helper, off the UI thread (rider of R28e). A path that is still one of the place's
/// folders is kept; LOCAL has no helper.
pub fn release_place_roots(app: &App, place: crate::places::PlaceId, paths: Vec<PathBuf>) {
    let Some(s) = app.places.ssh(place) else {
        return;
    };
    let Some(fs) = s.live().and_then(|l| l.server.clone()) else {
        return;
    };
    let roots = s.ws.paths();
    let gone: Vec<PathBuf> = paths.into_iter().filter(|p| !roots.contains(p)).collect();
    if gone.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for p in gone {
            fs.close_root(&p);
        }
    });
}
