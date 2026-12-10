//! Account usage kept current from every session of the account (D-WS2-10, AC-U1..AC-U3).
//!
//! Every vr-ide window records the windows its claude sessions report as the account's last
//! usage, with the time it read them, in the shared account state (`<state>/ai-account-state`,
//! [`limits`], D92). This module reads that state back off the UI thread at most every [`GAP`]
//! and brings what other sessions of the same account reported into this window: a local
//! session whose own last report is older than the account's record (or that has none yet)
//! takes the record's windows ([`apply`]). Its tab, its menu, `/ai usage` and the account
//! switch then show what another vr-ide window's session on that account last reported, within
//! [`GAP`] and one pass of the loop.
//!
//! Sources (BASE-34, USER-4, AC-U3): only claude's documented statusLine JSON (`rate_limits`),
//! which reaches vr-ide through the helper named in the `--settings` file of a session vr-ide
//! started ([`usage`]). claude documents no other account-level source: no CLI command, flag or
//! file holds the windows, and the statusLine JSON does not name the account. A claude that
//! vr-ide did not start gets the helper only from a settings file vr-ide does not own (the
//! user's `~/.claude/settings.json`, or the `settings.json` claude itself keeps in an account
//! folder, which vr-ide never opens, SEC-16): such a session does not report, and what is shown
//! carries the time of the last report that came ("as of 14:05" once older than [`OLD_AFTER`]).
//! Nothing here asks claude or the provider anything: no request, no headless prompt, no usage
//! spent, no file written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use super::limits::{self, LastUsage};
use super::usage::{self, Usage};
use crate::app::App;

/// The shared state is read at most this often (AC-U1: well inside 60 s).
pub const GAP: Duration = Duration::from_secs(10);
/// Usage older than this (seconds) is shown with its time: "as of 14:05".
pub const OLD_AFTER: i64 = 600;

/// What [`tick`] keeps between passes.
#[derive(Debug, Default)]
pub struct UsageSync {
    /// The read under way; its thread sends the per-account usage once.
    pending: Option<Receiver<BTreeMap<String, LastUsage>>>,
    /// No new read starts before this.
    next_read: Option<Instant>,
    /// The per-account usage of the last read, by [`limits::state_key`].
    pub(crate) shared: BTreeMap<String, LastUsage>,
}

/// The per-account last usage of the shared state (D92); empty when unreadable.
fn read(state: &Path) -> BTreeMap<String, LastUsage> {
    limits::load_state(state)
        .into_iter()
        .filter_map(|(k, a)| Some((k, a.usage?)))
        .collect()
}

/// Starts one read of the shared state: on its own thread, so a slow or hung file system never
/// holds the UI thread (a read that never returns keeps `pending` and no other read starts).
/// Tests read at once, so a pass sees the result deterministically.
fn start_read(state: PathBuf) -> Option<Receiver<BTreeMap<String, LastUsage>>> {
    let (tx, rx) = mpsc::channel();
    if cfg!(test) {
        let _ = tx.send(read(&state));
        return Some(rx);
    }
    std::thread::Builder::new()
        .name("vr-usage-sync".into())
        .spawn(move || {
            let _ = tx.send(read(&state));
        })
        .ok()?;
    Some(rx)
}

/// Whether a read of the shared state can change anything here: only a LOCAL session that
/// reports usage takes the records ([`apply`]). A window whose sessions all run on an SSH
/// place, or that has none, never opens the local account state (SEC-R19, D160).
fn wants_read(app: &App) -> bool {
    app.ai
        .sessions
        .iter()
        .any(|s| usage::reports_usage(&s.tool) && super::session_place(app, s).is_local())
}

/// Each pass of the loop: starts a read every [`GAP`] while a LOCAL session can take it, and
/// applies one that answered. True when a session's shown usage changed.
pub(crate) fn tick(app: &mut App, now: Instant) -> bool {
    let due = app.ai.usage_sync.pending.is_none()
        && app.ai.usage_sync.next_read.is_none_or(|t| now >= t)
        && wants_read(app);
    if due && let Some(state) = app.state_dir.clone() {
        app.ai.usage_sync.next_read = Some(now + GAP);
        app.ai.usage_sync.pending = start_read(state);
    }
    let got = match app.ai.usage_sync.pending.as_ref().map(Receiver::try_recv) {
        Some(Ok(map)) => Some(map),
        Some(Err(TryRecvError::Disconnected)) => {
            app.ai.usage_sync.pending = None;
            None
        }
        Some(Err(TryRecvError::Empty)) | None => None,
    };
    let Some(map) = got else {
        return false;
    };
    app.ai.usage_sync.pending = None;
    app.ai.usage_sync.shared = map;
    apply(app, crate::time::now_secs())
}

/// The record's windows whose reset has not passed at `now`: a window past its reset says
/// nothing of the one that started since (AC-U2).
fn live_windows(rec: &LastUsage, now: i64) -> Option<Usage> {
    let keep = |w: Option<usage::Window>| w.filter(|w| w.resets_at.is_none_or(|t| t > now));
    let u = Usage {
        five_hour: keep(rec.five_hour),
        seven_day: keep(rec.seven_day),
        ..Usage::default()
    };
    (u.five_hour.is_some() || u.seven_day.is_some()).then_some(u)
}

/// Brings the shared records into the local claude sessions: one whose own last report was
/// read before the record of its account (another session of that account reported since), or
/// that shows no window yet, takes the record's windows; its id and model stay its own. A
/// session whose usage was set without a read time keeps it. The record's read time comes with
/// it, so a reading older than [`OLD_AFTER`] is shown with that time wherever it is shown
/// ([`usage::old_reading`], AC-U2). True when one changed.
pub(crate) fn apply(app: &mut App, now: i64) -> bool {
    let local: Vec<bool> = app
        .ai
        .sessions
        .iter()
        .map(|s| super::session_place(app, s).is_local())
        .collect();
    let shared = &app.ai.usage_sync.shared;
    let mut changed = false;
    for (s, local) in app.ai.sessions.iter_mut().zip(local) {
        if !local || !usage::reports_usage(&s.tool) {
            continue;
        }
        let Some(rec) =
            limits::state_key(&s.tool, s.account.as_deref()).and_then(|k| shared.get(&k))
        else {
            continue;
        };
        // A tab that shows no window yet (none read, or its run reported none so far) takes the
        // record whatever its own time.
        let shows = s
            .usage
            .as_ref()
            .is_some_and(|u| u.five_hour.is_some() || u.seven_day.is_some());
        let newer = match (shows, s.usage_at) {
            (false, _) => true,
            (true, Some(at)) => rec.as_of > at,
            (true, None) => false,
        };
        if !newer {
            continue;
        }
        let Some(w) = live_windows(rec, now) else {
            continue;
        };
        let old = s.usage.clone().unwrap_or_default();
        let new = Usage {
            five_hour: w.five_hour,
            seven_day: w.seven_day,
            ..old.clone()
        };
        s.usage_at = Some(rec.as_of);
        if s.usage.as_ref() != Some(&new) {
            s.usage = Some(new);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
#[path = "usage_sync_tests.rs"]
mod tests;
