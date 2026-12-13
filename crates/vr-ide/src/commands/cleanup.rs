//! Disk Cleanup (02_plan-cleanup.md §3, D129, AC-C1', AC-C3, D-WS2-7, AC-D1..D4): the
//! `cleanup.open` command, the view's state and the two passes it starts on worker threads.
//!
//! vr-ide code decides every step (USER-13): the scan lists what the categories found
//! (`off` never, `auto` checked, `ask` unchecked, blocked rows never checkable); nothing is
//! removed before the user's answer to the confirm dialog, which names every item that was
//! not checked by default; the confirmed run removes exactly the items that dialog listed,
//! one at a time, each through its category with the command the view showed, inside the
//! run's time box and the engine's throttle, logged before and after.
//!
//! **Clean all** (D-WS2-7) takes every item that can be checked, whatever is checked: the
//! regenerable ones (preselected, `auto`, D128) first, then those that may hold data (`ask`).
//! It always asks once first (D129), with the count and the total size, Cancel selected; when
//! some may hold data the dialog also names each of them with its size and offers only the
//! regenerable ones. Each item's freed size is measured around its removal
//! ([`cat::Category::reading`]), never taken from the estimate, and never more than the item
//! holds.
//!
//! Both passes take the per-user run lock (one cleanup pass per user across windows, SEC-C5),
//! run at nice 19 / idle IO and do every file and process step off the UI thread; the UI
//! thread only moves messages into the view ([`poll`]).
//!
//! LocalOnly: the command is refused while an SSH place is active (place table), the view is
//! neither drawn nor given keys then, and the welcome screen shows no button.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::dialog::DialogAction;
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::{App, Focus, NoticeLevel};
use crate::cleanup::cat::{
    self, Category, Cx, Item, Listing, Moment, Outcome, Owner, Reading, Row, ToolEnv,
};
use crate::cleanup::probe::{Clock, Probes};
use crate::cleanup::throttle::{Flow, Gate};
use crate::cleanup::{self as engine, Ctx, fsx, lock, log, prio};
use crate::i18n::{self, Lang};
use crate::supervise::watchdog::Watchdog;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};

/// The command id (palette "Disk Cleanup…", the welcome button; no default key, USER-5).
pub const OPEN: &str = "cleanup.open";

pub const COMMANDS: &[CommandSpec] = &[CommandSpec {
    name: OPEN,
    title: "Disk Cleanup…",
    run: open,
}];

/// What the window keeps for Disk Cleanup (one field of [`App`]).
#[derive(Default)]
pub struct CleanupUi {
    pub view: Option<View>,
    /// The low free space notice was shown in this session (02_plan-cleanup.md §3).
    pub floor_noticed: bool,
    /// A scan stopped by Esc that still holds the run lock until its next batch ([`poll`] joins
    /// it; a scan asked for meanwhile waits for it).
    finishing: Option<Worker>,
    /// Test seam: what the next opened view scans with.
    #[cfg(test)]
    pub(crate) seams: Option<Seams>,
}

/// What a view's passes run with: the categories, the environment tools are found in, the
/// clock and machine readings, and vr-ide's state folder (None: nothing can run).
#[derive(Clone)]
pub struct Seams {
    pub cats: Vec<&'static dyn Category>,
    pub env: ToolEnv,
    pub clock: Arc<dyn Clock>,
    pub probes: Arc<dyn Probes>,
    pub state: Option<PathBuf>,
}

impl Seams {
    /// The real ones: every view category, vr-ide's environment, the engine's clock and probes.
    fn of(app: &App) -> Seams {
        #[cfg(test)]
        if let Some(s) = &app.cleanup_ui.seams {
            return s.clone();
        }
        Seams {
            cats: cat::view_categories().to_vec(),
            env: ToolEnv::from_process(),
            clock: Arc::clone(&app.cleanup.clock),
            probes: Arc::clone(&app.cleanup.probes),
            state: app.state_dir.clone(),
        }
    }
}

/// Where the view is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// The scan runs: category `.0` of `.1` is being looked at.
    Scanning(usize, usize),
    /// The list is shown; items can be checked.
    Listed,
    /// The confirmed run removes the dialog's items.
    Running,
    /// The run ended; the list shows each item's result.
    Done,
    /// Another pass (in another window) holds the run lock.
    Busy,
    /// The cleanup folder could not be used (the reason, shown as it is).
    Failed(String),
}

/// How an item of the confirmed run stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    Waiting,
    Running,
    Ended(Outcome),
}

/// One listed item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub item: Item,
    pub checked: bool,
    /// Set for the items of the confirmed run.
    pub mark: Option<Mark>,
    /// What its removal really freed, measured around it (AC-D3); None: not measured (yet).
    pub freed: Option<u64>,
}

impl Entry {
    /// A blocked item can never be checked (D168: `blocked`, never an empty argv, decides).
    pub fn checkable(&self) -> bool {
        self.item.blocked.is_none()
    }
}

/// One category id's rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: &'static str,
    pub entries: Vec<Entry>,
    /// Stop or the scan box came first ("not measured — Rescan").
    pub not_measured: bool,
}

/// What a click in the view reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// An item row (index in [`View::entries`] order).
    Item(usize),
    Clean,
    CleanAll,
    Rescan,
    Stop,
    Close,
}

/// What a worker sends.
#[derive(Debug)]
enum Msg {
    Busy,
    Failed(String),
    /// Leftovers of earlier removals (`trash.list`), display text.
    Pending(Vec<String>),
    Scanning(usize, usize),
    Listed(Vec<Listing>, Flow),
    ScanDone(PathBuf),
    Start(usize, Flow),
    /// Run item `.0` ended with `.1`; `.2` is what it freed, measured (None: not measured).
    Ended(usize, Outcome, Option<u64>),
    RunDone(PathBuf),
}

/// What a run freed, measured (AC-D3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Freed {
    pub bytes: u64,
    /// Run items with a measured freed size.
    pub measured: usize,
    /// Removed items whose freed size could not be measured.
    pub unmeasured: usize,
}

