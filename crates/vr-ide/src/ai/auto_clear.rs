//! Auto-clear (HU-0): vr-ide clears a claude session's context by itself at a clean stop point
//! and resumes it with one line the session wrote, because the session cannot type `/clear`
//! into its own prompt.
//!
//! - **Hand-off channel.** Every local claude run gets `VR_IDE_HANDOFF=<state>/ai/handoff/<id>`
//!   ([`spawn::HANDOFF_ENV`]): a file name in a 0700 folder of this user, new for every run. The
//!   session writes its resume line there at a clean stop point (no agents running, its work
//!   committed); team leaders use the same path.
//! - **Trigger.** The file is there, the session printed nothing for [`IDLE`] and shows claude's
//!   idle input box (the same screen read as the account switch, [`switch::start_screen`]), the
//!   user typed, pasted or clicked nothing in it for [`IDLE`], a team leader has no native
//!   workers running (a leader whose team another vr-ide runs is refused: its workers are not
//!   known here), and the tab was not cleared in the last [`EVERY`].
//! - **Context fill.** When claude's own indicator ("Context left until auto-compact: 9%",
//!   "Context low (9% remaining)") is at or under `ai_auto_clear_context_left`, nothing is
//!   cleared blindly: one line asks the session to write its hand-off; the clear follows once the
//!   file is there. No hand-off within [`ASK_WAIT`]: one notice, nothing else.
//! - **Action.** The file is read (no link, a regular file of this user, at most [`MAX`] bytes)
//!   and removed before anything is typed, so it cannot loop; then `/clear` + Enter; once the
//!   input box is back, the resume line (one line, control characters dropped; empty: a default
//!   line) + Enter; one notice. Input from the user after `/clear` leaves the resume line untyped.
//! - **Place.** Local windows only (`// place: local-only`): a remote window's sessions run on
//!   the server, get no hand-off channel and are never typed into from here.

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::fs::{FileType, Mode, OFlags};

use super::{AiSession, limits, spawn, switch, usage};
use crate::app::App;
use crate::commands::registry::{CmdArgs, CmdResult};
use crate::orch::runtime::Role;

/// No output and no user input in the tab for this long counts as idle.
pub const IDLE: Duration = Duration::from_secs(20);
/// At most one clear (and one hand-off request) per tab in this time.
pub const EVERY: Duration = Duration::from_secs(10 * 60);
/// How long the input box gets to come back after `/clear`.
pub const READY_WAIT: Duration = Duration::from_secs(30);
/// How long a session asked for its hand-off gets to write it.
pub const ASK_WAIT: Duration = Duration::from_secs(15 * 60);
/// How often a tab's hand-off file is looked for.
pub const POLL: Duration = Duration::from_secs(1);
/// Largest hand-off file read, in bytes.
pub const MAX: u64 = 1024;
/// The hand-off folder under `<state>/ai/`.
pub const DIR: &str = "handoff";

/// Typed after `/clear` when the hand-off is empty.
pub const DEFAULT_RESUME: &str = "Continue the work from where you left off.";
/// The same for a team leader.
pub const TEAM_RESUME: &str =
    "Read .ai-dev-team/workspace/02_tasks.md and continue the run from its hand-off line.";
/// Typed into a session whose context is nearly full.
pub const ASK_PROMPT: &str = "vr-ide: your context is nearly full. At the next clean stop point \
     (no agents running, work committed), write a one-line resume prompt to the file named by \
     $VR_IDE_HANDOFF; vr-ide then clears the context and sends that line back to you.";

/// What vr-ide keeps for auto-clear: the hand-off file of each run and each tab's state.
#[derive(Default)]
pub(crate) struct Book {
    /// The hand-off file of each local claude run, by its pid.
    runs: BTreeMap<u32, PathBuf>,
    /// Per tab, by session serial.
    tabs: BTreeMap<u64, Tab>,
    /// Hand-off files of ended vr-ide processes were removed (once per process).
    swept: bool,
}

