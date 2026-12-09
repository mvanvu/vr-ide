//! Auto-switch (AC-6, AC-7): a claude session whose screen shows the limit message is moved to
//! the next account that works, in the same tab, on the same conversation.
//!
//! One switch is a small state machine kept on the session and advanced on every loop pass
//! ([`tick`], after [`limits::check`]); nothing here blocks the loop:
//!
//! ```text
//! limit event ──on_limit──▶ Ending ──old run exited──▶ Starting ──input box ready──▶ done
//!   (pick B, hold B,          │  5 s: SIGKILL            │  login screen: B not working,
//!    hang up A)               │  +2 s: given up          │    pick C, hang up B ─▶ Ending
//!                             ▼                          │  dialog / 30 s: "type to continue"
//!                       start failed: tab exited,        ▼
//!                       no hold left                 prompt typed once
//! ```
//!
//! - **Order (SEC-28).** The target is chosen, its history link checked, its hold taken and its
//!   folder checked before the old run is touched; a target failing any of these is skipped. The
//!   old run's process group is hung up and must have exited before the new one is started (the
//!   two would write one transcript): after [`END_WAIT`] the group is killed, and when it is
//!   still there [`KILL_WAIT`] later the switch is given up with the target's hold dropped. The
//!   old account's hold is released only once its run has exited; `account` and `account_lock`
//!   change together.
//! - **Arguments (SEC-24, SEC-31, SEC-32).** The new run gets the tool's `args`, its resume
//!   words (claude `--resume`, codex `resume`) and the session's own id as separate arguments ([`spawn::args_by_id`], which checks the id again);
//!   never the continue arguments, which would pick the folder's latest conversation.
//! - **No loops (SEC-29).** One switch per limit event; each account at most once per event; at
//!   most [`SWITCH_MAX`] starts per session in [`SWITCH_WINDOW`], then auto-switch turns itself
//!   off for the session; a limit within [`SETTLE`] of a switch counts only once the new run sent
//!   a validated report; an exited session is never started by this module.
//! - **Continue prompt (SEC-30).** Written to the switched session's own terminal (the state
//!   lives on the session and names the new run's pid), once, only when its screen has been
//!   quiet for a second and shows the tool's idle input box and no dialog, and only when no key,
//!   paste or mouse report reached the session since the limit. Otherwise nothing is typed; a
//!   dialog, or no input box within [`PROMPT_WAIT`], gives a notice instead.
//!
//! claude and codex switch here, each by the id of its own report: claude's statusLine
//! (T3), codex's notify program (SEC-32, see [`usage`]); codex resumes with `resume <id>` and
//! never `resume --last`. codex's input box and dialogs are not known, so its new run is only
//! read for its sign-in screen and never gets the continue prompt: the notice says to type.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::accounts::AccountLock;
use super::limits::{self, AccountState, Screen, Tool, Zone};
use super::spawn::{self, StartMode};
use super::{AiSession, accounts, usage};
use crate::app::App;

/// How long a hung-up run gets to end before its process group is killed.
pub const END_WAIT: Duration = Duration::from_secs(5);
/// How long a killed run gets to be gone before the switch is given up.
pub const KILL_WAIT: Duration = Duration::from_secs(2);
/// How long the new run gets to show its input box.
pub const PROMPT_WAIT: Duration = Duration::from_secs(30);
/// Starts by a switch allowed per session in [`SWITCH_WINDOW`].
pub const SWITCH_MAX: usize = 3;
pub const SWITCH_WINDOW: Duration = Duration::from_secs(30 * 60);
/// A limit this soon after a switch is a new event only once the new run reported.
pub const SETTLE: Duration = Duration::from_secs(60);
/// Follows the tab's label while auto-switch is off for a session that could switch.
pub const OFF_MARK: &str = " ⊘";
/// How long after a known reset a session waiting for it goes on (D90): claude shows the reset
/// rounded to the minute.
pub const RESET_MARGIN: Duration = Duration::from_secs(30);
/// How long "AI: Start Team" waits for a plain claude tab's idle point ([`to_team`]) before it
/// gives up and leaves the session as it is: the idle point is an allow-list
/// ([`super::claude_screen::idle`]), so a draft in the input box or a footer row it does not
/// know would otherwise keep the promote waiting without end.
pub const IDLE_WAIT: Duration = Duration::from_secs(120);

#[cfg(test)]
thread_local! {
    /// Seconds a test has moved the wall clock on (a machine that slept).
    pub(crate) static WALL_SKEW: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// The wall clock (unix seconds). A wait for a reset is measured against it: it goes on while
/// the machine sleeps, which the loop's clock does not.
fn wall() -> i64 {
    #[cfg(test)]
    let skew = WALL_SKEW.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let skew = 0;
    usage::now_secs().saturating_add(skew)
}

/// What a session keeps for its switches.
#[derive(Default)]
pub(crate) struct State {
    /// The current limit event was acted on (one switch per event).
    handled: bool,
    /// A key, paste or mouse report reached the session since its limit event.
    pub(crate) typed: bool,
    pending: Option<Pending>,
    /// When a switch started a run in this tab, or typed the continue prompt into the live
    /// run at its reset (D90): both count towards the cap (SEC-29).
    times: Vec<Instant>,
    /// The latest of `times` is such a continue prompt: no account was changed for it.
    continued: bool,
    /// The run in the tab was started by id and has not reported yet: whether the tool found
    /// that conversation is not known.
    pub(crate) unconfirmed: bool,
    /// Every account was limited at the last limit event: the session goes on by itself at
    /// the earliest known reset (D90). Kept in memory only: an app restart forgets it.
    wait: Option<Wait>,
    /// A promoted tab's run met a limit before its team prompt was typed (D-WS2-6): the run
    /// that goes on after the limit (the next account's, or this one's after its reset) gets
    /// [`spawn::TEAM_PROMPT`] in place of the continue prompt. Memory only.
    owed: bool,
    /// The promote gave the tab the team tab's name (the user had not named it): while the
    /// team prompt is still owed, the session file keeps the tab unnamed ([`State::owes_prompt`]).
    pub(crate) named: bool,
}

/// A session waiting for the earliest known reset of its accounts (D90).
struct Wait {
    /// The reset plus [`RESET_MARGIN`], on the loop's clock: when the wait ends should the
    /// wall clock, which it is measured against, have been set back meanwhile.
    at: Instant,
    /// The account whose reset it is: the session's own (the live run is continued) or another
    /// one (the conversation is resumed there by id, as a switch does).
    to: Option<String>,
    /// The limited run: another run in the tab ends the wait.
    pid: Option<u32>,
    /// The reset waited for (unix seconds).
    reset: i64,
}

impl State {
    /// The run met a limit again after the continue prompt typed at its reset (D90): the
    /// event is new and has not been acted on.
    pub(crate) fn new_event(&mut self) {
        self.handled = false;
    }

    /// A switch is under way: the tab's run is being replaced.
    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// "AI: Start Team" is turning this tab's run into the team leader ([`to_team`]).
    pub(crate) fn promoting(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.team)
    }

    /// Busy answers the copy check of a team tab's switch has had so far; `None` when the
    /// switch does not wait for a check.
    #[cfg(test)]
    pub(crate) fn ensure_tries(&self) -> Option<u8> {
        match self.pending.as_ref().map(|p| &p.phase) {
            Some(Phase::Ensuring { tries, .. }) => Some(*tries),
            _ => None,
        }
    }

    /// The session waits for a reset to go on by itself (D90).
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> bool {
        self.wait.is_some()
    }

    /// The reset the session waits for (unix seconds).
    #[cfg(test)]
    pub(crate) fn waits_until(&self) -> Option<i64> {
        self.wait.as_ref().map(|w| w.reset)
    }

    /// A switch started a run in this tab at `at` (SEC-29).
    #[cfg(test)]
    pub(crate) fn count_start(&mut self, at: Instant) {
        self.times.push(at);
    }

    /// A promote waits for its run's idle point before it hangs the run up (at most
    /// [`IDLE_WAIT`]).
    pub(crate) fn waits_for_idle(&self) -> bool {
        matches!(
            self.pending,
            Some(Pending {
                phase: Phase::Idle { .. },
                ..
            })
        )
    }

    /// The team run of a promote ([`to_team`]) has not had its team prompt yet: the run that
    /// is watched for its input box is owed it, or the one that goes on after a limit is. Its
    /// leader has not started, so the session file keeps the tab as the ordinary session it was
    /// (AC-T2): reopened as a team tab, nothing would type the prompt.
    pub(crate) fn owes_prompt(&self) -> bool {
        self.owed || self.pending.as_ref().is_some_and(|p| p.owed)
    }

    /// The old run is being ended (its limit event is the one being handled), or a promote
    /// waits to end it: a limit then ends the turn, so the promote goes on at once ([`advance`]).
    fn ending(&self) -> bool {
        matches!(
            self.pending,
            Some(Pending {
                phase: Phase::Idle { .. } | Phase::Ending { .. } | Phase::Ensuring { .. },
                ..
            })
        )
    }
}

/// One switch under way.
struct Pending {
    /// The account being left, for the notice.
    from: Option<String>,
    /// Until when that account is limited, when known.
    until: Option<i64>,
    /// The conversation, a canonical UUID; `None` when the switch cannot take its conversation
    /// along, whether chosen by hand (D65) or made by itself at a limit (AC-20): the id is not
    /// known, or the target account cannot open the transcript ([`reachable`]; for a tool where
    /// that is not known, one of the two histories is not the shared one). The new run then
    /// starts a new conversation.
    id: Option<String>,
    /// The target's history is the shared one.
    shared: bool,
    /// Chosen by hand in the tab menu (D14): no other account is tried, nothing is typed into
    /// the new run and the start does not count towards [`SWITCH_MAX`].
    manual: bool,
    /// The wait for the session's own reset ended (D90): nothing was started, the live run is
    /// given the continue prompt.
    here: bool,
    /// "AI: Start Team" in this plain claude tab (D-WS2-6): the same account and conversation
    /// start again as a team run, and the new run gets [`spawn::TEAM_PROMPT`] once instead of
    /// the continue prompt. A team leader's `--mcp-config`, environment and settings are given
    /// only when its process starts, so the run cannot become one in place. Such a promote
    /// stays on the session's account: no other one is tried, and a failure leaves the tab the
    /// plain session it was ([`promote_failed`]).
    team: bool,
    /// The new run is given [`spawn::TEAM_PROMPT`] at its idle input box in place of the
    /// continue prompt: the run of a promote, or the run that took over from a promoted run
    /// that met a limit before it got the prompt ([`State::owed`]).
    owed: bool,
    /// Accounts already used or refused for this limit event, the first one included.
    tried: Vec<Option<String>>,
    /// Why each account passed over for this event was not taken, for the notice when none is
    /// left.
    skipped: Vec<(Option<String>, Skip)>,
    phase: Phase,
}

