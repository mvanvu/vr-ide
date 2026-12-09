//! The Monitor view of the AI panel (P3 M8/M9, AC-M1, AC-M8..AC-M12, AC-M14, SEC-M4, SEC-M10):
//! the monitor store of the repo (`<state>/team/monitor/<repo key>/monitor.json`) read through a
//! viewer handle (`Access::ReadOnly`: nothing is written, created or moved on disk), shown as the
//! state header, the findings, the proposals and the user-level overrides, with a detail pane per
//! item.
//!
//! Like the Board view it takes the place of the session grid while shown, the tab bar stays, and
//! it steps aside when the panel moves on ([`sync`]). It is local-only: the place table refuses
//! the `team.monitor*` commands in a remote window, the commands refuse while an SSH place is
//! active, and every entry here returns first in a remote window.
//!
//! Writers (M9). Reading never writes; the user's keys in the view do, each through the one
//! Owner store handle of the orchestrating runtime (`Orchestrator::monitor_store`, published only
//! after the start reconcile), so a viewer window or a window without a team writes nothing:
//! - `a` approves the selected proposal. Code first checks it again on its destination's base
//!   (D1: the head of the run's pull request branch `team-rules/<n>`, or `origin/<branch>` of the
//!   ai-dev-team work clone fetched now for a new run, `mon_pr::validate_for_pr`; D2: the run's
//!   pinned snapshot commit) and stores the re-hashed body; only then the confirm dialog opens,
//!   showing the destination, the files with the blob oids they were checked against, the
//!   content hash and the safety band. Its Approve button is the only place a [`UserApproval`]
//!   is built ([`approve_confirmed`]): bound to exactly what the dialog showed, kept in memory,
//!   moved into the job thread and dropped there; never stored or serialized (AC-M9, SEC-M4).
//!   A D1 approve commits to the run's pull request branch (`mon_pr::commit`, D-WS2-8) and is
//!   refused while monitoring is off (AC-M3); with monitoring on the monitor thread commits
//!   accepted text proposals by itself, so `a` is only needed for one it did not take.
//! - `d` (and the dialog's second button, and `team.monitor_destination`) switches a text
//!   proposal between D1 and D2: checked again on the other base and re-hashed before approve can
//!   run (one job at a time, so approve waits for the switch). On a proposal `in PR` it first
//!   adds a revert commit to its pull request branch, then switches it to D2 (`mon_pr::revert`).
//! - `r` rejects with an optional reason the next draft digest lists; on a proposal `in PR` the
//!   reject is a revert commit on its pull request branch (AC-M4).
//! - `x` removes an override entry (the next leader start no longer gets it).
//!
//! Git, the plugin's check, the push and gh run on a thread of their own ([`Job`]); the UI tick
//! takes its result ([`poll`]) and quitting stops and joins it ([`shutdown`]). Every decision
//! (which base, which states may be approved or reverted, the run, the board of a code task, the
//! MON-6 identifiers, shared with the scan) is made here in code, never asked of a model
//! (USER-13).
//!
//! The notice (AC-M8): [`poll`] reads the store at most once per [`POLL`] while the view is shown
//! or a team runtime exists for the window, and says once per proposal id when a proposal that
//! was not there at the first read is waiting. The decision is made here, in code: which ids
//! were seen is data, never something the model is asked about.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind as MK};

use crate::app::{App, Focus};
use crate::commands::dialog::DialogAction;
use crate::i18n::{self, Lang};
use crate::orch::mon_apply::{PluginCheck, WorkConfig};
use crate::orch::mon_model::{AckOutcome, Destination, Finding, FindingClass, FindingRecord};
use crate::orch::mon_model::{ProposalKind, ProposalRecord, ProposalState};
use crate::orch::mon_override::{self, D2Apply, Dropped, Entry, Listing, OverrideError};
use crate::orch::mon_pr::{self, How, PrConfig, PrJob, PrNote, Then};
use crate::orch::mon_store::{self, MonStoreError, MonitorFile, MonitorStore};
use crate::orch::mon_validate::{self, ApprovalError, ProposalContext, SafetyLine, UserApproval};
use crate::orch::runtime::{Orchestrator, Role};
use crate::orch::store::{Access, OrchestratorLock};
use crate::orch::worker::PinnedRun;
use crate::ui::dialog::{ConfirmDialog, DialogWidget, PromptDialog};
use crate::ui::safe_text::sanitize;

/// Least time between two reads of the store.
pub const POLL: Duration = Duration::from_secs(2);
/// Leader checkpoints a run-fix may stay open before the view flags it (AC-M6).
pub const UNACKED_AT: u32 = 2;
/// States a proposal can be approved, rejected or switched from: waiting, and the ends a new
/// approval retries (stale needs a fresh check, gate-failed and push-failed a new landing).
pub const OPEN: [ProposalState; 4] = [
    ProposalState::Waiting,
    ProposalState::Stale,
    ProposalState::GateFailed,
    ProposalState::PushFailed,
];
/// Longest reject reason kept, in characters (the digest caps the reasons again).
pub const REASON_MAX: usize = 500;
/// Safety lines the confirm dialog lists, and their width.
const SAFETY_SHOWN: usize = 6;
const SAFETY_LINE: usize = 120;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------- what the store holds, as rows

/// One selectable row of the view.
#[derive(Debug, Clone, Copy)]
pub enum Item<'a> {
    Finding(&'a FindingRecord),
    Proposal(&'a ProposalRecord),
    /// An override entry the next leader start gets (AC-M12).
    Override(&'a Entry),
    /// A block of `overrides.md` the next leader start leaves out, with why (never silently).
    Dropped(&'a Dropped),
}

/// The rows of the view: the findings in store order, then the proposals, the waiting ones first
/// (they are what asks for the user), the others in store order.
pub fn items(file: &MonitorFile) -> Vec<Item<'_>> {
    let waiting = |p: &&ProposalRecord| p.state == ProposalState::Waiting;
    file.findings
        .iter()
        .map(Item::Finding)
        .chain(file.proposals.iter().filter(waiting).map(Item::Proposal))
        .chain(
            file.proposals
                .iter()
                .filter(|p| !waiting(p))
                .map(Item::Proposal),
        )
        .collect()
}

/// Every row the view lists: [`items`], then the overrides the next leader start gets, then the
/// blocks it leaves out.
pub fn rows(w: &Watch) -> Vec<Item<'_>> {
    let mut out = items(&w.file);
    out.extend(w.overrides.kept.iter().map(Item::Override));
    out.extend(w.overrides.dropped.iter().map(Item::Dropped));
    out
}

/// A finding's state as the view shows it, decided here from the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingState {
    /// A `rules` or `note` finding: nothing to answer.
    Plain,
    /// A run-fix routed to the user (effect or effect lexicon): the leader never sees it.
    ForYou,
    Done,
    Declined,
    /// A run-fix the leader has not answered yet.
    Open,
    /// Open through [`UNACKED_AT`] checkpoints or more.
    Unacked,
}

pub fn finding_state(r: &FindingRecord) -> FindingState {
    if r.finding.class != FindingClass::RunFix {
        return FindingState::Plain;
    }
    match (&r.ack, r.user_item) {
        (Some(a), _) => match a.outcome {
            AckOutcome::Done => FindingState::Done,
            AckOutcome::Declined => FindingState::Declined,
        },
        (None, true) => FindingState::ForYou,
        (None, false) if r.checkpoints_open >= UNACKED_AT => FindingState::Unacked,
        (None, false) => FindingState::Open,
    }
}

/// Proposals waiting for the user.
pub fn waiting(file: &MonitorFile) -> usize {
    file.proposals
        .iter()
        .filter(|p| p.state == ProposalState::Waiting)
        .count()
}

// ---------------------------------------------------------------- the reader

