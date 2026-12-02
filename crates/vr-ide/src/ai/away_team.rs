//! Away mode and the ai-dev-team commands (AW-4, D187, D195). The plugin ships two user-typed
//! commands that switch its leader guard's hang-up mode: `/ai-dev-team:hangs-up` (ask every
//! open point once, then never ask until the return) and `/ai-dev-team:iam-back` (end it, give
//! the return summary). vr-ide keeps them in step with its own away mode by itself:
//!
//! - Away on (the command, a typed phrase, auto away): every local vr-ide team session (started
//!   by "AI: Start Team" / `/team`, so its run loaded vr-ide's ai-dev-team snapshot;
//!   [`super::usage::SessionFiles::team_run`]) gets `/ai-dev-team:hangs-up` + Enter once per
//!   away period, at its next idle prompt (the restart's idle point, [`super::away::idle`]:
//!   quiet, input box empty, no dialog, no turn running). Never while a switch, an auto-clear
//!   (its `/clear` or its hand-off request), a planned restart or the screen fallback works on
//!   it, nor within [`super::auto_clear::IDLE`] of the user's last key in the tab ([`wait`]).
//! - Away off: `/ai-dev-team:iam-back` + Enter, under the same rules, only into the sessions
//!   that were told this period. A hang-up still waiting when away goes off is dropped (no
//!   iam-back for it); an iam-back still waiting when away comes back is dropped (the session
//!   stays told). So however auto away flaps, a session gets at most one hangs-up / iam-back
//!   pair per period.
//! - The told state keeps the claude session id it was given to: a new conversation in the tab
//!   (`/clear`, a new run) is not in hang-up mode, so while away it is told again; while back
//!   the tab is simply forgotten (nothing to take back).
//! - The user typing `/ai-dev-team:hangs-up` / `/hangs-up` as the whole line of an AI tab marks
//!   that tab told and makes away mode pending on it: away goes on once the turn the line
//!   started is over (output since the line, quiet, no dialog, no turn running, the input box on
//!   screen; the footer is not judged), or [`PENDING_MAX`] after the line once there was output
//!   and no dialog is open, or earlier when away goes on another way (auto away). The plugin's
//!   one question round reaches the user; no refusal or nudge meets it.
//!   `/ai-dev-team:iam-back` / `/iam-back` turns away off at once. Either line still goes to
//!   claude and nothing is echoed back into that tab.
//! - Whether the plugin's hang-up mode really turns on is the model's part: its guard switches
//!   it on only when the hand-off turn's final message opens with `✅`, which the skill writes
//!   only once nothing blocks. vr-ide's own away guarantees (the PreToolUse hook, the screen
//!   fallback, the Stop cap) do not depend on it.
//! - A line `/ai-dev-team:update` (or `/update`) in a team tab is not sent: the plugin's own
//!   update script answers n-a for a `--plugin-dir` copy, so when claude's input box shows that
//!   line and no dialog, vr-ide clears it (ctrl+e, ctrl+u) and runs its own update
//!   ([`super::team_update`]).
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

/// What vr-ide types into a team session.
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

/// The whole line (trimmed) is the plugin's update command, full or short.
pub fn is_update(line: &str) -> bool {
    matches!(line.trim(), UPDATE | "/update")
}

/// A start of this kind is told about away mode: a team run (it has vr-ide's snapshot and the
/// dev-team leader); an ordinary tab, with or without the plugin, is not.
pub(crate) fn hears(kind: spawn::Kind<'_>) -> bool {
    matches!(kind, spawn::Kind::Team { .. })
}

/// Per team session (by serial): told this period, and what is still to be typed.
#[derive(Debug, Default)]
pub struct Book {
    /// The away state the book last followed.
    on: bool,
    tabs: BTreeMap<u64, Tab>,
    /// The remote notice of this away period was shown.
    remote_noticed: bool,
    /// The user typed the hang-up command into this session at that time: away goes on once
    /// it is idle after that turn.
    pending: Option<(u64, Instant)>,
}

#[derive(Debug, Default, Clone)]
struct Tab {
    /// The session is in the plugin's hang-up mode (vr-ide or the user typed `hangs-up`).
    told: bool,
    /// The claude session id the told state belongs to, when known.
    id: Option<String>,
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
    /// follows from whether it is told. Away on by any path ends a pending hang-up.
    pub fn follow(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        self.remote_noticed = false;
        if on {
            self.pending = None;
        }
        for t in self.tabs.values_mut() {
            t.due(on);
        }
    }

    /// Session `serial` is a team session: kept from now on (a new one is due a hang-up while
    /// away).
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

    /// vr-ide typed `cmd` into session `serial` (claude session `id`).
    pub fn typed(&mut self, serial: u64, cmd: Cmd, id: Option<&str>) {
        self.mark(serial, cmd == Cmd::HangsUp, id, None);
    }

    /// The user typed the hang-up (`on`) or return command into session `serial` (claude
    /// session `id`): it is told (or no longer), nothing is typed back.
    pub fn user_typed(&mut self, serial: u64, on: bool, id: Option<&str>) {
        self.mark(serial, on, id, None);
    }