#[derive(Default)]
struct Tab {
    /// The user's last key, paste or mouse report in the tab.
    typed_at: Option<Instant>,
    /// The last clear (rate limit).
    cleared: Option<Instant>,
    /// The last hand-off request (rate limit).
    asked_last: Option<Instant>,
    /// A hand-off request waits for its file.
    asked: Option<Instant>,
    /// The last refused hand-off or failed write (rate limit of its warning: a folder left at
    /// the hand-off path, which is never removed, is warned about once per [`EVERY`]).
    failed: Option<Instant>,
    /// When the hand-off file was last looked for.
    polled: Option<Instant>,
    /// `/clear` was typed; the resume line waits for the input box.
    clearing: Option<Clearing>,
}

struct Clearing {
    pid: u32,
    at: Instant,
    line: String,
}

impl Book {
    /// The user typed, pasted or clicked in tab `serial`.
    pub(crate) fn typed(&mut self, serial: u64, now: Instant) {
        self.tabs.entry(serial).or_default().typed_at = Some(now);
    }

    /// The hand-off file of run `pid`.
    pub(crate) fn path_for(&self, pid: u32) -> Option<&Path> {
        self.runs.get(&pid).map(PathBuf::as_path)
    }

    /// Run `pid` was started with `path` in its environment.
    pub(crate) fn add_run(&mut self, pid: u32, path: PathBuf) {
        self.runs.insert(pid, path);
    }

    /// A new hand-off file name in `<state>/ai/handoff` (the folder made 0700 and checked);
    /// `None` when the folder cannot be used or no random name can be made.
    pub(crate) fn new_path(&mut self, state: &Path) -> Option<PathBuf> {
        let dir = private_dir(&state.join("ai").join(DIR))?;
        if !self.swept {
            self.swept = true;
            sweep(&dir);
        }
        let mut b = [0u8; 16];
        let n = rustix::rand::getrandom(&mut b[..], rustix::rand::GetRandomFlags::empty()).ok()?;
        if n != b.len() {
            return None;
        }
        let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
        Some(dir.join(format!("{}-{hex}", std::process::id())))
    }

    /// Tab `serial` is clearing (its resume line is still to come).
    pub(crate) fn clearing(&self, serial: u64) -> bool {
        self.tabs.get(&serial).is_some_and(|t| t.clearing.is_some())
    }

    /// The user's last input in tab `serial` (tests).
    #[cfg(test)]
    pub(crate) fn typed_at(&self, serial: u64) -> Option<Instant> {
        self.tabs.get(&serial).and_then(|t| t.typed_at)
    }

    /// Tab `serial` waits for the hand-off it was asked for (tests).
    #[cfg(test)]
    pub(crate) fn asked(&self, serial: u64) -> bool {
        self.tabs.get(&serial).is_some_and(|t| t.asked.is_some())
    }
}

/// `dir` created 0700 if missing; a real folder of this user (not a link) whose group and other
/// bits are then cleared. `None` when it is not one.
pub(crate) fn private_dir(dir: &Path) -> Option<PathBuf> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .ok()?;
    let m = std::fs::symlink_metadata(dir).ok()?;
    if !m.file_type().is_dir() || m.uid() != rustix::process::geteuid().as_raw() {
        return None;
    }
    if m.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    }
    Some(dir.to_path_buf())
}

/// Removes the hand-off files of vr-ide processes that are gone (`<pid>-<hex>`).
fn sweep(dir: &Path) {
    let own = std::process::id();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some((pid, _)) = name.to_str().and_then(|n| n.split_once('-')) else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        if pid != own && !Path::new(&format!("/proc/{pid}")).exists() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Why a hand-off file was not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// It went away before it could be read.
    Gone,
    /// A link, a folder, a FIFO, or a file of another user.
    NotOwnFile,
    /// Over [`MAX`] bytes.
    TooBig,
}