/// The monitor store as this window reads it, the overrides, the notice book and the one job
/// that checks or applies a proposal. One per window (`AiPanel::mon_watch`); the view and the
/// notice share it, so the file is read once per poll.
#[derive(Debug, Default)]
pub struct Watch {
    /// Tests: the state folder to use instead of vr-ide's own.
    state: Option<PathBuf>,
    repo: Option<PathBuf>,
    store: Option<MonitorStore>,
    /// The owner handle of [`toggle`] with the lock it was opened on, used only when the runtime
    /// has no monitor store of its own (no monitor runs). A second owner open resets approvals
    /// (`mon_store`), so the toggle does not open one per call; but the handle is only good while
    /// that lock is the runtime's current one and still held, so it is reopened when either
    /// changes.
    owner: Option<(Arc<OrchestratorLock>, MonitorStore)>,
    file: MonitorFile,
    /// Why the store could not be read (corrupt, unknown schema, foreign owner, a link).
    error: Option<String>,
    /// Proposal ids already seen; `None` until the first read that worked (nothing is announced
    /// for what was there before this window looked).
    seen: Option<BTreeSet<String>>,
    notes: Vec<String>,
    pub(crate) polled: Option<Instant>,
    /// `<state>/team/overrides.md` as the next leader start gets it.
    overrides: Listing,
    overrides_error: Option<String>,
    /// The check or landing that runs now (one at a time).
    job: Option<Job>,
    /// Tests: the Owner store, work clone and pinned run the actions use instead of the
    /// runtime's.
    #[cfg(test)]
    hooks: Option<Hooks>,
}

/// What a test hands the actions instead of an orchestrating runtime.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Hooks {
    pub store: Arc<Mutex<MonitorStore>>,
    pub work: WorkConfig,
    /// Where a D1 approve commits (the runtime's: `PrConfig::new(work)`).
    pub pr: PrConfig,
    /// The team run's key (the runtime's: `Orchestrator::monitor_run_key`).
    pub run: String,
    pub pin: Option<PinnedRun>,
    pub task_board: Option<(String, Arc<OrchestratorLock>)>,
    /// The leader view's board the monitor's scan reads (its Files paths are MON-6
    /// identifiers).
    pub board: Option<crate::orch::board::Board>,
}

#[cfg(test)]
impl fmt::Debug for Hooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hooks")
            .field("work", &self.work)
            .field("run", &self.run)
            .field("pin", &self.pin.as_ref().map(|p| p.commit.as_str()))
            .finish_non_exhaustive()
    }
}

impl Watch {
    #[cfg(test)]
    pub(crate) fn set_state(&mut self, state: PathBuf) {
        self.state = Some(state);
    }

    /// A view's data without a store (render tests).
    #[cfg(test)]
    pub(crate) fn set_file(&mut self, file: MonitorFile) {
        self.file = file;
    }

    /// The override entries a view shows without a state folder (render tests).
    #[cfg(test)]
    pub(crate) fn set_overrides(&mut self, overrides: Listing) {
        self.overrides = overrides;
    }

    #[cfg(test)]
    pub(crate) fn set_hooks(&mut self, hooks: Hooks) {
        self.hooks = Some(hooks);
    }

    pub(crate) fn state_dir(&self) -> PathBuf {
        self.state.clone().unwrap_or_else(vr_config::state_dir)
    }

    pub fn file(&self) -> &MonitorFile {
        &self.file
    }

    /// The last read of `repo`'s store says its monitor is on (D-WS2-5). A store of another
    /// repo, one not read yet or one that failed to read says off.
    pub fn shows_on(&self, repo: &Path) -> bool {
        self.repo.as_deref() == Some(repo) && self.store.is_some() && self.file.state.on
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn overrides_error(&self) -> Option<&str> {
        self.overrides_error.as_deref()
    }

    /// The proposal a job works on now, and what it does.
    pub fn busy(&self) -> Option<(&str, JobKind)> {
        self.job.as_ref().map(|j| (j.proposal.as_str(), j.kind))
    }

    /// Forgets the repo's store (the window went remote, the repo changed); keeps the test
    /// state folder, the running job (its thread finishes and writes through its own handle)
    /// and the test hooks.
    fn forget(&mut self) {
        let state = self.state.take();
        let job = self.job.take();
        #[cfg(test)]
        let hooks = self.hooks.take();
        *self = Watch::default();
        self.state = state;
        self.job = job;
        #[cfg(test)]
        {
            self.hooks = hooks;
        }
    }

    /// Reads the store of `repo` (opens it the first time) and the overrides; true when what the
    /// view shows changed.
    fn read(&mut self, repo: &Path) -> bool {
        if self.repo.as_deref() != Some(repo) {
            let owner = self.owner.take();
            self.forget();
            self.owner = owner;
            self.repo = Some(repo.to_path_buf());
        }
        let state = self.state_dir();
        let before = (
            std::mem::take(&mut self.file),
            self.error.take(),
            std::mem::take(&mut self.overrides),
            self.overrides_error.take(),
        );
        let result = match &mut self.store {
            // place: guarded (the callers return first in a remote window, SEC-M10)
            Some(s) => s.reload(),
            None => MonitorStore::open(&state, repo, Access::ReadOnly).map(|s| {
                self.store = Some(s);
            }),
        };
        match result {
            Ok(()) => {
                if let Some(s) = &mut self.store {
                    self.file = s.data().clone();
                    self.notes.extend(s.take_notices());
                }
            }
            Err(e) => {
                self.store = None;
                self.error = Some(e.to_string());
            }
        }
        // The user-level overrides (AC-M12): read only, nothing is created.
        match mon_override::list(&state) {
            Ok(l) => self.overrides = l,
            Err(e) => self.overrides_error = Some(e.to_string()),
        }
        let now = (
            self.file.clone(),
            self.error.clone(),
            self.overrides.clone(),
            self.overrides_error.clone(),
        );
        now != before
    }

    /// Ids of the proposals waiting now that were not there at the first read, once each.
    fn newly_waiting(&mut self) -> Vec<String> {
        if self.error.is_some() {
            return Vec::new();
        }
        let Some(seen) = &mut self.seen else {
            self.seen = Some(
                self.file
                    .proposals
                    .iter()
                    .map(|p| p.proposal.id.clone())
                    .collect(),
            );
            return Vec::new();
        };
        let mut out = Vec::new();
        for p in &self.file.proposals {
            if seen.insert(p.proposal.id.clone()) && p.state == ProposalState::Waiting {
                out.push(p.proposal.id.clone());
            }
        }
        // A proposal that arrived already decided is seen and not announced: only what still
        // asks for the user is.
        out
    }
}

// ---------------------------------------------------------------- the view

/// The view's state. The data is in [`Watch`].
#[derive(Debug)]
pub struct MonitorTab {
    pub(crate) repo: PathBuf,
    /// Index into [`rows`] of the selected row.
    pub selected: usize,
    /// First list row drawn (set by the frame so the selection stays in view).
    pub(crate) scroll: Cell<usize>,
    /// The detail pane of the selected item is open.
    pub detail: bool,
    pub(crate) detail_scroll: Cell<usize>,
    /// Rows the last frame had room for (list or detail).
    pub(crate) page: Cell<usize>,
    /// Lines the detail had at the last frame, for the end of the scroll.
    pub(crate) detail_len: Cell<usize>,
    /// What the panel showed when the view opened; any other state means the panel moved on.
    anchor: Option<Anchor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Anchor {
    active: usize,
    sessions: usize,
    picker: bool,
    serial: Option<u64>,
}

impl Anchor {
    fn of(app: &App) -> Anchor {
        let p = &app.ai;
        Anchor {
            active: p.active,
            sessions: p.sessions.len(),
            picker: p.picker.is_some(),
            serial: p.active_session().map(|s| s.serial),
        }
    }
}

impl MonitorTab {
    pub fn new(repo: PathBuf) -> MonitorTab {
        MonitorTab {
            repo,
            selected: 0,
            scroll: Cell::new(0),
            detail: false,
            detail_scroll: Cell::new(0),
            page: Cell::new(0),
            detail_len: Cell::new(0),
            anchor: None,
        }
    }

    fn stale(&self, app: &App) -> bool {
        self.anchor.is_some_and(|a| a != Anchor::of(app))
    }

