//! A planned restart of a session at its idle point (P4-6, D141, D-WS2-35): a session whose
//! roots file could not be kept current (removed, so its hook refuses every call it checks) is
//! hung up at claude's next idle point ([`super::claude_screen::idle`]) and started again on its
//! conversation by id, with a new roots file.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::app::App;

/// Between two reads of one session's screen.
pub const READ_GAP: Duration = Duration::from_millis(250);
/// A session still not restarted this long after the restart was planned gets one notice asking
/// the user to restart it.
pub const RESTART_NOTICE: Duration = Duration::from_secs(600);

/// One session's planned restart.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Restart {
    /// When the run was hung up, and when it was killed after
    /// [`super::switch::END_WAIT`].
    ending: Option<(Instant, Option<Instant>)>,
    read_at: Option<Instant>,
    /// When the restart was planned.
    planned: Option<Instant>,
    /// The "restart it yourself" notice was shown ([`RESTART_NOTICE`]).
    noticed: bool,
}

/// The planned restarts, by session serial.
pub(crate) type Restarts = BTreeMap<u64, Restart>;

/// Session `serial`'s roots file could not be kept current: it is restarted on its
/// conversation at its next idle point ([`tick`]). A remote or ended session is left alone.
pub(crate) fn plan_roots_restart(app: &mut App, serial: u64) {
    let Some(s) = app.ai.sessions.iter().find(|s| s.serial == serial) else {
        return;
    };
    if !s.running() || s.tab.is_remote() {
        return;
    }
    app.ai.restarts.entry(serial).or_insert_with(|| Restart {
        planned: Some(Instant::now()),
        ..Restart::default()
    });
}

/// Moves each planned restart on: at the session's idle point (and once its conversation id is
/// known) the run is hung up; once it has exited (killed after [`super::switch::END_WAIT`]) it is
/// started again on that conversation by id, as Enter on an exited session does. A switch under
/// way goes first; a run that ended by itself is left to the user; one that does not end is
/// given up with a notice. True when something must be redrawn.
pub fn tick(app: &mut App, now: Instant) -> bool {
    use super::switch::{END_WAIT, KILL_WAIT};
    if app.ai.restarts.is_empty() {
        return false;
    }
    let mut dirty = false;
    let mut stuck = Vec::new();
    let serials: Vec<u64> = app.ai.restarts.keys().copied().collect();
    for serial in serials {
        let Some(i) = app.ai.sessions.iter().position(|s| s.serial == serial) else {
            app.ai.restarts.remove(&serial);
            continue;
        };
        let s = &app.ai.sessions[i];
        if s.switch.busy() {
            continue;
        }
        let Some(r) = app.ai.restarts.get_mut(&serial) else {
            continue;
        };
        match r.ending {
            None => {
                if !s.running() {
                    app.ai.restarts.remove(&serial);
                    continue;
                }
                if r.read_at
                    .is_some_and(|t| now.saturating_duration_since(t) < READ_GAP)
                {
                    continue;
                }
                r.read_at = Some(now);
                if s.session_id().is_none() || !super::claude_screen::idle(s, now) {
                    // Not restartable for RESTART_NOTICE: one notice asks the user to do it.
                    let late = r
                        .planned
                        .is_some_and(|t| now.saturating_duration_since(t) >= RESTART_NOTICE);
                    if late && !r.noticed {
                        r.noticed = true;
                        stuck.push(i);
                    }
                    continue;
                }
                r.ending = Some((now, None));
                s.tab.hang_up();
            }
            Some((_, _)) if !s.running() => {
                app.ai.restarts.remove(&serial);
                start_again(app, i);
                dirty = true;
            }
            Some((since, None)) => {
                if now.saturating_duration_since(since) >= END_WAIT {
                    r.ending = Some((since, Some(now)));
                    s.tab.force_kill();
                }
            }
            Some((_, Some(at))) => {
                if now.saturating_duration_since(at) >= KILL_WAIT {
                    app.ai.restarts.remove(&serial);
                    let label = app.ai.label(i);
                    let text = app.tf("ai_roots.restart_failed", &[("session", &label)]);
                    app.warn(text);
                    dirty = true;
                }
            }
        }
    }
    for i in stuck {
        let label = app.ai.label(i);
        let text = app.tf("ai_roots.restart_stuck", &[("session", &label)]);
        app.warn(text);
        dirty = true;
    }
    dirty
}

/// Starts session `i`'s tool again in its tab on its conversation (the run has exited): a local
/// claude tab after its snapshot check, as Enter does.
pub(crate) fn start_again(app: &mut App, i: usize) {
    let s = &app.ai.sessions[i];
    let (team, serial, tool) = (s.team, s.serial, s.tool.clone());
    if !super::team_start::needs_check(app, &tool, team) {
        super::restart_in(app, i, super::spawn::Kind::Ordinary);
        return;
    }
    if super::team_start::waits_for(app, serial) {
        return;
    }
    if let Err(e) = super::team_start::check(app, super::team_start::Then::Restart { serial }) {
        app.error(e);
    }
}