    /// The session whose typed hang-up waits for its idle point, if any.
    pub fn pending(&self) -> Option<u64> {
        self.pending.map(|(serial, _)| serial)
    }

    /// Session `serial` now shows claude session `id`: a told state of another conversation
    /// no longer holds. While away the session is told again; while back it is forgotten.
    pub fn seen_id(&mut self, serial: u64, id: Option<&str>) {
        let Some(t) = self.tabs.get_mut(&serial) else {
            return;
        };
        let (Some(cur), true) = (id, t.told) else {
            return;
        };
        let Some(old) = &t.id else {
            t.id = Some(cur.to_owned());
            return;
        };
        if old == cur {
            return;
        }
        if self.on {
            t.told = false;
            t.id = None;
            t.want = Some(Cmd::HangsUp);
        } else {
            self.tabs.remove(&serial);
        }
    }

    fn mark(&mut self, serial: u64, told: bool, id: Option<&str>, at: Option<Instant>) {
        let t = self.tabs.entry(serial).or_default();
        t.told = told;
        t.id = id.filter(|_| told).map(str::to_owned);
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

/// The session's current run is a team run on vr-ide's snapshot.
fn team_run(s: &AiSession) -> bool {
    s.usage_files.as_ref().is_some_and(|f| f.team_run)
}

/// A local claude team session on vr-ide's snapshot (where the plugin's commands exist and
/// the typed update is vr-ide's).
pub(crate) fn team_session(app: &App, s: &AiSession) -> bool {
    s.tool == spawn::TEAM_TOOL && !remote(app, s) && team_run(s)
}

/// What [`wait`] decides from.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Facts {
    /// An account switch replaces the run.
    pub switching: bool,
    /// Away mode's restart without the away settings is planned.
    pub restarting: bool,
    /// The screen fallback has an Esc, a line or an Enter of its own under way.
    pub fallback: bool,
    /// Auto-clear typed `/clear` and waits to type the resume line.
    pub clearing: bool,
    /// Auto-clear asked the session for its hand-off and waits for it.
    pub asked: bool,
    /// The user typed, pasted or clicked in the tab within [`super::auto_clear::IDLE`].
    pub typed: bool,
    /// claude waits at its idle prompt ([`super::away::idle`]).
    pub idle: bool,
}

/// Why vr-ide does not type into a session now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    Switch,
    Restart,
    Fallback,
    Clearing,
    Asked,
    Typed,
    NotIdle,
}

/// `None` when vr-ide may type into the session now.
pub(crate) fn wait(f: &Facts) -> Option<Wait> {
    if f.switching {
        Some(Wait::Switch)
    } else if f.restarting {
        Some(Wait::Restart)
    } else if f.fallback {
        Some(Wait::Fallback)
    } else if f.clearing {
        Some(Wait::Clearing)
    } else if f.asked {
        Some(Wait::Asked)
    } else if f.typed {
        Some(Wait::Typed)
    } else if !f.idle {
        Some(Wait::NotIdle)
    } else {
        None
    }
}

fn facts(app: &App, s: &AiSession, now: Instant) -> Facts {
    let book = &app.ai.auto_clear;
    let typed = book
        .typed_at(s.serial)
        .is_some_and(|t| now.saturating_duration_since(t) < super::auto_clear::IDLE);
    let mut f = Facts {
        switching: s.switch.busy(),
        restarting: app.away.restarts.contains_key(&s.serial),
        fallback: !super::away::fallback_idle(app, s.serial),
        clearing: book.clearing(s.serial),
        asked: book.asked(s.serial),
        typed,
        idle: false,
    };
    // The screen is read only when nothing else holds the session.
    if wait(&f) == Some(Wait::NotIdle) {
        f.idle = super::away::idle(s, now);
    }
    f
}

/// One loop pass, after away mode's own: a typed hang-up whose turn ended turns away on; the
/// book follows the away state and the session ids; what is due is typed into each team
/// session that is ready. True when a notice was shown.
pub(crate) fn tick(app: &mut App, now: Instant) -> bool {
    app.away.team.follow(app.away.on);
    pending_tick(app, now);
    let on = app.away.on;
    app.away.team.follow(on);
    let mut remote_running = false;
    let mut tracked = Vec::new();
    for s in &app.ai.sessions {
        if s.tool != spawn::TEAM_TOOL {
            continue;
        }
        if remote(app, s) {
            remote_running |= s.running();
            continue;
        }
        if team_run(s) {
            tracked.push((s.serial, s.session_id().map(str::to_owned)));
        }
    }
    let book = &mut app.away.team;
    book.retain(|serial| tracked.iter().any(|(s, _)| *s == serial));
    for (serial, id) in &tracked {
        book.track(*serial, on);
        book.seen_id(*serial, id.as_deref());
    }
    let mut due = Vec::new();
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
        if wait(&facts(app, s, now)).is_none() {
            due.push((i, cmd));
        }
    }
    for (i, cmd) in due {
        let s = &mut app.ai.sessions[i];
        let serial = s.serial;
        let id = s.session_id().map(str::to_owned);
        if super::auto_clear::type_line(s, cmd.text()) {
            let told = cmd == Cmd::HangsUp;
            app.away.team.mark(serial, told, id.as_deref(), Some(now));
        }
    }
    if on && remote_running && !app.away.team.remote_noticed {
        app.away.team.remote_noticed = true;
        app.warn(app.t("away_team.remote"));
        return true;
    }
    false
}