    fn step(&mut self, delta: isize, len: usize) {
        if self.detail {
            let max = self.detail_len.get().saturating_sub(self.page.get().max(1));
            let to = self
                .detail_scroll
                .get()
                .saturating_add_signed(delta)
                .min(max);
            self.detail_scroll.set(to);
        } else {
            self.selected = self
                .selected
                .saturating_add_signed(delta)
                .min(len.saturating_sub(1));
        }
    }
}

/// Opens the view (or refreshes the open one) and gives the panel the keys.
pub fn show(app: &mut App) {
    // The store is read from the local state folder (SEC-M10); the commands refuse a remote
    // window with the place table's notice, and this keeps any other caller out.
    if !app.active_place().is_local() {
        return close(app);
    }
    let repo = super::start_folder(app);
    super::reveal(app);
    super::board_tab::close(app);
    match &mut app.ai.monitor {
        Some(tab) if tab.repo == repo => {}
        slot => *slot = Some(MonitorTab::new(repo.clone())),
    }
    refresh(app, &repo);
    let anchor = Anchor::of(app);
    if let Some(tab) = &mut app.ai.monitor {
        tab.anchor = Some(anchor);
    }
    app.dirty = true;
}

/// The view is on screen: the panel shows and has not moved on since the view opened.
pub fn shown(app: &App) -> bool {
    app.ai.visible && app.ai.monitor.as_ref().is_some_and(|t| !t.stale(app))
}

/// Drops a view the panel moved on from.
pub fn sync(app: &mut App) {
    if app.ai.monitor.as_ref().is_some_and(|t| t.stale(app)) {
        close(app);
    }
}

pub fn close(app: &mut App) {
    app.ai.monitor = None;
    app.dirty = true;
}

/// Quit (COST-39): the window's job is told to stop (a running plugin check kills its process
/// group and fails, so nothing is pushed) and its thread is joined within [`QUIT_WAIT`]. A job
/// still in a git call then is left to end on its own; a landing it leaves `applying` is
/// settled by the next start's reconcile.
pub fn shutdown(app: &mut App) {
    let Some(job) = app.ai.mon_watch.job.take() else {
        return;
    };
    job.cancel.store(true, Ordering::SeqCst);
    let ended = !matches!(
        job.rx.recv_timeout(QUIT_WAIT),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    if ended {
        let _ = job.thread.join();
    }
}

/// Reads the store and says what is new: one notice per newly waiting proposal, and the store's
/// own notices. True when the view's data changed.
fn refresh(app: &mut App, repo: &Path) -> bool {
    let changed = app.ai.mon_watch.read(repo);
    for id in app.ai.mon_watch.newly_waiting() {
        let note = app.tf("orch_monitor.new_waiting", &[("id", &sanitize(&id))]);
        app.info(note);
        app.dirty = true;
    }
    for n in std::mem::take(&mut app.ai.mon_watch.notes) {
        app.info(sanitize(&n));
        app.dirty = true;
    }
    changed
}

/// Reads the store of the open view at once (after a write of the view's own).
fn refresh_now(app: &mut App) {
    let repo = app.ai.monitor.as_ref().map(|t| t.repo.clone());
    if let Some(repo) = repo {
        refresh(app, &repo);
    }
    app.dirty = true;
}

/// UI tick: takes the result of a finished job, and reads the store while the view is shown or
/// a team runtime exists for this window. True when the screen must be redrawn.
pub fn poll(app: &mut App, now: Instant) -> bool {
    sync(app);
    let finished = finish_job(app);
    if !app.active_place().is_local() {
        // A view or reader left over from before the window became remote reads nothing more.
        let had = app.ai.monitor.is_some();
        app.ai.mon_watch.forget();
        if had {
            close(app);
        }
        return had || finished;
    }
    let repo = match (&app.ai.monitor, app.orch.get()) {
        (Some(t), _) => t.repo.clone(),
        (None, Some(o)) => o.repo().to_path_buf(),
        (None, None) => return finished,
    };
    let w = &mut app.ai.mon_watch;
    if w.polled
        .is_some_and(|t| now.saturating_duration_since(t) < POLL)
    {
        return finished;
    }
    w.polled = Some(now);
    // The status bar's mark follows the switch whether or not the view is shown (D-WS2-5).
    let was_on = app.ai.mon_watch.shows_on(&repo);
    let changed = refresh(app, &repo);
    let mark = app.ai.mon_watch.shows_on(&repo) != was_on;
    finished || mark || (changed && app.ai.visible && app.ai.monitor.is_some())
}

/// What a key in the view asks for (run once the view's borrow ends).
enum Action {
    Approve,
    Reject,
    Destination,
    Remove,
}

/// Keys while the view is shown: Esc goes back (the detail, then the view), ↑↓ and the page
/// keys move or scroll, Enter opens or closes the detail, `a` / `r` / `d` / `x` act on the
/// selected item (see the module doc), the global keys of `team.*` commands run them; every
/// other key is taken (the session behind is not typed into).
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    sync(app);
    if !shown(app) {
        return false;
    }
    if let Some(cmd) = crate::event_loop::chord_from_key(key, app.keyboard_enhanced)
        .and_then(|c| {
            app.keymap
                .command_for_in(vr_config::Context::Global, &c)
                .map(str::to_owned)
        })
        .filter(|c| c.starts_with("team."))
    {
        app.run_command(&cmd, crate::commands::CmdArgs::None);
        app.dirty = true;
        return true;
    }
    let len = rows(&app.ai.mon_watch).len();
    let Some(tab) = &mut app.ai.monitor else {
        return false;
    };
    let page = tab.page.get().max(1) as isize;
    let plain = key.modifiers.difference(KeyModifiers::SHIFT).is_empty();
    let mut closed = false;
    let mut action = None;
    match key.code {
        KeyCode::Esc if tab.detail => tab.detail = false,
        KeyCode::Esc => closed = true,
        KeyCode::Enter if plain && len > 0 => {
            tab.detail = !tab.detail;
            tab.detail_scroll.set(0);
        }
        KeyCode::Up => tab.step(-1, len),
        KeyCode::Down => tab.step(1, len),
        KeyCode::PageUp => tab.step(-page, len),
        KeyCode::PageDown => tab.step(page, len),
        KeyCode::Home => tab.step(isize::MIN / 2, len),
        KeyCode::End => tab.step(isize::MAX / 2, len),
        KeyCode::Char('a') if plain => action = Some(Action::Approve),
        KeyCode::Char('r') if plain => action = Some(Action::Reject),
        KeyCode::Char('d') if plain => action = Some(Action::Destination),
        KeyCode::Char('x') if plain => action = Some(Action::Remove),
        _ => {}
    }
    if closed {
        close(app);
    }
    match action {
        Some(Action::Approve) => approve_key(app),
        Some(Action::Reject) => reject_key(app),
        Some(Action::Destination) => destination_key(app),
        Some(Action::Remove) => remove_key(app),
        None => {}
    }
    app.dirty = true;
    true
}

/// The mouse over the view: the wheel scrolls, a click on the tab bar closes the view and is then
/// handled as a tab click (returns false), anything else is taken.
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    sync(app);
    if !shown(app) {
        return false;
    }
    if matches!(ev.kind, MK::Down(_)) && ev.row == app.layout.ai.y {
        close(app);
        return false;
    }
    let len = rows(&app.ai.mon_watch).len();
    if let Some(tab) = &mut app.ai.monitor {
        match ev.kind {
            MK::ScrollUp => tab.step(-3, len),
            MK::ScrollDown => tab.step(3, len),
            _ => {}
        }
    }
    if matches!(ev.kind, MK::Down(_)) {
        app.focus = Focus::Ai;
    }
    app.dirty = true;
    true
}

// ---------------------------------------------------------------- the selection

/// The selected row, as the actions need it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sel {
    None,
    Finding,
    Proposal {
        id: String,
        state: ProposalState,
        kind: ProposalKind,
        destination: Destination,
    },
    Override(u32),
    Dropped,
}

fn selected(app: &App) -> Sel {
    let Some(tab) = &app.ai.monitor else {
        return Sel::None;
    };
    let rows = rows(&app.ai.mon_watch);
    if rows.is_empty() {
        return Sel::None;
    }
    match rows[tab.selected.min(rows.len() - 1)] {
        Item::Finding(_) => Sel::Finding,
        Item::Proposal(p) => Sel::Proposal {
            id: p.proposal.id.clone(),
            state: p.state,
            kind: p.proposal.kind,
            destination: p.proposal.destination,
        },
        Item::Override(e) => Sel::Override(e.n),
        Item::Dropped(_) => Sel::Dropped,
    }
}

/// The footer's keys for the selected row: the action keys only where they can act (the window
/// holds the runtime's Owner store), else the reading keys. A code proposal offers "create
/// task" only where a task board exists for it.
pub fn hint(app: &App, detail: bool) -> &'static str {
    match selected(app) {
        // Committed to its pull request branch: `r` and `d` revert it there.
        Sel::Proposal {
            state: ProposalState::InPr,
            kind: ProposalKind::Text,
            ..
        } if can_act(app) => {
            if detail {
                app.t("orch_monitor.hint_detail_in_pr")
            } else {
                app.t("orch_monitor.hint_in_pr")
            }
        }
        Sel::Proposal { state, kind, .. } if OPEN.contains(&state) && can_act(app) => {
            let board = kind == ProposalKind::Code && has_task_board(app);
            match (kind, detail) {
                (ProposalKind::Text, false) => app.t("orch_monitor.hint_proposal"),
                (ProposalKind::Text, true) => app.t("orch_monitor.hint_detail_proposal"),
                (ProposalKind::Code, false) if board => app.t("orch_monitor.hint_task"),
                (ProposalKind::Code, true) if board => app.t("orch_monitor.hint_detail_task"),
                (ProposalKind::Code, false) => app.t("orch_monitor.hint_code"),
                (ProposalKind::Code, true) => app.t("orch_monitor.hint_detail_code"),
            }
        }
        Sel::Override(_) if detail => app.t("orch_monitor.hint_detail_override"),
        Sel::Override(_) => app.t("orch_monitor.hint_override"),
        _ if detail => app.t("orch_monitor.hint_detail"),
        _ => app.t("orch_monitor.hint"),
    }
}

