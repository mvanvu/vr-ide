//! A remote window after the connect (R29a): the link's events become notices and file
//! re-checks, the status row segment shows every link state, and the title names the server.
//!
//! Everything the user reads about the server here names it by the target the one validator
//! accepted at the connect (SEC-R10, SEC-R21), never by what the helper or a remote program
//! reports. The reconnect itself is vr-remote's supervisor; this file starts it for the window,
//! reads its events on the UI thread ([`tick`]) and stops it with the window.

use std::sync::mpsc::Receiver;

use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, LinkState, RemoteEvent};
use vr_remote::supervisor::{Connector, Supervisor, SystemClock};

use crate::app::{App, NoticeLevel};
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
}

/// The window just became remote: its events are read from now on and, with a connector, the
/// supervisor reconnects it after a drop (it re-runs only the connect the user made, SEC-R17).
pub fn attach(app: &mut App, fs: RemoteFs, connector: Option<Box<dyn Connector>>) {
    let Some(remote) = app.remote() else {
        return;
    };
    // Subscribed before the supervisor starts, so no state of its first cycle is missed.
    let events = remote.events();
    let supervisor = connector.map(|c| Supervisor::start(fs, c, Box::new(SystemClock)));
    app.remote_ui.life = Some(Life {
        events,
        supervisor,
        down: false,
        said: Vec::new(),
    });
}

/// Like [`attach`] with a supervisor the caller started (tests drive their own connector and
/// clock).
#[cfg(test)]
pub(crate) fn attach_with(app: &mut App, start: impl FnOnce() -> Option<Supervisor>) {
    let Some(remote) = app.remote() else {
        return;
    };
    let events = remote.events();
    app.remote_ui.life = Some(Life {
        events,
        supervisor: start(),
        down: false,
        said: Vec::new(),
    });
}

/// The events that came since the last tick, applied in order (from `remote::tick`).
pub fn tick(app: &mut App) {
    let Some(life) = app.remote_ui.life.as_ref() else {
        return;
    };
    let events: Vec<RemoteEvent> = life.events.try_iter().collect();
    for ev in events {
        apply(app, ev);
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
        RemoteEvent::StateChanged(LinkState::Stalled | LinkState::Reconnecting { .. }) => {
            if !set_down(app, true) {
                let text = app.tf("rlife.lost", &[("target", &target)]);
                say(app, NoticeLevel::Warning, text);
            }
        }
        RemoteEvent::StateChanged(LinkState::LoginNeeded) => {
            set_down(app, true);
            let text = app.tf("rlife.login_needed", &[("target", &target)]);
            say(app, NoticeLevel::Warning, text);
        }
        RemoteEvent::StateChanged(LinkState::Failed(why)) => {
            set_down(app, true);
            let reason = fail_text(app, &why);
            let text = app.tf("rlife.failed", &[("target", &target), ("reason", &reason)]);
            say(app, NoticeLevel::Error, text);
        }
        RemoteEvent::StateChanged(LinkState::Connected | LinkState::Closed) => {}
        RemoteEvent::Reconnected => {
            set_down(app, false);
            let text = app.tf("rlife.reconnected", &[("target", &target)]);
            say(app, NoticeLevel::Info, text);
        }
        // Open files the server changed while the link was down (AC-R14): reloaded when
        // unmodified, marked changed when modified, one notice names them.
        RemoteEvent::FilesChanged(paths) => crate::place_jobs::files_changed(app, paths),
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

/// The server as notices name it: the validated target, else a word for "the server".
fn target_text(app: &App) -> String {
    match shown_target(app) {
        Some(t) => t,
        None => app.t("rlife.the_server").to_string(),
    }
}

/// The validated target as the status row shows it: `root@host` when the helper runs as root
/// and the target names no user (the spec's `SSH: root@host`). `None`: a local window, or a
/// remote window made without the connect flow.
pub fn shown_target(app: &App) -> Option<String> {
    let target = app.remote_target()?;
    let root = app.remote().is_some_and(|r| r.info().uid == 0);
    let shown = if root && !target.contains('@') {
        format!("root@{target}")
    } else {
        target.to_string()
    };
    Some(sanitize(&shown))
}

/// The title's tag of a remote window: `[SSH: host]` from the validated target, `[SSH]` when
/// the window has none. Never the server's own host name or a remote program's title.
pub fn title_tag(app: &App) -> Option<String> {
    if !app.is_remote() {
        return None;
    }
    Some(match app.remote_target() {
        Some(t) => format!("[SSH: {t}]"),
        None => "[SSH]".to_string(),
    })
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

/// The status segment for the link state now; `None` in a local window or one without a
/// validated target.
pub fn segment(app: &App) -> Option<Segment> {
    let target = shown_target(app)?;
    let state = app.remote()?.state();
    Some(segment_for(app, &target, &state))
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

/// The deleted-file question of a modified tab in a remote window: the server is named by its
/// target, the file name made safe (SEC-R10). `None` in a local window.
pub fn deleted_wording(app: &App, name: &str) -> Option<(String, String)> {
    if !app.is_remote() {
        return None;
    }
    let host = target_text(app);
    let name = sanitize(name);
    Some((
        app.tf("rlife.deleted_title", &[("host", &host)]),
        app.tf("rlife.deleted_ask", &[("name", &name), ("host", &host)]),
    ))
}

/// The notice after a disk check that kept a modified buffer (`deleted`, else changed),
/// worded for the server in a remote window. `name` is already safe to show.
pub fn kept_notice(app: &App, name: &str, deleted: bool) -> String {
    if !app.is_remote() {
        return if deleted {
            app.tf("rlife.deleted_kept", &[("name", &name)])
        } else {
            app.tf("rlife.changed_kept", &[("name", &name)])
        };
    }
    let a: [(&str, &dyn std::fmt::Display); 2] = [("name", &name), ("host", &target_text(app))];
    if deleted {
        app.tf("rlife.deleted_kept_remote", &a)
    } else {
        app.tf("rlife.changed_kept_remote", &a)
    }
}