impl Pending {
    /// Its phase, moved out to be acted on; the switch sets the next one (or ends).
    fn take_phase(&mut self) -> Phase {
        std::mem::replace(
            &mut self.phase,
            Phase::Ensuring {
                to: None,
                lock: None,
                tries: 0,
            },
        )
    }
}

/// Why an account was not switched to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// Limited until then (`None`: the reset is not known, [`limits::GUESSED_LIMIT`]).
    Limited(Option<i64>),
    /// Not known to work: claude or codex never reported from it in vr-ide.
    NotUsed,
    /// Its history entry is not the shared one (a warning said why).
    NotShared,
    /// Its hold was refused: being removed or set up in a window.
    Busy,
    /// Its folder fails the account checks now.
    NotReady,
    /// It showed the tool's login screen during this event.
    NotLoggedIn,
}

impl Skip {
    /// What a notice says of an account passed over for this reason.
    pub fn text(self, now: i64) -> String {
        match self {
            Skip::Limited(Some(t)) => {
                format!(
                    "limited until {}",
                    usage::reset_clock(t, now, Zone::local())
                )
            }
            Skip::Limited(None) => "limited".into(),
            Skip::NotUsed => "not used in vr-ide yet".into(),
            Skip::NotShared => "history not shared".into(),
            Skip::Busy => "busy (being removed or set up)".into(),
            Skip::NotReady => "account folder not usable".into(),
            Skip::NotLoggedIn => "not logged in".into(),
        }
    }
}

enum Phase {
    /// A promote ([`to_team`]) waits for the run's idle point
    /// ([`super::claude_screen::idle`]), as a planned restart does ([`super::restart`]), so a
    /// turn under way is never cut short; `read_at`: when its screen was last read; `since`:
    /// when the wait began (it ends after [`IDLE_WAIT`]).
    Idle {
        read_at: Option<Instant>,
        since: Instant,
    },
    /// The old run was hung up; `to` (held by `lock`) starts once it has exited.
    Ending {
        to: Option<String>,
        lock: Option<AccountLock>,
        since: Instant,
        killed: Option<Instant>,
    },
    /// The old run of a team tab has exited; `to` (held by `lock`) starts once the team's copy
    /// is checked, off the UI thread ([`super::team_start::check`], [`ensured`]). `tries`: the
    /// busy answers it has had so far.
    Ensuring {
        to: Option<String>,
        lock: Option<AccountLock>,
        tries: u8,
    },
    /// The new run (`pid`) is starting; `read`: the output its screen was last read after.
    Starting {
        pid: Option<u32>,
        since: Instant,
        read: Option<Option<Instant>>,
    },
}

/// The account to try after `current`: the named accounts `all` in their order, starting after
/// `current` and wrapping; never the default one, `current`, one in `tried`, one not known to
/// work, or one limited beyond `now` (unix seconds). Whether its history is shared is checked
/// when it is taken ([`on_limit`]), with its hold.
pub fn next_account(
    current: Option<&str>,
    all: &[String],
    state: &BTreeMap<String, AccountState>,
    tool: &str,
    now: i64,
    tried: &[Option<String>],
) -> Option<Option<String>> {
    candidates(current, all, state, tool, now, tried)
        .0
        .into_iter()
        .next()
}

/// An account passed over, with why (`None`: the tool's own config).
pub type Skipped = (Option<String>, Skip);

/// Every account [`next_account`] may take after `current`, in order, and every other one not
/// in `tried` with why it is passed over (pure: the shared state only; the history link, the
/// hold and the folder are checked when one is taken). The team switch (orch::accounts) walks
/// the first list and waits on [`earliest_reset`] of the second.
pub fn candidates(
    current: Option<&str>,
    all: &[String],
    state: &BTreeMap<String, AccountState>,
    tool: &str,
    now: i64,
    tried: &[Option<String>],
) -> (Vec<Option<String>>, Vec<Skipped>) {
    let mut usable = Vec::new();
    let mut skipped = Vec::new();
    for cand in order_after(current, all) {
        if tried.contains(&cand) {
            continue;
        }
        match known_usable(state, tool, cand.as_deref(), now) {
            Ok(()) => usable.push(cand),
            Err(why) => skipped.push((cand, why)),
        }
    }
    (usable, skipped)
}

/// What the shared state says of `account` now ([`known_usable`]): usable, or why not.
pub fn usable(
    state: &BTreeMap<String, AccountState>,
    tool: &str,
    account: Option<&str>,
    now: i64,
) -> Result<(), Skip> {
    known_usable(state, tool, account, now)
}

/// The earliest known reset after `now` among the accounts passed over, with its account; none
/// unless every one was passed over for a limit or as busy (another reason leaves it to the
/// user), and never a guessed reset (no time to wait for).
pub fn earliest_reset(
    skipped: &[(Option<String>, Skip)],
    now: i64,
) -> Option<(i64, Option<String>)> {
    let all = skipped
        .iter()
        .all(|(_, why)| matches!(why, Skip::Limited(_) | Skip::Busy));
    if !all {
        return None;
    }
    skipped
        .iter()
        .filter_map(|(a, why)| match why {
            Skip::Limited(Some(t)) if *t > now => Some((*t, a.clone())),
            _ => None,
        })
        .min_by_key(|(t, _)| *t)
}

/// Every named account but `current`, in the picker's order, starting after `current` and
/// wrapping.
fn order_after(current: Option<&str>, all: &[String]) -> Vec<Option<String>> {
    // The tool's own config is never a target (D63, A1): it is the account first signed in
    // to, not one the user picked. A `current` not among them starts the order at the top.
    let order: Vec<Option<&str>> = all.iter().map(|a| Some(a.as_str())).collect();
    let start = order
        .iter()
        .position(|a| *a == current)
        .map_or(0, |at| at + 1);
    (0..order.len())
        .map(|k| order[(start + k) % order.len()])
        .filter(|cand| *cand != current)
        .map(|cand| cand.map(str::to_string))
        .collect()
}

/// What the shared state says of `account`: known to work and not limited beyond `now`, else why
/// not (a limit first: it is the reason that ends).
fn known_usable(
    state: &BTreeMap<String, AccountState>,
    tool: &str,
    account: Option<&str>,
    now: i64,
) -> Result<(), Skip> {
    let a = limits::state_key(tool, account)
        .and_then(|key| state.get(&key))
        .ok_or(Skip::NotUsed)?;
    match a.limited_until {
        Some(t) if t > now => Err(Skip::Limited((!a.guessed).then_some(t))),
        _ if !a.works => Err(Skip::NotUsed),
        _ => Ok(()),
    }
}

/// The notice when no account is left: "all … limited until" (the earliest reset of the others)
/// only when every other account was passed over for a limit, else each one with its reason.
fn none_left_text(tool: &str, skipped: &[(Option<String>, Skip)], now: i64) -> String {
    if skipped.is_empty() {
        return format!("no other {tool} account to switch to");
    }
    let limits: Vec<Option<i64>> = skipped
        .iter()
        .filter_map(|(_, why)| match why {
            Skip::Limited(t) => Some(*t),
            _ => None,
        })
        .collect();
    if limits.len() == skipped.len() {
        // A guessed reset is no time to name: the earliest one could be that one.
        return match limits.iter().copied().collect::<Option<Vec<i64>>>() {
            Some(times) => format!(
                "all {tool} accounts are limited until {}",
                usage::reset_clock(times.into_iter().min().unwrap_or(now), now, Zone::local())
            ),
            None => format!("all {tool} accounts are limited"),
        };
    }
    let reasons: Vec<String> = skipped
        .iter()
        .map(|(a, why)| {
            format!(
                "{}: {}",
                usage::account_name(tool, a.as_deref()),
                why.text(now)
            )
        })
        .collect();
    format!(
        "no other {tool} account can be used now ({})",
        reasons.join("; ")
    )
}

/// ` ⊘` for a session that could switch and has auto-switch off, else nothing.
pub fn off_mark(s: &AiSession) -> &'static str {
    if !s.auto_switch && spawn::resume_words(&s.tool).is_some() {
        OFF_MARK
    } else {
        ""
    }
}

/// `/ai autoswitch on|off` for the active session.
pub fn command(app: &mut App, rest: &str) -> Result<(), String> {
    let on = match rest.trim() {
        "on" => true,
        "off" => false,
        _ => return Err("/ai autoswitch takes on or off".into()),
    };
    let s = app
        .ai
        .active_session_mut()
        .ok_or("/ai autoswitch: no AI session is active")?;
    s.auto_switch = on;
    if on {
        // Turned on by hand: the count that turned it off starts again.
        s.switch.times.clear();
    }
    let who = usage::account_name(&s.tool, s.account.as_deref());
    app.info(format!(
        "auto-switch {} for {who}",
        if on { "on" } else { "off" }
    ));
    app.dirty = true;
    Ok(())
}

