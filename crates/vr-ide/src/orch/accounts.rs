//! Team-wide account switch (AC-O7, SEC-O10, USER-7): a usage limit on any worker pauses
//! scheduling, ends every worker on the limited account, and resumes each one by its stored
//! session id on the next account with room.
//!
//! ```text
//! AgentEvent::Limit ─▶ scheduling paused ─▶ target chosen, its history link checked, its hold
//!   (P2-0b's typed        (pause flag)        taken, its folder checked (switch.rs SEC-28)
//!    Receiver)                                     │ none: every worker paused, wait for the
//!                                                  │ earliest known reset (tick), else retry
//!                                                  ▼ after GUESSED_LIMIT
//!                 every affected worker paused (its run has exited) ─▶ each resumed on the
//!                 target by id (Start::Resume: RESUME_PROMPT, never the brief) ─▶ scheduling on
//! ```
//!
//! - **Input.** The runtime calls [`TeamAccounts::handle_limit`] for each event of its typed
//!   `Receiver<AgentEvent>` and [`TeamAccounts::tick`] on its timer. Processes are reached only
//!   through [`Team`] (the runtime implements it over its `ToolEnv`), so this module starts and
//!   stops nothing by itself. Both calls may block for a worker's stop grace: call them from the
//!   runtime's consumer thread, never the UI thread.
//! - **Order (SEC-28).** The target passes every check before any worker is touched; a target
//!   failing one is skipped. Every affected worker is paused before the first one is resumed, and
//!   one whose run did not end is never resumed (two runs would write one transcript).
//! - **Holds (SEC-O10).** One `AccountLock` per named account in use (the team's current account
//!   and any account a run the switch started is on): never a second hold on one account, dropped
//!   once no live run uses it. A conversation runs in one process on one account at a time.
//! - **Names.** Accounts come only from `ai::accounts::for_tool`; an event names a run, never an
//!   account.
//! - **Leader.** The leader tab is never touched: its own switch (ai/switch.rs) handles its limit.
//! - **No loops.** Each account at most once per event; at most [`switch::SWITCH_MAX`] switches
//!   per session in [`switch::SWITCH_WINDOW`], then that worker stays paused with a notice. An
//!   event of a run the switch already ended is ignored.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::mcp::Agent;
use super::stream::LimitSignal;
use super::tools::{AgentEvent, AgentEventKind};
use super::worker::{SessionId, WorkerEnv};
use crate::ai::accounts::{self as acc, AccountLock};
use crate::ai::limits::{self, Zone};
use crate::ai::switch::{self, Skip, Skipped};
use crate::ai::{history, usage};

/// The tool workers run (accounts of other tools are never taken).
pub const TOOL: &str = "claude";
/// Ended runs remembered so a late event of one is ignored.
const RETIRED_MAX: usize = 256;
/// Ended runs whose account is remembered (a late limit event of one still finds it); live
/// runs are never forgotten (review_P2-14 #3).
const ENDED_RUNS_MAX: usize = 256;

/// One worker run as the switch sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    pub handle: String,
    /// The board feature of its row.
    pub board: String,
    pub task_id: String,
    pub agent: Agent,
    pub session: SessionId,
}

/// What the switch needs of the runtime's workers (`ToolEnv` in vr-ide).
pub trait Team {
    /// The runs still running.
    fn live(&self) -> Vec<Live>;
    /// Ends run `handle` (input closed, group stopped) and waits for it to have exited. True
    /// when it is not running any more (also when it had already ended); false: still alive.
    fn pause(&self, handle: &str) -> bool;
    /// Starts `worker`'s stored conversation again by its session id (`Start::Resume`: the
    /// resume prompt, never the brief) with `account_env` in the child's environment (see
    /// [`worker_env_on`]). Returns the new run's handle.
    fn resume(&self, worker: &Live, account_env: &[(OsString, OsString)])
    -> Result<String, String>;
}

/// `env` for a run on the account whose variables are `account_env`
/// ([`Spawn::env`]): an inherited variable pointing into vr-ide's account folders is removed
/// first (SEC-38, `history::stray_vars`: a run on claude's own config must not run on an
/// account nobody holds), then the account's `CLAUDE_CONFIG_DIR` replaces an inherited one;
/// nothing (the tool's own config) leaves the rest of vr-ide's environment as it is.
pub fn worker_env_on(env: &WorkerEnv, account_env: &[(OsString, OsString)]) -> WorkerEnv {
    let mut env = env.clone();
    let stray = history::stray_vars(&env.state_dir, env.base_env.iter().cloned());
    env.base_env.retain(|(k, _)| !stray.contains(k));
    if !account_env.is_empty() {
        env.base_env
            .retain(|(k, _)| !account_env.iter().any(|(a, _)| a == k));
        env.base_env.extend(account_env.iter().cloned());
    }
    env
}

/// Where the switch reads and checks accounts.
#[derive(Debug, Clone)]
pub struct Config {
    /// vr-ide's state dir (`accounts/`, the shared account state).
    pub state: PathBuf,
    /// claude's shared history folder (`ai::history::dirs`); `None`: no account (claude's own
    /// config included) is known to share it, so none is a target.
    pub shared_history: Option<PathBuf>,
}

/// The account a new worker starts on, from [`TeamAccounts::spawn_env`]; handed back to
/// [`TeamAccounts::started`] so the run is recorded on the account it was really built for,
/// even when the team's account changed in between (review_P2-14 #2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spawn {
    /// `None`: claude's own config.
    pub account: Option<String>,
    /// The account's history was the shared one when the run started (review_P2-14 #1).
    pub shared: bool,
    /// The variables of the account ([`worker_env_on`]).
    pub env: Vec<(OsString, OsString)>,
}

/// A worker left paused by a call: the runtime puts its row back (review_P2-14 #4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub board: String,
    pub task_id: String,
    /// Why it was not resumed (no account names from outside the account list).
    pub reason: String,
}

/// What one call did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Not a limit, or a run the switch already ended.
    Ignored,
    /// The workers on `from` were paused and `resumed` (task ids) run on `to` now; `kept` stay
    /// paused (their run did not end, their resume failed, their cap is met, or their history
    /// was not shared and cannot move).
    Switched {
        from: Option<String>,
        to: Option<String>,
        resumed: Vec<String>,
        kept: Vec<Kept>,
    },
    /// No account has room: the workers stay paused and scheduling stays paused until `until`
    /// (unix seconds); `known`: a reset an account reported, else a retry after
    /// [`limits::GUESSED_LIMIT`].
    /// `kept`: workers that cannot go along even then (as in `Switched`).
    Waiting {
        until: i64,
        known: bool,
        kept: Vec<Kept>,
    },
    /// A run whose account is not known reported a limit: only that run was paused (nothing
    /// is resolved to the team's current account).
    Paused { kept: Vec<Kept> },
}

/// A worker being moved, with the account its run was on.
#[derive(Debug, Clone)]
struct Moving {
    live: Live,
    account: Option<String>,
    /// That account's history was the shared one when the run started.
    shared: bool,
}

/// Workers paused for want of an account.
#[derive(Debug)]
struct Wait {
    until: i64,
    /// Each with its own account: a wait merged from events of several accounts keeps them all
    /// (review_P2-14 #5).
    workers: Vec<Moving>,
    from: Option<String>,
}

/// The account of one run started on this side.
#[derive(Debug, Clone)]
struct RunInfo {
    handle: String,
    account: Option<String>,
    shared: bool,
}

/// The team's accounts: which one new workers start on, the holds, the pause of scheduling.
pub struct TeamAccounts {
    cfg: Config,
    /// The account new workers start on (`None`: claude's own config).
    current: Option<String>,
    /// Its history is the shared one (checked when it became current).
    current_shared: bool,
    holds: BTreeMap<String, AccountLock>,
    /// The account of each run started on this side (oldest first; ended ones bounded).
    runs: VecDeque<RunInfo>,
    /// Runs the switch ended: their late events are ignored.
    retired: VecDeque<String>,
    paused: Arc<AtomicBool>,
    wait: Option<Wait>,
    /// Switches per session (unix seconds), for the cap.
    starts: HashMap<SessionId, Vec<i64>>,
    /// Accounts whose broken history link was already reported.
    warned: BTreeSet<String>,
    notices: Vec<String>,
}