/// The proposal actions can run in this window: it orchestrates the view's repo and the runtime
/// published its Owner store (after the start reconcile).
pub fn can_act(app: &App) -> bool {
    #[cfg(test)]
    if app.ai.mon_watch.hooks.is_some() {
        return true;
    }
    let Some(tab) = &app.ai.monitor else {
        return false;
    };
    app.active_place().is_local()
        && app.orch.get().is_some_and(|o| {
            o.role() == Role::Orchestrator && o.serves(&tab.repo) && o.monitor_store().is_some()
        })
}

/// The board a code proposal's task row goes on, decided by code: the feature and the lock of
/// the team this vr-ide runs on the ai-dev-team work clone `work_dir`, when it does (plan-p4:
/// else no task row here).
fn task_board(
    app: &App,
    o: &Orchestrator,
    work_dir: &Path,
) -> Option<(String, Arc<OrchestratorLock>)> {
    if !app.orch.orchestrates(work_dir) {
        return None;
    }
    let lock = o.lock().cloned()?;
    o.boards()
        .iter()
        .find(|b| b.board().is_some())
        .map(|b| (b.feature().to_owned(), lock))
}

/// A code proposal of the shown view can become a task in this window.
fn has_task_board(app: &App) -> bool {
    #[cfg(test)]
    if let Some(h) = &app.ai.mon_watch.hooks {
        return h.task_board.is_some();
    }
    let Some(o) = app.orch.get() else {
        return false;
    };
    let work = WorkConfig::new(&app.ai.mon_watch.state_dir(), &app.settings.team);
    task_board(app, o, &work.dir).is_some()
}

// ---------------------------------------------------------------- the job

/// What the running job does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    /// Checks the proposal on its destination's base again; the confirm dialog opens after.
    Check,
    /// Checks it on the other destination's base and stores it so; no dialog after.
    Switch,
    /// Commits it to the run's pull request branch (D1), adds the override (D2) or the task
    /// (code).
    Apply,
    /// Adds the revert commit of a proposal `in PR` to its branch (`r`, `d`).
    Revert,
}

/// The one check or landing of a window, on a thread of its own. Its thread is joined at quit
/// within [`QUIT_WAIT`] ([`shutdown`]).
pub struct Job {
    proposal: String,
    kind: JobKind,
    rx: Receiver<Done>,
    thread: JoinHandle<()>,
    /// Set at quit: the plugin's check of a landing kills its process group and fails.
    cancel: Arc<AtomicBool>,
}

/// How long quitting waits for the window's job. Git calls end within their own timeout; a
/// landing still running then stays `applying` and the next start's reconcile settles it.
pub const QUIT_WAIT: Duration = Duration::from_secs(5);

impl fmt::Debug for Job {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Job")
            .field("proposal", &self.proposal)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// A job's result.
enum Done {
    Checked(Result<Checked, String>),
    Applied(Vec<Note>),
}

struct Note {
    warn: bool,
    text: String,
}

fn info(text: String) -> Note {
    Note { warn: false, text }
}

fn warn(text: String) -> Note {
    Note { warn: true, text }
}

fn notes_of(notes: Vec<PrNote>) -> Vec<Note> {
    notes
        .into_iter()
        .map(|n| Note {
            warn: n.warn,
            text: n.text,
        })
        .collect()
}

/// A proposal checked again and stored with its new hash: what the confirm dialog shows.
#[derive(Debug, Clone)]
struct Checked {
    id: String,
    hash: String,
    destination: Destination,
    kind: ProposalKind,
    blobs: BTreeMap<String, String>,
    safety: Vec<SafetyLine>,
}

/// What the actions use: the runtime's Owner store and the user's settings.
#[derive(Clone)]
struct Act {
    store: Arc<Mutex<MonitorStore>>,
    state: PathBuf,
    repo: PathBuf,
    work: WorkConfig,
    /// Where a D1 approve commits and a revert goes (the run's pull request branch).
    pr: PrConfig,
    /// The team run the monitor commits for now (`Orchestrator::monitor_run_key`).
    run: String,
    pin: Option<PinnedRun>,
    identifiers: Vec<String>,
    lang: Lang,
    /// The board a code proposal's task row goes on: the feature and the lock of the team this
    /// vr-ide runs on the ai-dev-team work clone, when it does (plan-p4: else no task here).
    task_board: Option<(String, Arc<OrchestratorLock>)>,
}

/// The actions' inputs, or the notice that says why this window cannot act: no view, no team, a
/// viewer, another folder, or the monitor not running yet (its store is published only after the
/// start reconcile, so nothing approves before).
fn act(app: &App) -> Result<Act, String> {
    let Some(tab) = &app.ai.monitor else {
        return Err(app.t("orch_monitor.act_closed").into());
    };
    let state = app.ai.mon_watch.state_dir();
    let lang = app.lang();
    #[cfg(test)]
    if let Some(h) = &app.ai.mon_watch.hooks {
        return Ok(Act {
            store: Arc::clone(&h.store),
            state,
            repo: tab.repo.clone(),
            work: h.work.clone(),
            pr: h.pr.clone(),
            run: h.run.clone(),
            pin: h.pin.clone(),
            identifiers: crate::orch::runtime::mon6_identifiers(&tab.repo, h.board.as_ref()),
            lang,
            task_board: h.task_board.clone(),
        });
    }
    let Some(o) = app.orch.get() else {
        return Err(app.t("orch_monitor.act_none").into());
    };
    if o.role() == Role::Viewer {
        return Err(app.t("orch_monitor.act_viewer").into());
    }
    if !o.serves(&tab.repo) {
        return Err(app.t("orch_monitor.act_other").into());
    }
    let (Some(store), Some(run)) = (o.monitor_store(), o.monitor_run_key()) else {
        return Err(app.t("orch_monitor.act_starting").into());
    };
    let work = WorkConfig::new(&state, &app.settings.team);
    let task_board = task_board(app, o, &work.dir);
    Ok(Act {
        store,
        state,
        repo: o.repo().to_path_buf(),
        // The settings the runtime's PR lane got (`Orchestrator::start_monitor`).
        pr: PrConfig::new(work.clone()),
        run,
        pin: o.tools().and_then(|t| t.latest_pinned_run()),
        // The scan's own set (the leader view's board): what the scan accepted is judged alike.
        identifiers: o.monitor_identifiers(),
        work,
        lang,
        task_board,
    })
}

/// Starts `work` as the window's job on `id`; `work` gets the job's cancel flag.
fn spawn_job(
    app: &mut App,
    id: &str,
    kind: JobKind,
    work: impl FnOnce(Arc<AtomicBool>) -> Done + Send + 'static,
) -> bool {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let started = std::thread::Builder::new()
        .name("vr-monitor-approve".into())
        .spawn(move || {
            let _ = tx.send(work(flag));
        });
    match started {
        Ok(thread) => {
            app.ai.mon_watch.job = Some(Job {
                proposal: id.to_owned(),
                kind,
                rx,
                thread,
                cancel,
            });
            true
        }
        Err(e) => {
            let note = app.tf(
                "orch_monitor.store_failed",
                &[("error", &sanitize(&e.to_string()))],
            );
            app.warn(note);
            false
        }
    }
}

/// Takes the result of a finished job: opens the confirm dialog after a check, says what a switch
/// or a landing did. True when a job ended.
fn finish_job(app: &mut App) -> bool {
    let done = match &app.ai.mon_watch.job {
        None => return false,
        Some(j) => match j.rx.try_recv() {
            Ok(d) => Some(d),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        },
    };
    let Some(job) = app.ai.mon_watch.job.take() else {
        return false;
    };
    let id = sanitize(&job.proposal);
    match done {
        None => {
            let n = app.tf("orch_monitor.job_failed", &[("id", &id)]);
            app.warn(n);
        }
        Some(Done::Checked(Err(e))) => app.warn(sanitize(&e)),
        Some(Done::Checked(Ok(c))) => match job.kind {
            JobKind::Switch => {
                let n = app.tf(
                    "orch_monitor.switched",
                    &[
                        ("id", &id),
                        ("dest", &dest_label(app.lang(), c.destination)),
                        ("hash", &short(&c.hash)),
                    ],
                );
                app.info(n);
            }
            _ => open_confirm(app, c),
        },
        Some(Done::Applied(notes)) => {
            for n in notes {
                if n.warn {
                    app.warn(sanitize(&n.text));
                } else {
                    app.info(sanitize(&n.text));
                }
            }
        }
    }
    app.ai.mon_watch.polled = None;
    app.dirty = true;
    true
}

fn short(hash: &str) -> String {
    hash.chars().take(12).collect()
}

fn dest_label(lang: Lang, d: Destination) -> &'static str {
    match d {
        Destination::Repo => i18n::t(lang, "orch_monitor.dest_repo"),
        Destination::Override => i18n::t(lang, "orch_monitor.dest_override"),
    }
}