/// Reads the hand-off file at `path` and removes it, whatever it was, before anything is typed:
/// opened without following a link and without blocking, a regular file of this user of at most
/// [`MAX`] bytes.
pub(crate) fn take_handoff(path: &Path) -> Result<String, Refusal> {
    let read = || -> Result<String, Refusal> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let fd = match rustix::fs::open(path, flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Err(Refusal::Gone),
            Err(_) => return Err(Refusal::NotOwnFile),
        };
        let st = rustix::fs::fstat(&fd).map_err(|_| Refusal::NotOwnFile)?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile
            || st.st_uid != rustix::process::geteuid().as_raw()
        {
            return Err(Refusal::NotOwnFile);
        }
        if u64::try_from(st.st_size).map_or(true, |n| n > MAX) {
            return Err(Refusal::TooBig);
        }
        let mut buf = Vec::new();
        std::fs::File::from(fd)
            .take(MAX + 1)
            .read_to_end(&mut buf)
            .map_err(|_| Refusal::NotOwnFile)?;
        if buf.len() as u64 > MAX {
            return Err(Refusal::TooBig);
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    };
    let text = read();
    // A link is removed, not its target.
    let _ = std::fs::remove_file(path);
    text
}

/// The resume line typed after `/clear`: `text` on one line, control and direction-changing
/// characters dropped, spaces collapsed; empty: the default line.
pub(crate) fn resume_line(text: &str, team: bool) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_control() || crate::ui::safe_text::is_unsafe_char(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let line = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if !line.is_empty() {
        line
    } else if team {
        TEAM_RESUME.to_string()
    } else {
        DEFAULT_RESUME.to_string()
    }
}

/// The percent of context claude says is left, read from the rows under its input box (the last
/// rule on screen): "Context left until auto-compact: 9%", "Context low (9% remaining)",
/// "9% context left". `None`: no indicator shown.
pub(crate) fn context_left(rows: &[&str]) -> Option<u8> {
    let last_rule = rows.iter().rposition(|r| limits::is_rule(r))?;
    rows[last_rule + 1..].iter().find_map(|row| indicator(row))
}

fn indicator(row: &str) -> Option<u8> {
    let percent_after = |s: &str| -> Option<u8> {
        let digits: String = s
            .trim_start()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let rest = s.trim_start()[digits.len()..].trim_start();
        (!digits.is_empty() && rest.starts_with('%'))
            .then(|| digits.parse::<u8>().ok())
            .flatten()
            .filter(|n| *n <= 100)
    };
    if let Some(at) = row.find("Context left until auto-compact:") {
        return percent_after(&row[at + "Context left until auto-compact:".len()..]);
    }
    if let Some(at) = row.find("Context low (") {
        return percent_after(&row[at + "Context low (".len()..]);
    }
    if let Some(at) = row.find("% context left") {
        let head = &row[..at];
        let start = head
            .char_indices()
            .rev()
            .take_while(|(_, c)| c.is_ascii_digit())
            .last()
            .map(|(i, _)| i)?;
        return percent_after(&row[start..]);
    }
    None
}

/// Native workers of a team leader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Workers {
    /// None running (or not a team leader).
    None,
    Running,
    /// Another vr-ide runs this team: its workers are not known here.
    Unknown,
}

/// What the trigger looks at for one tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Facts {
    /// `ai_auto_clear`.
    pub on: bool,
    /// The window and the tab's program are local.
    pub local: bool,
    /// The tab runs claude.
    pub claude: bool,
    pub running: bool,
    /// A clear of this tab is under way.
    pub busy: bool,
    /// No output for [`IDLE`].
    pub idle: bool,
    /// claude's idle input box, no dialog.
    pub ready: bool,
    /// The input box holds no unsent draft ([`input_empty`]).
    pub empty: bool,
    /// No user input in the tab for [`IDLE`].
    pub untouched: bool,
    pub workers: Workers,
    /// Not cleared in the last [`EVERY`].
    pub rate_ok: bool,
}

/// Why a tab is not cleared now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Block {
    Off,
    Remote,
    NotClaude,
    Exited,
    Busy,
    Output,
    Typing,
    NotReady,
    /// The input box holds a draft the user has not sent.
    Draft,
    Workers,
    Viewer,
    Rate,
}

/// Who asks for the clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    /// The hand-off file or the context indicator, on a loop pass.
    Auto,
    /// "AI: Clear Context Now": the setting, idle time, typing and the rate limit do not apply.
    Now,
}