impl TeamAccounts {
    /// The team starts on `current` (a name from `ai::accounts::for_tool`, held from now on, or
    /// `None` for claude's own config). Its history link is checked as a target's is
    /// (SEC-28): when it is not shared, workers still start there, but none of them is ever
    /// resumed on another account (its conversation would not be found there).
    pub fn new(cfg: Config, current: Option<String>) -> Result<TeamAccounts, String> {
        let mut t = TeamAccounts {
            cfg,
            current: None,
            current_shared: false,
            holds: BTreeMap::new(),
            runs: VecDeque::new(),
            retired: VecDeque::new(),
            paused: Arc::new(AtomicBool::new(false)),
            wait: None,
            starts: HashMap::new(),
            warned: BTreeSet::new(),
            notices: Vec::new(),
        };
        match current.as_deref() {
            Some(name) => {
                if !acc::for_tool(&t.cfg.state, TOOL).iter().any(|a| a == name) {
                    return Err(format!("{} is no {TOOL} account", acct_name(Some(name))));
                }
                // The link check before the hold: a migration needs the exclusive one.
                t.current_shared = match t.link(name) {
                    Ok(()) => true,
                    Err(Skip::NotShared) => false,
                    Err(_) => return Err(format!("{} is not ready", acct_name(Some(name)))),
                };
                acc::ready(Some(&t.cfg.state), TOOL, name)?;
                t.holds
                    .insert(name.to_owned(), acc::hold(&t.cfg.state, name)?);
            }
            None => t.current_shared = t.cfg.shared_history.is_some(),
        }
        if !t.current_shared {
            t.notices.push(format!(
                "AI team: the history of {} is not shared; its workers are not moved to another \
                 account on a limit",
                acct_name(current.as_deref())
            ));
        }
        t.current = current;
        Ok(t)
    }