fn other(d: Destination) -> Destination {
    match d {
        Destination::Repo => Destination::Override,
        Destination::Override => Destination::Repo,
    }
}

/// The wire name of a state (`gate-failed`, …).
fn state_name(s: ProposalState) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// One store write through the Owner handle, tried again once when another writer moved the
/// file on (the handle then holds the newer state and `edit` runs on it).
fn update(
    store: &Mutex<MonitorStore>,
    mut edit: impl FnMut(&mut MonitorFile),
) -> Result<(), MonStoreError> {
    let mut g = lock(store);
    match g.update(&mut edit) {
        Err(MonStoreError::Stale { .. }) => g.update(&mut edit).map(drop),
        r => r.map(drop),
    }
}

/// The ids of the `rules` findings accepted in scan `scan`.
fn rules_of(f: &MonitorFile, scan: &str) -> Vec<String> {
    f.findings
        .iter()
        .filter(|x| x.scan_id == scan && x.finding.class == FindingClass::Rules)
        .map(|x| x.finding.id.clone())
        .collect()
}

// ---------------------------------------------------------------- check (before the dialog)

/// Starts the check of `id` on `dest`'s base (`None`: the stored destination). `Check` opens the
/// confirm dialog after it, `Switch` only says what it stored.
fn start_check(app: &mut App, id: &str, dest: Option<Destination>, kind: JobKind) {
    let act = match act(app) {
        Ok(a) => a,
        Err(e) => return app.warn(e),
    };
    if let Some((busy, _)) = app.ai.mon_watch.busy() {
        let n = app.tf("orch_monitor.busy", &[("id", &sanitize(busy))]);
        return app.warn(n);
    }
    let shown_dest = {
        let g = lock(&act.store);
        let stored = g
            .data()
            .proposals
            .iter()
            .find(|p| p.proposal.id == id)
            .map(|p| p.proposal.destination);
        dest.or(stored).unwrap_or(Destination::Repo)
    };
    let job_id = id.to_owned();
    let work = move |_: Arc<AtomicBool>| Done::Checked(check(&act, &job_id, dest));
    if spawn_job(app, id, kind, work) {
        let n = app.tf(
            "orch_monitor.checking",
            &[
                ("id", &sanitize(id)),
                ("dest", &dest_label(app.lang(), shown_dest)),
            ],
        );
        app.info(n);
    }
}

/// The check (job thread): the stored body validated again on `dest`'s base, fetched now, then
/// stored with the destination, class, safety flag, blob oids and hash code computed; the
/// proposal waits for the user again. Refused when the body changed in the store meanwhile.
fn check(act: &Act, id: &str, dest: Option<Destination>) -> Result<Checked, String> {
    let lang = act.lang;
    let (stored, rules) = {
        let g = lock(&act.store);
        let f = g.data();
        let Some(r) = f.proposals.iter().find(|p| p.proposal.id == id) else {
            return Err(i18n::tf(lang, "orch_monitor.gone", &[("id", &id)]));
        };
        if !OPEN.contains(&r.state) {
            return Err(i18n::tf(
                lang,
                "orch_monitor.not_open",
                &[("id", &id), ("state", &state_name(r.state))],
            ));
        }
        (r.proposal.clone(), rules_of(f, &r.scan_id))
    };
    let dest = dest.unwrap_or(stored.destination);
    let ctx = ProposalContext {
        destination: dest,
        identifiers: &act.identifiers,
        rules_findings: &rules,
    };
    let invalid = |e: &dyn fmt::Display| {
        i18n::tf(
            lang,
            "orch_monitor.invalid",
            &[
                ("id", &id),
                ("dest", &dest_label(lang, dest)),
                ("error", &e.to_string()),
            ],
        )
    };
    let v = match dest {
        // The base the commit lands on: the run's branch head, or origin fetched now.
        Destination::Repo => {
            match mon_pr::validate_for_pr(&act.pr, &act.store, &act.run, &stored, &ctx, lang)? {
                Err(r) => return Err(invalid(&r)),
                Ok(v) => v,
            }
        }
        Destination::Override => {
            let Some(pin) = &act.pin else {
                return Err(i18n::t(lang, "orch_monitor.no_pin").to_owned());
            };
            let base =
                mon_validate::d2_base(&pin.source, &pin.commit, &stored.targets).map_err(|e| {
                    i18n::tf(
                        lang,
                        "orch_monitor.base_failed",
                        &[("id", &id), ("error", &e)],
                    )
                })?;
            mon_validate::validate_proposal(&stored, &base, &ctx).map_err(|r| invalid(&r))?
        }
    };
    let mut kept = false;
    update(&act.store, |f| {
        kept = false;
        if let Some(r) = f.proposals.iter_mut().find(|p| p.proposal.id == id)
            && OPEN.contains(&r.state)
            && r.proposal == stored
        {
            r.proposal = v.proposal.clone();
            r.state = ProposalState::Waiting;
            kept = true;
        }
    })
    .map_err(|e| {
        i18n::tf(
            lang,
            "orch_monitor.store_failed",
            &[("error", &e.to_string())],
        )
    })?;
    if !kept {
        return Err(i18n::tf(lang, "orch_monitor.changed", &[("id", &id)]));
    }
    Ok(Checked {
        id: id.to_owned(),
        hash: v.proposal.content_hash.clone(),
        destination: v.proposal.destination,
        kind: v.proposal.kind,
        blobs: v.proposal.target_blobs.clone(),
        safety: v.safety_lines,
    })
}

// ---------------------------------------------------------------- the confirm dialog

/// Opens the confirm dialog of a checked proposal: destination, files with their blob oids, the
/// content hash and, when flagged, the safety band with the lines it concerns. Cancel is the
/// button selected first. Not over another dialog, not when the view is gone.
fn open_confirm(app: &mut App, c: Checked) {
    let id = sanitize(&c.id);
    if !shown(app) || app.dialog.is_some() {
        let n = app.tf("orch_monitor.ready", &[("id", &id)]);
        return app.info(n);
    }
    let mut lines: Vec<String> = Vec::new();
    if !c.safety.is_empty() {
        lines.push(format!("⚠ {}", app.t("orch_monitor.band")));
        for s in c.safety.iter().take(SAFETY_SHOWN) {
            let text: String = s.text.trim().chars().take(SAFETY_LINE).collect();
            lines.push(app.tf(
                "orch_monitor.confirm_safety_line",
                &[
                    ("file", &sanitize(&s.target)),
                    ("line", &s.line),
                    ("text", &sanitize(&text)),
                ],
            ));
        }
        lines.push(String::new());
    }
    let (title, buttons, cancel) = match c.kind {
        ProposalKind::Code => {
            let act = match act(app) {
                Ok(a) => a,
                Err(e) => return app.warn(e),
            };
            let dir = sanitize(&act.work.dir.display().to_string());
            if act.task_board.is_none() {
                let n = app.tf("orch_monitor.code_no_board", &[("id", &id), ("dir", &dir)]);
                return app.warn(n);
            }
            lines.push(app.tf("orch_monitor.confirm_task", &[("dir", &dir)]));
            (
                app.tf("orch_monitor.confirm_task_title", &[("id", &id)]),
                vec![
                    app.t("orch_monitor.btn_task"),
                    app.t("orch_monitor.btn_cancel"),
                ],
                1,
            )
        }
        ProposalKind::Text => {
            lines.push(app.tf(
                "orch_monitor.confirm_dest",
                &[("dest", &dest_label(app.lang(), c.destination))],
            ));
            let switch = match c.destination {
                Destination::Repo => app.t("orch_monitor.btn_to_override"),
                Destination::Override => app.t("orch_monitor.btn_to_repo"),
            };
            (
                app.tf("orch_monitor.confirm_title", &[("id", &id)]),
                vec![
                    app.t("orch_monitor.btn_approve"),
                    switch,
                    app.t("orch_monitor.btn_cancel"),
                ],
                2,
            )
        }
    };
    lines.push(app.t("orch_monitor.confirm_files").to_owned());
    for (t, b) in &c.blobs {
        lines.push(format!("  {}  blob {}", sanitize(t), short(b)));
    }
    lines.push(app.tf("orch_monitor.confirm_hash", &[("hash", &short(&c.hash))]));
    let mut dialog = ConfirmDialog::new(title, lines.join("\n"), &buttons);
    dialog.selected = cancel;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::MonitorApprove {
            id: c.id,
            hash: c.hash,
            destination: c.destination,
            blobs: c.blobs,
            kind: c.kind,
        },
    );
}