/// Every loop pass, after the limit check: acts once on each new limit event and advances the
/// switches under way. True when something to draw changed.
pub(crate) fn tick(app: &mut App, now: Instant) -> bool {
    let mut changed = false;
    for i in 0..app.ai.sessions.len() {
        // No account switch for a session of an SSH place (R25, D36 Q4): it runs on the
        // server's own login.
        if !super::session_place(app, &app.ai.sessions[i]).is_local() {
            continue;
        }
        let s = &mut app.ai.sessions[i];
        if !s.limit_seen {
            s.switch.handled = false;
        } else if !s.switch.handled && !s.switch.ending() {
            // The new run hit a limit of its own while its start was watched: that start is
            // over, and the event is acted on now rather than used up.
            // A team prompt not typed yet goes on to the run that takes over (USER-7).
            if let Some(p) = s.switch.pending.take() {
                s.switch.owed |= p.owed;
            }
            s.switch.handled = true;
            s.switch.typed = false;
            on_limit(app, i, now);
            owed_left(app, i);
            changed = true;
            continue;
        }
        if app.ai.sessions[i].switch.wait.is_some() {
            changed |= wait_over(app, i, now);
        }
        if app.ai.sessions[i].switch.pending.is_some() {
            changed |= advance(app, i, now);
        }
    }
    changed
}

/// Session `i` hit its limit (a new event): with auto-switch on and a usable next account, its
/// run is hung up and the switch begins, on the same conversation by id when the id is known and
/// the account taken can open it ([`reachable`]), else on a new conversation (AC-20; never the
/// continue arguments, SEC-31, nor an id the tool would only refuse);
/// with every account limited, the session waits for the earliest known reset (D90); else a
/// notice says why not, where the limit notice does not already.
pub fn on_limit(app: &mut App, i: usize, now: Instant) {
    let Some(s) = app.ai.sessions.get_mut(i) else {
        return;
    };
    // A new event replaces an earlier wait.
    s.switch.wait = None;
    if !s.auto_switch
        || s.switch.pending.is_some()
        || !s.running()
        || spawn::resume_words(&s.tool).is_none()
    {
        return;
    }
    let who = usage::account_name(&s.tool, s.account.as_deref());
    // A run continued on its own account was not switched: its next limit moves on as usual.
    let recent = !s.switch.continued
        && s.switch
            .times
            .last()
            .is_some_and(|t| now.saturating_duration_since(*t) < SETTLE);
    if recent && !s.limit_watch.works_marked {
        app.warn(format!(
            "{who} hit its limit right after the switch; not switching again"
        ));
        // No second switch at once (SEC-29), but the session is not left stuck either: it
        // waits for the earliest known reset (D90, D94), which cannot loop faster than the
        // resets do. The account may have been limited outside vr-ide (A4a review).
        wait_after_settle(app, i, now, wall());
        return;
    }
    move_on(app, i, now, wall());
}

/// The limit of `account` as recorded (written or not yet), unless it is a guess, which is not
/// named as the time the account is limited until.
fn known_until(app: &App, tool: &str, account: Option<&str>) -> Option<i64> {
    app.ai
        .state_dir
        .as_deref()
        .zip(limits::state_key(tool, account))
        .and_then(|(state, key)| {
            let a = *app.ai.state_writes.load(state).get(&key)?;
            a.limited_until.filter(|_| !a.guessed)
        })
}

/// Session `i` hit its limit within [`SETTLE`] of a switch: nothing is switched to now, but
/// with a reset ahead known for its own account or for another one passed over for its limit,
/// it waits for the earliest one as [`wait_or_notice`] does, then goes on there. Without one
/// the warning already given stays the only notice.
fn wait_after_settle(app: &mut App, i: usize, now: Instant, secs: i64) {
    let Some(state) = app.ai.state_dir.clone() else {
        return;
    };
    let s = &app.ai.sessions[i];
    let (tool, here) = (s.tool.clone(), s.account.clone());
    let until = known_until(app, &tool, here.as_deref());
    let known = app.ai.state_writes.load(&state);
    // Only read, never held: no switch starts here.
    let skipped: Vec<(Option<String>, Skip)> =
        order_after(here.as_deref(), &accounts::for_tool(&state, &tool))
            .into_iter()
            .filter_map(|a| {
                known_usable(&known, &tool, a.as_deref(), secs)
                    .err()
                    .map(|why| (a, why))
            })
            .collect();
    if let Some((t, to)) = soonest_reset(app, i, until, &skipped, secs) {
        // An account not passed over may be free: the notice does not say none is.
        start_wait(app, i, t, to, now, secs, WaitNotice::AfterSwitch);
    }
}

/// Session `i` leaves its account: the next usable one takes over (its run hung up first), or,
/// with none left, it waits for the earliest known reset (D90) or a notice says why not.
fn move_on(app: &mut App, i: usize, now: Instant, secs: i64) {
    let s = &mut app.ai.sessions[i];
    let (tool, from, root) = (s.tool.clone(), s.account.clone(), s.root.clone());
    let id = s.session_id().map(str::to_string);
    // Only what the tab's first start found about its history: a later start of the account
    // may have linked it since. Used only where the target's history cannot be looked into.
    let was_shared = s.shared;
    if !room(s, now) {
        turn_off(app, i);
        return;
    }
    let until = known_until(app, &tool, from.as_deref());
    let mut tried = vec![from.clone()];
    let mut skipped = Vec::new();
    let Some((to, lock)) = choose(app, &tool, from.as_deref(), &mut tried, &mut skipped, secs)
    else {
        wait_or_notice(app, i, until, &skipped, now, secs);
        return;
    };
    // As for a switch by hand: the conversation goes along when the account taken can open it,
    // looked up after `choose` linked its history. Without the id, or with a transcript it
    // cannot reach, the account still takes over, on a new conversation (AC-20).
    let id = id.filter(|id| reachable(app, &tool, to.as_deref(), id, &root).unwrap_or(was_shared));
    let s = &mut app.ai.sessions[i];
    s.tab.hang_up();
    let owed = std::mem::take(&mut s.switch.owed);
    s.switch.pending = Some(Pending {
        from,
        until,
        id,
        shared: true,
        manual: false,
        here: false,
        team: false,
        owed,
        tried,
        skipped,
        phase: Phase::Ending {
            to,
            lock,
            since: now,
            killed: None,
        },
    });
}

/// No account to switch to (D90): when every other account was passed over for its limit, or
/// as busy (D94), and a reset ahead is known, of the session's own account (`until`, to the
/// second when its report has it) or of another one, the session waits for the earliest one
/// and the notice says when and where it goes on (in the language in use; with an account
/// passed over as busy it does not call every account limited); else the notice of
/// [`none_left`]. A guessed
/// reset is never waited for; an account passed over for another reason (never used, not
/// shared, not ready, not logged in) leaves the session to the user.
fn wait_or_notice(
    app: &mut App,
    i: usize,
    until: Option<i64>,
    skipped: &[(Option<String>, Skip)],
    now: Instant,
    secs: i64,
) {
    let Some((t, to)) = soonest_reset(app, i, until, skipped, secs) else {
        let tool = app.ai.sessions[i].tool.clone();
        none_left(app, &tool, skipped);
        return;
    };
    // An account passed over as busy is not limited: the notice must not say all of them are.
    let busy = skipped.iter().any(|(_, why)| matches!(why, Skip::Busy));
    let key = if busy {
        WaitNotice::NoneFree
    } else {
        WaitNotice::AllLimited
    };
    start_wait(app, i, t, to, now, secs, key);
}

/// The reset [`wait_or_notice`] waits for, with the account it goes on with: the earliest one
/// ahead of `secs` among the session's own (`until`) and the accounts passed over for a known
/// limit; none when another account was passed over for a reason other than a limit or busy,
/// or the tool has no named accounts.
fn soonest_reset(
    app: &App,
    i: usize,
    until: Option<i64>,
    skipped: &[(Option<String>, Skip)],
    secs: i64,
) -> Option<(i64, Option<String>)> {
    let s = &app.ai.sessions[i];
    let named = app
        .ai
        .state_dir
        .as_deref()
        .is_some_and(|state| !accounts::for_tool(state, &s.tool).is_empty());
    let all = skipped
        .iter()
        .all(|(_, why)| matches!(why, Skip::Limited(_) | Skip::Busy));
    if !(named && all) {
        return None;
    }
    until
        .map(|t| (exact(t, s.usage.as_ref()), s.account.clone()))
        .into_iter()
        .chain(skipped.iter().filter_map(|(a, why)| match why {
            Skip::Limited(Some(t)) => Some((*t, a.clone())),
            _ => None,
        }))
        .filter(|(t, _)| *t > secs)
        .min_by_key(|(t, _)| *t)
}

/// Session `i` waits until `t` (unix seconds), then goes on with account `to`; the notice
/// `notice` (with the tool, the time and the account) says so.
fn start_wait(
    app: &mut App,
    i: usize,
    t: i64,
    to: Option<String>,
    now: Instant,
    secs: i64,
    notice: WaitNotice,
) {
    let s = &mut app.ai.sessions[i];
    let tool = s.tool.clone();
    let left = Duration::from_secs(u64::try_from(t - secs).unwrap_or(0));
    s.switch.wait = Some(Wait {
        at: now + left + RESET_MARGIN,
        to: to.clone(),
        pid: s.tab.pid(),
        reset: t,
    });
    let when = usage::reset_clock(t, secs, Zone::local());
    let account = usage::account_name(&tool, to.as_deref());
    let args: [(&str, &dyn std::fmt::Display); 3] =
        [("tool", &tool), ("when", &when), ("account", &account)];
    let text = match notice {
        WaitNotice::AllLimited => app.tf("ai_switch.wait_all_limited", &args),
        WaitNotice::NoneFree => app.tf("ai_switch.wait_none_free", &args),
        WaitNotice::AfterSwitch => app.tf("ai_switch.wait_after_switch", &args),
    };
    app.warn(text);
}

/// What the notice of a wait for a reset says besides when and where it goes on.
#[derive(Clone, Copy)]
enum WaitNotice {
    /// Every other account was passed over for its limit.
    AllLimited,
    /// Another account was passed over as busy (D94): not all of them are limited.
    NoneFree,
    /// A limit right after a switch (SEC-29): accounts not looked at may be free.
    AfterSwitch,
}

/// The reset `shown` on the tool's screen, to the second: the report of the same run has the
/// window's reset exactly, where the screen rounds it to the minute. `shown` itself when no
/// window of the report resets within a minute of it.
pub(crate) fn exact(shown: i64, report: Option<&usage::Usage>) -> i64 {
    report
        .into_iter()
        .flat_map(|u| [u.five_hour, u.seven_day])
        .flatten()
        .filter_map(|w| w.resets_at)
        .filter(|t| (t - shown).abs() < 60)
        .max()
        .unwrap_or(shown)
}