    /// Scheduling must start no worker while this is set (a switch or a wait is under way).
    pub fn scheduling_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Uses `flag` as the pause flag from now on (its value set to this one's), so a consumer
    /// that set it before taking the lock keeps one flag across replacements.
    pub fn share_pause_flag(&mut self, flag: Arc<AtomicBool>) {
        flag.store(self.scheduling_paused(), Ordering::SeqCst);
        self.paused = flag;
    }

    /// Clears a pause the caller set before a call that turned out to need none (no switch
    /// and no wait under way).
    fn settle_pause(&self) {
        if self.wait.is_none() {
            self.paused.store(false, Ordering::SeqCst);
        }
    }

    /// The flag behind [`Self::scheduling_paused`], for a scheduler on another thread. A
    /// consumer may set it before it takes the lock for a limit event, so a spawn is refused
    /// rather than waiting for the switch; [`Self::handle_limit`] clears it when no switch or
    /// wait follows.
    pub fn pause_flag(&self) -> Arc<AtomicBool> {
        self.paused.clone()
    }

    /// The account new workers start on.
    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// The named accounts held now.
    pub fn held(&self) -> Vec<String> {
        self.holds.keys().cloned().collect()
    }

    /// When paused workers go on by themselves (unix seconds).
    pub fn waiting_until(&self) -> Option<i64> {
        self.wait.as_ref().map(|w| w.until)
    }

    /// The account a new worker starts on: the current one, its folder checked now. Hand the
    /// result to [`Self::started`] with the new run's handle.
    pub fn spawn_env(&self) -> Result<Spawn, String> {
        Ok(Spawn {
            env: acc::env(Some(&self.cfg.state), TOOL, self.current.as_deref())?,
            account: self.current.clone(),
            shared: self.current_shared,
        })
    }

    /// Worker run `handle` was started with `spawn` ([`Self::spawn_env`]): it runs on
    /// `spawn.account`, whatever the current account is now. An account whose hold was let go
    /// in between is held again.
    pub fn started(&mut self, handle: &str, spawn: &Spawn) {
        if let Some(name) = spawn.account.as_deref()
            && !self.holds.contains_key(name)
        {
            match acc::hold(&self.cfg.state, name) {
                Ok(lock) => {
                    self.holds.insert(name.to_owned(), lock);
                }
                Err(e) => self
                    .notices
                    .push(format!("AI team: {} not held ({e})", acct_name(Some(name)))),
            }
        }
        self.remember(handle, spawn.account.clone(), spawn.shared);
    }

    /// Notices for the user since the last call (account names as `claude@<name>`).
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    fn remember(&mut self, handle: &str, account: Option<String>, shared: bool) {
        self.runs.retain(|r| r.handle != handle);
        self.runs.push_back(RunInfo {
            handle: handle.to_owned(),
            account,
            shared,
        });
    }

    /// Forgets the oldest ended runs past [`ENDED_RUNS_MAX`]; a live run is never forgotten.
    fn prune(&mut self, live: &BTreeSet<String>) {
        let ended = self
            .runs
            .iter()
            .filter(|r| !live.contains(&r.handle))
            .count();
        let mut drop_n = ended.saturating_sub(ENDED_RUNS_MAX);
        self.runs.retain(|r| {
            if drop_n > 0 && !live.contains(&r.handle) {
                drop_n -= 1;
                false
            } else {
                true
            }
        });
    }

    fn retire(&mut self, handle: &str) {
        if !self.retired.iter().any(|h| h == handle) {
            self.retired.push_back(handle.to_owned());
        }
        while self.retired.len() > RETIRED_MAX {
            self.retired.pop_front();
        }
    }

    /// The run's account and whether it was shared; `None`: not a run started here.
    fn run_of(&self, handle: &str) -> Option<&RunInfo> {
        self.runs.iter().find(|r| r.handle == handle)
    }

    /// A worker reported a usage limit: its account is recorded limited, scheduling pauses,
    /// every worker on that account is paused and resumed on the next account with room, or
    /// they wait for the earliest known reset. `now`: unix seconds.
    pub fn handle_limit(&mut self, team: &dyn Team, ev: &AgentEvent, now: i64) -> Outcome {
        let AgentEventKind::Limit(sig) = &ev.kind else {
            self.settle_pause();
            return Outcome::Ignored;
        };
        if self.retired.iter().any(|h| *h == ev.handle) {
            self.settle_pause();
            return Outcome::Ignored;
        }
        let first = Live {
            handle: ev.handle.clone(),
            board: ev.board.clone(),
            task_id: ev.task_id.clone(),
            agent: ev.agent,
            session: ev.session.clone(),
        };
        self.retire(&ev.handle);
        let Some(run) = self.run_of(&ev.handle).cloned() else {
            // Account unknown: never resolved to the current one; that run alone stops.
            let reason = if team.pause(&ev.handle) {
                "its account is not known, so it is not moved"
            } else {
                "its account is not known and it did not stop"
            };
            self.notices.push(format!(
                "AI team: the worker of {} hit a limit; {reason}",
                ev.task_id
            ));
            self.settle_pause();
            return Outcome::Paused {
                kept: vec![kept(&first, reason)],
            };
        };
        // Paused first: a spawn reads the flag without the lock, so it never waits for a switch.
        self.paused.store(true, Ordering::SeqCst);
        let from = run.account.clone();
        let until = self.record(from.as_deref(), sig, now);
        let mut workers = vec![Moving {
            live: first,
            account: from.clone(),
            shared: run.shared,
        }];
        for w in team.live() {
            let Some(r) = self.run_of(&w.handle) else {
                continue;
            };
            if r.account == from && !workers.iter().any(|a| a.live.session == w.session) {
                let shared = r.shared;
                workers.push(Moving {
                    live: w,
                    account: from.clone(),
                    shared,
                });
            }
        }
        self.move_workers(team, workers, from, until, now, false)
    }

    /// Ends a wait once its reset (plus [`switch::RESET_MARGIN`]) has passed: the paused workers
    /// are resumed on the account with room, the limited ones included. Also forgets old ended
    /// runs. `None`: nothing to do.
    pub fn tick(&mut self, team: &dyn Team, now: i64) -> Option<Outcome> {
        let live: BTreeSet<String> = team.live().into_iter().map(|w| w.handle).collect();
        self.prune(&live);
        let margin = i64::try_from(switch::RESET_MARGIN.as_secs()).unwrap_or(0);
        if now < self.wait.as_ref()?.until.saturating_add(margin) {
            return None;
        }
        let w = self.wait.take()?;
        // The reset of `from` has passed: no "until" to log.
        Some(self.move_workers(team, w.workers, w.from, None, now, true))
    }

    /// Records the limit of `from` in the shared state (the reset when known, else a guess).
    /// Returns the reset when known.
    fn record(&mut self, from: Option<&str>, sig: &LimitSignal, now: i64) -> Option<i64> {
        let until = sig
            .resets_at
            .filter(|t| *t > now && *t <= now.saturating_add(limits::RESET_MAX));
        let Some(key) = limits::state_key(TOOL, from) else {
            return until;
        };
        let r = limits::update_state(&self.cfg.state, |m| {
            let e = m.entry(key).or_default();
            match until {
                Some(t) => limits::record_limit(e, t, sig.sticky),
                None => limits::record_guess(e, now + limits::GUESSED_LIMIT),
            }
        });
        if let Err(e) = r {
            self.notices.push(format!(
                "AI team: limit of {} not recorded ({e})",
                acct_name(from)
            ));
        }
        until
    }

    /// Pauses `workers` (on `from`) and resumes them on the account chosen, or makes them wait.
    /// `again`: a wait ended, so the workers' own accounts may have room now. `limited_until`:
    /// the reset of `from` when the limit just hit said it (for the run log).
    fn move_workers(
        &mut self,
        team: &dyn Team,
        workers: Vec<Moving>,
        from: Option<String>,
        limited_until: Option<i64>,
        now: i64,
        again: bool,
    ) -> Outcome {
        self.paused.store(true, Ordering::SeqCst);
        let mut workers = workers;
        let mut kept_out = Vec::new();
        // Workers waiting from an earlier event go along once an account has room.
        let waiting = self.wait.take();
        let mut own: Vec<Option<String>> = Vec::new();
        if again {
            for m in &workers {
                if !own.contains(&m.account) {
                    own.push(m.account.clone());
                }
            }
        }
        match self.choose(from.as_deref(), &own, now) {
            Ok((to, lock)) => {
                if let Some(w) = waiting {
                    for x in w.workers {
                        if !workers.iter().any(|a| a.live.session == x.live.session) {
                            workers.push(x);
                        }
                    }
                }
                // Every worker is paused before the first one is resumed (SEC-O10).
                let mut ended = Vec::new();
                for m in workers {
                    let stopped = team.pause(&m.live.handle);
                    self.retire(&m.live.handle);
                    if !stopped {
                        self.notices.push(format!(
                            "AI team: the worker of {} did not stop; it is not resumed",
                            m.live.task_id
                        ));
                        kept_out.push(kept(&m.live, "its run did not stop"));
                    } else if !m.shared && m.account != to {
                        // Its transcript is in that account's own folder: --resume elsewhere
                        // would not find it (review_P2-14 #1).
                        self.notices.push(format!(
                            "AI team: the worker of {} stays paused: the history of {} is not \
                             shared",
                            m.live.task_id,
                            acct_name(m.account.as_deref())
                        ));
                        kept_out.push(kept(&m.live, "its account's history is not shared"));
                    } else if !self.room(&m.live.session, now) {
                        self.notices.push(format!(
                            "AI team: the worker of {} switched accounts {} times in {} min; \
                             it stays paused",
                            m.live.task_id,
                            switch::SWITCH_MAX,
                            switch::SWITCH_WINDOW.as_secs() / 60
                        ));
                        kept_out.push(kept(&m.live, "it switched accounts too often"));
                    } else {
                        ended.push(m);
                    }
                }
                if let (Some(name), Some(lock)) = (to.clone(), lock) {
                    self.holds.entry(name).or_insert(lock);
                }
                let env = match acc::env(Some(&self.cfg.state), TOOL, to.as_deref()) {
                    Ok(env) => env,
                    Err(e) => {
                        // Checked when it was taken; changed since: nobody is resumed there.
                        self.notices.push(format!("AI team: {e}"));
                        self.release(team);
                        return self.wait_for(Vec::new(), ended, kept_out, from, now);
                    }
                };
                let to_shared = to.is_none() || self.cfg.shared_history.is_some();
                let mut resumed = Vec::new();
                for m in ended {
                    match team.resume(&m.live, &env) {
                        Ok(handle) => {
                            self.remember(&handle, to.clone(), to_shared);
                            self.starts
                                .entry(m.live.session.clone())
                                .or_default()
                                .push(now);
                            resumed.push(m.live.task_id.clone());
                        }
                        Err(e) => {
                            self.notices.push(format!(
                                "AI team: the worker of {} was not resumed on {}: {e}",
                                m.live.task_id,
                                acct_name(to.as_deref())
                            ));
                            kept_out.push(kept(&m.live, "its resume failed"));
                        }
                    }
                }
                self.current_shared = to_shared;
                self.current = to.clone();
                if !resumed.is_empty() && from != to {
                    // R1: the team's switch goes into vr-ide's run log, for the run report.
                    let ev = crate::ai::run_log::Event::Switch {
                        at: now,
                        tool: TOOL.to_string(),
                        from: from.clone(),
                        to: to.clone(),
                        reason: crate::ai::run_log::Reason::Limit,
                        team: true,
                        // This thread has no window: away mode as vr-ide's state file holds it.
                        away: matches!(
                            crate::ai::away::state_of(
                                &self.cfg.state.join(crate::ai::away::STATE_FILE)
                            ),
                            crate::ai::away::StateRead::Read(true, _)
                        ),
                        limited_until,
                        from_five_hour: None,
                        from_seven_day: None,
                    };
                    if let Err(e) = crate::ai::run_log::append(&self.cfg.state, &ev) {
                        self.notices
                            .push(format!("AI team: the switch was not logged ({e})"));
                    }
                }
                self.release(team);
                self.paused.store(false, Ordering::SeqCst);
                self.notices.push(format!(
                    "AI team: {} worker(s) resumed on {} ({} was limited)",
                    resumed.len(),
                    acct_name(to.as_deref()),
                    acct_name(from.as_deref())
                ));
                Outcome::Switched {
                    from,
                    to,
                    resumed,
                    kept: kept_out,
                }
            }
            Err(skipped) => {
                let mut all = waiting.map(|w| w.workers).unwrap_or_default();
                for m in workers {
                    if !team.pause(&m.live.handle) {
                        self.notices.push(format!(
                            "AI team: the worker of {} did not stop",
                            m.live.task_id
                        ));
                    }
                    self.retire(&m.live.handle);
                    if !all.iter().any(|a| a.live.session == m.live.session) {
                        all.push(m);
                    }
                }
                self.wait_for(skipped, all, Vec::new(), from, now)
            }
        }
    }

    /// The workers wait (scheduling stays paused) until the earliest known reset, or retry after
    /// [`limits::GUESSED_LIMIT`] when no reset is known.
    fn wait_for(
        &mut self,
        skipped: Vec<Skipped>,
        workers: Vec<Moving>,
        kept: Vec<Kept>,
        from: Option<String>,
        now: i64,
    ) -> Outcome {
        self.paused.store(true, Ordering::SeqCst);
        let state = limits::load_state(&self.cfg.state);
        let mut with_own = skipped.clone();
        // Every account a waiting worker came from (a merged wait keeps each one).
        let mut own: Vec<Option<String>> = vec![from.clone()];
        for m in &workers {
            if !own.contains(&m.account) {
                own.push(m.account.clone());
            }
        }
        for a in own {
            if let Err(why) = switch::usable(&state, TOOL, a.as_deref(), now) {
                with_own.push((a, why));
            }
        }
        let (until, known) = match switch::earliest_reset(&with_own, now) {
            Some((t, _)) => (t, true),
            None => (now + limits::GUESSED_LIMIT, false),
        };
        let margin = i64::try_from(switch::RESET_MARGIN.as_secs()).unwrap_or(0);
        let when = usage::reset_clock(until.saturating_add(margin), now, Zone::local());
        let reasons: Vec<String> = skipped
            .iter()
            .map(|(a, why)| format!("{}: {}", acct_name(a.as_deref()), why.text(now)))
            .collect();
        self.notices.push(if known {
            format!("AI team: every {TOOL} account is limited; the workers go on at {when}")
        } else if reasons.is_empty() {
            format!("AI team: no other {TOOL} account to switch to; trying again at {when}")
        } else {
            format!(
                "AI team: no {TOOL} account can be used now ({}); trying again at {when}",
                reasons.join("; ")
            )
        });
        self.wait = Some(Wait {
            until,
            workers,
            from,
        });
        Outcome::Waiting { until, known, kept }
    }

    /// Another switch of `session` stays within the cap.
    fn room(&mut self, session: &SessionId, now: i64) -> bool {
        let window = i64::try_from(switch::SWITCH_WINDOW.as_secs()).unwrap_or(i64::MAX);
        let times = self.starts.entry(session.clone()).or_default();
        times.retain(|t| now.saturating_sub(*t) < window);
        times.len() < switch::SWITCH_MAX
    }

    /// The account the workers of `from` go to, with a new hold when it was not held yet:
    /// `own` first (the workers' own accounts, after their wait ended), then the team's current
    /// account when the limited one is an older one, else the next named one in order. Each
    /// passes the shared state, then [`Self::take`]. Err: every one passed over, with why.
    fn choose(
        &mut self,
        from: Option<&str>,
        own: &[Option<String>],
        now: i64,
    ) -> Result<(Option<String>, Option<AccountLock>), Vec<Skipped>> {
        let state = limits::load_state(&self.cfg.state);
        let all = acc::for_tool(&self.cfg.state, TOOL);
        let from = from.map(str::to_owned);
        let mut order: Vec<Option<String>> = Vec::new();
        let mut skipped = Vec::new();
        let mut tried = vec![from.clone()];
        let mut consider =
            |cand: Option<String>| match switch::usable(&state, TOOL, cand.as_deref(), now) {
                Ok(()) => order.push(cand),
                Err(why) => skipped.push((cand, why)),
            };
        for a in own {
            if !tried.contains(a) {
                tried.push(a.clone());
            }
            consider(a.clone());
        }
        if !tried.contains(&self.current) {
            tried.push(self.current.clone());
            consider(self.current.clone());
        }
        let (ok, sk) = switch::candidates(from.as_deref(), &all, &state, TOOL, now, &tried);
        order.extend(ok);
        skipped.extend(sk);
        for cand in order {
            // A name the account list no longer has is never taken.
            if cand.as_deref().is_some_and(|n| !all.iter().any(|a| a == n)) {
                continue;
            }
            match self.take(cand.as_deref()) {
                Ok(lock) => return Ok((cand, lock)),
                Err(why) => skipped.push((cand, why)),
            }
        }
        Err(skipped)
    }

    /// The account's history entry is the link to the shared history (SEC-28), made so when it
    /// can be; its folder exists.
    fn link(&mut self, name: &str) -> Result<(), Skip> {
        let shared = self.cfg.shared_history.clone().ok_or(Skip::NotShared)?;
        let dir = acc::path_of(&self.cfg.state, name).map_err(|_| Skip::NotReady)?;
        // place: local-state — an account folder under vr-ide's own state dir.
        if dir.symlink_metadata().is_err() {
            return Err(Skip::NotReady);
        }
        if let history::Shared::NotShared(why) = history::ensure(&dir, TOOL, &shared) {
            if self.warned.insert(name.to_owned()) {
                self.notices.push(format!(
                    "AI team: {}: history not shared ({why})",
                    acct_name(Some(name))
                ));
            }
            return Err(Skip::NotShared);
        }
        Ok(())
    }

    /// The checks every target passes before any worker is touched (switch.rs SEC-28): its
    /// history entry is the link to the shared history, its hold is taken (once: an account
    /// already held is not held again), its folder passes the account checks. claude's own
    /// config needs no hold, but only takes a conversation along when the shared history is
    /// its own one (a known shared folder).
    fn take(&mut self, account: Option<&str>) -> Result<Option<AccountLock>, Skip> {
        let Some(name) = account else {
            return match self.cfg.shared_history {
                Some(_) => Ok(None),
                None => Err(Skip::NotShared),
            };
        };
        self.link(name)?;
        let lock = if self.holds.contains_key(name) {
            None
        } else {
            Some(acc::hold(&self.cfg.state, name).map_err(|_| Skip::Busy)?)
        };
        acc::ready(Some(&self.cfg.state), TOOL, name).map_err(|_| Skip::NotReady)?;
        Ok(lock)
    }

    /// Drops the hold of every account neither current nor used by a live run started here.
    fn release(&mut self, team: &dyn Team) {
        let live: BTreeSet<String> = team.live().into_iter().map(|w| w.handle).collect();
        let mut used: BTreeSet<String> = self.current.iter().cloned().collect();
        for r in &self.runs {
            if let Some(a) = &r.account
                && live.contains(&r.handle)
            {
                used.insert(a.clone());
            }
        }
        self.holds.retain(|name, _| used.contains(name));
        self.prune(&live);
    }
}

fn kept(w: &Live, reason: &str) -> Kept {
    Kept {
        board: w.board.clone(),
        task_id: w.task_id.clone(),
        reason: reason.to_owned(),
    }
}

/// `claude` or `claude@<name>`, as every other notice names accounts.
fn acct_name(account: Option<&str>) -> String {
    usage::account_name(TOOL, account)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use crate::orch::mcp::{Role, Token};
    use crate::orch::stream::{self, LimitSource, Signal};
    use crate::orch::watchdog::Watchdog;
    use crate::orch::worker::{
        CrateName, Limits, Model, RESUME_PROMPT, Sessions, Start, Worker, WorkerSpec, user_message,
    };

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    struct Fx {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        state: PathBuf,
        shared: PathBuf,
    }

    fn private_dir(p: &Path) {
        fs::create_dir_all(p).unwrap();
        fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// A state dir with claude accounts `names`, each known to work (a report came from it).
    fn fx(names: &[&str]) -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let state = root.join("state");
        private_dir(&state);
        let shared = root.join("home/.claude/projects");
        private_dir(&root.join("home"));
        private_dir(&root.join("home/.claude"));
        private_dir(&shared);
        for n in names {
            acc::create(&state, TOOL, n).unwrap();
        }
        limits::update_state(&state, |m| {
            for n in names {
                m.entry(format!("claude/{n}")).or_default().works = true;
            }
        })
        .unwrap();
        Fx {
            _tmp: tmp,
            root,
            state,
            shared,
        }
    }

    impl Fx {
        fn cfg(&self) -> Config {
            Config {
                state: self.state.clone(),
                shared_history: Some(self.shared.clone()),
            }
        }

        fn limit(&self, name: &str, until: i64) {
            limits::update_state(&self.state, |m| {
                let e = m.entry(format!("claude/{name}")).or_default();
                e.limited_until = Some(until);
                e.guessed = false;
            })
            .unwrap();
        }

        fn limited_until(&self, name: &str) -> Option<i64> {
            limits::load_state(&self.state)
                .get(&format!("claude/{name}"))
                .and_then(|e| e.limited_until)
        }

        /// Nobody holds the account: a removal could take it now. Retried for a while: a child
        /// another test thread forks keeps a copy of a just-dropped hold's fd until its exec.
        fn free(&self, name: &str) -> bool {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if acc::hold_exclusive(&self.state, name).is_ok() {
                    return true;
                }
                if Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        /// Someone holds the account (an exclusive hold is refused now).
        fn held(&self, name: &str) -> bool {
            acc::hold_exclusive(&self.state, name).is_err()
        }
    }

    fn worker(task: &str, handle: &str) -> Live {
        Live {
            handle: handle.into(),
            board: "p2".into(),
            task_id: task.into(),
            agent: Agent::Developer,
            session: SessionId::generate().unwrap(),
        }
    }

    /// Records run `handle` as started on the team's current account.
    fn start(a: &mut TeamAccounts, handle: &str) {
        let sp = a.spawn_env().unwrap();
        a.started(handle, &sp);
    }

    fn ids(k: &[Kept]) -> Vec<String> {
        k.iter().map(|k| k.task_id.clone()).collect()
    }

    fn limit_event(w: &Live, resets_at: Option<i64>) -> AgentEvent {
        AgentEvent {
            handle: w.handle.clone(),
            board: "p2".into(),
            task_id: w.task_id.clone(),
            agent: w.agent,
            session: w.session.clone(),
            kind: AgentEventKind::Limit(LimitSignal {
                source: LimitSource::RateLimitEvent,
                resets_at,
                sticky: false,
                kind: Some("five_hour".into()),
            }),
        }
    }

    /// The account a run was given, by its `CLAUDE_CONFIG_DIR` (`default`: none).
    fn account_in(env: &[(OsString, OsString)]) -> String {
        env.iter()
            .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
            .map(|(_, v)| {
                Path::new(v)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|| "default".into())
    }

    /// Workers as a list; logs every pause and resume with whether scheduling was paused then.
    struct FakeTeam {
        live: Mutex<Vec<Live>>,
        log: Mutex<Vec<String>>,
        /// Handles whose run does not stop.
        stuck: Mutex<Vec<String>>,
        next: Mutex<u32>,
        flag: Arc<AtomicBool>,
        /// Runs at every pause (after the target was chosen).
        on_pause: Mutex<Option<Box<dyn Fn() + Send>>>,
    }

    impl FakeTeam {
        fn new(acc: &TeamAccounts, live: Vec<Live>) -> FakeTeam {
            FakeTeam {
                live: Mutex::new(live),
                log: Mutex::new(Vec::new()),
                stuck: Mutex::new(Vec::new()),
                next: Mutex::new(100),
                flag: acc.pause_flag(),
                on_pause: Mutex::new(None),
            }
        }

        fn sched(&self) -> &'static str {
            if self.flag.load(Ordering::SeqCst) {
                "paused"
            } else {
                "RUNNING"
            }
        }

        fn log(&self) -> Vec<String> {
            lock(&self.log).clone()
        }

        fn handle_of(&self, task: &str) -> Live {
            lock(&self.live)
                .iter()
                .find(|w| w.task_id == task)
                .cloned()
                .unwrap()
        }
    }

    impl Team for FakeTeam {
        fn live(&self) -> Vec<Live> {
            lock(&self.live).clone()
        }
        fn pause(&self, handle: &str) -> bool {
            let task = lock(&self.live)
                .iter()
                .find(|w| w.handle == handle)
                .map_or_else(|| "(ended)".to_string(), |w| w.task_id.clone());
            lock(&self.log).push(format!("pause {task} sched={}", self.sched()));
            if let Some(f) = lock(&self.on_pause).as_ref() {
                f();
            }
            if lock(&self.stuck).iter().any(|h| h == handle) {
                return false;
            }
            lock(&self.live).retain(|w| w.handle != handle);
            true
        }
        fn resume(&self, w: &Live, env: &[(OsString, OsString)]) -> Result<String, String> {
            lock(&self.log).push(format!(
                "resume {} on {} sched={}",
                w.task_id,
                account_in(env),
                self.sched()
            ));
            let mut n = lock(&self.next);
            *n += 1;
            let handle = format!("agent-{n}");
            lock(&self.live).push(Live {
                handle: handle.clone(),
                ..w.clone()
            });
            Ok(handle)
        }
    }

    /// AC-O7: a limit on one worker pauses scheduling, pauses every worker on that account
    /// before the first resume, resumes each by its session on the next account, then lets
    /// scheduling go on. Each account is held once: the old hold goes, a worker of an older
    /// account joins the held one without a second hold.
    #[test]
    fn a_limit_pauses_scheduling_and_resumes_every_worker_on_the_next_account() {
        let f = fx(&["a", "b", "c"]);
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        assert_eq!(accts.held(), ["a"]);
        assert_eq!(account_in(&accts.spawn_env().unwrap().env), "a");
        let (t1, t2, t4) = (
            worker("T1", "agent-1"),
            worker("T2", "agent-2"),
            worker("T4", "agent-4"),
        );
        for w in [&t1, &t2, &t4] {
            start(&mut accts, &w.handle);
        }
        // T4 already ended on its own (its limit event comes later).
        let team = FakeTeam::new(&accts, vec![t1.clone(), t2.clone()]);
        let out = accts.handle_limit(&team, &limit_event(&t1, Some(now + 900)), now);
        assert_eq!(
            out,
            Outcome::Switched {
                from: Some("a".into()),
                to: Some("b".into()),
                resumed: vec!["T1".into(), "T2".into()],
                kept: vec![],
            }
        );
        assert_eq!(
            team.log(),
            [
                "pause T1 sched=paused",
                "pause T2 sched=paused",
                "resume T1 on b sched=paused",
                "resume T2 on b sched=paused",
            ]
        );
        assert!(!accts.scheduling_paused());
        assert_eq!(f.limited_until("a"), Some(now + 900));
        assert_eq!(accts.current(), Some("b"));
        assert_eq!(account_in(&accts.spawn_env().unwrap().env), "b");
        assert_eq!(accts.held(), ["b"]);
        assert!(f.free("a"), "the hold of the account left is dropped");
        assert!(f.held("b"));
        // The resumed runs keep their sessions.
        let sessions: Vec<SessionId> = team.live().into_iter().map(|w| w.session).collect();
        assert_eq!(sessions, [t1.session.clone(), t2.session.clone()]);
        // T2's old run reports the same limit late: ignored, nothing moves.
        assert_eq!(
            accts.handle_limit(&team, &limit_event(&t2, Some(now + 900)), now),
            Outcome::Ignored
        );
        assert_eq!(team.log().len(), 4);
        // T4's late event from account a: it joins b, which is already held (no second hold).
        let out = accts.handle_limit(&team, &limit_event(&t4, Some(now + 900)), now);
        assert!(
            matches!(&out, Outcome::Switched { from: Some(a), to: Some(b), resumed, .. }
                if a == "a" && b == "b" && resumed == &["T4".to_string()]),
            "{out:?}"
        );
        assert_eq!(accts.held(), ["b"]);
        assert_eq!(
            team.log()[4..],
            ["pause (ended) sched=paused", "resume T4 on b sched=paused"]
        );
        // A limit on b moves every worker of b on to c.
        let new_t1 = team.handle_of("T1");
        let out = accts.handle_limit(&team, &limit_event(&new_t1, Some(now + 1200)), now);
        assert!(
            matches!(&out, Outcome::Switched { to: Some(c), resumed, .. }
                if c == "c" && resumed.len() == 3),
            "{out:?}"
        );
        assert_eq!(accts.held(), ["c"]);
        assert!(f.free("a") && f.free("b") && f.held("c"));
        let notes = accts.take_notices();
        assert!(
            notes.iter().any(|n| n.contains("resumed on claude@c")),
            "{notes:?}"
        );
    }

    /// R1 (review minor): the team's move after a limit goes into vr-ide's run log with the
    /// reset the limit gave and whether away mode was on; without a reset, none is logged.
    #[test]
    fn a_team_switch_is_logged_with_its_reset_and_away_mode() {
        use crate::ai::away;
        use crate::ai::run_log::{self, Event, Reason};
        let f = fx(&["a", "b", "c"]);
        let now = usage::now_secs();
        let away_file = f.state.join(away::STATE_FILE);
        away::write_state(&away_file, true, 0).unwrap();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let t1 = worker("T1", "agent-1");
        start(&mut accts, &t1.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone()]);
        let out = accts.handle_limit(&team, &limit_event(&t1, Some(now + 900)), now);
        assert!(matches!(out, Outcome::Switched { .. }), "{out:?}");

        away::write_state(&away_file, false, 0).unwrap();
        let moved = team.handle_of("T1");
        let out = accts.handle_limit(&team, &limit_event(&moved, None), now + 60);
        assert!(matches!(out, Outcome::Switched { .. }), "{out:?}");

        let switch = |at, from: &str, to: &str, away, until| Event::Switch {
            at,
            tool: TOOL.into(),
            from: Some(from.into()),
            to: Some(to.into()),
            reason: Reason::Limit,
            team: true,
            away,
            limited_until: until,
            from_five_hour: None,
            from_seven_day: None,
        };
        assert_eq!(
            run_log::read(&f.state).unwrap().events,
            [
                switch(now, "a", "b", true, Some(now + 900)),
                switch(now + 60, "b", "c", false, None),
            ]
        );
    }

    /// SEC-O10 / SEC-28: an account whose history entry links elsewhere is refused before any
    /// worker is touched, and never held; with no other account the workers wait.
    #[test]
    fn a_broken_history_link_refuses_the_account() {
        let f = fx(&["a", "b"]);
        let elsewhere = f.root.join("elsewhere");
        private_dir(&elsewhere);
        std::os::unix::fs::symlink(&elsewhere, f.state.join("accounts/b/projects")).unwrap();
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let t1 = worker("T1", "agent-1");
        start(&mut accts, &t1.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone()]);
        let out = accts.handle_limit(&team, &limit_event(&t1, None), now);
        assert!(
            matches!(out, Outcome::Waiting { known: false, until, .. } if until == now + limits::GUESSED_LIMIT),
            "{out:?}"
        );
        assert_eq!(team.log(), ["pause T1 sched=paused"], "never resumed on b");
        assert!(accts.scheduling_paused());
        assert!(f.free("b"), "b was never held");
        assert_eq!(accts.held(), ["a"]);
        // The link is left as it was.
        assert_eq!(
            fs::read_link(f.state.join("accounts/b/projects")).unwrap(),
            elsewhere
        );
        let notes = accts.take_notices();
        assert!(
            notes
                .iter()
                .any(|n| n.contains("claude@b: history not shared")),
            "{notes:?}"
        );
        // Without a shared history folder no named account is a target either.
        let g = fx(&["a", "b"]);
        let mut accts = TeamAccounts::new(
            Config {
                shared_history: None,
                ..g.cfg()
            },
            Some("a".into()),
        )
        .unwrap();
        start(&mut accts, &t1.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone()]);
        let out = accts.handle_limit(&team, &limit_event(&t1, None), now);
        assert!(matches!(out, Outcome::Waiting { .. }), "{out:?}");
        assert!(g.free("b"));
    }

    /// USER-7 / D90: every account limited: the workers stay paused with scheduling, and go on
    /// at the earliest known reset (plus the margin) on the account it belongs to.
    #[test]
    fn every_account_limited_waits_for_the_earliest_reset() {
        let f = fx(&["a", "b", "c"]);
        let now = usage::now_secs();
        f.limit("b", now + 600);
        f.limit("c", now + 300);
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let (t1, t2) = (worker("T1", "agent-1"), worker("T2", "agent-2"));
        start(&mut accts, &t1.handle);
        start(&mut accts, &t2.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone(), t2.clone()]);
        let out = accts.handle_limit(&team, &limit_event(&t2, Some(now + 900)), now);
        assert_eq!(
            out,
            Outcome::Waiting {
                until: now + 300,
                known: true,
                kept: vec![],
            }
        );
        assert_eq!(
            team.log(),
            ["pause T2 sched=paused", "pause T1 sched=paused"]
        );
        assert!(accts.scheduling_paused());
        assert_eq!(accts.waiting_until(), Some(now + 300));
        let notes = accts.take_notices();
        assert!(
            notes
                .iter()
                .any(|n| n.contains("every claude account is limited")),
            "{notes:?}"
        );
        // Not before the reset and its margin.
        assert_eq!(accts.tick(&team, now + 300), None);
        assert!(accts.scheduling_paused());
        let margin = switch::RESET_MARGIN.as_secs() as i64;
        let later = now + 300 + margin;
        // The state forgets c's limit once it has passed (as a later read would).
        f.limit("c", now + 1);
        let out = accts.tick(&team, later).expect("the wait ended");
        assert_eq!(
            out,
            Outcome::Switched {
                from: Some("a".into()),
                to: Some("c".into()),
                resumed: vec!["T2".into(), "T1".into()],
                kept: vec![],
            }
        );
        assert_eq!(
            team.log()[4..],
            ["resume T2 on c sched=paused", "resume T1 on c sched=paused"]
        );
        assert!(!accts.scheduling_paused());
        assert_eq!(accts.held(), ["c"]);
        assert!(f.free("a"));
    }

    /// A worker whose run does not end is never resumed (two runs would share one transcript);
    /// the others go on.
    #[test]
    fn a_worker_that_does_not_stop_is_never_resumed() {
        let f = fx(&["a", "b"]);
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let (t1, t2) = (worker("T1", "agent-1"), worker("T2", "agent-2"));
        start(&mut accts, &t1.handle);
        start(&mut accts, &t2.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone(), t2.clone()]);
        lock(&team.stuck).push(t2.handle.clone());
        let out = accts.handle_limit(&team, &limit_event(&t1, None), now);
        assert_eq!(
            out,
            Outcome::Switched {
                from: Some("a".into()),
                to: Some("b".into()),
                resumed: vec!["T1".into()],
                kept: vec![Kept {
                    board: "p2".into(),
                    task_id: "T2".into(),
                    reason: "its run did not stop".into(),
                }],
            }
        );
        assert!(!team.log().iter().any(|l| l.starts_with("resume T2")));
        // T2 still runs on a: a stays held while that run lives.
        assert_eq!(accts.held(), ["a", "b"]);
        let notes = accts.take_notices();
        assert!(
            notes.iter().any(|n| n.contains("T2 did not stop")),
            "{notes:?}"
        );
    }

    /// SEC-29: a session switching again and again stays paused after the cap.
    #[test]
    fn a_session_switching_in_a_loop_stops_at_the_cap() {
        let names: Vec<String> = (0..6).map(|i| format!("n{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let f = fx(&refs);
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("n0".into())).unwrap();
        let t1 = worker("T1", "agent-1");
        start(&mut accts, &t1.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone()]);
        for i in 0..switch::SWITCH_MAX {
            let w = team.handle_of("T1");
            let out = accts.handle_limit(&team, &limit_event(&w, None), now);
            assert!(
                matches!(&out, Outcome::Switched { resumed, .. } if resumed.len() == 1),
                "{i}: {out:?}"
            );
        }
        let w = team.handle_of("T1");
        let out = accts.handle_limit(&team, &limit_event(&w, None), now);
        assert!(
            matches!(&out, Outcome::Switched { resumed, kept, .. } if resumed.is_empty() && ids(kept) == ["T1"]),
            "{out:?}"
        );
        assert!(team.live().is_empty());
    }

    /// review_P2-14 #1: the team's account has a private history folder: its workers are
    /// paused on a limit but never resumed on another account (`--resume` would not find the
    /// conversation there); claude's own config is no target while no shared folder is known.
    #[test]
    fn a_worker_on_an_unshared_account_is_never_resumed_elsewhere() {
        let f = fx(&["a", "b"]);
        let elsewhere = f.root.join("elsewhere");
        private_dir(&elsewhere);
        std::os::unix::fs::symlink(&elsewhere, f.state.join("accounts/a/projects")).unwrap();
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let notes = accts.take_notices();
        assert!(
            notes
                .iter()
                .any(|n| n.contains("claude@a: history not shared"))
                && notes
                    .iter()
                    .any(|n| n.contains("not moved to another account")),
            "{notes:?}"
        );
        assert!(!accts.spawn_env().unwrap().shared);
        let t1 = worker("T1", "agent-1");
        start(&mut accts, &t1.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone()]);
        let out = accts.handle_limit(&team, &limit_event(&t1, None), now);
        assert_eq!(
            out,
            Outcome::Switched {
                from: Some("a".into()),
                to: Some("b".into()),
                resumed: vec![],
                kept: vec![Kept {
                    board: "p2".into(),
                    task_id: "T1".into(),
                    reason: "its account's history is not shared".into(),
                }],
            }
        );
        assert_eq!(team.log(), ["pause T1 sched=paused"]);
        // New workers start on b, whose history is shared.
        assert!(accts.spawn_env().unwrap().shared);
        assert_eq!(accts.held(), ["b"]);

        // No shared folder known: claude's own config is no target either.
        let g = fx(&["a"]);
        let cfg = Config {
            shared_history: None,
            ..g.cfg()
        };
        let mut accts = TeamAccounts::new(cfg, None).unwrap();
        assert!(!accts.spawn_env().unwrap().shared);
        start(&mut accts, &t1.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone()]);
        // claude's own config limited: a (no shared folder) and nothing else can take it.
        let out = accts.handle_limit(&team, &limit_event(&t1, None), now);
        assert!(matches!(out, Outcome::Waiting { .. }), "{out:?}");
        assert_eq!(team.log(), ["pause T1 sched=paused"]);
        assert!(g.free("a"));
        assert!(matches!(accts.take(None), Err(Skip::NotShared)));
        assert!(matches!(accts.take(Some("a")), Err(Skip::NotShared)));
    }

    /// review_P2-14 #2: a worker built for account a while a switch moved the team to b is
    /// recorded on a (held again while it runs), and its own limit is a's, not b's.
    #[test]
    fn a_run_started_across_a_switch_keeps_the_account_it_was_built_for() {
        let f = fx(&["a", "b", "c"]);
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let t1 = worker("T1", "agent-1");
        start(&mut accts, &t1.handle);
        // The scheduler builds T9's environment on a ...
        let sp = accts.spawn_env().unwrap();
        assert_eq!(account_in(&sp.env), "a");
        // ... a limit moves the team to b before T9 is recorded ...
        let team = FakeTeam::new(&accts, vec![t1.clone()]);
        let out = accts.handle_limit(&team, &limit_event(&t1, Some(now + 900)), now);
        assert!(
            matches!(&out, Outcome::Switched { to: Some(b), .. } if b == "b"),
            "{out:?}"
        );
        assert_eq!(accts.held(), ["b"]);
        // ... and T9 really runs on a: recorded there, a held again while it lives.
        let t9 = worker("T9", "agent-9");
        lock(&team.live).push(t9.clone());
        accts.started(&t9.handle, &sp);
        assert_eq!(accts.held(), ["a", "b"]);
        assert!(f.held("a"));
        // Its limit is a's: b is not recorded limited, T9 joins b, a is let go.
        let out = accts.handle_limit(&team, &limit_event(&t9, Some(now + 900)), now);
        assert!(
            matches!(&out, Outcome::Switched { from: Some(a), to: Some(b), resumed, .. }
                if a == "a" && b == "b" && resumed == &["T9".to_string()]),
            "{out:?}"
        );
        assert_eq!(f.limited_until("b"), None);
        assert_eq!(accts.held(), ["b"]);
        assert!(f.free("a"));
    }

    /// review_P2-14 #3: a long-lived run is never forgotten by newer starts, and a run that
    /// was never recorded is paused alone, never resolved to the team's current account.
    #[test]
    fn an_unknown_run_is_paused_alone_and_a_long_lived_run_is_never_forgotten() {
        let f = fx(&["a", "b"]);
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let t1 = worker("T1", "agent-1");
        start(&mut accts, &t1.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone()]);
        for i in 0..(ENDED_RUNS_MAX + 50) {
            start(&mut accts, &format!("old-{i}"));
        }
        assert_eq!(accts.tick(&team, now), None);
        assert_eq!(accts.runs.len(), ENDED_RUNS_MAX + 1);
        assert!(
            accts.run_of(&t1.handle).is_some(),
            "the live run stays known"
        );
        // A run never recorded reports a limit: only it stops; nothing is recorded or moved.
        let stray = worker("T7", "agent-7");
        lock(&team.live).push(stray.clone());
        let out = accts.handle_limit(&team, &limit_event(&stray, Some(now + 900)), now);
        assert_eq!(
            out,
            Outcome::Paused {
                kept: vec![Kept {
                    board: "p2".into(),
                    task_id: "T7".into(),
                    reason: "its account is not known, so it is not moved".into(),
                }],
            }
        );
        assert_eq!(team.log(), ["pause T7 sched=RUNNING"]);
        assert!(!accts.scheduling_paused());
        assert_eq!(f.limited_until("a"), None);
        assert_eq!(accts.current(), Some("a"));
        // T1 (live, started long before) is still found on a.
        let out = accts.handle_limit(&team, &limit_event(&t1, Some(now + 900)), now);
        assert!(
            matches!(&out, Outcome::Switched { from: Some(a), resumed, .. }
                if a == "a" && resumed == &["T1".to_string()]),
            "{out:?}"
        );
    }

    /// review_P2-14 #5: a wait merged from limits of two accounts keeps both workers' accounts;
    /// when it ends, either one may take them.
    #[test]
    fn a_merged_wait_keeps_every_account_it_came_from() {
        let f = fx(&["a", "b"]);
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let (t1, t2) = (worker("T1", "agent-1"), worker("T2", "agent-2"));
        start(&mut accts, &t1.handle);
        // T2 runs on b (started there across an earlier switch).
        let on_b = Spawn {
            account: Some("b".into()),
            shared: true,
            env: Vec::new(),
        };
        accts.started(&t2.handle, &on_b);
        f.limit("b", now + 600);
        let team = FakeTeam::new(&accts, vec![t1.clone(), t2.clone()]);
        let out = accts.handle_limit(&team, &limit_event(&t1, Some(now + 300)), now);
        assert_eq!(
            out,
            Outcome::Waiting {
                until: now + 300,
                known: true,
                kept: vec![],
            }
        );
        let out = accts.handle_limit(&team, &limit_event(&t2, Some(now + 600)), now);
        assert_eq!(
            out,
            Outcome::Waiting {
                until: now + 300,
                known: true,
                kept: vec![],
            },
            "a's reset still comes first"
        );
        let froms: Vec<Option<String>> = accts
            .wait
            .as_ref()
            .unwrap()
            .workers
            .iter()
            .map(|m| m.account.clone())
            .collect();
        assert_eq!(froms, [Some("a".to_string()), Some("b".to_string())]);
        // Both limits have passed: one of the accounts they came from takes both.
        f.limit("b", now + 1);
        let margin = switch::RESET_MARGIN.as_secs() as i64;
        let out = accts
            .tick(&team, now + 300 + margin)
            .expect("the wait ended");
        assert!(
            matches!(&out, Outcome::Switched { to: Some(to), resumed, kept, .. }
                if (to == "a" || to == "b") && resumed.len() == 2 && kept.is_empty()),
            "{out:?}"
        );
    }

    #[test]
    fn worker_env_on_replaces_only_the_account_variable() {
        let base: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin"),
            ("CLAUDE_CONFIG_DIR", "/home/me/.claude-inherited"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let env = test_env(base.clone(), PathBuf::from("/x"));
        let on = worker_env_on(
            &env,
            &[("CLAUDE_CONFIG_DIR".into(), "/s/accounts/b".into())],
        );
        assert_eq!(account_in(&on.base_env), "b");
        assert_eq!(on.base_env.len(), 2);
        assert_eq!(worker_env_on(&env, &[]).base_env, base);
    }

    /// review_P2-14b N1 (SEC-38): vr-ide started from one of its own account sessions inherits
    /// `CLAUDE_CONFIG_DIR=<state>/accounts/<name>`; a worker on claude's own config (a new run
    /// or a resume, both built here) must not run on that unheld account.
    #[test]
    fn an_inherited_account_variable_never_reaches_a_worker() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let stray = root.join("vrstate/accounts/x");
        fs::create_dir_all(&stray).unwrap();
        let base: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin".to_string()),
            ("CLAUDE_CONFIG_DIR", stray.display().to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let env = test_env(base, root.clone());
        let own = worker_env_on(&env, &[]);
        assert_eq!(account_in(&own.base_env), "default");
        assert_eq!(own.base_env.len(), 1);
        let on_b = worker_env_on(
            &env,
            &[(
                "CLAUDE_CONFIG_DIR".into(),
                root.join("vrstate/accounts/b").into_os_string(),
            )],
        );
        assert_eq!(account_in(&on_b.base_env), "b");
        assert_eq!(on_b.base_env.len(), 2);
    }

    /// review_P2-14b N2: the target's folder goes away after the pause loop: the workers that
    /// stopped wait, and the one that did not stop comes back in `kept` (its row is parked).
    #[test]
    fn a_target_lost_after_the_pause_still_returns_the_kept_workers() {
        let f = fx(&["a", "b"]);
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let (t1, t2) = (worker("T1", "agent-1"), worker("T2", "agent-2"));
        start(&mut accts, &t1.handle);
        start(&mut accts, &t2.handle);
        let team = FakeTeam::new(&accts, vec![t1.clone(), t2.clone()]);
        lock(&team.stuck).push(t2.handle.clone());
        let b = f.state.join("accounts/b");
        *lock(&team.on_pause) = Some(Box::new(move || {
            let _ = fs::remove_dir_all(&b);
        }));
        let out = accts.handle_limit(&team, &limit_event(&t1, None), now);
        assert!(
            matches!(&out, Outcome::Waiting { kept, .. }
            if kept == &[Kept {
                board: "p2".into(),
                task_id: "T2".into(),
                reason: "its run did not stop".into(),
            }]),
            "{out:?}"
        );
        assert!(accts.scheduling_paused());
        let waiting: Vec<String> = accts
            .wait
            .as_ref()
            .unwrap()
            .workers
            .iter()
            .map(|m| m.live.task_id.clone())
            .collect();
        assert_eq!(waiting, ["T1"]);
        assert!(!team.log().iter().any(|l| l.starts_with("resume")));
    }

    /// review_P2-14b N3: a consumer sets the pause flag before it takes the lock; a call that
    /// needs no switch (a late event, an unknown run) clears it again unless a wait runs.
    #[test]
    fn a_pause_set_before_the_lock_is_cleared_when_no_switch_follows() {
        let f = fx(&["a", "b"]);
        let now = usage::now_secs();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let shared = Arc::new(AtomicBool::new(false));
        accts.share_pause_flag(shared.clone());
        let stray = worker("T7", "agent-7");
        let team = FakeTeam::new(&accts, vec![stray.clone()]);
        shared.store(true, Ordering::SeqCst);
        let out = accts.handle_limit(&team, &limit_event(&stray, None), now);
        assert!(matches!(out, Outcome::Paused { .. }), "{out:?}");
        assert!(!shared.load(Ordering::SeqCst));
        // A late event of that run: ignored, the pause cleared again.
        shared.store(true, Ordering::SeqCst);
        assert_eq!(
            accts.handle_limit(&team, &limit_event(&stray, None), now),
            Outcome::Ignored
        );
        assert!(!shared.load(Ordering::SeqCst));
    }

    // ------------------------------------------------ real workers on a fake claude

    /// Replays a recorded stream: `usage_limit.jsonl` on an account named in `FAKE_LIMITED`,
    /// `normal.jsonl` elsewhere; logs its account, argv and first input line per process, then
    /// waits for its input to close (as `claude -p` with stream-json input does).
    const FAKE_CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --probe ] && exit 0