/// A button of the confirm dialog: 0 approves (creates the task for code), 1 of a text proposal
/// switches the destination (checked again, then the dialog reopens), anything else cancels.
pub fn answer_confirm(
    app: &mut App,
    id: &str,
    hash: &str,
    destination: Destination,
    blobs: &BTreeMap<String, String>,
    kind: ProposalKind,
    button: usize,
) {
    match (kind, button) {
        (_, 0) => approve_confirmed(app, id, hash, destination, blobs),
        (ProposalKind::Text, 1) => {
            start_check(app, id, Some(other(destination)), JobKind::Check);
        }
        _ => {}
    }
}

/// The confirm dialog's Approve (the user's keypress and yes, AC-M9): the only place a
/// [`UserApproval`] is built. It binds exactly the body the dialog showed (id, hash,
/// destination, blobs, still waiting in the store); the proposal is marked `applying` in the same
/// store write and the approval moves into the job thread, where it ends with the job.
/// Refused while a job runs, in a window that cannot act, when the stored body moved on since
/// the dialog opened (the user presses `a` again), and for D1 while monitoring is off (AC-M3) or
/// another text proposal is being committed (one commit on the work clone at a time).
pub fn approve_confirmed(
    app: &mut App,
    id: &str,
    hash: &str,
    destination: Destination,
    blobs: &BTreeMap<String, String>,
) {
    if !app.active_place().is_local() {
        return;
    }
    if let Some((busy, _)) = app.ai.mon_watch.busy() {
        let n = app.tf("orch_monitor.busy", &[("id", &sanitize(busy))]);
        return app.warn(n);
    }
    let act = match act(app) {
        Ok(a) => a,
        Err(e) => return app.warn(e),
    };
    let lang = act.lang;
    let has_board = act.task_board.is_some();
    let mut approval: Option<UserApproval> = None;
    let mut why: Option<String> = None;
    let written = update(&act.store, |f| {
        approval = None;
        why = None;
        let on = f.state.on;
        // One D1 commit at a time on the work clone (the monitor thread's or this window's).
        let landing = f
            .proposals
            .iter()
            .find(|p| {
                p.proposal.id != id
                    && p.state == ProposalState::Applying
                    && p.proposal.kind == ProposalKind::Text
                    && p.proposal.destination == Destination::Repo
            })
            .map(|p| p.proposal.id.clone());
        let Some(r) = f.proposals.iter_mut().find(|p| p.proposal.id == id) else {
            why = Some(i18n::tf(lang, "orch_monitor.gone", &[("id", &id)]));
            return;
        };
        let p = &r.proposal;
        let same = r.state == ProposalState::Waiting
            && p.content_hash == hash
            && p.destination == destination
            && &p.target_blobs == blobs
            && mon_validate::content_hash(p) == p.content_hash;
        if !same {
            why = Some(i18n::tf(lang, "orch_monitor.changed", &[("id", &id)]));
            return;
        }
        if p.kind == ProposalKind::Code && !has_board {
            let dir = act.work.dir.display().to_string();
            why = Some(i18n::tf(
                lang,
                "orch_monitor.code_no_board",
                &[("id", &id), ("dir", &dir)],
            ));
            return;
        }
        if p.kind == ProposalKind::Text && destination == Destination::Repo {
            // AC-M3: with monitoring off nothing is committed to the plugin repository.
            if !on {
                why = Some(i18n::tf(lang, "orch_monitor.pr_off", &[("id", &id)]));
                return;
            }
            if let Some(other) = &landing {
                why = Some(i18n::tf(lang, "orch_monitor.busy", &[("id", other)]));
                return;
            }
        }
        approval = Some(UserApproval::from_confirm_dialog(p));
        r.state = ProposalState::Applying;
    });
    if let Err(e) = written {
        let n = app.tf(
            "orch_monitor.store_failed",
            &[("error", &sanitize(&e.to_string()))],
        );
        return app.warn(n);
    }
    if let Some(why) = why {
        refresh_now(app);
        return app.warn(sanitize(&why));
    }
    let Some(approval) = approval else {
        return;
    };
    let job_id = id.to_owned();
    let job_act = act.clone();
    if !spawn_job(app, id, JobKind::Apply, move |cancel| {
        Done::Applied(apply(&job_act, approval, &job_id, cancel))
    }) {
        // The approval died with the closure; the proposal waits again.
        let _ = update(&act.store, |f| {
            set_state(f, id, ProposalState::Applying, ProposalState::Waiting)
        });
    }
    refresh_now(app);
}