struct Worker {
    rx: Receiver<Msg>,
    handle: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

/// The Disk Cleanup view's state.
pub struct View {
    pub phase: Phase,
    pub groups: Vec<Group>,
    /// Category ids the running scan has not reported yet (shown "measuring…", AC-D1).
    pub measuring: Vec<&'static str>,
    /// Leftovers of earlier removals ("pending removal"), finished by the next run.
    pub pending: Vec<String>,
    /// The highlighted item (index in [`View::entries`] order).
    pub cursor: usize,
    /// First list line shown (kept by the renderer so the cursor stays in view).
    pub scroll: usize,
    /// The throttle's last state ("throttled: system busy", "paused while you type").
    pub flow: Flow,
    /// The run's items as (group, entry), in run order.
    pub run: Vec<(usize, usize)>,
    /// The log of the last pass.
    pub log: Option<PathBuf>,
    /// Click targets of the last frame.
    pub hits: Vec<(Rect, Hit)>,
    seams: Seams,
    input: Arc<AtomicU64>,
    worker: Option<Worker>,
    /// The scan waits for the stopped one to let go of the run lock.
    deferred: bool,
}

impl Drop for View {
    fn drop(&mut self) {
        // A pass ends at its next batch; a running child gets TERM. Only quitting waits for a
        // run ([`shutdown_within`]); a scan reads only, nobody waits for it.
        if let Some(w) = &self.worker {
            w.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl View {
    fn new(seams: Seams, input: u64) -> View {
        View {
            phase: Phase::Scanning(0, seams.cats.len()),
            groups: Vec::new(),
            measuring: Vec::new(),
            pending: Vec::new(),
            cursor: 0,
            scroll: 0,
            flow: Flow::Running,
            run: Vec::new(),
            log: None,
            hits: Vec::new(),
            seams,
            input: Arc::new(AtomicU64::new(input)),
            worker: None,
            deferred: false,
        }
    }

    /// Every item in list order.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.groups.iter().flat_map(|g| g.entries.iter())
    }

    /// (group, entry) of the `n`th item.
    pub fn position(&self, n: usize) -> Option<(usize, usize)> {
        let mut left = n;
        for (g, group) in self.groups.iter().enumerate() {
            if left < group.entries.len() {
                return Some((g, left));
            }
            left -= group.entries.len();
        }
        None
    }

    fn entry_mut(&mut self, n: usize) -> Option<&mut Entry> {
        let (g, e) = self.position(n)?;
        self.groups.get_mut(g)?.entries.get_mut(e)
    }

    pub fn count(&self) -> usize {
        self.entries().count()
    }

    /// The checked items, in list order.
    pub fn checked(&self) -> Vec<Item> {
        self.entries()
            .filter(|e| e.checked && e.checkable())
            .map(|e| e.item.clone())
            .collect()
    }

    /// Every item that can be checked, in list order: what the total line sums and Clean all
    /// takes (a blocked row never counts, AC-D1).
    pub fn cleanable(&self) -> Vec<Item> {
        self.entries()
            .filter(|e| e.checkable())
            .map(|e| e.item.clone())
            .collect()
    }

    /// Clean all's items (D-WS2-7, D128): the regenerable ones (checked by default) and the
    /// ones that may hold data (unchecked by default), each in list order; the run takes the
    /// first group first, so a Stop or the run's time box leaves the data-holding ones.
    pub fn clean_all(&self) -> (Vec<Item>, Vec<Item>) {
        self.cleanable().into_iter().partition(|i| i.selected)
    }

    /// What the run freed so far, measured.
    pub fn freed(&self) -> Freed {
        let mut f = Freed::default();
        for &(g, e) in &self.run {
            let entry = &self.groups[g].entries[e];
            match entry.freed {
                Some(b) => {
                    f.bytes = f.bytes.saturating_add(b);
                    f.measured += 1;
                }
                None if entry.mark == Some(Mark::Ended(Outcome::Done)) => f.unmeasured += 1,
                None => {}
            }
        }
        f
    }

    /// Items can be checked and the run started.
    pub fn editable(&self) -> bool {
        self.phase == Phase::Listed
    }

    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }

    /// The scan waits for a stopped one to end ("finishing the last scan").
    pub fn waiting(&self) -> bool {
        self.deferred
    }

    /// Toggles item `n` (a blocked one never changes).
    pub fn toggle(&mut self, n: usize) {
        if !self.editable() {
            return;
        }
        if let Some(e) = self.entry_mut(n)
            && e.checkable()
        {
            e.checked = !e.checked;
        }
    }

    /// Toggles every checkable item of the cursor's category: all checked when any was not.
    pub fn toggle_category(&mut self) {
        if !self.editable() {
            return;
        }
        let Some((g, _)) = self.position(self.cursor) else {
            return;
        };
        let group = &mut self.groups[g];
        let all = group
            .entries
            .iter()
            .filter(|e| e.checkable())
            .all(|e| e.checked);
        for e in group.entries.iter_mut().filter(|e| e.checkable()) {
            e.checked = !all;
        }
    }

    fn step(&mut self, by: isize) {
        let n = self.count();
        if n == 0 {
            self.cursor = 0;
            return;
        }
        let at = self.cursor as isize + by;
        self.cursor = at.clamp(0, n as isize - 1) as usize;
    }

    fn stop(&self) {
        if let Some(w) = &self.worker {
            w.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Adds a category's scan result (hidden and empty categories get no rows).
    fn add_listing(&mut self, l: Listing) {
        let group = match l.row {
            Row::Items(items) if items.is_empty() => return,
            Row::Items(items) => Group {
                id: l.id,
                entries: items
                    .into_iter()
                    .map(|item| Entry {
                        checked: item.selected && item.blocked.is_none(),
                        item,
                        mark: None,
                        freed: None,
                    })
                    .collect(),
                not_measured: false,
            },
            Row::NotMeasured => Group {
                id: l.id,
                entries: Vec::new(),
                not_measured: true,
            },
            Row::Unavailable(_) => return,
        };
        self.groups.push(group);
    }

    /// The run's progress: (items ended, items in the run).
    pub fn progress(&self) -> (usize, usize) {
        let ended = self
            .run
            .iter()
            .filter(|&&(g, e)| matches!(self.groups[g].entries[e].mark, Some(Mark::Ended(_))))
            .count();
        (ended, self.run.len())
    }

    /// The run item now running.
    pub fn current(&self) -> Option<(usize, &Entry)> {
        self.run.iter().enumerate().find_map(|(i, &(g, e))| {
            let entry = &self.groups[g].entries[e];
            (entry.mark == Some(Mark::Running)).then_some((i, entry))
        })
    }
}

/// A docker row listed without a measured size (DC3: bytes 0) shows "size unknown".
pub fn size_unknown(item: &Item) -> bool {
    cat::size_unknown(item)
}

/// The size column of an item: "size unknown", "up to 1.2 GiB" or "1.2 GiB".
pub fn size_text(lang: Lang, item: &Item) -> String {
    if size_unknown(item) {
        return i18n::t(lang, "cleanup.size_unknown").to_string();
    }
    let size = engine::size::size_label(item.bytes);
    if item.up_to {
        i18n::tf(lang, "cleanup.up_to", &[("size", &size)])
    } else {
        size
    }
}

/// A total size, "up to …" when any part of it is an estimate or unknown (the confirm dialog,
/// the title row and the summary read the same).
pub fn total_text(lang: Lang, bytes: u64, estimate: bool) -> String {
    let size = engine::size::size_label(bytes);
    if estimate {
        i18n::tf(lang, "cleanup.up_to", &[("size", &size)])
    } else {
        size
    }
}

/// The total of `items` as [`total_text`] shows it.
pub fn items_size(lang: Lang, items: &[Item]) -> String {
    let bytes = items.iter().fold(0u64, |a, i| a.saturating_add(i.bytes));
    let estimate = items.iter().any(|i| i.up_to || size_unknown(i));
    total_text(lang, bytes, estimate)
}

/// The total line's size: like [`items_size`], but an item without a size makes the sum a
/// minimum ("7.4 GiB + unknown"), which "up to" would misstate.
pub fn items_total_size(lang: Lang, items: &[Item]) -> String {
    if items.iter().any(size_unknown) {
        let bytes = items.iter().fold(0u64, |a, i| a.saturating_add(i.bytes));
        let size = engine::size::size_label(bytes);
        return i18n::tf(lang, "cleanup.plus_unknown", &[("size", &size)]);
    }
    items_size(lang, items)
}

/// "1 item" / "5 items".
pub fn count_text(lang: Lang, n: usize) -> String {
    i18n::pick(
        n,
        i18n::t(lang, "cleanup.items_one").to_string(),
        i18n::tf(lang, "cleanup.items", &[("count", &n)]),
    )
}

/// A measured freed size (AC-D3): the size; "at least …" when some removed item could not be
/// measured; "not measured" when none could.
pub fn freed_text(lang: Lang, f: Freed) -> String {
    let size = engine::size::size_label(f.bytes);
    if f.unmeasured == 0 {
        size
    } else if f.measured == 0 {
        i18n::t(lang, "cleanup.freed_unknown").to_string()
    } else {
        i18n::tf(lang, "cleanup.at_least", &[("size", &size)])
    }
}

/// The age column of an item (D218): "< 1 h", "5 h" under two days, then "12 d"; None when
/// the category does not know it.
pub fn age_text(lang: Lang, item: &Item) -> Option<String> {
    const HOUR: u64 = 3_600;
    const DAY: u64 = 86_400;
    let secs = item.age?;
    Some(if secs < HOUR {
        i18n::t(lang, "cleanup.age_new").to_string()
    } else if secs < 2 * DAY {
        i18n::tf(lang, "cleanup.age_hours", &[("n", &(secs / HOUR))])
    } else {
        i18n::tf(lang, "cleanup.age_days", &[("n", &(secs / DAY))])
    })
}

/// What removes the item, as the view shows it: the exact argv, or for a project folder (D168,
/// removed in-process) "move aside, then remove <path>"; a blocked item shows its reason.
pub fn action_text(lang: Lang, item: &Item) -> String {
    if let Some(why) = &item.blocked {
        return i18n::tf(lang, "cleanup.blocked", &[("reason", &cat::display(why))]);
    }
    if cat::owner(item.category) == Some(Owner::Projects) || item.argv.is_empty() {
        return i18n::tf(lang, "cleanup.move_aside", &[("path", &item.label)]);
    }
    cat::display(&log::quote_argv(&item.argv))
}

/// The short form of an item's action for the progress line: the program's name and its
/// first words, or "move aside" for a project folder (its row already shows the path, and a
/// long path would crowd the freed size out of the title row).
pub fn short_action(lang: Lang, item: &Item) -> String {
    if cat::owner(item.category) == Some(Owner::Projects) || item.argv.is_empty() {
        return i18n::t(lang, "cleanup.move_aside_short").to_string();
    }
    let mut words: Vec<String> = Vec::new();
    for (i, a) in item.argv.iter().enumerate().take(3) {
        let s = a.to_string_lossy();
        let w = if i == 0 {
            s.rsplit('/').next().unwrap_or(&s).to_string()
        } else {
            s.into_owned()
        };
        words.push(cat::display(&w));
    }
    words.join(" ")
}

/// What the item is, for its row: its label, or for a category-wide row its count.
pub fn item_label(lang: Lang, item: &Item) -> String {
    if !item.label.is_empty() {
        return item.label.clone();
    }
    i18n::pick(
        item.count,
        i18n::t(lang, "cleanup.items_one").to_string(),
        i18n::tf(lang, "cleanup.items", &[("count", &item.count)]),
    )
}

/// The view's name of category `id`.
pub fn category_name(lang: Lang, id: &str) -> String {
    let name = match id {
        "docker_dangling" => i18n::t(lang, "cleanup.cat_docker_dangling"),
        "docker_build_cache" => i18n::t(lang, "cleanup.cat_docker_build_cache"),
        "docker_stopped" => i18n::t(lang, "cleanup.cat_docker_stopped"),
        "docker_tagged" => i18n::t(lang, "cleanup.cat_docker_tagged"),
        "cargo_targets" => i18n::t(lang, "cleanup.cat_cargo_targets"),
        "node_modules" => i18n::t(lang, "cleanup.cat_node_modules"),
        "cargo_registry" => i18n::t(lang, "cleanup.cat_cargo_registry"),
        "gradle" => i18n::t(lang, "cleanup.cat_gradle"),
        "go_cache" => i18n::t(lang, "cleanup.cat_go_cache"),
        "pip_cache" => i18n::t(lang, "cleanup.cat_pip_cache"),
        "npm_cache" => i18n::t(lang, "cleanup.cat_npm_cache"),
        "pnpm_store" => i18n::t(lang, "cleanup.cat_pnpm_store"),
        "yarn_cache" => i18n::t(lang, "cleanup.cat_yarn_cache"),
        other => other,
    };
    name.to_string()
}

// ---- the command and the view's life ---------------------------------------------------------

/// The view is open and may show: LOCAL is the active place and the editor area shows no SSH
/// tab, whatever has the focus, so the view drawn there is the one that takes its clicks and
/// keys and none reaches a server program under it.
pub fn shown(app: &App) -> bool {
    let ssh_shown = crate::commands::terminal::shown_editor(app)
        .is_some_and(|k| !app.terminal.editor[k].place().is_local());
    app.cleanup_ui.view.is_some() && !ssh_shown && app.active_place().is_local()
}

/// `Disk Cleanup…`: opens the view over the editor and starts the scan; an open view is
/// shown again as it is.
fn open(app: &mut App, _: CmdArgs) -> CmdResult {
    // The place table refused it with its notice while an SSH place is active (LocalOnly).
    if !app.active_place().is_local() {
        return Ok(());
    }
    // An SSH tab shown in the editor area would hide the view while the focus is elsewhere:
    // refused with the same notice, so the user sees a result.
    if crate::commands::terminal::shown_editor(app)
        .is_some_and(|k| !app.terminal.editor[k].place().is_local())
    {
        app.warn(crate::place::not_available(app.lang(), "Disk Cleanup"));
        return Ok(());
    }
    app.focus = Focus::Editor;
    if app.cleanup_ui.view.is_some() {
        return Ok(());
    }
    let view = View::new(Seams::of(app), app.input_count);
    app.cleanup_ui.view = Some(view);
    start_scan(app);
    Ok(())
}

/// Closes the view; a scan is stopped, a running removal is never left behind unseen (the
/// view stays while it runs).
pub fn close(app: &mut App) {
    let Some(view) = &app.cleanup_ui.view else {
        return;
    };
    if view.phase == Phase::Running {
        return;
    }
    app.cleanup_ui.view = None;
    app.dirty = true;
}

/// The pass's context: the window's input count and Stop flag, the settings and LOCAL's roots.
fn pass_ctx(app: &App, view: &View, stop: &Arc<AtomicBool>) -> Option<Ctx> {
    let state = view.seams.state.as_ref()?;
    let roots = engine::local_roots(app);
    Some(Ctx {
        dir: state.join(engine::DIR),
        clock: Arc::clone(&view.seams.clock),
        probes: Arc::clone(&view.seams.probes),
        input: Arc::clone(&view.input),
        stop: Arc::clone(stop),
        last_input: None,
        settings: app.settings.cleanup.clone(),
        floor: app.settings.cleanup.disk_floor_gb.saturating_mul(1 << 30),
        roots,
        dog: Watchdog::new(),
    })
}

/// Starts a pass on its own thread: `body` gets the context, the tool environment, the
/// categories and the channel.
fn spawn(
    app: &mut App,
    body: impl FnOnce(Ctx, ToolEnv, Vec<&'static dyn Category>, Sender<Msg>) + Send + 'static,
) -> bool {
    let stop = Arc::new(AtomicBool::new(false));
    let Some(view) = app.cleanup_ui.view.as_ref() else {
        return false;
    };
    let Some(ctx) = pass_ctx(app, view, &stop) else {
        let why = app.t("cleanup.no_state").to_string();
        if let Some(v) = app.cleanup_ui.view.as_mut() {
            v.phase = Phase::Failed(why);
        }
        return false;
    };
    let (env, cats) = (view.seams.env.clone(), view.seams.cats.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("vr-cleanup-view".into())
        .spawn(move || body(ctx, env, cats, tx));
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return false;
    };
    match spawned {
        Ok(h) => {
            view.worker = Some(Worker {
                rx,
                handle: Some(h),
                stop,
            });
            true
        }
        Err(e) => {
            view.phase = Phase::Failed(e.to_string());
            false
        }
    }
}

/// (Re)starts the scan: the list is read again from nothing.
fn start_scan(app: &mut App) {
    let finishing = app.cleanup_ui.finishing.is_some();
    let settings = app.settings.cleanup.clone();
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return;
    };
    if view.busy() {
        return;
    }
    view.phase = Phase::Scanning(0, view.seams.cats.len());
    view.groups.clear();
    // Every category the scan will look at reads "measuring…" until it has reported.
    view.measuring = view
        .seams
        .cats
        .iter()
        .flat_map(|c| c.ids().iter().copied())
        .filter(|id| cat::listed(settings.mode(id)))
        .collect();
    view.pending.clear();
    view.run.clear();
    view.cursor = 0;
    view.scroll = 0;
    view.flow = Flow::Running;
    // A stopped scan still holds the run lock: this one starts when [`poll`] has joined it.
    view.deferred = finishing;
    if !finishing {
        spawn(app, scan_pass);
    }
    app.dirty = true;
}

/// "Clean selected…": the confirm dialog with the count, the total and every checked item that
/// was not checked by default (D129). Nothing runs before its answer.
pub fn ask_confirm(app: &mut App) {
    let lang = app.lang();
    let Some(view) = app.cleanup_ui.view.as_ref() else {
        return;
    };
    if !view.editable() {
        return;
    }
    let items = view.checked();
    if items.is_empty() {
        app.info(app.t("cleanup.nothing_selected"));
        return;
    }
    let size = items_size(lang, &items);
    let count = i18n::pick(
        items.len(),
        i18n::t(lang, "cleanup.items_one").to_string(),
        i18n::tf(lang, "cleanup.items", &[("count", &items.len())]),
    );
    let mut message = i18n::tf(
        lang,
        "cleanup.confirm_message",
        &[("items", &count), ("size", &size)],
    );
    let extra: Vec<&Item> = items.iter().filter(|i| !i.selected).collect();
    if !extra.is_empty() {
        message.push('\n');
        message.push_str(i18n::t(lang, "cleanup.confirm_unchecked"));
        // Every one of them, however many (D129, D218): the dialog scrolls a long message.
        for i in &extra {
            message.push_str(&format!(
                "\n• {}: {} ({})",
                category_name(lang, i.category),
                item_label(lang, i),
                size_text(lang, i)
            ));
        }
    }
    let mut d = ConfirmDialog::new(
        i18n::t(lang, "cleanup.confirm_title"),
        message,
        &[
            i18n::t(lang, "cleanup.remove"),
            i18n::t(lang, "cleanup.cancel"),
        ],
    );
    // Cancel first: a stray Enter removes nothing.
    d.selected = 1;
    d.note = Some(i18n::t(lang, "cleanup.confirm_note").to_string());
    app.open_dialog(DialogWidget::Confirm(d), DialogAction::CleanupRun(items));
}

/// "Clean all" (D-WS2-7, AC-D2, D129): every item that can be checked, checked or not, after
/// one dialog with their count and total size: Remove all / Cancel, Cancel first, so a stray
/// `c` or Enter removes nothing. When some may hold data (unchecked by default, D128) it also
/// names each of them with its size and offers "Only the regenerable ones" between the two.
pub fn ask_clean_all(app: &mut App) {
    let lang = app.lang();
    let Some(view) = app.cleanup_ui.view.as_ref() else {
        return;
    };
    if !view.editable() {
        return;
    }
    let (regenerable, data) = view.clean_all();
    if regenerable.is_empty() && data.is_empty() {
        app.info(app.t("cleanup.nothing_to_clean"));
        return;
    }
    let all: Vec<Item> = regenerable.iter().chain(&data).cloned().collect();
    let mut message = i18n::tf(
        lang,
        "cleanup.all_message",
        &[
            ("items", &count_text(lang, all.len())),
            ("size", &items_total_size(lang, &all)),
        ],
    );
    if !data.is_empty() {
        message.push('\n');
        message.push_str(&i18n::tf(
            lang,
            "cleanup.all_data",
            &[("size", &items_size(lang, &data))],
        ));
        // Every one of them, however many (as the selected-items dialog, D218).
        for i in &data {
            message.push_str(&format!(
                "\n• {}: {} ({})",
                category_name(lang, i.category),
                item_label(lang, i),
                size_text(lang, i)
            ));
        }
    }
    // "Only the regenerable ones" is a choice only beside data-holding rows; without it the
    // dialog's action carries none, so its Cancel (second) runs nothing.
    let regenerable = if data.is_empty() {
        Vec::new()
    } else {
        regenerable
    };
    let mut buttons = vec![i18n::t(lang, "cleanup.all_remove")];
    if !regenerable.is_empty() {
        buttons.push(i18n::t(lang, "cleanup.all_regenerable"));
    }
    buttons.push(i18n::t(lang, "cleanup.cancel"));
    let mut d = ConfirmDialog::new(i18n::t(lang, "cleanup.confirm_title"), message, &buttons);
    // Cancel first: a stray Enter removes nothing.
    d.selected = buttons.len() - 1;
    d.note = Some(i18n::t(lang, "cleanup.confirm_note").to_string());
    app.open_dialog(
        DialogWidget::Confirm(d),
        DialogAction::CleanupRunAll { all, regenerable },
    );
}

/// The confirm dialog's Remove: runs exactly the items it listed.
pub fn confirmed(app: &mut App, items: Vec<Item>) {
    if !app.active_place().is_local() {
        return;
    }
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return;
    };
    if !view.editable() || view.busy() {
        return;
    }
    let mut run = Vec::new();
    for item in &items {
        let at = view.groups.iter().enumerate().find_map(|(g, group)| {
            group
                .entries
                .iter()
                .position(|e| e.item == *item && e.checkable())
                .map(|e| (g, e))
        });
        if let Some((g, e)) = at {
            view.groups[g].entries[e].mark = Some(Mark::Waiting);
            run.push((g, e));
        }
    }
    if run.is_empty() {
        return;
    }
    let items: Vec<Item> = run
        .iter()
        .map(|&(g, e)| view.groups[g].entries[e].item.clone())
        .collect();
    view.run = run;
    view.phase = Phase::Running;
    view.flow = Flow::Running;
    spawn(app, move |ctx, env, cats, tx| {
        run_pass(ctx, env, cats, items, tx)
    });
    app.dirty = true;
}

/// Stop: the running pass ends at its next batch; a running child gets TERM.
pub fn stop(app: &mut App) {
    if let Some(v) = &app.cleanup_ui.view {
        v.stop();
    }
}

/// A confirmed run is removing files, whether the view shows or is hidden behind an active
/// SSH place. The one Quit question names it (D199); a reload is refused meanwhile.
pub fn running(app: &App) -> bool {
    app.cleanup_ui
        .view
        .as_ref()
        .is_some_and(|v| v.phase == Phase::Running)
}

/// How long quitting waits for a stopped run: the running child's TERM grace, then time for
/// the run to write each item's result and its last log line.
pub const EXIT_WAIT: Duration = Duration::from_secs(prio::TERM_GRACE.as_secs() + 2);

/// Quitting during a confirmed run: Stop, then wait up to `bound` for the worker so the
/// running child gets TERM and the log holds every item's result and "run ends" (a running
/// removal is never left behind unseen). What the run did goes to `exit_messages`; a worker
/// that has not ended by then is named there with the cleanup folder. A scan only reads and
/// is left to the view's Drop.
pub fn shutdown_within(app: &mut App, bound: Duration) {
    if !running(app) {
        return;
    }
    let lang = app.lang();
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return;
    };
    view.stop();
    let Some(mut worker) = view.worker.take() else {
        return;
    };
    let end = std::time::Instant::now() + bound;
    let ended = loop {
        if worker.handle.as_ref().is_none_or(|h| h.is_finished()) {
            break true;
        }
        if std::time::Instant::now() >= end {
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if !ended {
        let dir = view
            .seams
            .state
            .as_ref()
            .map(|s| s.join(engine::DIR).display().to_string())
            .unwrap_or_default();
        // Kept so the view's Drop still finds the stop flag of a worker that goes on.
        view.worker = Some(worker);
        app.exit_messages.push(i18n::tf(
            lang,
            "quit.cleanup_unfinished",
            &[("secs", &bound.as_secs()), ("dir", &dir)],
        ));
        return;
    }
    if let Some(h) = worker.handle.take() {
        let _ = h.join();
    }
    let mut said = None;
    for m in worker.rx.try_iter() {
        if let Some((_, text)) = apply_to(view, lang, m) {
            said = Some(text);
        }
    }
    let summary = said.unwrap_or_else(|| i18n::t(lang, "quit.cleanup_no_result").to_string());
    app.exit_messages.push(i18n::tf(
        lang,
        "quit.cleanup_stopped",
        &[("summary", &summary)],
    ));
}

// ---- the UI thread's poll ---------------------------------------------------------------------

/// The window's tick ([`App::tick`]): hands the input count to the pass, moves its messages
/// into the view, shows the run's summary notice and the low free space notice. No file I/O.
pub fn poll(app: &mut App) {
    floor_notice(app);
    let ended = app
        .cleanup_ui
        .finishing
        .as_ref()
        .is_some_and(|w| w.handle.as_ref().is_none_or(|h| h.is_finished()));
    if ended && let Some(mut w) = app.cleanup_ui.finishing.take() {
        if let Some(h) = w.handle.take() {
            let _ = h.join();
        }
        app.dirty = true;
    }
    if app.cleanup_ui.finishing.is_none()
        && app.cleanup_ui.view.as_ref().is_some_and(|v| v.deferred)
    {
        start_scan(app);
    }
    let input = app.input_count;
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return;
    };
    view.input.store(input, Ordering::Relaxed);
    let Some(worker) = view.worker.as_mut() else {
        return;
    };
    let ended = worker.handle.as_ref().is_some_and(|h| h.is_finished());
    let mut msgs = Vec::new();
    while let Ok(m) = worker.rx.try_recv() {
        msgs.push(m);
    }
    let last = msgs.iter().any(|m| {
        matches!(
            m,
            Msg::ScanDone(_) | Msg::RunDone(_) | Msg::Busy | Msg::Failed(_)
        )
    });
    // A pass sends its last message holding nothing ([`finish`]): the view lets go of it then,
    // even while its thread is still returning (the thread is left to end on its own).
    if ended || last {
        if ended && let Some(h) = worker.handle.take() {
            let _ = h.join();
        }
        // A worker that ended (a panic) without its last message leaves no pass behind.
        if !last {
            msgs.push(Msg::Failed(String::new()));
        }
        view.worker = None;
    }
    if msgs.is_empty() {
        return;
    }
    app.dirty = true;
    for m in msgs {
        apply(app, m);
    }
}

fn apply(app: &mut App, m: Msg) {
    let lang = app.lang();
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return;
    };
    if let Some((level, text)) = apply_to(view, lang, m) {
        app.notify(level, text);
    }
}

/// Moves one message into the view; returns the notice it gives, if any.
fn apply_to(view: &mut View, lang: Lang, m: Msg) -> Option<(NoticeLevel, String)> {
    let running = view.phase == Phase::Running;
    if matches!(
        m,
        Msg::Busy | Msg::Failed(_) | Msg::ScanDone(_) | Msg::RunDone(_)
    ) {
        view.measuring.clear();
    }
    match m {
        Msg::Busy if running => {
            clear_run(view);
            view.phase = Phase::Listed;
            return Some((
                NoticeLevel::Warning,
                i18n::t(lang, "cleanup.run_busy").to_string(),
            ));
        }
        Msg::Busy => view.phase = Phase::Busy,
        Msg::Failed(e) if running => {
            clear_run(view);
            view.phase = Phase::Listed;
            let text = if e.is_empty() {
                i18n::t(lang, "cleanup.ended").to_string()
            } else {
                i18n::tf(lang, "cleanup.failed", &[("error", &e)])
            };
            return Some((NoticeLevel::Error, text));
        }
        Msg::Failed(e) => view.phase = Phase::Failed(e),
        Msg::Pending(p) => view.pending = p,
        Msg::Scanning(i, n) => view.phase = Phase::Scanning(i, n),
        Msg::Listed(listings, flow) => {
            view.flow = flow;
            // The category this result belongs to has reported, its hidden and empty ids too.
            if let Phase::Scanning(i, _) = view.phase
                && let Some(c) = i.checked_sub(1).and_then(|k| view.seams.cats.get(k))
            {
                let ids = c.ids();
                view.measuring.retain(|id| !ids.contains(id));
            }
            for l in listings {
                view.measuring.retain(|id| *id != l.id);
                view.add_listing(l);
            }
        }
        Msg::ScanDone(log) => {
            view.log = Some(log);
            view.phase = Phase::Listed;
            view.flow = Flow::Running;
        }
        Msg::Start(i, flow) => {
            view.flow = flow;
            if let Some(&(g, e)) = view.run.get(i) {
                view.groups[g].entries[e].mark = Some(Mark::Running);
            }
        }
        Msg::Ended(i, outcome, freed) => {
            if let Some(&(g, e)) = view.run.get(i) {
                let entry = &mut view.groups[g].entries[e];
                entry.mark = Some(Mark::Ended(outcome));
                entry.freed = freed;
                entry.checked = false;
            }
        }
        Msg::RunDone(log) => {
            view.log = Some(log.clone());
            view.phase = Phase::Done;
            view.flow = Flow::Running;
            let (text, warn) = summary(lang, view, &log);
            let level = if warn {
                NoticeLevel::Warning
            } else {
                NoticeLevel::Info
            };
            return Some((level, text));
        }
    }
    None
}

fn clear_run(view: &mut View) {
    for &(g, e) in &view.run {
        view.groups[g].entries[e].mark = None;
        view.groups[g].entries[e].freed = None;
    }
    view.run.clear();
}

/// The one notice of a confirmed run (02_plan-cleanup.md §3) and whether it warns.
fn summary(lang: Lang, view: &View, log: &std::path::Path) -> (String, bool) {
    let (mut removed, mut failed, mut not_run) = (0usize, 0usize, 0usize);
    for &(g, e) in &view.run {
        match &view.groups[g].entries[e].mark {
            Some(Mark::Ended(Outcome::Done)) => removed += 1,
            Some(Mark::Ended(Outcome::Failed(_) | Outcome::Refused(_))) => failed += 1,
            _ => not_run += 1,
        }
    }
    let (_, total) = view.progress();
    let size = freed_text(lang, view.freed());
    let log = log.display().to_string();
    let mut text = i18n::tf(
        lang,
        "cleanup.run_summary",
        &[
            ("removed", &removed),
            ("total", &total),
            ("size", &size),
            ("log", &log),
        ],
    );
    if failed + not_run > 0 {
        text.push_str(&i18n::tf(
            lang,
            "cleanup.run_problems",
            &[("failed", &failed), ("not_run", &not_run)],
        ));
    }
    (text, failed > 0)
}

/// One info notice per session when LOCAL's free space (the welcome monitor's reading) is
/// below `cleanup.disk_floor_gb` (02_plan-cleanup.md §3). Windows without a state folder (tests)
/// keep quiet, like the engine.
fn floor_notice(app: &mut App) {
    if app.cleanup_ui.floor_noticed || app.state_dir.is_none() || !app.active_place().is_local() {
        return;
    }
    let Some(free) = app.monitor.reading.disk.as_ref().map(|d| d.free) else {
        return;
    };
    let floor_gb = app.settings.cleanup.disk_floor_gb;
    if free >= floor_gb.saturating_mul(1 << 30) {
        return;
    }
    app.cleanup_ui.floor_noticed = true;
    let size = engine::size::size_label(free);
    let text = app.tf(
        "cleanup.low_space",
        &[("free", &size), ("floor", &floor_gb)],
    );
    app.info(text);
}

// ---- keys and the mouse -----------------------------------------------------------------------

/// Command groups that act on the active document (its text, cursor, selection or search):
/// hidden under the view, it must not change unseen.
const DOCUMENT_COMMANDS: [&str; 4] = ["edit.", "editor.", "nav.", "find."];

/// A chord under the view reaches the keymap only when it is bound to a command that leaves
/// the document alone (the palette, the panels, quitting). Unbound chords stop too: the
/// editor's built-in chords (word moves, word deletes) would act on the hidden document.
fn passes_through(app: &App, key: &KeyEvent) -> bool {
    let Some(chord) = crate::event_loop::chord_from_key(key, app.keyboard_enhanced) else {
        return false;
    };
    app.keymap
        .command_for_in(app.focus.context(), &chord)
        .is_some_and(|cmd| !DOCUMENT_COMMANDS.iter().any(|g| cmd.starts_with(g)))
}

/// The view's keys while it shows and the editor has the focus. Every key stays here so nothing
/// reaches the document under the view, except a chord (ctrl, alt or a function key) that
/// [`passes_through`] to the keymap.
pub fn handle_key(app: &mut App, key: &KeyEvent) -> bool {
    if app.focus != Focus::Editor || !shown(app) {
        return false;
    }
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        || matches!(key.code, KeyCode::F(_))
    {
        if passes_through(app, key) {
            return false;
        }
        app.dirty = true;
        return true;
    }
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return false;
    };
    let page = 5;
    match key.code {
        KeyCode::Up => view.step(-1),
        KeyCode::Down => view.step(1),
        KeyCode::PageUp => view.step(-page),
        KeyCode::PageDown => view.step(page),
        KeyCode::Home => view.step(-(view.count() as isize)),
        KeyCode::End => view.step(view.count() as isize),
        KeyCode::Char(' ') => {
            let c = view.cursor;
            view.toggle(c);
        }
        KeyCode::Char('a') => view.toggle_category(),
        KeyCode::Char('r') if !view.busy() => start_scan(app),
        KeyCode::Char('s') if view.busy() => view.stop(),
        KeyCode::Enter if view.editable() => ask_confirm(app),
        KeyCode::Char('c') if view.editable() => ask_clean_all(app),
        KeyCode::Esc if view.busy() => {
            let scanning = matches!(view.phase, Phase::Scanning(..));
            view.stop();
            if scanning {
                // The stopped scan holds the run lock until its next batch: it is kept and
                // joined by [`poll`], and a view opened meanwhile waits for it instead of
                // reading "another cleanup is running".
                let worker = view.worker.take();
                app.cleanup_ui.finishing = worker;
                app.cleanup_ui.view = None;
            }
        }
        KeyCode::Esc => close(app),
        _ => {}
    }
    app.dirty = true;
    true
}

/// A click or the wheel over the view (the caller checked the editor area).
pub fn handle_mouse(app: &mut App, ev: &MouseEvent) -> bool {
    if !shown(app) {
        return false;
    }
    let Some(view) = app.cleanup_ui.view.as_mut() else {
        return false;
    };
    match ev.kind {
        MouseEventKind::ScrollDown => view.step(3),
        MouseEventKind::ScrollUp => view.step(-3),
        MouseEventKind::Down(MouseButton::Left) => {
            let hit = view
                .hits
                .iter()
                .find(|(r, _)| {
                    ev.column >= r.x
                        && ev.column < r.x + r.width
                        && ev.row >= r.y
                        && ev.row < r.y + r.height
                })
                .map(|(_, h)| *h);
            match hit {
                Some(Hit::Item(n)) => {
                    view.cursor = n;
                    view.toggle(n);
                }
                Some(Hit::Clean) => ask_confirm(app),
                Some(Hit::CleanAll) => ask_clean_all(app),
                Some(Hit::Rescan) => start_scan(app),
                Some(Hit::Stop) => view.stop(),
                Some(Hit::Close) => close(app),
                None => {}
            }
        }
        _ => {}
    }
    app.dirty = true;
    true
}

// ---- the passes (worker threads) ---------------------------------------------------------------

/// The start of a pass: low priority, the state folder, the run lock and the log. None (after
/// telling the view why) when it cannot run.
fn begin(ctx: &Ctx, tx: &Sender<Msg>) -> Option<(lock::RunLock, log::Log)> {
    prio::lower_current_thread();
    if let Err(e) = fsx::ensure_state_dir(&ctx.dir) {
        let _ = tx.send(Msg::Failed(e.to_string()));
        return None;
    }
    // A lock held only by a child forked meanwhile is free within the wait; Stop ends it.
    let held = match lock::RunLock::take_within(&ctx.dir, lock::RUN_LOCK_WAIT, &ctx.stop) {
        Ok(Some(l)) => l,
        Ok(None) => {
            let _ = tx.send(Msg::Busy);
            return None;
        }
        Err(e) => {
            let _ = tx.send(Msg::Failed(e.to_string()));
            return None;
        }
    };
    let now = engine::now_secs();
    let offset = crate::time::utc_offset(now);
    let log = match log::Log::open(&ctx.dir, now, offset) {
        Ok(l) => l,
        Err(e) => {
            // The last message goes out with the lock let go, as in [`finish`].
            drop(held);
            let _ = tx.send(Msg::Failed(e.to_string()));
            return None;
        }
    };
    log::prune(&ctx.dir, log::KEEP_DAYS);
    Some((held, log))
}

/// The read-only scan of every view category inside [`engine::SCAN_BOX`]; a category reached
/// after Stop or the box reads "not measured".
fn scan_pass(ctx: Ctx, env: ToolEnv, cats: Vec<&'static dyn Category>, tx: Sender<Msg>) {
    let Some((held, mut log)) = begin(&ctx, &tx) else {
        return;
    };
    log.line(engine::now_secs(), "view: scan starts");
    let pending = fsx::trash_read(&ctx.dir)
        .map(|list| {
            list.iter()
                .map(|e| cat::display(&e.path.to_string_lossy()))
                .collect()
        })
        .unwrap_or_default();
    let _ = tx.send(Msg::Pending(pending));
    let deadline = ctx.clock.now() + engine::SCAN_BOX;
    let mut th = ctx.throttle(deadline);
    let cx = Cx {
        ctx: &ctx,
        env: &env,
    };
    for (i, c) in cats.iter().enumerate() {
        let _ = tx.send(Msg::Scanning(i + 1, cats.len()));
        let listings = if th.ended() {
            let l: Vec<Listing> = c
                .ids()
                .iter()
                .filter(|id| cat::listed(ctx.settings.mode(id)))
                .map(|id| Listing {
                    id,
                    row: Row::NotMeasured,
                })
                .collect();
            cat::log_listings(&mut log, &l);
            l
        } else {
            // The category writes its own listing lines.
            c.scan(&cx, &mut th, &mut log)
        };
        // AC-C3: an `off` category never appears, whatever a category returned.
        let listings: Vec<Listing> = listings
            .into_iter()
            .filter(|l| cat::listed(ctx.settings.mode(l.id)))
            .collect();
        let _ = tx.send(Msg::Listed(listings, th.flow()));
    }
    log.line(engine::now_secs(), "view: scan ends");
    let path = log.path().to_path_buf();
    finish(held, log, || {
        let _ = tx.send(Msg::ScanDone(path));
    });
}

/// The end of a pass that began: closes the log, lets go of the run lock, then runs `send`,
/// which sends the pass's last message. Once the view has it the pass holds nothing, so
/// [`poll`] lets go of it at once and the next pass can start while this thread is still
/// returning.
fn finish(held: lock::RunLock, log: log::Log, send: impl FnOnce()) {
    drop(log);
    drop(held);
    send();
}

/// The item limit of a confirmed run item (02_plan-cleanup.md §1 time limits).
pub fn item_limit(item: &Item) -> Duration {
    match cat::owner(item.category) {
        Some(Owner::Projects) => engine::ITEM_DRAIN,
        Some(Owner::Tools) if item.category != "cargo_registry" => engine::ITEM_CACHE,
        _ => engine::ITEM_TOOL,
    }
}

/// The confirmed run: the leftovers of earlier removals first (a deletion the user confirmed
/// before, M10), then each item through its category, one at a time, inside the run's box
/// (the sum of the item limits, at most [`engine::RUN_MAX`]).
fn run_pass(
    ctx: Ctx,
    env: ToolEnv,
    cats: Vec<&'static dyn Category>,
    items: Vec<Item>,
    tx: Sender<Msg>,
) {
    let Some((held, mut log)) = begin(&ctx, &tx) else {
        return;
    };
    let total = items.iter().fold(0u64, |a, i| a.saturating_add(i.bytes));
    log.line(
        engine::now_secs(),
        &format!(
            "view: confirmed run: {} item(s), {total} bytes listed",
            items.len()
        ),
    );
    let limits: Vec<Duration> = items.iter().map(item_limit).collect();
    let deadline = engine::run_deadline(ctx.clock.now(), &limits);
    let mut th = ctx.throttle(deadline);
    match fsx::finish_pending(&ctx.dir, &mut th) {
        Ok(done) => {
            for p in &done {
                log.line(engine::now_secs(), &format!("view: pending removal: {p:?}"));
            }
        }
        Err(e) => log.line(engine::now_secs(), &format!("view: trash list: {e}")),
    }
    let cx = Cx {
        ctx: &ctx,
        env: &env,
    };
    let n = items.len();
    // The reading after the previous item: the next item of the same category starts from it
    // when it is a tool's own report (a docker `system df` costs seconds; free space is free
    // to read again and may be another file system).
    let mut carry: Option<(&'static str, Reading)> = None;
    // Categories whose costly reading failed in this run: not read again (each failure can
    // cost a probe's time limit, taken from the run's box).
    let mut unread = vec![false; cats.len()];
    for (i, item) in items.iter().enumerate() {
        let prev = carry.take();
        let mut freed = None;
        let outcome = if !cat::listed(ctx.settings.mode(item.category)) || item.blocked.is_some() {
            // Turned off since the scan, or blocked: never run (D129, D168).
            Outcome::Refused(format!("{}: not cleanable now", item.category))
        } else if th.before_item() == Gate::Stop {
            if ctx.stop.load(Ordering::Relaxed) {
                Outcome::Stopped
            } else {
                Outcome::NoTime
            }
        } else {
            let _ = tx.send(Msg::Start(i, th.flow()));
            // The plan line: what the user confirmed, before the category's own lines. Key,
            // label and argv come from tools and paths; `Log::line` escapes control and
            // direction characters (CWE-117), so the argv stays exact and unambiguous.
            let what = if item.argv.is_empty() {
                format!("move aside, then remove {}", item.label)
            } else {
                log::quote_argv(&item.argv)
            };
            log.line(
                engine::now_secs(),
                &format!(
                    "view: confirmed {}/{n}: {}: {} ({} bytes): {what}",
                    i + 1,
                    item.category,
                    item.key,
                    item.bytes
                ),
            );
            match cats.iter().position(|c| c.ids().contains(&item.category)) {
                Some(k) => {
                    let c = cats[k];
                    // AC-D3: what went is measured around the removal, never the estimate.
                    let before = match prev {
                        Some((id, r @ Reading::Used(..))) if id == item.category => Some(r),
                        _ => {
                            reading_of(c, &mut unread[k], &cx, item, th.deadline(), Moment::Before)
                        }
                    };
                    let end = c.clean(&cx, item, &mut th, &mut log);
                    // Only an action that ran can have freed something: a refusal (the
                    // command changed since the scan, …) or no time reads nothing, so what
                    // other writers freed meanwhile is never called freed. After Stop no
                    // reading is taken (`reading_of`): a stopped item reads "not measured".
                    let ran = matches!(end, Outcome::Done | Outcome::Failed(_) | Outcome::Stopped);
                    let after = if ran && before.is_some() {
                        reading_of(c, &mut unread[k], &cx, item, th.deadline(), Moment::After)
                    } else {
                        None
                    };
                    freed = cat::freed(item, before.as_ref(), after.as_ref());
                    carry = match (after, ran) {
                        (Some(r), _) => Some((item.category, r)),
                        // Nothing ran: the reading before still holds for the next item.
                        (None, false) => before.map(|r| (item.category, r)),
                        (None, true) => None,
                    };
                    end
                }
                None => Outcome::Refused(format!("{}: no such category", item.category)),
            }
        };
        let measured = match freed {
            Some(b) => format!(", freed {b} bytes (measured)"),
            None => String::new(),
        };
        log.line(
            engine::now_secs(),
            &format!("view: result {}/{n}: {outcome:?}{measured}", i + 1),
        );
        let _ = tx.send(Msg::Ended(i, outcome, freed));
    }
    log.line(engine::now_secs(), "view: run ends");
    let path = log.path().to_path_buf();
    finish(held, log, || {
        let _ = tx.send(Msg::RunDone(path));
    });
}

/// `c`'s reading of `item` `when`, unless `off` (its costly reading failed earlier in this run)
/// or Stop came: Stop and quit never wait for a reading (quit waits only [`EXIT_WAIT`] for
/// the run's last log lines), and a reading Stop cut measures nothing. A costly reading that
/// fails on its own sets `off`.
fn reading_of(
    c: &dyn Category,
    off: &mut bool,
    cx: &Cx,
    item: &Item,
    deadline: std::time::Instant,
    when: Moment,
) -> Option<Reading> {
    let stopped = || cx.ctx.stop.load(Ordering::Relaxed);
    if *off || stopped() {
        return None;
    }
    let r = c.reading(cx, item, deadline, when);
    if stopped() {
        return None;
    }
    if r.is_none() && c.costly_reading() {
        *off = true;
    }
    r
}

#[cfg(test)]
#[path = "cleanup_tests.rs"]
mod tests;