d="$FAKE_DIR"
acct=$(basename "${CLAUDE_CONFIG_DIR:-default}")
{ echo "ACCT $acct"; for a in "$@"; do echo "ARG $a"; done; } > "$d/run.$$.tmp"
IFS= read -r line
printf 'STDIN %s\n' "$line" >> "$d/run.$$.tmp"
mv "$d/run.$$.tmp" "$d/run.$$"
case " $FAKE_LIMITED " in
  *" $acct "*) cat "$FAKE_STREAMS/usage_limit.jsonl" ;;
  *) cat "$FAKE_STREAMS/normal.jsonl" ;;
esac
cat > /dev/null
exit 0
"#;

    struct NoMcp(PathBuf);

    impl Sessions for NoMcp {
        fn socket_path(&self) -> PathBuf {
            self.0.clone()
        }
        fn issue(&self, _role: Role) -> std::io::Result<Token> {
            Token::generate()
        }
        fn bind_root(&self, _token: &Token, _pid: u32) -> bool {
            true
        }
        fn revoke(&self, _token: &Token) {}
    }

    fn test_env(base_env: Vec<(OsString, OsString)>, root: PathBuf) -> WorkerEnv {
        WorkerEnv {
            repo: root.join("repo"),
            claude: root.join("bin/claude"),
            vr_ide: PathBuf::from("/opt/vr-ide/bin/vr-ide"),
            state_dir: root.join("vrstate"),
            run: Default::default(),
            run_dir: root.join("run"),
            base_env,
            sessions: Arc::new(NoMcp(root.join("run/1.sock"))),
            dog: Watchdog::new(),
            limits: Limits {
                stall: Duration::from_secs(60),
                wall: Duration::from_secs(600),
                grace: Duration::from_millis(300),
            },
            live: Arc::default(),
        }
    }

    fn script(path: &Path, body: &str) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        // A child forked by another test thread may hold the write fd until its exec.
        for _ in 0..200 {
            match std::process::Command::new(path).arg("--probe").status() {
                Ok(_) => return,
                Err(e) if e.raw_os_error() == Some(rustix::io::Errno::TXTBSY.raw_os_error()) => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("{e}"),
            }
        }
        panic!("{} stays busy", path.display());
    }

    struct Run {
        live: Live,
        spec: WorkerSpec,
        worker: Worker,
        tracker: stream::Tracker,
    }

    /// Real workers (`Worker::spawn` below the shim) on the fake claude.
    struct RealTeam {
        env: WorkerEnv,
        runs: Mutex<Vec<Run>>,
        next: Mutex<u32>,
        log: Mutex<Vec<String>>,
        flag: Arc<AtomicBool>,
    }

    impl RealTeam {
        fn spawn(
            &self,
            spec: &WorkerSpec,
            start: Start,
            account_env: &[(OsString, OsString)],
        ) -> Result<String, String> {
            let w = Worker::spawn(&worker_env_on(&self.env, account_env), spec, start)
                .map_err(|e| format!("{e:?}"))?;
            let mut n = lock(&self.next);
            *n += 1;
            let handle = format!("agent-{n}");
            lock(&self.runs).push(Run {
                live: Live {
                    handle: handle.clone(),
                    board: "p2".into(),
                    task_id: spec.task_id.clone(),
                    agent: spec.agent,
                    session: spec.session.clone(),
                },
                spec: spec.clone(),
                worker: w,
                tracker: stream::Tracker::new(&spec.agent.agent_id()),
            });
            Ok(handle)
        }

        /// Reads every run's stream lines; the limit events, as the runtime emits them.
        fn poll(&self) -> Vec<AgentEvent> {
            let mut out = Vec::new();
            for r in lock(&self.runs).iter_mut() {
                while let Ok(line) = r.worker.lines().try_recv() {
                    for sig in r.tracker.push_line(&line) {
                        if let Signal::Limit(l) = sig {
                            out.push(AgentEvent {
                                handle: r.live.handle.clone(),
                                board: "p2".into(),
                                task_id: r.live.task_id.clone(),
                                agent: r.live.agent,
                                session: r.live.session.clone(),
                                kind: AgentEventKind::Limit(l),
                            });
                        }
                    }
                }
            }
            out
        }

        fn sched(&self) -> &'static str {
            if self.flag.load(Ordering::SeqCst) {
                "paused"
            } else {
                "RUNNING"
            }
        }
    }

    impl Team for RealTeam {
        fn live(&self) -> Vec<Live> {
            lock(&self.runs)
                .iter()
                .filter(|r| r.worker.exit().is_none())
                .map(|r| r.live.clone())
                .collect()
        }
        fn pause(&self, handle: &str) -> bool {
            let runs = lock(&self.runs);
            let Some(r) = runs.iter().find(|r| r.live.handle == handle) else {
                return true;
            };
            lock(&self.log).push(format!("pause {} sched={}", r.live.task_id, self.sched()));
            r.worker.close_input();
            r.worker.stop();
            r.worker.wait(Duration::from_secs(10)).is_some()
        }
        fn resume(&self, w: &Live, env: &[(OsString, OsString)]) -> Result<String, String> {
            lock(&self.log).push(format!(
                "resume {} on {} sched={}",
                w.task_id,
                account_in(env),
                self.sched()
            ));
            let spec = lock(&self.runs)
                .iter()
                .rev()
                .find(|r| r.live.session == w.session)
                .map(|r| r.spec.clone())
                .ok_or("unknown session")?;
            self.spawn(&spec, Start::Resume, env)
        }
    }

    fn run_logs(dir: &Path) -> Vec<Vec<String>> {
        let mut v: Vec<Vec<String>> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                // A run paused before its log was complete leaves the `.tmp` part.
                n.starts_with("run.")
            })
            .map(|e| {
                fs::read_to_string(e.path())
                    .unwrap()
                    .lines()
                    .map(str::to_owned)
                    .collect()
            })
            .collect();
        v.sort();
        v
    }

    /// USER-7 on a real build: two workers on account a replay the recorded limit stream; the
    /// first limit pauses scheduling, ends both runs, and resumes both by their stored session
    /// ids on b (`--resume <id>`, the resume prompt, never the brief); the second worker's own
    /// limit event is ignored; only b is held.
    #[test]
    fn a_recorded_limit_on_real_workers_resumes_both_on_the_next_account() {
        let f = fx(&["a", "b"]);
        let root = f.root.clone();
        let fake = root.join("fake");
        fs::create_dir_all(&fake).unwrap();
        private_dir(&root.join("run"));
        fs::create_dir_all(root.join("bin")).unwrap();
        script(&root.join("bin/claude"), FAKE_CLAUDE);
        let streams = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/orch/testdata/streams");
        let base: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin:/bin".to_string()),
            ("HOME", root.join("home").display().to_string()),
            ("FAKE_DIR", fake.display().to_string()),
            ("FAKE_STREAMS", streams.display().to_string()),
            ("FAKE_LIMITED", "a".to_string()),
            ("LANG", "C".to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let mut accts = TeamAccounts::new(f.cfg(), Some("a".into())).unwrap();
        let team = RealTeam {
            // P4-2a: task workers start only on their run's pinned snapshot.
            env: WorkerEnv {
                run: crate::ai::plugin_fixture::pinned_run(&root.join("vrstate")),
                ..test_env(base, root.clone())
            },
            runs: Mutex::new(Vec::new()),
            next: Mutex::new(0),
            log: Mutex::new(Vec::new()),
            flag: accts.pause_flag(),
        };
        let mut sessions = Vec::new();
        for task in ["T1", "T2"] {
            let wt = root.join("repo/.claude/worktrees").join(task);
            fs::create_dir_all(&wt).unwrap();
            let spec = WorkerSpec {
                task_id: task.into(),
                agent: Agent::Developer,
                worktree: wt,
                crates: vec![CrateName::parse("vr-ide").unwrap()],
                model: Model::parse("opus").unwrap(),
                session: SessionId::generate().unwrap(),
            };
            sessions.push(spec.session.clone());
            let brief = Start::New {
                brief: format!("Task {task}: SECRET-BRIEF-TEXT"),
            };
            let sp = accts.spawn_env().unwrap();
            let h = team.spawn(&spec, brief, &sp.env).unwrap();
            accts.started(&h, &sp);
        }
        let mut outcomes = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            for ev in team.poll() {
                outcomes.push(accts.handle_limit(&team, &ev, usage::now_secs()));
            }
            let done = lock(&team.runs)
                .iter()
                .filter(|r| {
                    r.tracker.outcome.is_some() && !r.tracker.outcome.as_ref().unwrap().is_error
                })
                .count();
            let on_b = run_logs(&fake)
                .iter()
                .filter(|l| {
                    l.first().is_some_and(|a| a == "ACCT b")
                        && l.len() > 1
                        && l.last().unwrap().starts_with("STDIN ")
                })
                .count();
            if done == 2 && on_b == 2 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "outcomes {outcomes:?}, log {:?}, runs {:?}, trackers {:?}",
                lock(&team.log),
                run_logs(&fake),
                lock(&team.runs)
                    .iter()
                    .map(|r| (
                        r.live.handle.clone(),
                        r.tracker.outcome.as_ref().map(|o| o.is_error),
                        r.tracker.recent()
                    ))
                    .collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // Late lines of the ended runs.
        std::thread::sleep(Duration::from_millis(100));
        for ev in team.poll() {
            outcomes.push(accts.handle_limit(&team, &ev, usage::now_secs()));
        }
        let switched: Vec<&Outcome> = outcomes
            .iter()
            .filter(|o| matches!(o, Outcome::Switched { .. }))
            .collect();
        assert_eq!(switched.len(), 1, "{outcomes:?}");
        assert!(
            matches!(switched[0], Outcome::Switched { from: Some(a), to: Some(b), resumed, kept }
                if a == "a" && b == "b" && resumed.len() == 2 && kept.is_empty()),
            "{outcomes:?}"
        );
        assert!(
            outcomes
                .iter()
                .all(|o| matches!(o, Outcome::Switched { .. } | Outcome::Ignored)),
            "{outcomes:?}"
        );
        // Every pause before the first resume, all while scheduling was paused.
        let log = lock(&team.log).clone();
        assert_eq!(log.len(), 4, "{log:?}");
        assert!(
            log[..2]
                .iter()
                .all(|l| l.starts_with("pause ") && l.ends_with("sched=paused")),
            "{log:?}"
        );
        assert!(
            log[2..]
                .iter()
                .all(|l| l.starts_with("resume ") && l.contains(" on b sched=paused")),
            "{log:?}"
        );
        assert!(!accts.scheduling_paused());
        assert_eq!(accts.held(), ["b"]);
        assert!(f.free("a"));
        assert!(f.limited_until("a").is_some_and(|t| t > usage::now_secs()));
        // Two runs on a with the brief (the second may have been paused before it logged it
        // all), two on b resumed by id with the prompt only.
        let logs = run_logs(&fake);
        assert!(logs.len() <= 4, "{logs:?}");
        let on_a = logs.iter().filter(|l| l[0] == "ACCT a").count();
        assert!(on_a >= 1, "{logs:?}");
        let prompt = format!("STDIN {}", user_message(RESUME_PROMPT));
        let mut resumed_ids = Vec::new();
        for l in &logs {
            let arg_after = |flag: &str| {
                l.iter()
                    .position(|x| *x == format!("ARG {flag}"))
                    .map(|i| l[i + 1].trim_start_matches("ARG ").to_string())
            };
            let stdin = l.iter().find(|x| x.starts_with("STDIN "));
            match l[0].as_str() {
                "ACCT a" => {
                    assert_eq!(arg_after("--resume"), None, "{l:?}");
                    if let Some(stdin) = stdin {
                        assert!(stdin.contains("SECRET-BRIEF-TEXT"), "{l:?}");
                    }
                }
                "ACCT b" => {
                    let stdin = stdin.unwrap();
                    assert_eq!(arg_after("--session-id"), None, "{l:?}");
                    resumed_ids.push(arg_after("--resume").expect("--resume <id>"));
                    assert_eq!(stdin, &prompt);
                    assert!(!l.iter().any(|x| x.contains("SECRET-BRIEF-TEXT")), "{l:?}");
                }
                other => panic!("account {other}"),
            }
        }
        resumed_ids.sort();
        let mut want: Vec<String> = sessions.iter().map(|s| s.as_str().to_owned()).collect();
        want.sort();
        assert_eq!(resumed_ids, want);
        for r in lock(&team.runs).iter() {
            r.worker.close_input();
            r.worker.wait(Duration::from_secs(10));
        }
    }
}