/// Sets `id`'s state to `to` when it is `from`.
fn set_state(f: &mut MonitorFile, id: &str, from: ProposalState, to: ProposalState) {
    if let Some(r) = f
        .proposals
        .iter_mut()
        .find(|p| p.proposal.id == id && p.state == from)
    {
        r.state = to;
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The landing (job thread), by class and approved destination. The approval is checked again
/// against the stored body and the current base by each path (`check_approval`), so nothing the
/// store holds is trusted on its own (SEC-M4, SEC-M12).
fn apply(act: &Act, approval: UserApproval, id: &str, cancel: Arc<AtomicBool>) -> Vec<Note> {
    let lang = act.lang;
    let (stored, rules, findings) = {
        let g = lock(&act.store);
        let f = g.data();
        match f.proposals.iter().find(|p| p.proposal.id == id) {
            Some(r) if r.state == ProposalState::Applying => (
                r.proposal.clone(),
                rules_of(f, &r.scan_id),
                f.findings
                    .iter()
                    .map(|x| x.finding.clone())
                    .collect::<Vec<Finding>>(),
            ),
            _ => return vec![warn(i18n::tf(lang, "orch_monitor.gone", &[("id", &id)]))],
        }
    };
    let ctx = ProposalContext {
        destination: approval.destination(),
        identifiers: &act.identifiers,
        rules_findings: &rules,
    };
    let back = |to: ProposalState| {
        let _ = update(&act.store, |f| {
            set_state(f, id, ProposalState::Applying, to)
        });
    };
    match (stored.kind, approval.destination()) {
        (ProposalKind::Code, _) => {
            let Some((feature, board_lock)) = &act.task_board else {
                back(ProposalState::Waiting);
                let dir = act.work.dir.display().to_string();
                return vec![warn(i18n::tf(
                    lang,
                    "orch_monitor.code_no_board",
                    &[("id", &id), ("dir", &dir)],
                ))];
            };
            let made = crate::orch::mon_task::create_task(
                &act.work.dir,
                feature,
                Access::Owner(Arc::clone(board_lock)),
                &approval,
                &stored,
                &findings,
                now_unix(),
            );
            match made {
                Ok(c) => {
                    back(ProposalState::Task);
                    vec![info(i18n::tf(
                        lang,
                        "orch_monitor.task_added",
                        &[("id", &id), ("row", &c.row_id), ("file", &c.data_file)],
                    ))]
                }
                Err(e) => {
                    back(ProposalState::Waiting);
                    vec![warn(i18n::tf(
                        lang,
                        "orch_monitor.task_failed",
                        &[("id", &id), ("error", &e.to_string())],
                    ))]
                }
            }
        }
        // D-WS2-8: one more commit on the run's pull request branch, never the plugin branch.
        (ProposalKind::Text, Destination::Repo) => {
            let gate = PluginCheck {
                cancel: Some(Arc::clone(&cancel)),
                ..PluginCheck::default()
            };
            let scratch = act.state.join(mon_override::TEAM_DIR);
            let job = PrJob {
                cfg: &act.pr,
                store: &act.store,
                run: &act.run,
                gate: &gate,
                scratch: &scratch,
                lang,
                cancel: &cancel,
            };
            notes_of(mon_pr::commit(&job, id, How::Approved(&approval, ctx)))
        }
        (ProposalKind::Text, Destination::Override) => {
            let Some(pin) = &act.pin else {
                back(ProposalState::Waiting);
                return vec![warn(i18n::t(lang, "orch_monitor.no_pin").to_owned())];
            };
            let base = match mon_validate::d2_base(&pin.source, &pin.commit, &stored.targets) {
                Ok(b) => b,
                Err(e) => {
                    back(ProposalState::Waiting);
                    return vec![warn(i18n::tf(
                        lang,
                        "orch_monitor.base_failed",
                        &[("id", &id), ("error", &e)],
                    ))];
                }
            };
            let origin = match mon_store::repo_key(&act.repo) {
                Ok(k) => k,
                Err(e) => {
                    back(ProposalState::Waiting);
                    return vec![warn(i18n::tf(
                        lang,
                        "orch_monitor.override_failed",
                        &[("id", &id), ("error", &e)],
                    ))];
                }
            };
            let at: String = crate::orch::mon_task::approved_time(now_unix())
                .chars()
                .take(16)
                .collect();
            let d2 = D2Apply {
                approval: &approval,
                stored: &stored,
                base: &base,
                ctx: &ctx,
                findings: &findings,
                at: &at,
                origin: &origin,
            };
            match mon_override::apply_d2(&act.state, &d2) {
                Ok(a) => {
                    back(ProposalState::Override);
                    let mut out = vec![info(i18n::tf(
                        lang,
                        "orch_monitor.override_added",
                        &[("id", &id), ("n", &a.n)],
                    ))];
                    if let Err(e) = a.proposal_file {
                        out.push(warn(i18n::tf(
                            lang,
                            "orch_monitor.override_file_failed",
                            &[("n", &a.n), ("error", &e)],
                        )));
                    }
                    out
                }
                Err(OverrideError::Approval(ApprovalError::Stale(t))) => {
                    back(ProposalState::Stale);
                    vec![warn(i18n::tf(
                        lang,
                        "orch_monitor.override_stale",
                        &[("id", &id), ("targets", &t.join(", "))],
                    ))]
                }
                Err(e) => {
                    back(ProposalState::Waiting);
                    vec![warn(i18n::tf(
                        lang,
                        "orch_monitor.override_failed",
                        &[("id", &id), ("error", &e)],
                    ))]
                }
            }
        }
    }
}

/// `r` / `d` on a proposal `in PR` (job thread): its revert commit on the run's pull request
/// branch, checked and pushed like any commit (`mon_pr::revert`, AC-M4); after `d` the
/// proposal, waiting again, is checked on the user-level override's base and stored so, as the
/// switch does. `cancel` stops the plugin's check at quit.
fn revert(act: &Act, id: &str, then: &Then, cancel: Arc<AtomicBool>) -> Vec<Note> {
    let lang = act.lang;
    let gate = PluginCheck {
        cancel: Some(Arc::clone(&cancel)),
        ..PluginCheck::default()
    };
    let scratch = act.state.join(mon_override::TEAM_DIR);
    let job = PrJob {
        cfg: &act.pr,
        store: &act.store,
        run: &act.run,
        gate: &gate,
        scratch: &scratch,
        lang,
        cancel: &cancel,
    };
    let mut out = match mon_pr::revert(&job, id, then) {
        Ok(notes) => notes_of(notes),
        Err(e) => return vec![warn(e)],
    };
    if *then == Then::Unpublish {
        match check(act, id, Some(Destination::Override)) {
            Ok(c) => out.push(info(i18n::tf(
                lang,
                "orch_monitor.switched",
                &[
                    ("id", &id),
                    ("dest", &dest_label(lang, c.destination)),
                    ("hash", &short(&c.hash)),
                ],
            ))),
            Err(e) => out.push(warn(e)),
        }
    }
    out
}

/// Starts the revert of `id` (`in PR`) as the window's job. Refused while any job runs: a
/// revert uses the work clone a check or a commit may be using.
fn start_revert(app: &mut App, id: &str, then: Then) {
    let act = match act(app) {
        Ok(a) => a,
        Err(e) => return app.warn(e),
    };
    if let Some((busy, _)) = app.ai.mon_watch.busy() {
        let n = app.tf("orch_monitor.busy", &[("id", &sanitize(busy))]);
        return app.warn(n);
    }
    let job_id = id.to_owned();
    spawn_job(app, id, JobKind::Revert, move |cancel| {
        Done::Applied(revert(&act, &job_id, &then, cancel))
    });
    refresh_now(app);
}

// ---------------------------------------------------------------- the keys

fn pick_proposal(app: &mut App) {
    let n = app.t("orch_monitor.pick_proposal");
    app.info(n);
}

/// `a`: checks the selected proposal on its destination's base; the confirm dialog follows.
fn approve_key(app: &mut App) {
    let Sel::Proposal {
        id,
        state,
        kind,
        destination,
    } = selected(app)
    else {
        return pick_proposal(app);
    };
    if !OPEN.contains(&state) {
        let n = app.tf(
            "orch_monitor.not_open",
            &[("id", &sanitize(&id)), ("state", &state_name(state))],
        );
        return app.info(n);
    }
    // A code proposal with no task board here is refused before any fetch or check.
    if kind == ProposalKind::Code && can_act(app) && !has_task_board(app) {
        let dir = sanitize(&work_dir(app).display().to_string());
        let n = app.tf(
            "orch_monitor.code_no_board",
            &[("id", &sanitize(&id)), ("dir", &dir)],
        );
        return app.warn(n);
    }
    // AC-M3: no commit to the plugin repository while monitoring is off (as the view last read
    // it; the Approve checks the store again).
    if kind == ProposalKind::Text
        && destination == Destination::Repo
        && can_act(app)
        && !app.ai.mon_watch.file().state.on
    {
        let n = app.tf("orch_monitor.pr_off", &[("id", &sanitize(&id))]);
        return app.warn(n);
    }
    start_check(app, &id, None, JobKind::Check);
}

/// The ai-dev-team work clone the actions use.
fn work_dir(app: &App) -> PathBuf {
    #[cfg(test)]
    if let Some(h) = &app.ai.mon_watch.hooks {
        return h.work.dir.clone();
    }
    WorkConfig::new(&app.ai.mon_watch.state_dir(), &app.settings.team).dir
}

/// `d` and `team.monitor_destination`: the selected text proposal checked on the other
/// destination's base and stored so (AC-M12: re-validated and re-hashed before approve runs).
/// A proposal `in PR` is first reverted on its pull request branch, then switched to the
/// user-level override (D-WS2-8).
fn destination_key(app: &mut App) {
    let Sel::Proposal {
        id,
        state,
        kind,
        destination,
    } = selected(app)
    else {
        return pick_proposal(app);
    };
    if kind != ProposalKind::Text {
        let n = app.t("orch_monitor.pick_text");
        return app.info(n);
    }
    if state == ProposalState::InPr {
        return start_revert(app, &id, Then::Unpublish);
    }
    if !OPEN.contains(&state) {
        let n = app.tf(
            "orch_monitor.not_open",
            &[("id", &sanitize(&id)), ("state", &state_name(state))],
        );
        return app.info(n);
    }
    start_check(app, &id, Some(other(destination)), JobKind::Switch);
}

/// `team.monitor_destination`: [`destination_key`] on the shown view's selection.
pub fn destination(app: &mut App) {
    if !app.active_place().is_local() {
        return;
    }
    if !shown(app) {
        let n = app.t("orch_monitor.act_closed");
        return app.info(n);
    }
    destination_key(app);
}

/// `r`: asks for the optional reason of a reject (of a proposal `in PR` too: its revert).
fn reject_key(app: &mut App) {
    let Sel::Proposal { id, state, .. } = selected(app) else {
        return pick_proposal(app);
    };
    if !OPEN.contains(&state) && state != ProposalState::InPr {
        let n = app.tf(
            "orch_monitor.not_open",
            &[("id", &sanitize(&id)), ("state", &state_name(state))],
        );
        return app.info(n);
    }
    if let Err(e) = act(app) {
        return app.warn(e);
    }
    let title = app.tf("orch_monitor.reject_title", &[("id", &sanitize(&id))]);
    let label = app.t("orch_monitor.reject_label");
    app.open_dialog(
        DialogWidget::Prompt(PromptDialog::new(title, label, "")),
        DialogAction::MonitorReject { id },
    );
}

/// The reject prompt was submitted (an empty text is no reason): the proposal is `rejected` with
/// the reason, which the next draft digest lists (`mon_run`). Not for the proposal a job works on.
/// A proposal `in PR` is rejected by its revert commit (AC-M4), a job of its own.
pub fn reject_confirmed(app: &mut App, id: &str, text: &str) {
    if !app.active_place().is_local() {
        return;
    }
    let act = match act(app) {
        Ok(a) => a,
        Err(e) => return app.warn(e),
    };
    let reason: String = text.trim().chars().take(REASON_MAX).collect();
    let in_pr = lock(&act.store)
        .data()
        .proposals
        .iter()
        .any(|p| p.proposal.id == id && p.state == ProposalState::InPr);
    if in_pr {
        let reason = (!reason.is_empty()).then_some(reason);
        return start_revert(app, id, Then::Reject(reason));
    }
    if app.ai.mon_watch.busy().is_some_and(|(p, _)| p == id) {
        let n = app.tf("orch_monitor.busy", &[("id", &sanitize(id))]);
        return app.warn(n);
    }
    let mut found = None;
    let written = update(&act.store, |f| {
        found = None;
        if let Some(r) = f.proposals.iter_mut().find(|p| p.proposal.id == id) {
            found = Some(r.state);
            if OPEN.contains(&r.state) {
                r.state = ProposalState::Rejected;
                r.reject_reason = (!reason.is_empty()).then(|| reason.clone());
            }
        }
    });
    let id = sanitize(id);
    match (written, found) {
        (Err(e), _) => {
            let n = app.tf(
                "orch_monitor.store_failed",
                &[("error", &sanitize(&e.to_string()))],
            );
            app.warn(n);
        }
        (Ok(()), None) => {
            let n = app.tf("orch_monitor.gone", &[("id", &id)]);
            app.warn(n);
        }
        (Ok(()), Some(s)) if !OPEN.contains(&s) => {
            let n = app.tf(
                "orch_monitor.not_open",
                &[("id", &id), ("state", &state_name(s))],
            );
            app.warn(n);
        }
        (Ok(()), Some(_)) => {
            let n = app.tf("orch_monitor.rejected", &[("id", &id)]);
            app.info(n);
        }
    }
    refresh_now(app);
}

/// `x`: asks before an override entry is removed.
fn remove_key(app: &mut App) {
    match selected(app) {
        Sel::Override(n) => {
            let title = app.tf("orch_monitor.remove_title", &[("n", &n)]);
            let message = app.t("orch_monitor.remove_message");
            let mut dialog = ConfirmDialog::new(
                title,
                message,
                &[
                    app.t("orch_monitor.btn_remove"),
                    app.t("orch_monitor.btn_cancel"),
                ],
            );
            dialog.selected = 1;
            app.open_dialog(
                DialogWidget::Confirm(dialog),
                DialogAction::MonitorRemoveOverride { n },
            );
        }
        Sel::Dropped => {
            let file = app
                .ai
                .mon_watch
                .state_dir()
                .join(mon_override::TEAM_DIR)
                .join(mon_override::OVERRIDES_FILE);
            let n = app.tf(
                "orch_monitor.dropped_note",
                &[("file", &sanitize(&file.display().to_string()))],
            );
            app.info(n);
        }
        _ => {
            let n = app.t("orch_monitor.pick_override");
            app.info(n);
        }
    }
}

/// Remove was chosen: `OVR-<n>` and its index line go (the next leader start no longer gets it).
pub fn remove_confirmed(app: &mut App, n: u32) {
    if !app.active_place().is_local() {
        return;
    }
    let state = app.ai.mon_watch.state_dir();
    let note = match mon_override::remove(&state, n) {
        Ok(true) => app.tf("orch_monitor.removed", &[("n", &n)]),
        Ok(false) => app.tf("orch_monitor.remove_gone", &[("n", &n)]),
        Err(e) => {
            let n = app.tf(
                "orch_monitor.remove_failed",
                &[("n", &n), ("error", &sanitize(&e.to_string()))],
            );
            app.warn(n);
            return refresh_now(app);
        }
    };
    app.info(note);
    refresh_now(app);
}

// ---------------------------------------------------------------- the switch

/// `Team: Monitor On/Off` (AC-M1, SEC-M10): flips the repo's switch in the monitor store. Only
/// the window that holds the orchestrator lock writes, through the runtime's one Owner handle
/// when its monitor runs; a viewer window (another vr-ide orchestrates) and a window with no team
/// runtime get a notice and write nothing. The command refuses a remote window and an active SSH
/// place before this runs.
pub fn toggle(app: &mut App) {
    switch(app, None);
}

/// `/team monitor on|off`: the same write as [`toggle`] with the wanted value (`None` flips).
pub fn switch(app: &mut App, want: Option<bool>) {
    // One write for both ways: an explicit value is set, no value flips what is on disk.
    let apply = |s: &mut MonitorStore| match want {
        Some(on) => s.set_on(on).map(|_| on),
        None => s.toggle(),
    };
    if !app.active_place().is_local() {
        return;
    }
    let (repo, lock, runtime_store) = match app.orch.get() {
        None => {
            let note = app.t("orch_monitor.toggle_none");
            app.info(note);
            return;
        }
        Some(o) => match o.lock() {
            Some(l) => (o.repo().to_path_buf(), l.clone(), o.monitor_store()),
            // No lock: another vr-ide orchestrates this repo.
            None => {
                let note = app.t("orch_monitor.toggle_viewer");
                app.info(note);
                return;
            }
        },
    };
    let result = match runtime_store {
        // The runtime's handle: no second Owner open (it would reset approvals).
        Some(store) => {
            let mut g = self::lock(&store);
            match apply(&mut g) {
                Err(MonStoreError::Stale { .. }) => apply(&mut g),
                r => r,
            }
        }
        None => {
            let state = app.ai.mon_watch.state_dir();
            let w = &mut app.ai.mon_watch;
            if w.owner
                .as_ref()
                .is_none_or(|(held, _)| !Arc::ptr_eq(held, &lock) || !lock.held())
            {
                match MonitorStore::open(&state, &repo, Access::Owner(lock.clone())) {
                    Ok(s) => w.owner = Some((lock, s)),
                    Err(e) => {
                        w.owner = None;
                        return failed(app, &e);
                    }
                }
            }
            let Some((_, store)) = &mut w.owner else {
                return;
            };
            // Another writer moved the file on since this handle read it: the handle holds the
            // newer state now and the flip is made on that.
            match apply(store) {
                Err(MonStoreError::Stale { .. }) => apply(store),
                r => r,
            }
        }
    };
    match result {
        Ok(on) => {
            let note = if on {
                app.t("orch_monitor.switched_on")
            } else {
                app.t("orch_monitor.switched_off")
            };
            app.info(note);
            refresh(app, &repo);
        }
        Err(e) => failed(app, &e),
    }
    app.dirty = true;
}

/// D-WS2-5, AC-T1: the status bar's monitor mark (` Monitor ON `, or ` MON ` when the bar is
/// narrow) while the team repo of this window has its monitor on, as the last poll or toggle
/// read it; `None` when it is off, there is no team runtime, the window is remote, or even the
/// short form would leave the bar under 12 cells. Read on every frame from memory only.
pub fn indicator(app: &App, width: u16) -> Option<String> {
    if !app.active_place().is_local() {
        return None;
    }
    let repo = app.orch.get()?.repo();
    if !app.ai.mon_watch.shows_on(repo) {
        return None;
    }
    let cells = |s: &str| ratatui::text::Span::raw(s).width();
    let full = format!(" {} ", app.t("orch_monitor.indicator"));
    let short = format!(" {} ", app.t("orch_monitor.indicator_short"));
    let width = usize::from(width);
    if cells(&full) + 30 <= width {
        Some(full)
    } else if cells(&short) + 12 <= width {
        Some(short)
    } else {
        None
    }
}

fn failed(app: &mut App, e: &MonStoreError) {
    let note = app.tf(
        "orch_monitor.toggle_failed",
        &[("error", &sanitize(&e.to_string()))],
    );
    app.warn(note);
}

#[cfg(test)]
#[path = "monitor_approve_tests.rs"]
mod approve_tests;
