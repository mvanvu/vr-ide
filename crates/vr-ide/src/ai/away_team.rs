//! Away mode and the ai-dev-team commands (AW-4, D187). The plugin ships two user-typed
//! commands that switch its leader guard's hang-up mode: `/ai-dev-team:hangs-up` (ask every
//! open point once, then never ask until the return) and `/ai-dev-team:iam-back` (end it, give
//! the return summary). vr-ide keeps them in step with its own away mode by itself:
//!
//! - Away on (the command, a typed phrase, auto away): every local claude session whose run
//!   loaded vr-ide's ai-dev-team snapshot (`--plugin-dir`, [`super::usage::SessionFiles::plugin`])
//!   gets `/ai-dev-team:hangs-up` + Enter once per away period, at its next idle prompt (the
//!   restart's idle point, [`super::away::idle`]: quiet, input box empty, no dialog, no turn
//!   running), never while a switch, an auto-clear, a planned restart or the screen fallback
//!   works on it.
//! - Away off: `/ai-dev-team:iam-back` + Enter, also at idle, only into the sessions that were
//!   told this period. A hang-up still waiting when away goes off is dropped (no iam-back for
//!   it); an iam-back still waiting when away comes back is dropped (the session stays told).
//!   So however auto away flaps, a session gets at most one hangs-up / iam-back pair per period.
//! - The user typing `/ai-dev-team:hangs-up` / `/hangs-up` or `/ai-dev-team:iam-back` /
//!   `/iam-back` as the whole line of an AI tab turns away mode on / off like the typed phrase;
//!   the line still goes to claude and that tab counts as told (nothing is echoed back).
//! - A line `/ai-dev-team:update` in a plugin tab is not sent: the plugin's own update script
//!   answers n-a for a `--plugin-dir` copy, so vr-ide clears the input line (ctrl+u) and runs
//!   its own update ([`super::team_update`]).
//! - A session of an SSH workspace runs on the server, which does not load vr-ide's snapshot:
//!   it is never typed into; one notice per away period says so.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::{AiSession, spawn};
use crate::app::App;

/// The plugin's hang-up command.
pub const HANGS_UP: &str = "/ai-dev-team:hangs-up";
/// The plugin's return command.
pub const IAM_BACK: &str = "/ai-dev-team:iam-back";
/// The plugin's update command (vr-ide runs its own instead).
pub const UPDATE: &str = "/ai-dev-team:update";
/// After vr-ide typed a command into a session, the next one waits at least this long (the
/// screen shows the turn the first one started by then).
pub const TYPE_GAP: Duration = Duration::from_secs(5);

/// What vr-ide types into a plugin session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    HangsUp,
    IamBack,
}

impl Cmd {
    pub fn text(self) -> &'static str {
        match self {
            Cmd::HangsUp => HANGS_UP,
            Cmd::IamBack => IAM_BACK,
        }
    }
}

/// A line the user typed into an AI tab, as a whole (trimmed): `Some(true)` for the hang-up
/// command, `Some(false)` for the return command, in their full or short form.
pub fn typed_mode(line: &str) -> Option<bool> {
    match line.trim() {
        HANGS_UP | "/hangs-up" => Some(true),
        IAM_BACK | "/iam-back" => Some(false),
        _ => None,
    }
}

/// The whole line (trimmed) is the plugin's update command.
pub fn is_update(line: &str) -> bool {
    line.trim() == UPDATE
}

/// Per plugin session (by serial): told this period, and what is still to be typed.
#[derive(Debug, Default)]
pub struct Book {
    /// The away state the book last followed.
    on: bool,
    tabs: BTreeMap<u64, Tab>,
    /// The remote notice of this away period was shown.
    remote_noticed: bool,
}

#[derive(Debug, Default, Clone, Copy)]
struct Tab {
    /// The session is in the plugin's hang-up mode (vr-ide or the user typed `hangs-up`).
    told: bool,
    /// The command still to type at the next idle prompt.
    want: Option<Cmd>,
    /// When vr-ide last typed into it.
    typed_at: Option<Instant>,
}

impl Tab {
    fn due(&mut self, on: bool) {
        self.want = match (on, self.told) {
            (true, false) => Some(Cmd::HangsUp),
            (false, true) => Some(Cmd::IamBack),
            _ => None,
        };
    }
}

impl Book {
    /// The away state is `on` now: a change starts a period, and each session's due command
    /// follows from whether it is told.
    pub fn follow(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        self.remote_noticed = false;
        for t in self.tabs.values_mut() {
            t.due(on);
        }
    }

    /// Session `serial` runs with the plugin: kept from now on (a new one is due a hang-up
    /// while away).
    pub fn track(&mut self, serial: u64, on: bool) {
        self.tabs.entry(serial).or_insert_with(|| {
            let mut t = Tab::default();
            t.due(on);
            t
        });
    }

    /// The command due for session `serial`.
    pub fn want(&self, serial: u64) -> Option<Cmd> {
        self.tabs.get(&serial).and_then(|t| t.want)
    }