/// The wait of session `i` (D90): ended by any input to the session, another run in the tab,
/// a switch under way or auto-switch turned off; once the wall clock is past the reset by
/// [`RESET_MARGIN`] (or the loop's clock has counted that long, should the wall clock have been
/// set back) the session goes on, on its own
/// account (the live run gets the continue prompt) or on another one (resumed by id, as a
/// switch does). True when something changed on screen.
fn wait_over(app: &mut App, i: usize, now: Instant) -> bool {
    let s = &mut app.ai.sessions[i];
    let Some(w) = &s.switch.wait else {
        return false;
    };
    if s.switch.typed
        || s.switch.pending.is_some()
        || !s.auto_switch
        || !s.running()
        || s.tab.pid() != w.pid
    {
        s.switch.wait = None;
        // The wait was what would have given the team prompt: the user is told to type it.
        if std::mem::take(&mut s.switch.owed) {
            type_team_prompt(app);
            return true;
        }
        return false;
    }
    let margin = i64::try_from(RESET_MARGIN.as_secs()).unwrap_or(0);
    if wall() < w.reset.saturating_add(margin) && now < w.at {
        return false;
    }
    let Some(w) = s.switch.wait.take() else {
        return false;
    };
    if w.to != s.account {
        // Its reset has passed, by the loop's clock if not by the wall clock: a limit ending
        // by then is over.
        move_on(app, i, now, wall().max(w.reset));
        return true;
    }
    // The session's own account has room again: the live run goes on. claude's limit dialog,
    // still open, is closed first (`Esc to cancel`); the prompt is typed once the input box
    // shows, as after a switch.
    let grid = s.tab.grid_now();
    let rows: Vec<String> = (0..grid.rows).map(|r| grid.row_text(r)).collect();
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    if limits::limit_dialog(&rows).is_some() {
        // A write error shows as the run's exit; the wait for the box then ends.
        let _ = s.tab.write(b"\x1b");
    }
    let who = usage::account_name(&s.tool, s.account.as_deref());
    let owed = std::mem::take(&mut s.switch.owed);
    s.switch.pending = Some(Pending {
        from: s.account.clone(),
        until: None,
        id: s.session_id().map(str::to_string),
        shared: s.shared,
        manual: false,
        here: true,
        team: false,
        owed,
        tried: Vec::new(),
        skipped: Vec::new(),
        phase: Phase::Starting {
            pid: w.pid,
            since: now,
            read: None,
        },
    });
    app.warn(format!("{who}: its limit has reset; continuing"));
    true
}

/// Another start by a switch fits the session's window (SEC-29).
fn room(s: &mut AiSession, now: Instant) -> bool {
    s.switch
        .times
        .retain(|t| now.saturating_duration_since(*t) < SWITCH_WINDOW);
    s.switch.times.len() < SWITCH_MAX
}

fn turn_off(app: &mut App, i: usize) {
    let s = &mut app.ai.sessions[i];
    s.auto_switch = false;
    let who = usage::account_name(&s.tool, s.account.as_deref());
    app.warn(format!(
        "{who}: {SWITCH_MAX} account switches in 30 minutes; auto-switch is off for this \
         session (/ai autoswitch on turns it back on)"
    ));
}

/// The next account that can be used now, with its hold (SEC-28): known to work and not
/// limited, its history is the shared one, no window is removing it, its folder passes the
/// account checks. One that fails goes into `tried` like one that is taken, and into `skipped`
/// with the reason.
fn choose(
    app: &mut App,
    tool: &str,
    current: Option<&str>,
    tried: &mut Vec<Option<String>>,
    skipped: &mut Vec<(Option<String>, Skip)>,
    now: i64,
) -> Option<(Option<String>, Option<AccountLock>)> {
    let state = app.ai.state_dir.clone()?;
    let all = accounts::for_tool(&state, tool);
    // With the records not written yet (D90): a limit seen while the lock was busy counts.
    let known = app.ai.state_writes.load(&state);
    for cand in order_after(current, &all) {
        if tried.contains(&cand) {
            continue;
        }
        tried.push(cand.clone());
        if let Err(why) = known_usable(&known, tool, cand.as_deref(), now) {
            skipped.push((cand, why));
            continue;
        }
        match take(app, &state, tool, cand.as_deref()) {
            Ok(lock) => return Some((cand, lock)),
            Err(why) => skipped.push((cand, why)),
        }
    }
    None
}

/// The checks every switch target passes before the run it replaces is touched (SEC-28): its
/// history is the shared one, its hold is taken, its folder passes the account checks. The
/// default account needs no hold.
fn take(
    app: &mut App,
    state: &std::path::Path,
    tool: &str,
    account: Option<&str>,
) -> Result<Option<AccountLock>, Skip> {
    // The link first: making it needs the account to itself (as a session start does).
    if !super::share_history(app, tool, account) {
        return Err(Skip::NotShared);
    }
    let Some(name) = account else {
        return Ok(None);
    };
    let lock = accounts::hold(state, name).map_err(|_| Skip::Busy)?;
    accounts::ready(Some(state), tool, name).map_err(|_| Skip::NotReady)?;
    Ok(Some(lock))
}

/// AC-12, D65: session `i` moves to account `to`, chosen in its tab menu, at once (busy or
/// not, nothing is asked), through the steps of an automatic switch: the target is checked and
/// held before the old run is touched, the old run is hung up and must have ended (killed after
/// [`END_WAIT`]) before the new one starts in the same tab, with its name and folder. The
/// conversation goes along (by id) when the tool resumes by id, the id is known and the
/// account chosen can open it: its history holds the transcript ([`reachable`]; for a tool
/// where that is not known, both histories are the shared one). Else the new run starts a new
/// conversation (never the continue arguments, which would pick the folder's latest
/// conversation of any tab and account, nor an id the tool would only refuse) and one notice
/// says the old one stays on the account left (AC-3). No other account is tried, nothing is
/// typed into the new run, and auto-switch's own count is left alone. An exited session starts
/// on `to` at once.
pub fn to_account(app: &mut App, i: usize, to: Option<String>, now: Instant) -> Result<(), String> {
    let s = app.ai.sessions.get(i).ok_or("the session is gone")?;
    let (tool, from, root) = (s.tool.clone(), s.account.clone(), s.root.clone());
    let who = usage::account_name(&tool, from.as_deref());
    let target = usage::account_name(&tool, to.as_deref());
    if to == from {
        return Ok(());
    }
    if s.switch.busy() {
        return Err(format!("{who}: an account switch is under way"));
    }
    if accounts::var_for(&tool).is_none() {
        return Err(format!("{tool} has no accounts"));
    }
    let id = s
        .session_id()
        .filter(|_| spawn::resume_words(&tool).is_some())
        .map(str::to_string);
    // Only what the tab's first start found about its history: a later start of the account
    // may have linked it since.
    let was_shared = s.shared;
    let state = app.ai.state_dir.clone().ok_or("account folder missing")?;
    if let Some(name) = &to
        && !accounts::for_tool(&state, &tool).contains(name)
    {
        return Err(format!("{target}: no such account"));
    }
    // The link first: making it needs the account to itself (as a session start does). An
    // unshared target still runs, on a new conversation (D65).
    let shared = super::share_history(app, &tool, to.as_deref());
    let id = id.filter(|id| {
        reachable(app, &tool, to.as_deref(), id, &root).unwrap_or(was_shared && shared)
    });
    let lock = match &to {
        None => None,
        Some(name) => {
            let held = accounts::hold(&state, name).map_err(|_| Skip::Busy);
            let lock = held.and_then(|lock| {
                accounts::ready(Some(&state), &tool, name)
                    .map(|_| lock)
                    .map_err(|_| Skip::NotReady)
            });
            Some(lock.map_err(|why| format!("{target}: {}", why.text(usage::now_secs())))?)
        }
    };
    let s = &mut app.ai.sessions[i];
    if s.running() {
        s.tab.hang_up();
    }
    s.switch.pending = Some(Pending {
        from: from.clone(),
        until: None,
        id,
        shared,
        manual: true,
        here: false,
        team: false,
        owed: false,
        tried: vec![from, to.clone()],
        skipped: Vec::new(),
        phase: Phase::Ending {
            to,
            lock,
            since: now,
            killed: None,
        },
    });
    // An exited run has nothing to end: the new one starts now.
    advance(app, i, now);
    app.dirty = true;
    Ok(())
}

/// Whether account `to` of `tool` can open conversation `id`, started in folder `root`: the
/// account's history entry (the tool's shared folder for its own config) holds the transcript
/// ([`super::history::holds`]). `None` when that is not known (a tool that keeps its
/// conversations another way, no state folder, no shared folder).
fn reachable(
    app: &App,
    tool: &str,
    to: Option<&str>,
    id: &str,
    root: &std::path::Path,
) -> Option<bool> {
    let history = match to {
        None => app.ai.history_dirs.get(tool)?.clone(),
        Some(name) => {
            let state = app.ai.state_dir.as_deref()?;
            let entry = super::history::entry(tool)?;
            // Only the account's history entry is looked into, by history.rs.
            accounts::path_of(state, name).ok()?.join(entry)
        }
    };
    super::history::holds(&history, tool, id, root)
}