/// The hand-off turn is over on session `s`: quiet, no dialog, no turn running, claude's input
/// box on screen. The footer is not looked at: a background agent's or shell's pill, the
/// auto-compact notice or a cut row stays there after the turn in a dev-team run.
fn turn_over(s: &AiSession, now: Instant) -> bool {
    if !s.limit_watch.quiet(now) {
        return false;
    }
    let Some((rows, cols)) = screen(s) else {
        return false;
    };
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    super::away::dialog(&rows).is_none()
        && !rows.iter().any(|r| r.contains("esc to interrupt"))
        && super::switch::start_screen(&s.tool, &rows, cols) == super::switch::Shown::Ready
}

/// No dialog shows on session `s`'s screen (a scrolled-back screen is not judged).
fn no_dialog(s: &AiSession) -> bool {
    screen(s).is_some_and(|(rows, _)| {
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        super::away::dialog(&rows).is_none()
    })
}

/// Session `s`'s screen rows and width, `None` while it is scrolled back.
fn screen(s: &AiSession) -> Option<(Vec<String>, usize)> {
    let grid = s.tab.grid_now();
    (grid.scroll_offset == 0).then(|| {
        (
            (0..grid.rows).map(|r| grid.row_text(r)).collect(),
            grid.cols,
        )
    })
}

/// After a typed hang-up, away goes on at the latest this long after the line, once the
/// session printed and no dialog is open (a turn-over the screen test cannot see).
pub const PENDING_MAX: Duration = Duration::from_secs(120);

/// The typed hang-up's session printed since the line and its turn is over ([`turn_over`]),
/// or [`PENDING_MAX`] passed with output and no dialog open: away goes on. A session that
/// closed or ended drops it (auto away still covers the user leaving).
fn pending_tick(app: &mut App, now: Instant) {
    let Some((serial, at)) = app.away.team.pending else {
        return;
    };
    if app.away.on {
        app.away.team.pending = None;
        return;
    }
    let Some(s) = app.ai.sessions.iter().find(|s| s.serial == serial) else {
        app.away.team.pending = None;
        return;
    };
    if !s.running() {
        app.away.team.pending = None;
        return;
    }
    let turned = s.limit_watch.last_output().is_some_and(|t| t > at);
    let late = now.saturating_duration_since(at) >= PENDING_MAX;
    if turned && (turn_over(s, now) || (late && no_dialog(s))) {
        app.away.team.pending = None;
        super::away::set(app, true);
    }
}

/// The user's typed line `line` in the active AI tab `serial`, after away mode's phrase check:
/// the hang-up command marks the tab told and makes away pending on it (on at once without a
/// tab); the return command turns away off and marks the tab not told.
pub(crate) fn typed_line(app: &mut App, serial: Option<u64>, line: &str) {
    let Some(on) = typed_mode(line) else {
        return;
    };
    let id = serial.and_then(|serial| {
        app.ai
            .sessions
            .iter()
            .find(|s| s.serial == serial)
            .and_then(|s| s.session_id().map(str::to_owned))
    });
    match (on, serial) {
        (true, Some(serial)) if !app.away.on => {
            let book = &mut app.away.team;
            book.user_typed(serial, true, id.as_deref());
            book.pending = Some((serial, Instant::now()));
        }
        _ => {
            if !on {
                app.away.team.pending = None;
            }
            super::away::set(app, on);
            let book = &mut app.away.team;
            book.follow(app.away.on);
            if let Some(serial) = serial {
                book.user_typed(serial, on, id.as_deref());
            }
        }
    }
}

/// The text in claude's input box on session `s`'s screen, when no dialog shows.
fn input_line(s: &AiSession) -> Option<String> {
    let (rows, _) = screen(s)?;
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    if super::away::dialog(&rows).is_some() {
        return None;
    }
    super::away::input_text(&rows).map(str::to_owned)
}

/// Enter (`bytes`) in the active team tab while claude's input box shows `/ai-dev-team:update`
/// (or `/update`) and no dialog: the line is cleared in claude (ctrl+e to its end, ctrl+u)
/// instead of being sent, and vr-ide's own update runs. True when it took the key.
pub(crate) fn take_update(app: &mut App, bytes: &[u8]) -> bool {
    if bytes != b"\r" {
        return false;
    }
    let Some(s) = app.ai.active_session() else {
        return false;
    };
    if !team_session(app, s) || !input_line(s).is_some_and(|l| is_update(&l)) {
        return false;
    }
    let _ = s.tab.write(b"\x05\x15");
    super::away::typed(app, b"\x15");
    app.run_command(super::team_update::COMMAND, crate::commands::CmdArgs::None);
    true
}