/// The first condition that keeps the tab from being cleared, `None`: clear it.
pub(crate) fn blocked(f: &Facts, by: Trigger) -> Option<Block> {
    let auto = by == Trigger::Auto;
    if auto && !f.on {
        return Some(Block::Off);
    }
    if !f.local {
        return Some(Block::Remote);
    }
    if !f.claude {
        return Some(Block::NotClaude);
    }
    if !f.running {
        return Some(Block::Exited);
    }
    if f.busy {
        return Some(Block::Busy);
    }
    if auto && !f.idle {
        return Some(Block::Output);
    }
    if auto && !f.untouched {
        return Some(Block::Typing);
    }
    if !f.ready {
        return Some(Block::NotReady);
    }
    if !f.empty {
        return Some(Block::Draft);
    }
    match f.workers {
        Workers::Running => return Some(Block::Workers),
        Workers::Unknown => return Some(Block::Viewer),
        Workers::None => {}
    }
    if auto && !f.rate_ok {
        return Some(Block::Rate);
    }
    None
}

fn since(now: Instant, t: Option<Instant>, d: Duration) -> bool {
    t.is_none_or(|t| now.saturating_duration_since(t) >= d)
}

/// The screen rows of session `s` and its width, when they are the screen (not scrolled back).
fn rows(s: &AiSession) -> Option<(Vec<String>, usize)> {
    let grid = s.tab.grid_now();
    (grid.scroll_offset == 0).then(|| {
        let rows = (0..grid.rows).map(|r| grid.row_text(r)).collect();
        (rows, grid.cols)
    })
}

/// claude's idle input box, no dialog.
fn ready(tool: &str, rows: &[String], cols: usize) -> switch::Shown {
    let r: Vec<&str> = rows.iter().map(String::as_str).collect();
    switch::start_screen(tool, &r, cols)
}

/// claude's input box (the lowest prompt row between two rules) holds no text: nothing after
/// the prompt mark and only blank rows down to the rule under it. A draft the user has not sent
/// (typed or pasted) shows there, and `/clear` or a request typed after it would be sent with
/// it. False when no input box is found.
pub(crate) fn input_empty(rows: &[&str]) -> bool {
    let is_rule = |r: &str| limits::is_rule(r);
    let Some(p) = (1..rows.len()).rev().find(|&r| {
        limits::is_prompt(limits::strip(rows[r]).1)
            && is_rule(rows[r - 1])
            && rows[r + 1..].iter().take(4).any(|row| is_rule(row))
    }) else {
        return false;
    };
    let text = limits::strip(rows[p]).1;
    let after = text.strip_prefix(limits::PROMPTS).unwrap_or(text).trim();
    after.is_empty()
        && rows[p + 1..]
            .iter()
            .take_while(|row| !is_rule(row))
            .all(|row| limits::strip(row).1.trim().is_empty())
}

fn workers(app: &App, s: &AiSession) -> Workers {
    if !s.team {
        return Workers::None;
    }
    match app.orch.get() {
        Some(o) if o.serves(&s.root) => {
            if o.role() == Role::Viewer {
                return Workers::Unknown;
            }
            match o.tools() {
                Some(t) if !t.live_agents().is_empty() => Workers::Running,
                _ => Workers::None,
            }
        }
        _ => Workers::None,
    }
}

/// The facts of session `i` at `now`, and its screen rows when they were read (only once the
/// cheap conditions hold).
fn look(app: &App, i: usize, now: Instant) -> (Facts, Option<Vec<String>>) {
    let s = &app.ai.sessions[i];
    let tab = app.ai.auto_clear.tabs.get(&s.serial);
    let w = &s.limit_watch;
    let mut f = Facts {
        on: app.settings.ai_auto_clear,
        // The session's own place (S8b): a session of an SSH workspace beside a local window
        // runs on its server and is never cleared from here.
        local: super::session_place(app, s).is_local(),
        claude: s.tool == spawn::TEAM_TOOL,
        running: s.running(),
        busy: tab.is_some_and(|t| t.clearing.is_some()) || s.switch.busy(),
        idle: w.quiet(now) && since(now, w.last_output(), IDLE),
        ready: false,
        empty: false,
        untouched: since(now, tab.and_then(|t| t.typed_at), IDLE),
        workers: Workers::None,
        rate_ok: since(now, tab.and_then(|t| t.cleared), EVERY),
    };
    if !(f.local && f.claude && f.running && !f.busy) {
        return (f, None);
    }
    let rows = rows(s).map(|(rows, cols)| {
        f.ready = ready(&s.tool, &rows, cols) == switch::Shown::Ready;
        let r: Vec<&str> = rows.iter().map(String::as_str).collect();
        f.empty = input_empty(&r);
        rows
    });
    f.workers = workers(app, s);
    (f, rows)
}