/// D-WS2-6, AC-T2: "AI: Start Team" with plain claude session `i` focused makes that tab the
/// team leader. A leader's `--mcp-config`, environment, settings and pinned snapshot are given
/// only when its process starts, so the run is restarted through the steps of a switch on its
/// own account: the old run is hung up and must have ended (killed after [`END_WAIT`]), the
/// team's copy is checked as for a new team run, and the same conversation is resumed by id as
/// a team run in the same tab, which then gets [`spawn::TEAM_PROMPT`] typed once at its idle
/// input box. Without a usable id a new team conversation starts with the prompt as its first
/// argument (nothing is typed). The run is hung up only at its idle point (a turn under way is
/// never cut short; a limit ends the turn too); without one within [`IDLE_WAIT`] the promote is
/// dropped with a notice and the session is left as it is. The tab becomes a team tab only once the team
/// run is in it; a promote that fails before leaves the plain session it was, started again
/// on its conversation ([`promote_failed`]).
pub(crate) fn to_team(app: &mut App, i: usize, now: Instant) -> Result<(), String> {
    let s = app.ai.sessions.get(i).ok_or("the session is gone")?;
    if s.switch.busy() {
        let who = usage::account_name(&s.tool, s.account.as_deref());
        return Err(format!("{who}: an account switch is under way"));
    }
    // The account stays, so its history needs no link: the id goes along whenever it is known.
    let id = s
        .session_id()
        .filter(|_| spawn::resume_words(&s.tool).is_some())
        .map(str::to_string);
    let from = s.account.clone();
    let idle = !s.running() || s.limit_seen || super::claude_screen::idle(s, now);
    let s = &mut app.ai.sessions[i];
    s.switch.pending = Some(Pending {
        from: from.clone(),
        until: None,
        id,
        shared: s.shared,
        manual: false,
        here: false,
        team: true,
        owed: false,
        tried: vec![from],
        skipped: Vec::new(),
        phase: Phase::Idle {
            read_at: Some(now),
            since: now,
        },
    });
    let note = if idle {
        hang_up_promoted(app, i, now);
        app.t("team.in_place")
    } else {
        app.t("team.in_place_wait")
    };
    // Before anything the start itself says, which may fail at once.
    app.info(note);
    advance(app, i, now);
    app.dirty = true;
    Ok(())
}

/// Where the wait of a promote for its run's idle point stands ([`idle_point`]).
enum IdleWait {
    /// No wait (any other phase), or the run has just been hung up: the switch goes on.
    Over,
    /// Still waiting.
    Waiting,
    /// [`IDLE_WAIT`] went by without an idle point: the promote was dropped with a notice.
    GaveUp,
}

/// The promote of session `i` waits for its run's idle point: once it is there (or the run
/// met a limit, which ends its turn, or has exited) the run is hung up and the promote goes on
/// as a switch on the session's own account does. After [`IDLE_WAIT`] without one the promote
/// is dropped: nothing was touched, the session runs on as the plain session it is, and the
/// notice says to start the team again once it is idle (USER-13: the wait never depends on the
/// user noticing it).
fn idle_point(app: &mut App, i: usize, now: Instant) -> IdleWait {
    let s = &mut app.ai.sessions[i];
    let Some(Pending {
        phase: Phase::Idle { read_at, since },
        ..
    }) = &mut s.switch.pending
    else {
        return IdleWait::Over;
    };
    if s.tab.running() && !s.limit_seen {
        let due =
            read_at.is_none_or(|t| now.saturating_duration_since(t) >= super::restart::READ_GAP);
        let over = now.saturating_duration_since(*since) >= IDLE_WAIT;
        if due {
            *read_at = Some(now);
        }
        if !(due && super::claude_screen::idle(s, now)) {
            if !over {
                return IdleWait::Waiting;
            }
            s.switch.pending = None;
            let who = app.ai.label(i);
            let minutes = IDLE_WAIT.as_secs() / 60;
            let text = app.tf(
                "team.in_place_gave_up",
                &[("who", &who), ("minutes", &minutes)],
            );
            app.warn(text);
            return IdleWait::GaveUp;
        }
    }
    hang_up_promoted(app, i, now);
    IdleWait::Over
}

/// The promote of session `i` ends the plain run now: hung up (killed after [`END_WAIT`]); the
/// team run starts once it has exited. No target hold: the session keeps its own.
fn hang_up_promoted(app: &mut App, i: usize, now: Instant) {
    let s = &mut app.ai.sessions[i];
    let Some(p) = &mut s.switch.pending else {
        return;
    };
    p.phase = Phase::Ending {
        to: p.from.clone(),
        lock: None,
        since: now,
        killed: None,
    };
    // Only keys from now on keep the team prompt from being typed.
    s.switch.typed = false;
    if s.tab.running() {
        s.tab.hang_up();
    }
}

/// The promote of tab `i` failed once its plain run had ended (the copy check or the start):
/// the tab stays the plain session it was (no team flag, no pinned run, its own hold kept),
/// `text` says why, and its own run starts again on its conversation as Enter starts it, so no
/// team tab is left without its leader prompt (AC-T2) and the user's session goes on.
fn promote_failed(app: &mut App, i: usize, text: String) {
    let s = &mut app.ai.sessions[i];
    s.switch.pending = None;
    s.team = false;
    s.run = None;
    let who = app.ai.label(i);
    app.error(text);
    app.info(app.tf("team.in_place_back", &[("who", &who)]));
    super::restart::start_again(app, i);
    app.dirty = true;
}

/// After a limit event of session `i`: a team prompt still owed that no switch or wait took on
/// (auto-switch off, no account left) is the user's to type, and the notice says so.
fn owed_left(app: &mut App, i: usize) {
    let s = &mut app.ai.sessions[i];
    if s.switch.owed && s.switch.pending.is_none() && s.switch.wait.is_none() {
        s.switch.owed = false;
        type_team_prompt(app);
    }
}

/// The notice when the team prompt could not be typed into a promoted tab: the user types it.
fn type_team_prompt(app: &mut App) {
    let note = app.t("team.in_place_type");
    app.warn(note);
}

/// No account to switch to: why, per account (see [`none_left_text`]). A tool with only its
/// default account says nothing more than its limit notice.
fn none_left(app: &mut App, tool: &str, skipped: &[(Option<String>, Skip)]) {
    let Some(state) = app.ai.state_dir.clone() else {
        return;
    };
    if accounts::for_tool(&state, tool).is_empty() {
        return;
    }
    app.warn(none_left_text(tool, skipped, usage::now_secs()));
}

/// Moves the switch of session `i` on; true when something changed on screen.
fn advance(app: &mut App, i: usize, now: Instant) -> bool {
    match idle_point(app, i, now) {
        IdleWait::Waiting => return false,
        IdleWait::GaveUp => return true,
        IdleWait::Over => {}
    }
    let s = &mut app.ai.sessions[i];
    let Some(p) = &mut s.switch.pending else {
        return false;
    };
    let Phase::Ending { since, killed, .. } = &mut p.phase else {
        return watch(app, i, now);
    };
    if !s.tab.running() {
        start(app, i, now);
        return true;
    }
    match *killed {
        None if now.saturating_duration_since(*since) >= END_WAIT => {
            s.tab.force_kill();
            *killed = Some(now);
        }
        Some(at) if now.saturating_duration_since(at) >= KILL_WAIT => {
            // Dropping the state drops the target's hold; the session stays on its account.
            let promoted = s.switch.pending.take().is_some_and(|p| p.team);
            let who = usage::account_name(&s.tool, s.account.as_deref());
            if promoted {
                // Still the plain session it was: the tab became no team tab.
                app.warn(app.tf("team.in_place_not_ended", &[("who", &who)]));
            } else {
                app.warn(format!("{who} did not end; not switched"));
            }
            return true;
        }
        _ => {}
    }
    false
}

/// The old run has exited: the target's run goes into the tab, on the same conversation.
fn start(app: &mut App, i: usize, now: Instant) {
    let s = &mut app.ai.sessions[i];
    let Some(mut p) = s.switch.pending.take() else {
        return;
    };
    let Phase::Ending { to, lock, .. } = p.take_phase() else {
        return;
    };
    // A promote's run starts as a team run; the tab is marked a team tab only once it runs
    // ([`promoted`]).
    let (team, serial, tool) = (s.team || p.team, s.serial, s.tool.clone());
    if !super::team_start::needs_check(app, &tool, team) {
        run(app, i, now, p, to, lock, spawn::Kind::Ordinary);
        return;
    }
    // A team tab stays one on the next account, on its run's pinned snapshot (AC-T3); an
    // ordinary local claude tab takes the current snapshot (P4-2a). It is obtained first.
    let s = &mut app.ai.sessions[i];
    let then = check_for(&p, serial);
    p.phase = Phase::Ensuring { to, lock, tries: 0 };
    s.switch.pending = Some(p);
    if let Err(e) = super::team_start::check(app, then) {
        ensured(app, serial, now, Err(e), false);
    }
}

/// The copy check the switch `p` of tab `serial` waits for: a promoted tab's is a new team
/// run's ([`super::team_start::Then::Promote`]).
fn check_for(p: &Pending, serial: u64) -> super::team_start::Then {
    if p.team {
        super::team_start::Then::Promote { serial }
    } else {
        super::team_start::Then::Switch { serial }
    }
}

/// The copy check for the switch of team tab `serial` answered: the run on the next account
/// starts on that copy, or the switch fails with the check's notice and both holds go, as for
/// any start that fails. A tab closed meanwhile, or whose switch was dropped, is left alone.
/// A `busy` answer is passing (another vr-ide's cleanup holds the team lock) and the switch
/// usually runs while the user is away: the check runs once more with both holds kept, as a
/// restored team tab's does ([`super::restore::BUSY_TRIES`]); only the last busy answer fails.
pub(crate) fn ensured(
    app: &mut App,
    serial: u64,
    now: Instant,
    ready: Result<super::team_start::Ready<'_>, String>,
    busy: bool,
) {
    let Some(i) = app.ai.sessions.iter().position(|s| s.serial == serial) else {
        return;
    };
    let s = &mut app.ai.sessions[i];
    let Some(mut p) = s.switch.pending.take() else {
        return;
    };
    if !matches!(p.phase, Phase::Ensuring { .. }) {
        // Another phase is not this check's: it stays as it was.
        s.switch.pending = Some(p);
        return;
    }
    let Phase::Ensuring { to, lock, tries } = p.take_phase() else {
        return;
    };
    match ready {
        Ok(ready) => {
            let team = s.team || p.team;
            if team && let Some(r) = ready.run {
                s.run = Some(r.clone());
            }
            run(app, i, now, p, to, lock, ready.kind(team));
        }
        Err(_) if busy && tries + 1 < super::restore::BUSY_TRIES => {
            let then = check_for(&p, serial);
            p.phase = Phase::Ensuring {
                to,
                lock,
                tries: tries + 1,
            };
            s.switch.pending = Some(p);
            if let Err(e) = super::team_start::check(app, then) {
                ensured(app, serial, now, Err(e), false);
            }
        }
        Err(e) if p.team => {
            // A promote holds no target: the session's own hold stays for its run.
            drop(lock);
            let text = if busy {
                app.t("team.promote_busy").to_string()
            } else {
                app.tf("team.start_failed", &[("error", &e)])
            };
            promote_failed(app, i, text);
        }
        Err(e) => {
            s.account_lock = None;
            drop(lock);
            let target = usage::account_name(&s.tool, to.as_deref());
            let text = if busy {
                app.tf("team.switch_busy", &[("target", &target)])
            } else {
                format!("AI: switch to {target} failed: {e}")
            };
            app.error(text);
            app.dirty = true;
        }
    }
}

