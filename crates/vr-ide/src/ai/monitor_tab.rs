//! The read-only Monitor view of the AI panel (P3 M8, AC-M1, AC-M8, AC-M14, SEC-M10): the
//! monitor store of the repo (`<state>/team/monitor/<repo key>/monitor.json`) read through a
//! viewer handle (`Access::ReadOnly`: nothing is written, created or moved on disk), shown as the
//! state header, the findings and the proposals, with a detail pane per item.
//!
//! Like the Board view it takes the place of the session grid while shown, the tab bar stays, and
//! it steps aside when the panel moves on ([`sync`]). It is local-only: the place table refuses
//! `team.monitor` and `team.monitor_toggle` in a remote window, the commands refuse while an SSH
//! place is active, and every entry here returns first in a remote window.
//!
//! Nothing in the view changes the store: no key approves, rejects or toggles (M9 adds approval
//! in its own dialog). The one writer is [`toggle`], the "Team: Monitor On/Off" command, which
//! goes through an owner handle and only in the window that holds the orchestrator lock; a second
//! vr-ide on the repo (the viewer, AC-O12) gets a notice and writes nothing.
//!
//! The notice (AC-M8): [`poll`] reads the store at most once per [`POLL`] while the view is shown
//! or a team runtime exists for the window, and says once per proposal id when a proposal that
//! was not there at the first read is waiting. The decision is made here, in code: which ids
//! were seen is data, never something the model is asked about.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind as MK};

use crate::app::{App, Focus};
use crate::orch::mon_model::{AckOutcome, FindingClass, FindingRecord};
use crate::orch::mon_model::{ProposalRecord, ProposalState};
use crate::orch::mon_store::{MonStoreError, MonitorFile, MonitorStore};
use crate::orch::store::{Access, OrchestratorLock};
use crate::ui::safe_text::sanitize;

/// Least time between two reads of the store.
pub const POLL: Duration = Duration::from_secs(2);
/// Leader checkpoints a run-fix may stay open before the view flags it (AC-M6).
pub const UNACKED_AT: u32 = 2;

// ---------------------------------------------------------------- what the store holds, as rows

/// One selectable row of the view.
#[derive(Debug, Clone, Copy)]
pub enum Item<'a> {
    Finding(&'a FindingRecord),
    Proposal(&'a ProposalRecord),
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

/// The monitor store as this window reads it, and the notice book. One per window
/// (`AiPanel::mon_watch`); the view and the notice share it, so the file is read once per poll.
#[derive(Debug, Default)]
pub struct Watch {
    /// Tests: the state folder to use instead of vr-ide's own.
    state: Option<PathBuf>,
    repo: Option<PathBuf>,
    store: Option<MonitorStore>,
    /// The owner handle of [`toggle`] with the lock it was opened on. A second owner open resets
    /// approvals (`mon_store`), so the toggle does not open one per call; but the handle is only
    /// good while that lock is the runtime's current one and still held (a stopped and restarted
    /// team runtime has another), so it is reopened when either changes.
    owner: Option<(Arc<OrchestratorLock>, MonitorStore)>,
    file: MonitorFile,
    /// Why the store could not be read (corrupt, unknown schema, foreign owner, a link).
    error: Option<String>,
    /// Proposal ids already seen; `None` until the first read that worked (nothing is announced
    /// for what was there before this window looked).
    seen: Option<BTreeSet<String>>,
    notes: Vec<String>,
    polled: Option<Instant>,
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

    fn state_dir(&self) -> PathBuf {
        self.state.clone().unwrap_or_else(vr_config::state_dir)
    }

    pub fn file(&self) -> &MonitorFile {
        &self.file
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Forgets the repo's store (the window went remote, the repo changed); keeps the test
    /// state folder and the owner handle of another repo out of the way.
    fn forget(&mut self) {
        *self = Watch {
            state: self.state.take(),
            ..Watch::default()
        };
    }

    /// Reads the store of `repo` (opens it the first time); true when what the view shows changed.
    fn read(&mut self, repo: &Path) -> bool {
        if self.repo.as_deref() != Some(repo) {
            let owner = self.owner.take();
            self.forget();
            self.owner = owner;
            self.repo = Some(repo.to_path_buf());
        }
        let state = self.state_dir();
        let before = (std::mem::take(&mut self.file), self.error.take());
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
        (self.file.clone(), self.error.clone()) != before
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
    /// Index into [`items`] of the selected row.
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

/// UI tick: reads the store while the view is shown or a team runtime exists for this window.
/// True when the screen must be redrawn.
pub fn poll(app: &mut App, now: Instant) -> bool {
    sync(app);
    if !app.active_place().is_local() {
        // A view or reader left over from before the window became remote reads nothing more.
        let had = app.ai.monitor.is_some();
        app.ai.mon_watch.forget();
        if had {
            close(app);
        }
        return had;
    }
    let repo = match (&app.ai.monitor, app.orch.get()) {
        (Some(t), _) => t.repo.clone(),
        (None, Some(o)) => o.repo().to_path_buf(),
        (None, None) => return false,
    };
    let w = &mut app.ai.mon_watch;
    if w.polled
        .is_some_and(|t| now.saturating_duration_since(t) < POLL)
    {
        return false;
    }
    w.polled = Some(now);
    let changed = refresh(app, &repo);
    changed && app.ai.visible && app.ai.monitor.is_some()
}

/// Keys while the view is shown: Esc goes back (the detail, then the view), ↑↓ and the page keys
/// move or scroll, Enter opens or closes the detail, the global keys of `team.*` commands run
/// them; every other key is taken (the session behind is not typed into). No key changes the
/// store.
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
    let len = items(app.ai.mon_watch.file()).len();
    let Some(tab) = &mut app.ai.monitor else {
        return false;
    };
    let page = tab.page.get().max(1) as isize;
    let plain = key.modifiers.difference(KeyModifiers::SHIFT).is_empty();
    let mut closed = false;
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
        _ => {}
    }
    if closed {
        close(app);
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
    let len = items(app.ai.mon_watch.file()).len();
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

// ---------------------------------------------------------------- the switch

/// `Team: Monitor On/Off` (AC-M1, SEC-M10): flips the repo's switch in the monitor store. Only
/// the window that holds the orchestrator lock writes; a viewer window (another vr-ide
/// orchestrates) and a window with no team runtime get a notice and write nothing. The command
/// refuses a remote window and an active SSH place before this runs.
pub fn toggle(app: &mut App) {
    if !app.active_place().is_local() {
        return;
    }
    let (repo, lock) = match app.orch.get() {
        None => {
            let note = app.t("orch_monitor.toggle_none");
            app.info(note);
            return;
        }
        Some(o) => match o.lock() {
            Some(l) => (o.repo().to_path_buf(), l.clone()),
            // No lock: another vr-ide orchestrates this repo.
            None => {
                let note = app.t("orch_monitor.toggle_viewer");
                app.info(note);
                return;
            }
        },
    };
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
    let mut result = store.toggle();
    // Another writer moved the file on since this handle read it: the handle holds the newer
    // state now and the flip is made on that.
    if matches!(result, Err(MonStoreError::Stale { .. })) {
        result = store.toggle();
    }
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

fn failed(app: &mut App, e: &MonStoreError) {
    let note = app.tf(
        "orch_monitor.toggle_failed",
        &[("error", &sanitize(&e.to_string()))],
    );
    app.warn(note);
}