/// The event loop's hook, after the limit check: hand-off files and context fill of every
/// session, and the clears under way. True when a notice was shown.
pub(crate) fn tick(app: &mut App, now: Instant) -> bool {
    // place: local-only — the hand-off folder and the runs are on this machine; a remote
    // window's sessions run on the server and are never typed into from here.
    if app.is_remote() {
        for t in app.ai.auto_clear.tabs.values_mut() {
            t.clearing = None;
            t.asked = None;
        }
        return false;
    }
    prune(app);
    let mut changed = false;
    for i in 0..app.ai.sessions.len() {
        // Each session by its own place: one of an SSH workspace is never looked at here, not
        // even its hand-off path (that would be a path on this disk).
        if !super::session_place(app, &app.ai.sessions[i]).is_local() {
            let serial = app.ai.sessions[i].serial;
            app.ai.auto_clear.tabs.remove(&serial);
            continue;
        }
        changed |= step(app, i, now);
    }
    changed
}

/// Forgets the tabs that closed and the runs that ended (their hand-off files go).
fn prune(app: &mut App) {
    let live: Vec<(u64, Option<u32>)> = app
        .ai
        .sessions
        .iter()
        .map(|s| (s.serial, s.tab.pid().filter(|_| s.running())))
        .collect();
    let book = &mut app.ai.auto_clear;
    book.tabs
        .retain(|serial, _| live.iter().any(|(s, _)| s == serial));
    let gone: Vec<u32> = book
        .runs
        .keys()
        .filter(|pid| !live.iter().any(|(_, p)| *p == Some(**pid)))
        .copied()
        .collect();
    for pid in gone {
        if let Some(path) = book.runs.remove(&pid) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn who(s: &AiSession) -> String {
    usage::account_name(&s.tool, s.account.as_deref())
}

fn step(app: &mut App, i: usize, now: Instant) -> bool {
    let serial = app.ai.sessions[i].serial;
    if app
        .ai
        .auto_clear
        .tabs
        .get(&serial)
        .is_some_and(|t| t.clearing.is_some())
    {
        return resume(app, i, now);
    }
    if !app.settings.ai_auto_clear {
        return false;
    }
    let Some(pid) = app.ai.sessions[i].tab.pid() else {
        return false;
    };
    let Some(path) = app.ai.auto_clear.runs.get(&pid).cloned() else {
        return false;
    };
    let tab = app.ai.auto_clear.tabs.entry(serial).or_default();
    if !since(now, tab.polled, POLL) {
        return false;
    }
    tab.polled = Some(now);
    let present = path.symlink_metadata().is_ok();
    // A refused hand-off or a failed write is warned about once per EVERY, never every poll
    // (a folder at the path is never removed and would otherwise warn each second).
    if !since(now, tab.failed, EVERY) {
        return false;
    }
    if !present {
        if let Some(at) = tab.asked {
            if now.saturating_duration_since(at) < ASK_WAIT {
                return false;
            }
            tab.asked = None;
            let who = who(&app.ai.sessions[i]);
            let mins = ASK_WAIT.as_secs() / 60;
            let note = app.tf(
                "auto_clear.no_handoff",
                &[("who", &who), ("minutes", &mins)],
            );
            app.warn(note);
            return true;
        }
        if !since(now, tab.asked_last, EVERY) {
            return false;
        }
    }
    let (facts, rows) = look(app, i, now);
    if blocked(&facts, Trigger::Auto).is_some() {
        return false;
    }
    if present {
        return take_and_clear(app, i, now, &path);
    }
    let threshold = app.settings.ai_auto_clear_context_left;
    let Some(rows) = rows else {
        return false;
    };
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    match context_left(&rows) {
        Some(left) if left <= threshold => ask(app, i, now, left),
        _ => false,
    }
}

/// Types the hand-off request into session `i`.
fn ask(app: &mut App, i: usize, now: Instant, left: u8) -> bool {
    let s = &mut app.ai.sessions[i];
    let serial = s.serial;
    let who = who(s);
    if !type_line(s, ASK_PROMPT) {
        let tab = app.ai.auto_clear.tabs.entry(serial).or_default();
        tab.failed = Some(now);
        tab.asked_last = Some(now);
        let note = app.tf("auto_clear.write_failed", &[("who", &who)]);
        app.warn(note);
        return true;
    }
    let tab = app.ai.auto_clear.tabs.entry(serial).or_default();
    tab.asked = Some(now);
    tab.asked_last = Some(now);
    let note = app.tf("auto_clear.asked", &[("who", &who), ("left", &left)]);
    app.info(note);
    true
}

/// `text` and Enter into the session's program, as the account switch types its line. False
/// when the program could not be written to.
pub(crate) fn type_line(s: &mut AiSession, text: &str) -> bool {
    let mut bytes = vr_term::encode_paste(text, s.tab.grid_now().modes);
    bytes.push(b'\r');
    // What follows on the screen is the answer to this line, not the user's text.
    s.limit_watch.typed_input(&bytes);
    s.tab.write(&bytes).is_ok()
}

/// Reads and removes the hand-off file, then types `/clear`.
fn take_and_clear(app: &mut App, i: usize, now: Instant, path: &Path) -> bool {
    let who = who(&app.ai.sessions[i]);
    let team = app.ai.sessions[i].team;
    let serial = app.ai.sessions[i].serial;
    let text = take_handoff(path);
    if matches!(text, Err(Refusal::NotOwnFile | Refusal::TooBig)) {
        app.ai.auto_clear.tabs.entry(serial).or_default().failed = Some(now);
    }
    let text = match text {
        Ok(t) => t,
        Err(Refusal::Gone) => return false,
        Err(Refusal::NotOwnFile) => {
            let note = app.tf("auto_clear.not_own_file", &[("who", &who)]);
            app.warn(note);
            return true;
        }
        Err(Refusal::TooBig) => {
            let note = app.tf("auto_clear.too_big", &[("who", &who), ("max", &MAX)]);
            app.warn(note);
            return true;
        }
    };
    start_clear(app, i, now, resume_line(&text, team))
}

/// Types `/clear` into session `i`; the resume `line` follows once its input box is back.
fn start_clear(app: &mut App, i: usize, now: Instant, line: String) -> bool {
    let s = &mut app.ai.sessions[i];
    let (serial, pid, who) = (s.serial, s.tab.pid(), who(s));
    let Some(pid) = pid else {
        return false;
    };
    if !type_line(s, "/clear") {
        let tab = app.ai.auto_clear.tabs.entry(serial).or_default();
        tab.failed = Some(now);
        tab.cleared = Some(now);
        let note = app.tf("auto_clear.write_failed", &[("who", &who)]);
        app.warn(note);
        return true;
    }
    let tab = app.ai.auto_clear.tabs.entry(serial).or_default();
    tab.clearing = Some(Clearing { pid, at: now, line });
    tab.cleared = Some(now);
    tab.asked = None;
    true
}

/// A clear under way: once claude printed after `/clear`, went quiet and shows its idle input
/// box, the resume line is typed and the notice shown.
fn resume(app: &mut App, i: usize, now: Instant) -> bool {
    let s = &app.ai.sessions[i];
    let serial = s.serial;
    let who = who(s);
    let Some(tab) = app.ai.auto_clear.tabs.get_mut(&serial) else {
        return false;
    };
    let Some(c) = &tab.clearing else {
        return false;
    };
    // Another run took the tab, or it exited: nothing is typed.
    if !s.running() || s.tab.pid() != Some(c.pid) {
        tab.clearing = None;
        return false;
    }
    // The user took over: the resume line is theirs to type.
    if tab.typed_at.is_some_and(|t| t > c.at) {
        tab.clearing = None;
        return false;
    }
    if now.saturating_duration_since(c.at) >= READY_WAIT {
        tab.clearing = None;
        let note = app.tf("auto_clear.not_ready", &[("who", &who)]);
        app.warn(note);
        return true;
    }
    let w = &s.limit_watch;
    if !w.last_output().is_some_and(|t| t > c.at) || !w.quiet(now) {
        return false;
    }
    let Some((rows, cols)) = rows(s) else {
        return false;
    };
    let r: Vec<&str> = rows.iter().map(String::as_str).collect();
    let empty = input_empty(&r);
    match ready(&s.tool, &rows, cols) {
        switch::Shown::Busy => false,
        // Text in the box (it came after `/clear`): wait; the user's input ends the clear.
        switch::Shown::Ready if !empty => false,
        switch::Shown::Login | switch::Shown::Dialog => {
            tab.clearing = None;
            let note = app.tf("auto_clear.not_ready", &[("who", &who)]);
            app.warn(note);
            true
        }
        switch::Shown::Ready => {
            let line = tab.clearing.take().map(|c| c.line).unwrap_or_default();
            let s = &mut app.ai.sessions[i];
            if type_line(s, &line) {
                let note = app.tf("auto_clear.done", &[("who", &who)]);
                app.info(note);
            } else {
                let note = app.tf("auto_clear.write_failed", &[("who", &who)]);
                app.warn(note);
            }
            true
        }
    }
}

/// "AI: Clear Context Now" (`ai.clear_context`): clears the active claude session at once with
/// its hand-off line, else the default line; the setting, idle time and the rate limit do not
/// apply, claude's idle input box and (for a team leader) no running workers do.
pub fn command(app: &mut App, _: CmdArgs) -> CmdResult {
    // place: local-only — the place table refuses `ai.clear_context` in a remote window first.
    if app.is_remote() {
        return Ok(());
    }
    let now = Instant::now();
    let i = app.ai.active;
    if app.ai.active_session().is_none() {
        app.info(app.t("auto_clear.cmd_none"));
        return Ok(());
    }
    prune(app);
    let (facts, _) = look(app, i, now);
    let who = who(&app.ai.sessions[i]);
    let args: &[(&str, &dyn std::fmt::Display)] = &[("who", &who)];
    let refused = match blocked(&facts, Trigger::Now) {
        None => None,
        Some(Block::Remote) => Some(app.tf("auto_clear.cmd_remote", args)),
        Some(Block::NotClaude) => Some(app.tf("auto_clear.cmd_not_claude", args)),
        Some(Block::Exited) => Some(app.tf("auto_clear.cmd_exited", args)),
        Some(Block::Busy) => Some(app.tf("auto_clear.cmd_busy", args)),
        Some(Block::Workers) => Some(app.tf("auto_clear.cmd_workers", args)),
        Some(Block::Viewer) => Some(app.tf("auto_clear.cmd_viewer", args)),
        Some(Block::Draft) => Some(app.tf("auto_clear.cmd_draft", args)),
        Some(_) => Some(app.tf("auto_clear.cmd_not_ready", args)),
    };
    if let Some(note) = refused {
        app.info(note);
        return Ok(());
    }
    let team = app.ai.sessions[i].team;
    let path = app.ai.sessions[i]
        .tab
        .pid()
        .and_then(|pid| app.ai.auto_clear.path_for(pid))
        .map(Path::to_path_buf);
    let text = match path {
        Some(p) if p.symlink_metadata().is_ok() => match take_handoff(&p) {
            Ok(t) => t,
            Err(Refusal::Gone) => String::new(),
            Err(Refusal::NotOwnFile) => {
                let note = app.tf("auto_clear.not_own_file", &[("who", &who)]);
                app.warn(note);
                return Ok(());
            }
            Err(Refusal::TooBig) => {
                let note = app.tf("auto_clear.too_big", &[("who", &who), ("max", &MAX)]);
                app.warn(note);
                return Ok(());
            }
        },
        _ => String::new(),
    };
    start_clear(app, i, now, resume_line(&text, team));
    app.dirty = true;
    Ok(())
}

#[cfg(test)]
#[path = "auto_clear_tests.rs"]
mod tests;