/// The run on `to` goes into the tab of session `i` as `kind`, on the conversation of `p`.
fn run(
    app: &mut App,
    i: usize,
    now: Instant,
    mut p: Pending,
    to: Option<String>,
    lock: Option<AccountLock>,
    kind: spawn::Kind<'_>,
) {
    let s = &mut app.ai.sessions[i];
    let (tool_name, root) = (s.tool.clone(), s.root.clone());
    // The tracker goes on with the new run (the old one's exit paused it).
    if let Some(c) = &s.changes {
        c.resume();
    }
    let id = p.id.clone();
    // The session's own place: a switch never moves a session to this machine (SEC-S1).
    let place = super::place_of(app, i);
    let started = super::find_tool(app, &tool_name).and_then(|tool| {
        // Without an id the target can open, a new conversation starts, chosen by hand (D65)
        // or not (AC-20); SEC-31: never the continue arguments.
        let start = match id.as_deref() {
            Some(id) => spawn::Start::Id(id),
            None => spawn::Start::Mode(StartMode::New),
        };
        // A team tab keeps `--plugin-dir`; the first prompt goes again only when a new
        // conversation starts (SEC-T8, SEC-T11).
        super::start_program(app, place, &tool, to.as_deref(), start, &root, kind)
            .map(|r| (r, start.mode()))
    });
    let s = &mut app.ai.sessions[i];
    let target = usage::account_name(&tool_name, to.as_deref());
    match started {
        Err(e) if p.team => {
            // A promote holds no target: the session's own hold stays for its run.
            drop(lock);
            let old = s.team_grant.take();
            super::team_start::retire(app, old);
            let text = app.tf("team.start_failed", &[("error", &e)]);
            promote_failed(app, i, text);
        }
        Err(e) => {
            // Both holds go: the old run has ended, the new one never ran. No further attempt.
            s.account_lock = None;
            drop(lock);
            // P2-9: the ended run's leader token goes too.
            let old = s.team_grant.take();
            super::team_start::retire(app, old);
            app.error(format!("AI: switch to {target} failed: {e}"));
        }
        Ok(((t, program, output, usage_files, grant), mode)) => {
            // The run it replaces has exited, so nothing of it is left to end.
            s.tab.replace(t, program, output);
            // P2-9: a team leader's token is issued anew for the new account's run; the old
            // run's token is revoked.
            let old = std::mem::replace(&mut s.team_grant, grant);
            if p.team {
                promoted(app, i, now, p, mode, usage_files, &root);
                super::team_start::retire(app, old);
                app.dirty = true;
                return;
            }
            s.account = to.clone();
            s.account_lock = lock;
            s.shared = p.shared;
            s.mode = mode;
            // The windows and the warnings shown belong to the account left (D36).
            s.usage = None;
            s.usage_at = None;
            s.own_report = None;
            s.high_warned.new_account();
            s.usage_file = usage_files.as_ref().map(|f| f.report.clone());
            s.usage_files = usage_files;
            s.usage_poll = Default::default();
            s.limit_seen = false;
            s.limit_watch.restarted();
            s.started(match id.as_deref() {
                Some(id) => spawn::Start::Id(id),
                None => spawn::Start::Mode(mode),
            });
            s.switch.handled = false;
            // R1: the switch goes into vr-ide's run log, for the run report.
            let ev = logged(app, &tool_name, &p, to.as_deref());
            super::run_report::record(app, &ev);
            let s = &mut app.ai.sessions[i];
            // The account names every other notice uses (`claude`, `claude@work`).
            let from = usage::account_name(&tool_name, p.from.as_deref());
            if p.manual {
                super::team_start::retire(app, old);
                // The user chose it and is there: no screen to watch, nothing to type.
                if mode == StartMode::New {
                    app.info(format!(
                        "{target}: new conversation; the old one stays on {from}"
                    ));
                } else {
                    app.info(format!("switched from {from} to {target}"));
                }
                app.dirty = true;
                return;
            }
            s.switch.times.push(now);
            s.switch.continued = false;
            let pid = s.tab.pid();
            let mut text = match p.until {
                Some(t) => format!(
                    "switched from {from} to {target} ({from} limited until {})",
                    usage::reset_clock(t, usage::now_secs(), Zone::local()),
                ),
                None => format!("switched from {from} to {target}"),
            };
            if id.is_none() {
                // AC-20: the conversation could not go along (no id, or none the target can open).
                text.push_str(&format!("; new conversation, the old one stays on {from}"));
            }
            p.phase = Phase::Starting {
                pid,
                since: now,
                read: None,
            };
            s.switch.pending = Some(p);
            super::team_start::retire(app, old);
            // Not an info notice: the user may be away, and it must still be there after.
            app.warn(text);
        }
    }
    app.dirty = true;
}

/// The team run of promoted tab `i` is in it ([`to_team`]): the account, its hold and its usage
/// stay; the tab gets the team tab's name unless the user named it, the run report covers the
/// folder from here on, and the run is watched for its idle input box to get the team prompt,
/// unless it is a new conversation that got the prompt as its first argument.
#[allow(clippy::too_many_arguments)]
fn promoted(
    app: &mut App,
    i: usize,
    now: Instant,
    mut p: Pending,
    mode: StartMode,
    usage_files: Option<usage::SessionFiles>,
    root: &std::path::Path,
) {
    let tab_name = app.t("team.tab_name").to_string();
    let s = &mut app.ai.sessions[i];
    // The team run is in the tab: from here on it is a team tab (restart, switch, restore).
    s.team = true;
    s.mode = mode;
    s.usage_file = usage_files.as_ref().map(|f| f.report.clone());
    s.usage_files = usage_files;
    s.usage_poll = Default::default();
    s.limit_seen = false;
    s.limit_watch.restarted();
    s.started(match p.id.as_deref() {
        Some(id) => spawn::Start::Id(id),
        None => spawn::Start::Mode(mode),
    });
    // A new conversation: the old id must not be resumed for it.
    if mode == StartMode::New
        && let Some(u) = &mut s.usage
    {
        u.session_id = None;
    }
    if s.name.is_none() {
        s.name = Some(tab_name);
        s.switch.named = true;
    }
    s.switch.handled = false;
    let who = app.ai.label(i);
    // R1, D154: as for a new team tab, the run report covers the events from here on.
    super::run_report::record_run(app, root);
    if p.id.is_none() {
        app.info(app.tf("team.in_place_new", &[("who", &who)]));
        return;
    }
    let s = &mut app.ai.sessions[i];
    p.owed = true;
    p.phase = Phase::Starting {
        pid: s.tab.pid(),
        since: now,
        read: None,
    };
    s.switch.pending = Some(p);
    app.info(app.tf("team.in_place_done", &[("who", &who)]));
}

/// The run-log line of the switch `p` of a `tool` session to `to` that just started: chosen by
/// hand (`User`) or at a limit, with the account left's last known usage and limit.
fn logged(app: &App, tool: &str, p: &Pending, to: Option<&str>) -> super::run_log::Event {
    let last = limits::state_key(tool, p.from.as_deref())
        .and_then(|k| app.ai.account_usage.get(&k))
        .map(|u| u.at(usage::now_secs()));
    let pct = |w: Option<usage::Window>| w.map(|w| w.used_percentage);
    super::run_log::Event::Switch {
        at: usage::now_secs(),
        tool: tool.to_string(),
        from: p.from.clone(),
        to: to.map(str::to_string),
        reason: if p.manual {
            super::run_log::Reason::User
        } else {
            super::run_log::Reason::Limit
        },
        team: false,
        limited_until: p.until,
        from_five_hour: last.as_ref().and_then(|u| pct(u.five_hour)),
        from_seven_day: last.as_ref().and_then(|u| pct(u.seven_day)),
    }
}