    /// vr-ide typed `cmd` into session `serial`.
    pub fn typed(&mut self, serial: u64, cmd: Cmd) {
        self.mark(serial, cmd == Cmd::HangsUp, None);
    }

    /// The user typed the hang-up (`on`) or return command into session `serial`: it is told
    /// (or no longer), nothing is typed back.
    pub fn user_typed(&mut self, serial: u64, on: bool) {
        self.mark(serial, on, None);
    }

    fn mark(&mut self, serial: u64, told: bool, at: Option<Instant>) {
        let t = self.tabs.entry(serial).or_default();
        t.told = told;
        t.want = None;
        if at.is_some() {
            t.typed_at = at;
        }
    }

    /// Forgets the sessions `keep` does not accept.
    fn retain(&mut self, keep: impl Fn(u64) -> bool) {
        self.tabs.retain(|s, _| keep(*s));
    }
}

/// The session runs on a server (an SSH workspace, or this whole window is remote).
fn remote(app: &App, s: &AiSession) -> bool {
    app.is_remote() || s.tab.is_remote() || !super::session_place(app, s).is_local()
}

/// The session's current run loaded vr-ide's ai-dev-team snapshot.
fn plugin(s: &AiSession) -> bool {
    s.usage_files.as_ref().is_some_and(|f| f.plugin)
}

/// A local claude session whose run loaded vr-ide's snapshot (where the plugin's commands
/// exist and the typed update is vr-ide's).
pub(crate) fn plugin_session(app: &App, s: &AiSession) -> bool {
    s.tool == spawn::TEAM_TOOL && !remote(app, s) && plugin(s)
}

/// Nothing else of vr-ide works on session `s` now and it waits at its idle prompt.
fn ready(app: &App, s: &AiSession, now: Instant) -> bool {
    !s.switch.busy()
        && !app.away.restarts.contains_key(&s.serial)
        && super::away::fallback_idle(app, s.serial)
        && !app.ai.auto_clear.clearing(s.serial)
        && super::away::idle(s, now)
}

/// One loop pass, after away mode's own: follows the away state and types what is due into
/// each plugin session that is ready. True when a notice was shown.
pub(crate) fn tick(app: &mut App, now: Instant) -> bool {
    let on = app.away.on;
    app.away.team.follow(on);
    let mut remote_running = false;
    let mut due = Vec::new();
    let mut tracked = Vec::new();
    for s in &app.ai.sessions {
        if s.tool != spawn::TEAM_TOOL {
            continue;
        }
        if remote(app, s) {
            remote_running |= s.running();
            continue;
        }
        if !plugin(s) {
            continue;
        }
        tracked.push(s.serial);
    }
    let book = &mut app.away.team;
    book.retain(|serial| tracked.contains(&serial));
    for &serial in &tracked {
        book.track(serial, on);
    }
    for (i, s) in app.ai.sessions.iter().enumerate() {
        let Some(t) = app.away.team.tabs.get(&s.serial) else {
            continue;
        };
        let Some(cmd) = t.want else {
            continue;
        };
        if t.typed_at
            .is_some_and(|at| now.saturating_duration_since(at) < TYPE_GAP)
        {
            continue;
        }
        if ready(app, s, now) {
            due.push((i, cmd));
        }
    }
    for (i, cmd) in due {
        let s = &mut app.ai.sessions[i];
        let serial = s.serial;
        if super::auto_clear::type_line(s, cmd.text()) {
            app.away.team.mark(serial, cmd == Cmd::HangsUp, Some(now));
        }
    }
    if on && remote_running && !app.away.team.remote_noticed {
        app.away.team.remote_noticed = true;
        app.warn(app.t("away_team.remote"));
        return true;
    }
    false
}

/// The user's typed line `line` in the active AI tab, after away mode's phrase check: the
/// plugin's hang-up and return commands toggle away mode, and that tab counts as told.
pub(crate) fn typed_line(app: &mut App, serial: Option<u64>, line: &str) {
    let Some(on) = typed_mode(line) else {
        return;
    };
    super::away::set(app, on);
    let book = &mut app.away.team;
    book.follow(app.away.on);
    if let Some(serial) = serial {
        book.user_typed(serial, on);
    }
}

/// Enter (`bytes`) under the typed line `/ai-dev-team:update` (as away mode keeps it, before
/// this key) in the active plugin tab: the
/// line is cleared in claude (ctrl+u) instead of being sent, and vr-ide's own update runs.
/// True when it took the key.
pub(crate) fn take_update(app: &mut App, bytes: &[u8]) -> bool {
    if bytes != b"\r" || !is_update(super::away::line(app)) {
        return false;
    }
    let Some(s) = app.ai.active_session() else {
        return false;
    };
    if !plugin_session(app, s) {
        return false;
    }
    super::away::typed(app, b"\x15");
    if let Some(s) = app.ai.active_session() {
        let _ = s.tab.write(b"\x15");
    }
    app.run_command(super::team_update::COMMAND, crate::commands::CmdArgs::None);
    true
}