/// The new run is starting: reads its screen once after each quiet second and types the
/// continue prompt (the team prompt when it is owed, [`Pending::owed`]), moves on from a login
/// screen, or gives up with a notice.
fn watch(app: &mut App, i: usize, now: Instant) -> bool {
    let s = &mut app.ai.sessions[i];
    let Some(p) = &mut s.switch.pending else {
        return false;
    };
    let (team, owed) = (p.team, p.owed);
    let Phase::Starting { pid, since, read } = &mut p.phase else {
        return false;
    };
    // Exited, or another run took the tab: nothing is typed, nothing is started. A team prompt
    // owed to it is the user's to type then.
    if !s.tab.running() || s.tab.pid() != *pid {
        s.switch.pending = None;
        if owed {
            type_team_prompt(app);
        }
        return owed;
    }
    let who = usage::account_name(&s.tool, s.account.as_deref());
    if now.saturating_duration_since(*since) >= PROMPT_WAIT {
        let typed = s.switch.typed;
        s.switch.pending = None;
        // A run owed the team prompt is always told: its leader starts only on that prompt.
        let tell = !typed || owed;
        if tell {
            not_typed(app, owed, &who);
        }
        return tell;
    }
    let out = s.limit_watch.last_output();
    if !s.limit_watch.quiet(now)
        || *read == Some(out)
        || now.saturating_duration_since(*since) < limits::QUIET
    {
        return false;
    }
    let grid = s.tab.grid_now();
    if grid.scroll_offset != 0 {
        // Scrolled back: the rows are not the screen; read it again once back at the bottom.
        return false;
    }
    *read = Some(out);
    let rows: Vec<String> = (0..grid.rows).map(|r| grid.row_text(r)).collect();
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    match start_screen(&s.tool, &rows, grid.cols) {
        Shown::Busy => false,
        // The account of a promote was chosen by the user and just ran: no other one is tried;
        // the user signs in and types the team prompt.
        Shown::Login | Shown::Dialog if team => {
            s.switch.pending = None;
            type_team_prompt(app);
            true
        }
        Shown::Login => {
            next_after_login(app, i, now);
            true
        }
        Shown::Dialog => {
            let typed = s.switch.typed;
            s.switch.pending = None;
            let tell = !typed || owed;
            if tell {
                not_typed(app, owed, &who);
            }
            tell
        }
        Shown::Ready => {
            let typed = s.switch.typed;
            // A new conversation has nothing to continue: nothing is typed into it (a team
            // tab's got the team prompt as its first argument). The live run after a wait for
            // its reset goes on with its own conversation.
            let here = p.here;
            let fresh = p.id.is_none() && !here;
            s.switch.pending = None;
            if fresh {
                return false;
            }
            if typed {
                // Whatever the user typed first goes before the prompt would: not typed. The
                // team prompt is named, since the leader starts only on it.
                if owed {
                    type_team_prompt(app);
                }
                return owed;
            }
            let text = if owed {
                spawn::TEAM_PROMPT.to_string()
            } else {
                app.settings.ai_auto_switch_prompt.clone()
            };
            let fits = (1..=200).contains(&text.chars().count());
            if !fits || text.chars().any(char::is_control) {
                app.warn(waiting(&who));
                return true;
            }
            let s = &mut app.ai.sessions[i];
            let mut bytes = vr_term::encode_paste(&text, grid.modes);
            bytes.push(b'\r');
            // What follows on the screen is this run's answer, not the conversation's tail.
            s.limit_watch.typed_input(&bytes);
            if here {
                // The limit waited out lies behind this prompt. Should the run meet a limit
                // again (the wall clock ran ahead, a longer window is full too), its line
                // under the prompt is a new event with its own wait or notice, even when the
                // tool shows it before any read could find the old line gone. The prompt
                // counts as a start, so waits cannot follow one another without end (SEC-29).
                s.limit_watch.continued_with(&text);
                s.switch.times.push(now);
                s.switch.continued = true;
            }
            if s.tab.write(&bytes).is_err() {
                not_typed(app, owed, &who);
            }
            true
        }
    }
}

fn waiting(who: &str) -> String {
    format!("{who} is waiting: type to continue")
}

/// Nothing was typed into the new run of a switch: a run owed the team prompt names it, any
/// other says to type to continue.
fn not_typed(app: &mut App, owed: bool, who: &str) {
    if owed {
        type_team_prompt(app);
    } else {
        app.warn(waiting(who));
    }
}

/// The new run shows its login screen: the account is not working (SEC-29); the next one is
/// taken and this run hung up, or the session stays on the login screen with a notice.
fn next_after_login(app: &mut App, i: usize, now: Instant) {
    let s = &mut app.ai.sessions[i];
    let (tool, at) = (s.tool.clone(), s.account.clone());
    let who = usage::account_name(&tool, at.as_deref());
    if let Some(state) = app.ai.state_dir.clone()
        && let Some(key) = limits::state_key(&tool, at.as_deref())
    {
        app.ai
            .state_writes
            .record(&state, &key, limits::Record::NotWorking);
    }
    let s = &mut app.ai.sessions[i];
    let Some(mut p) = s.switch.pending.take() else {
        return;
    };
    if !room(s, now) {
        turn_off(app, i);
        if p.owed {
            type_team_prompt(app);
        }
        return;
    }
    app.warn(format!("{who} is not logged in; trying the next account"));
    p.skipped.push((at.clone(), Skip::NotLoggedIn));
    let Some((to, lock)) = choose(
        app,
        &tool,
        at.as_deref(),
        &mut p.tried,
        &mut p.skipped,
        usage::now_secs(),
    ) else {
        none_left(app, &tool, &p.skipped);
        // The user signs in here and types the team prompt the run is owed.
        if p.owed {
            type_team_prompt(app);
        }
        return;
    };
    let s = &mut app.ai.sessions[i];
    s.tab.hang_up();
    p.from = at;
    p.until = None;
    p.phase = Phase::Ending {
        to,
        lock,
        since: now,
        killed: None,
    };
    s.switch.pending = Some(p);
}

/// What a starting run's quiet screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// The tool's login screen.
    Login,
    /// A question that typed text and Enter would answer.
    Dialog,
    /// The idle input box, and no question.
    Ready,
    /// Neither yet.
    Busy,
}

/// Lines a claude dialog starts with: folder trust, login and first-run screens, the API key
/// question, the choice between a summary and the full conversation, a permission question,
/// the Bypass Permissions warning, MCP server and external import approvals, terminal setup.
/// Wording checked against the strings of claude 2.1.332; entries of older versions stay (an
/// extra entry only keeps the prompt from being typed).
const CLAUDE_DIALOGS: &[&str] = &[
    "Accessing workspace:",
    "Quick safety check",
    "Is this a project you created or one you trust?",
    "Do you trust the files in this folder?",
    "Yes, I trust",
    "Yes, proceed",
    "No, exit",
    "Security notes:",
    "WARNING: Claude Code running in Bypass Permissions mode",
    "In Bypass Permissions mode",
    "Yes, I accept",
    "New MCP server found in this project",
    "new MCP servers found in this project",
    "Allow external CLAUDE.md file imports?",
    "Use Claude Code's terminal setup?",
    "Do you want to ",
    "Select login method",
    "Choose the text style",
    "Let's get started",
    "Press Enter to continue",
    "Enter to confirm",
    "Detected a custom API key",
    "Resume from summary",
    "Resume full session",
    "Resume Session",
    "Browser didn't open?",
    "Paste code here",
];

/// The words of a row a dialog line is matched on: without a box border or a title drawn into
/// it (`╭─ Accessing workspace: ─╮`), a choice mark (lists may hide their numbers) and a leading
/// count (`3 new MCP servers …`).
fn dialog_text(row: &str) -> &str {
    let text = limits::strip(row)
        .1
        .trim_start_matches(|c: char| ('\u{2500}'..='\u{257f}').contains(&c) || c.is_whitespace());
    let text = text
        .strip_prefix(limits::PROMPTS)
        .map_or(text, str::trim_start);
    match text.split_once(' ') {
        Some((n, rest)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => rest,
        _ => text,
    }
}

/// Reads a starting run's screen (SEC-30): [`Shown::Ready`] needs the tool's own input box — a
/// prompt row right under a rule with a rule below it — among the last rows, and no line of a
/// dialog there. Only claude's screens are known; codex is read for its sign-in screen alone,
/// any other tool is never ready.
pub fn start_screen(tool: &str, rows: &[&str], cols: usize) -> Shown {
    let Some(kind) = Tool::of(tool) else {
        return Shown::Busy;
    };
    let screen = Screen::new(rows, cols);
    if limits::login_in(kind, &screen, "") {
        return Shown::Login;
    }
    if !matches!(kind, Tool::Claude) {
        return Shown::Busy;
    }
    let first = screen.window_start(limits::WINDOW);
    let last: Vec<usize> = (first..rows.len()).filter(|&r| !screen.blank(r)).collect();
    let dialog = last.iter().any(|&r| {
        let text = limits::strip(rows[r]).1;
        let words = dialog_text(rows[r]);
        limits::is_choice(text) || CLAUDE_DIALOGS.iter().any(|d| words.starts_with(d))
    });
    if dialog {
        return Shown::Dialog;
    }
    let boxed = |r: usize| {
        r > 0
            && limits::is_rule(rows[r - 1])
            && rows[r + 1..].iter().take(4).any(|row| limits::is_rule(row))
    };
    let ready = last
        .iter()
        .any(|&r| limits::is_prompt(limits::strip(rows[r]).1) && boxed(r));
    if ready { Shown::Ready } else { Shown::Busy }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(entries: &[(&str, bool, Option<i64>)]) -> BTreeMap<String, AccountState> {
        entries
            .iter()
            .map(|(name, works, until)| {
                (
                    format!("claude/{name}"),
                    AccountState {
                        works: *works,
                        limited_until: *until,
                        sticky: false,
                        guessed: false,
                        ..Default::default()
                    },
                )
            })
            .collect()
    }

    /// The named accounts in order, after the current one, wrapping; never the tool's own config
    /// (D63, A1: it is the account first signed in to, not one the user picked); an account that
    /// is tried, not known to work, or limited now is left out.
    #[test]
    fn next_account_order_and_skips() {
        let all: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let now = 1_000;
        let state = known(&[
            ("default", true, None),
            ("a", true, None),
            ("b", true, None),
            ("c", true, None),
        ]);
        let next =
            |current: Option<&str>, state: &BTreeMap<String, AccountState>, tried: &[&str]| {
                let tried: Vec<Option<String>> = tried
                    .iter()
                    .map(|t| (*t != "default").then(|| t.to_string()))
                    .collect();
                next_account(current, &all, state, "claude", now, &tried)
                    .map(|a| a.unwrap_or_else(|| "default".into()))
            };
        assert_eq!(next(None, &state, &[]).as_deref(), Some("a"));
        assert_eq!(next(Some("a"), &state, &[]).as_deref(), Some("b"));
        // The default config works and is never a target: the order wraps to the first account.
        assert_eq!(next(Some("c"), &state, &[]).as_deref(), Some("a"));
        assert_eq!(next(Some("b"), &state, &["c"]).as_deref(), Some("a"));
        assert_eq!(next(Some("b"), &state, &["c", "a"]), None);
        // An account removed meanwhile is not in the list: the order starts at the top.
        assert_eq!(next(Some("gone"), &state, &[]).as_deref(), Some("a"));
        let state = known(&[
            ("default", false, None),
            ("a", true, Some(now + 1)),
            ("b", true, Some(now)),
        ]);
        assert_eq!(
            next(Some("c"), &state, &[]).as_deref(),
            Some("b"),
            "not working, limited, never used (c is the current one)"
        );
        assert_eq!(next(Some("b"), &state, &[]), None);
        assert_eq!(next_account(None, &[], &state, "claude", now, &[]), None);
        // A tool without accounts has no state.
        assert_eq!(next_account(None, &all, &state, "gemini", now, &[]), None);
        assert_eq!(
            known_usable(&state, "claude", Some("a"), now),
            Err(Skip::Limited(Some(now + 1)))
        );
        assert_eq!(
            known_usable(&state, "claude", None, now),
            Err(Skip::NotUsed)
        );
        assert_eq!(
            known_usable(&state, "claude", Some("c"), now),
            Err(Skip::NotUsed)
        );
        assert_eq!(known_usable(&state, "claude", Some("b"), now), Ok(()));
    }

    /// FR-1 F2: "all … limited until" only when every other account is limited, with the
    /// earliest of their resets (a guessed one is no time to name); else each reason.
    #[test]
    fn none_left_names_the_reasons() {
        let now = 1_000_000;
        let clock = |t| usage::reset_clock(t, now, Zone::local());
        let w = |a: &str| Some(a.to_string());
        assert_eq!(
            none_left_text("claude", &[], now),
            "no other claude account to switch to"
        );
        let limited = [
            (w("a"), Skip::Limited(Some(now + 900))),
            (None, Skip::Limited(Some(now + 600))),
        ];
        assert_eq!(
            none_left_text("claude", &limited, now),
            format!("all claude accounts are limited until {}", clock(now + 600))
        );
        let guessed = [(w("a"), Skip::Limited(None)), limited[1].clone()];
        assert_eq!(
            none_left_text("codex", &guessed, now),
            "all codex accounts are limited"
        );
        let mixed = [
            (w("a"), Skip::NotShared),
            (w("b"), Skip::NotLoggedIn),
            (w("c"), Skip::NotReady),
            (None, Skip::Limited(None)),
        ];
        assert_eq!(
            none_left_text("claude", &mixed, now),
            "no other claude account can be used now (claude@a: history not shared; claude@b: \
             not logged in; claude@c: account folder not usable; claude: limited)"
        );
    }

    fn shown(screen: &str) -> Shown {
        let rows: Vec<&str> = screen.lines().collect();
        start_screen("claude", &rows, 80)
    }

    /// SEC-30: ready is the idle input box and nothing that asks; a choice list, a trust or
    /// login question, or a prompt mark outside a box is not.
    #[test]
    fn only_the_idle_input_box_is_ready() {
        let rule = "────────────────────";
        let idle = format!("● Earlier answer.\n\n{rule}\n❯ \n{rule}\n  ? for shortcuts");
        assert_eq!(shown(&idle), Shown::Ready);
        let boxed = "╭──────────────╮\n│ >            │\n╰──────────────╯\n  ? for shortcuts";
        assert_eq!(shown(boxed), Shown::Ready);
        let hint = format!("{rule}\n❯ Try \"fix the tests\"\n{rule}");
        assert_eq!(shown(&hint), Shown::Ready);
        assert_eq!(shown("Resuming conversation…"), Shown::Busy);
        assert_eq!(shown("❯ \n"), Shown::Busy, "a mark without its box");
        assert_eq!(shown(&format!("{rule}\n❯ ")), Shown::Busy, "no rule below");
        let trust =
            " Do you trust the files in this folder?\n\n ❯ 1. Yes, proceed\n   2. No, exit\n";
        assert_eq!(shown(trust), Shown::Dialog);
        let choice = format!("{rule}\n❯ \n{rule}\n\n ❯ 2. No");
        assert_eq!(shown(&choice), Shown::Dialog, "a list under the box");
        let permission = format!(" Do you want to proceed?\n{rule}\n❯ \n{rule}");
        assert_eq!(shown(&permission), Shown::Dialog);
        let summary = "  Resume from summary (recommended)\n  Resume full session as-is";
        assert_eq!(shown(summary), Shown::Dialog);
        assert_eq!(shown(" Select login method:\n"), Shown::Login);
        // Dialogs of claude 2.1.332 (from its strings), each over an idle box and with no
        // numbered choice (some lists hide their numbers): still a dialog.
        for dialog in [
            " Quick safety check: Is this a project you created or one you trust?",
            " Accessing workspace:\n\n /home/me/project",
            "╭─ Accessing workspace: ─────────╮",
            " Security notes:\n  Claude can make mistakes.",
            " WARNING: Claude Code running in Bypass Permissions mode",
            " In Bypass Permissions mode, Claude Code will not ask for your approval",
            " ❯ No, exit\n   Yes, I accept",
            "   No, exit\n ❯ Yes, I accept",
            " Yes, I trust these settings",
            " Allow external CLAUDE.md file imports?",
            " Use Claude Code's terminal setup?",
            " New MCP server found in this project: db",
            " 3 new MCP servers found in this project",
        ] {
            let screen = format!("{dialog}\n{rule}\n❯ \n{rule}");
            assert_eq!(shown(&screen), Shown::Dialog, "{dialog}");
        }
        let rows: Vec<&str> = idle.lines().collect();
        assert_eq!(start_screen("codex", &rows, 80), Shown::Busy);
        assert_eq!(start_screen("gemini", &rows, 80), Shown::Busy);
        // codex: its sign-in screen only (strings of codex 0.144.1).
        let sign_in = ["  Sign in with ChatGPT to use Codex as part of your paid plan"];
        assert_eq!(start_screen("codex", &sign_in, 80), Shown::Login);
        assert_eq!(start_screen("gemini", &sign_in, 80), Shown::Busy);
    }

    /// P2-14: the pure walk the team switch uses: the usable accounts in order and the others
    /// with their reasons; the earliest known reset only when every other one is limited (or
    /// busy), never a guessed one.
    #[test]
    fn candidates_and_the_earliest_reset() {
        let all: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let now = 1_000;
        let mut state = known(&[
            ("a", true, Some(now + 50)),
            ("b", true, None),
            ("c", false, None),
            ("d", true, None),
        ]);
        let (ok, skipped) = candidates(Some("a"), &all, &state, "claude", now, &[]);
        assert_eq!(ok, [Some("b".to_string()), Some("d".to_string())]);
        assert_eq!(skipped, [(Some("c".to_string()), Skip::NotUsed)]);
        assert_eq!(earliest_reset(&skipped, now), None, "c is not limited");
        let tried = [Some("b".to_string())];
        let (ok, _) = candidates(Some("a"), &all, &state, "claude", now, &tried);
        assert_eq!(ok, [Some("d".to_string())]);
        assert_eq!(
            usable(&state, "claude", Some("a"), now),
            Err(Skip::Limited(Some(now + 50)))
        );
        // Every other account limited: the earliest real reset, with its account.
        for (name, until) in [("b", now + 300), ("c", now + 100), ("d", now + 200)] {
            let e = state.get_mut(&format!("claude/{name}")).unwrap();
            e.works = true;
            e.limited_until = Some(until);
        }
        state.get_mut("claude/c").unwrap().guessed = true;
        let (ok, skipped) = candidates(Some("a"), &all, &state, "claude", now, &[]);
        assert!(ok.is_empty());
        assert_eq!(
            earliest_reset(&skipped, now),
            Some((now + 200, Some("d".into())))
        );
        assert_eq!(earliest_reset(&[(Some("b".into()), Skip::Busy)], now), None);
        assert_eq!(earliest_reset(&[], now), None);
    }

    /// review_P2-9 rider: a switch of a team tab whose new run cannot start revokes the old
    /// run's leader token (no token outlives the run it was issued for) and drops both holds.
    #[test]
    fn a_failed_switch_of_a_team_tab_revokes_the_old_token() {
        use crate::ai_tests::{WAIT, ai_app, pass, script, tool};
        use crate::orch::runtime::{Paths, Runtime};
        let (d, mut app) = ai_app();
        let state = d.path().join(".state");
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&state)
            .unwrap();
        app.ai.state_dir = Some(state.clone());
        crate::ai::plugin_fixture::install(&mut app, &state);
        let leader = script(d.path(), "leader", "#!/bin/sh\necho READY\nexec cat\n");
        app.settings.ai_tools[0] = tool("claude", &leader, true);
        app.ai.usage_exe = Some(script(d.path(), "helper", "#!/bin/sh\nexit 0\n"));
        std::fs::create_dir(d.path().join(".ai-dev-team")).unwrap();
        app.orch = Runtime::for_test(Paths {
            run_dir: d.path().join("run"),
            log_dir: d.path().join("logs"),
            state_dir: d.path().join("state"),
        });
        pass(&mut app, Instant::now());
        crate::ai::team_start::start(&mut app, "").unwrap();
        let deadline = Instant::now() + WAIT;
        while !app.ai.team_start.is_empty()
            || !app.ai.sessions[0]
                .team_grant
                .as_ref()
                .is_some_and(|g| g.bound)
        {
            assert!(Instant::now() < deadline, "the team start never answered");
            pass(&mut app, Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        let old = app.ai.sessions[0]
            .team_grant
            .as_ref()
            .unwrap()
            .token()
            .clone();
        accounts::create(&state, "claude", "b").unwrap();
        // The new run cannot start: claude is gone by the time it would.
        std::fs::remove_file(&leader).unwrap();
        to_account(&mut app, 0, Some("b".into()), Instant::now()).unwrap();
        let deadline = Instant::now() + WAIT;
        while app.ai.sessions[0].switch.busy() || app.ai.sessions[0].team_grant.is_some() {
            assert!(Instant::now() < deadline, "the switch never ended");
            pass(&mut app, Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        let s = &app.ai.sessions[0];
        assert!(s.account_lock.is_none(), "no hold left");
        assert_ne!(s.account.as_deref(), Some("b"));
        assert!(
            app.notices
                .iter()
                .any(|n| n.text.contains("switch to claude@b failed")),
            "{:?}",
            app.notices.iter().map(|n| &n.text).collect::<Vec<_>>()
        );
        // Revoked: the server no longer knows the token, so it cannot be bound to any pid.
        let server = app.orch.get().unwrap().server().unwrap();
        assert!(!server.bind_root(&old, std::process::id()));
        // Both holds dropped: b can be taken exclusively again.
        assert!(accounts::hold_exclusive(&state, "b").is_ok());
    }
}
