//! A shell in a PTY with an emulator fed by a reader thread.
//!
//! Threads per terminal (they end when the PTY is hung up, and at the latest when `Drop` fires
//! the wake eventfd, even if a process outside the child's group still holds the slave):
//! - reader: reads its own non-blocking copy of the PTY master, feeds the emulator in small
//!   locked slices, raises `Notify`; it runs below the UI thread's CPU priority and reads no
//!   faster than it parses, so a flood waits in the kernel's PTY buffer (the program blocks)
//!   rather than in memory;
//! - writer: writes queued input (keys, pastes, emulator replies; at most
//!   [`MAX_PENDING_INPUT`] bytes queued) so neither the UI nor the reader ever blocks on a
//!   program that does not read its input;
//! - waiter: waits for the child without reaping it, then reaps it under the status lock so a
//!   process-group signal can never reach a recycled pid.
//!
//! [`Terminal::attach`] runs the same reader and writer over the two pipes of a [`PtyLink`]; its
//! waiter asks the link's [`PtyControl`] instead, and signals, size and foreground go there too.

use std::os::fd::{BorrowedFd, OwnedFd};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{ClipboardType, Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use crate::alt::{self, Found};
use crate::integration;
use crate::link::{AttachOptions, PtyControl, PtyLink, PtySignal};
use crate::marks::{self, Mark};
use crate::snapshot;
use crate::types::{
    CommandMark, Copied, Copies, Grid, MAX_COPY, Notify, SelectionKind, SpawnExtras, SpawnOptions,
    TermError, TermStatus,
};

/// How long a child gets to exit after SIGHUP before the group gets SIGKILL, and again after it.
pub const KILL_GRACE: Duration = Duration::from_millis(300);
/// How long `Drop` waits for the helper threads after the child is gone before detaching them.
const JOIN_WAIT: Duration = Duration::from_millis(200);
/// Bytes read from the PTY per syscall.
const READ_BUF: usize = 64 * 1024;
/// Bytes parsed per emulator lock, so a snapshot never waits long behind a flood of output.
const PARSE_SLICE: usize = 4 * 1024;
/// Nice steps a reader runs below the thread that started the terminal, so floods in many
/// terminals never compete with the UI thread for the CPU as equals.
const READER_NICE: i32 = 10;
/// Input queued for a program that is not reading it; more is refused rather than buffered.
pub const MAX_PENDING_INPUT: usize = 1024 * 1024;

/// Variables that describe the terminal vr-ide itself runs in; a shell in vr-ide's terminal must
/// not see them (`tmux` would refuse to start as "nested", programs would size themselves to
/// the wrong window or pick features of the wrong emulator).
const OUTER_TERMINAL_ENV: &[&str] = &[
    "TMUX",
    "TMUX_PANE",
    "STY",
    "WINDOW",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "TERM_SESSION_ID",
    "TERMINAL_EMULATOR",
    "VTE_VERSION",
    "COLUMNS",
    "LINES",
    "WINDOWID",
    "KITTY_WINDOW_ID",
    "KITTY_PID",
    "KITTY_PUBLIC_KEY",
    "KITTY_LISTEN_ON",
    "KITTY_INSTALLATION_DIR",
    "WEZTERM_PANE",
    "WEZTERM_UNIX_SOCKET",
    "WEZTERM_EXECUTABLE",
    "WEZTERM_EXECUTABLE_DIR",
    "WEZTERM_CONFIG_DIR",
    "WEZTERM_CONFIG_FILE",
    "ALACRITTY_WINDOW_ID",
    "ALACRITTY_SOCKET",
    "ALACRITTY_LOG",
    "KONSOLE_VERSION",
    "KONSOLE_DBUS_SESSION",
    "KONSOLE_DBUS_SERVICE",
    "KONSOLE_DBUS_WINDOW",
    "SHELL_SESSION_ID",
    "GNOME_TERMINAL_SCREEN",
    "GNOME_TERMINAL_SERVICE",
    "TERMINATOR_UUID",
    "TERMINATOR_DBUS_NAME",
    "TERMINATOR_DBUS_PATH",
    "TILIX_ID",
    "GHOSTTY_RESOURCES_DIR",
    "GHOSTTY_BIN_DIR",
    "GHOSTTY_SHELL_FEATURES",
    "WT_SESSION",
    "WT_PROFILE_ID",
    "ITERM_SESSION_ID",
    "ITERM_PROFILE",
    "LC_TERMINAL",
    "LC_TERMINAL_VERSION",
    "VSCODE_INJECTION",
    "VSCODE_GIT_IPC_HANDLE",
];

/// Adds `len` to the queued-input count unless that passes [`MAX_PENDING_INPUT`]; on refusal
/// returns the count as it was.
fn reserve(pending: &AtomicUsize, len: usize) -> Result<(), usize> {
    pending
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n + len <= MAX_PENDING_INPUT).then_some(n + len)
        })
        .map(|_| ())
}

pub(crate) struct Size {
    pub cols: usize,
    pub rows: usize,
}

#[cfg(test)]
pub(crate) fn test_size(cols: usize, rows: usize) -> Size {
    Size { cols, rows }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// The place the jumps between commands go on from (VS Code's `markNavigationAddon`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nav {
    Top,
    Bottom,
    /// The prompt of this number.
    Command(u64),
}

enum Input {
    Bytes(Vec<u8>),
    Stop,
}

/// Receives the emulator's events on the reader thread (inside the emulator lock).
#[derive(Clone)]
pub(crate) struct Listener {
    title: Arc<Mutex<Option<String>>>,
    input: Sender<Input>,
    pending: Arc<AtomicUsize>,
    copies: Arc<Mutex<Copies>>,
    /// A copy came while none waited in `copies`: `Notify` is due even without a snapshot.
    copied: Arc<AtomicBool>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Title(title) => *lock(&self.title) = Some(title),
            Event::ResetTitle => *lock(&self.title) = None,
            // Replies to queries (cursor position, device attributes) go through the input queue:
            // writing here could block the reader with the emulator locked.
            // Over the cap the reply is dropped: a program that leaves its input unread cannot use
            // the answer, and queueing it would let printed queries grow memory without bound.
            Event::PtyWrite(text) if reserve(&self.pending, text.len()).is_ok() => {
                let _ = self.input.send(Input::Bytes(text.into_bytes()));
            }
            // An empty text would only clear what the user copied.
            Event::ClipboardStore(target, text) if !text.is_empty() => self.copy(target, text),
            // Clipboard, colour and pixel-size queries are not answered;
            // programs time out on them, as they do in terminals that lack them.
            _ => {}
        }
    }
}

impl Listener {
    fn copy(&self, target: ClipboardType, text: String) {
        let mut copies = lock(&self.copies);
        if *copies == Copies::default() {
            self.copied.store(true, Ordering::SeqCst);
        }
        if text.len() > MAX_COPY {
            copies.too_long = true;
            return;
        }
        let copied = Some(Copied {
            at: Instant::now(),
            text,
        });
        match target {
            ClipboardType::Clipboard => copies.clipboard = copied,
            ClipboardType::Selection => copies.primary = copied,
        }
    }
}

struct Shared {
    term: Mutex<Term<Listener>>,
    /// Snapshots waiting for the emulator lock; the reader steps aside while this is non-zero.
    snapshot_waiting: AtomicUsize,
    title: Arc<Mutex<Option<String>>>,
    status: Mutex<TermStatus>,
    status_changed: Condvar,
    /// Output (or an exit) arrived since the last snapshot; `Notify` fires on the
    /// false → true edge, and for a copy (see [`Listener::copied`]).
    dirty: AtomicBool,
    /// Set by `Drop`: no more `Notify` calls for a terminal the UI already let go.
    closed: AtomicBool,
    /// Set by `Drop` once its signals are sent: an attached terminal's waiter stops asking.
    waiter_stop: AtomicBool,
    /// The alternate screen the program last left (see [`alt`]): an exited program's snapshot
    /// shows it while [`alt::Left::holds`].
    alt_left: Mutex<Option<alt::Left>>,
    /// The last snapshot showed the kept alternate screen in place of the emulator's rows, so
    /// no selection can be made on it.
    composed: AtomicBool,
    /// The shell integration marks seen (see [`marks`]); locked after the emulator, never before.
    marks: Mutex<marks::Log>,
    /// Where the last jump to a previous / next command went (VS Code's mark navigation).
    nav: Mutex<Nav>,
    /// The history's cap (`SpawnOptions::scrollback`).
    scrollback: usize,
    /// The listener every emulator of this terminal gets (see [`Shared::empty_term`]).
    listener: Listener,
    notify: Notify,
    /// The selection being dragged; locked after the emulator, never before.
    held: Mutex<Option<Held>>,
}

impl Shared {
    /// Reads the held highlight off the emulator. Call under its lock before anything changes
    /// its cells: a release copies what was shown, not what is there by then.
    fn keep_shown(&self, term: &Term<Listener>) {
        if let Some(held) = lock(&self.held).as_mut()
            && matches!(held.shown, Shown::Live)
        {
            held.shown = Shown::Kept(selected_text(term));
        }
    }

    fn mark_dirty(&self) {
        let first = !self.dirty.swap(true, Ordering::SeqCst);
        let copied = self.listener.copied.swap(false, Ordering::SeqCst);
        if (first || copied) && !self.closed.load(Ordering::SeqCst) {
            (self.notify)();
        }
    }

    /// A new, empty emulator of `size` with this terminal's history cap and listener.
    fn empty_term(&self, size: Size) -> Term<Listener> {
        Term::new(term_config(self.scrollback), &size, self.listener.clone())
    }
}

fn term_config(scrollback: usize) -> Config {
    Config {
        scrolling_history: scrollback,
        osc52: Osc52::OnlyCopy,
        ..Config::default()
    }
}

/// Runs `f` on the emulator under its lock, for the reader. If `f` panics, the emulator it may
/// have left half-changed is replaced by an empty one of the same size, and the alternate-screen
/// copy dropped, before the lock is released, so the UI never reads a broken emulator; then the
/// panic goes on to the reader's own handler (see [`end_after_panic`]).
fn change_term<R>(shared: &Shared, f: impl FnOnce(&mut Term<Listener>) -> R) -> R {
    let mut term = lock(&shared.term);
    shared.keep_shown(&term);
    match panic::catch_unwind(AssertUnwindSafe(|| f(&mut term))) {
        Ok(out) => out,
        Err(payload) => {
            let size = Size {
                cols: term.columns(),
                rows: term.screen_lines(),
            };
            let broken = std::mem::replace(&mut *term, shared.empty_term(size));
            *lock(&shared.alt_left) = None;
            drop(term);
            drop(broken);
            panic::resume_unwind(payload)
        }
    }
}

/// One end of a held selection, found again after the program drew its lines again.
struct Place {
    line: i32,
    col: Column,
    text: String,
    /// The history's length at the time: what it grew by is how far the lines moved up.
    history: i32,
}

impl Place {
    fn new(term: &Term<Listener>, point: Point) -> Place {
        Place {
            line: point.line.0,
            col: point.column,
            text: line_text(term, point.line.0),
            history: term.history_size() as i32,
        }
    }

    /// Where it is now: on its line, moved up with the output, when that still reads the same,
    /// else on its screen row, where a live region stays. A `full` history does not tell how
    /// far lines moved: the nearest one above that reads the same, at most a screen up.
    fn point(&self, term: &Term<Listener>, full: bool) -> Option<Point> {
        let g = term.grid();
        let (history, rows) = (g.history_size() as i32, g.screen_lines() as i32);
        let moved = self.line - (history - self.history);
        let up = if full { rows } else { 0 };
        let line = (moved - up..=moved)
            .rev()
            .find(|l| (-history..rows).contains(l) && line_text(term, *l) == self.text)
            .unwrap_or(self.line);
        (-history..rows)
            .contains(&line)
            .then(|| Point::new(Line(line), self.col))
    }
}

/// The characters of a grid line without its trailing blanks.
fn line_text(term: &Term<Listener>, line: i32) -> String {
    let row = &term.grid()[Line(line)];
    let text: String = (0..term.columns()).map(|c| row[Column(c)].c).collect();
    text.trim_end().to_string()
}

/// The selection whose button is still down.
struct Held {
    ty: SelectionType,
    start: Place,
    /// `None`: nothing but the start (its cell, word or line).
    end: Option<Place>,
    /// The view cell of the pointer.
    pointer: (usize, usize),
    size: (usize, usize),
    alt: bool,
    /// The program erased its lines, so the emulator cannot tell where it belongs.
    dropped: bool,
    shown: Shown,
}

/// The text under the highlight in the last snapshot. Building it takes tens of milliseconds
/// for a long selection, so it is built only when the emulator is about to change.
enum Shown {
    /// No snapshot was taken since the pointer moved.
    Not,
    /// The emulator has not changed since: its selection is what was shown.
    Live,
    Kept(Option<String>),
}

/// What a held selection must not lose: the grid's size and which screen shows.
fn screen_of(term: &Term<Listener>) -> ((usize, usize), bool) {
    let alt = term.mode().contains(TermMode::ALT_SCREEN);
    ((term.columns(), term.screen_lines()), alt)
}

impl Held {
    /// The selection again, on the lines as they are now; `None` when they are gone, or the
    /// terminal has another size or shows its other screen.
    fn selection(&self, term: &Term<Listener>, full: bool) -> Option<Selection> {
        if (self.size, self.alt) != screen_of(term) {
            return None;
        }
        let mut sel = Selection::new(self.ty, self.start.point(term, full)?, Side::Left);
        if let Some(end) = &self.end {
            sel.update(end.point(term, full)?, Side::Right);
            sel.include_all();
        }
        Some(sel)
    }
}

/// The parts of a terminal every backend builds the same way.
struct Parts {
    shared: Arc<Shared>,
    input_tx: Sender<Input>,
    input_rx: Receiver<Input>,
    pending: Arc<AtomicUsize>,
}

impl Parts {
    fn new(cols: u16, rows: u16, scrollback: usize, notify: Notify) -> Parts {
        let (input_tx, input_rx) = mpsc::channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let title = Arc::new(Mutex::new(None));
        let listener = Listener {
            title: title.clone(),
            input: input_tx.clone(),
            pending: pending.clone(),
            copies: Arc::default(),
            copied: Arc::default(),
        };
        let size = Size {
            cols: usize::from(cols),
            rows: usize::from(rows),
        };
        let shared = Arc::new(Shared {
            term: Mutex::new(Term::new(term_config(scrollback), &size, listener.clone())),
            snapshot_waiting: AtomicUsize::new(0),
            title,
            status: Mutex::new(TermStatus::Running),
            status_changed: Condvar::new(),
            dirty: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            waiter_stop: AtomicBool::new(false),
            alt_left: Mutex::default(),
            composed: AtomicBool::new(false),
            marks: Mutex::default(),
            nav: Mutex::new(Nav::Bottom),
            scrollback,
            listener,
            notify,
            held: Mutex::default(),
        });
        Parts {
            shared,
            input_tx,
            input_rx,
            pending,
        }
    }
}

/// Starts a helper thread that holds a clone of `alive` until it ends.
fn spawn_thread(
    alive: &Sender<()>,
    name: &str,
    body: impl FnOnce() + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    let alive = alive.clone();
    thread::Builder::new().name(name.into()).spawn(move || {
        let _alive = alive;
        body();
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic on a helper thread must not take the UI down with it; the data stays usable.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A running (or exited) program in a PTY.
pub struct Terminal {
    shared: Arc<Shared>,
    master: Option<Box<dyn MasterPty + Send>>,
    /// The PTY elsewhere of an attached terminal (then `master` and `pid` are `None`).
    control: Option<Arc<dyn PtyControl>>,
    input: Sender<Input>,
    pending: Arc<AtomicUsize>,
    /// The child's pid, which is also its process group and session id (portable-pty `setsid`s).
    pid: Option<rustix::process::Pid>,
    size: Mutex<(u16, u16)>,
    /// The cell size in pixels the PTY was last given (0 x 0: not known).
    cell_px: Mutex<(u16, u16)>,
    threads: Vec<JoinHandle<()>>,
    /// Disconnects once every helper thread has ended.
    alive: Receiver<()>,
    /// Made readable by `Drop` so the reader and writer leave their polls and close their
    /// master fds even when something outside our process group still holds the slave.
    wake: Arc<OwnedFd>,
    /// The shell started through vr-ide's shell integration scripts.
    integrated: bool,
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminal")
            .field("pid", &self.pid())
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl Terminal {
    /// Starts `opts.shell` in a new PTY session with `TERM=xterm-256color`; `COLORTERM`
    /// is left as inherited (the caller sets it through `opts.env`). `notify` is called (coalesced) whenever there is something new to draw.
    pub fn spawn(opts: SpawnOptions, notify: Notify) -> Result<Terminal, TermError> {
        Terminal::spawn_with(opts, SpawnExtras::default(), notify)
    }

    /// [`Terminal::spawn`] for a session with variables to withhold.
    pub fn spawn_with(
        opts: SpawnOptions,
        extras: SpawnExtras,
        notify: Notify,
    ) -> Result<Terminal, TermError> {
        if opts.cols == 0 || opts.rows == 0 {
            return Err(TermError::BadSize {
                cols: opts.cols,
                rows: opts.rows,
            });
        }
        // portable-pty silently falls back to $HOME for a missing directory; refuse instead.
        if !opts.cwd.is_dir() {
            return Err(TermError::BadCwd(opts.cwd.clone()));
        }
        let pair = native_pty_system()
            .openpty(pty_size(opts.cols, opts.rows, 0, 0))
            .map_err(|e| TermError::Pty(e.to_string()))?;
        let injection = extras.shell_integration.as_deref().and_then(|dir| {
            integration::inject(dir, &opts.shell, &opts.args, &opts.env, |key| {
                (!extras.env_remove.iter().any(|k| k == key))
                    .then(|| std::env::var_os(key))
                    .flatten()
            })
        });
        let mut cmd = CommandBuilder::new(&opts.shell);
        match &injection {
            Some(i) => cmd.args(&i.args),
            None => cmd.args(&opts.args),
        }
        cmd.cwd(&opts.cwd);
        for key in OUTER_TERMINAL_ENV {
            cmd.env_remove(key);
        }
        // A shell started from a vr-ide terminal does not hand on what the integration set there.
        for key in integration::ENV {
            cmd.env_remove(key);
        }
        for key in &extras.env_remove {
            cmd.env_remove(key);
        }
        cmd.env("TERM", "xterm-256color");
        for (key, value) in &opts.env {
            cmd.env(key, value);
        }
        for (key, value) in injection.iter().flat_map(|i| &i.env) {
            cmd.env(key, value);
        }
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| TermError::Spawn {
                shell: opts.shell.display().to_string(),
                reason: e.to_string(),
            })?;
        // Only the child may hold the slave, so the reader sees EOF once the child's side closes.
        drop(pair.slave);
        let pid = child
            .process_id()
            .and_then(|p| rustix::process::Pid::from_raw(p as i32));

        let (reader, writer, wake) = match pty_io(pair.master.as_ref()) {
            Ok(io) => io,
            Err(e) => {
                if let Some(pid) = pid {
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                let _ = child.wait();
                return Err(TermError::Pty(e.to_string()));
            }
        };

        let Parts {
            shared,
            input_tx,
            input_rx,
            pending,
        } = Parts::new(opts.cols, opts.rows, opts.scrollback, notify);
        let (alive_tx, alive) = mpsc::channel::<()>();
        // The waiter goes first: once it runs, dropping the half-built terminal below kills and
        // reaps the child like any other terminal.
        let waiter_shared = shared.clone();
        let waiter = spawn_thread(&alive_tx, "vr-term-waiter", move || {
            wait_loop(child, pid, &waiter_shared)
        });
        let waiter = match waiter {
            Ok(handle) => handle,
            Err(e) => {
                if let Some(pid) = pid {
                    use rustix::process::{Signal, WaitOptions, kill_process_group, waitpid};
                    let _ = kill_process_group(pid, Signal::KILL);
                    let _ = waitpid(Some(pid), WaitOptions::empty());
                }
                return Err(e.into());
            }
        };
        let mut terminal = Terminal {
            shared: shared.clone(),
            master: Some(pair.master),
            control: None,
            input: input_tx,
            pending,
            pid,
            size: Mutex::new((opts.cols, opts.rows)),
            cell_px: Mutex::new((0, 0)),
            threads: vec![waiter],
            alive,
            wake,
            integrated: injection.is_some(),
        };
        // A host (ssh) is never the program that left: what its group shows is the remote side.
        let root = match pid {
            Some(pid) if !extras.hosts_programs => Root::Pid(pid),
            _ => Root::None,
        };
        terminal.start_io(&alive_tx, reader, writer, input_rx, root)?;
        Ok(terminal)
    }

    /// Runs the emulator over a PTY that lives elsewhere: `link.output` is read as the program's
    /// output, `link.input` gets its input, and the waiter, signals, size and foreground go to
    /// `link.control`. The PTY was sized by whoever created it. The alternate-screen copy works as for
    /// [`Terminal::spawn_with`] (`extras.env_remove` has nothing to act on). Dropping it hangs up (then kills) the program and closes both pipes.
    pub fn attach(
        opts: AttachOptions,
        extras: SpawnExtras,
        link: PtyLink,
        notify: Notify,
    ) -> Result<Terminal, TermError> {
        if opts.cols == 0 || opts.rows == 0 {
            return Err(TermError::BadSize {
                cols: opts.cols,
                rows: opts.rows,
            });
        }
        let PtyLink {
            output,
            input,
            control,
        } = link;
        let wake = pipe_io(&output, &input).map_err(|e| TermError::Pty(e.to_string()))?;
        let Parts {
            shared,
            input_tx,
            input_rx,
            pending,
        } = Parts::new(opts.cols, opts.rows, opts.scrollback, notify);
        let (alive_tx, alive) = mpsc::channel::<()>();
        let waiter_shared = shared.clone();
        let waiter_control = control.clone();
        // Nothing to undo if this fails: the link's owner still holds the program.
        let waiter = spawn_thread(&alive_tx, "vr-term-waiter", move || {
            link_wait_loop(&*waiter_control, &waiter_shared)
        })?;
        let mut terminal = Terminal {
            shared,
            master: None,
            control: Some(control.clone()),
            input: input_tx,
            pending,
            pid: None,
            size: Mutex::new((opts.cols, opts.rows)),
            cell_px: Mutex::new((0, 0)),
            threads: vec![waiter],
            alive,
            wake,
            integrated: false,
        };
        let root = if extras.hosts_programs {
            Root::None
        } else {
            Root::Link(control)
        };
        terminal.start_io(&alive_tx, output, input, input_rx, root)?;
        Ok(terminal)
    }

    /// Starts the reader and the writer. On failure the caller drops `self`, which ends the
    /// program like any other terminal.
    fn start_io(
        &mut self,
        alive_tx: &Sender<()>,
        reader: OwnedFd,
        writer: OwnedFd,
        input_rx: Receiver<Input>,
        root: Root,
    ) -> std::io::Result<()> {
        let shared = self.shared.clone();
        let reader_wake = self.wake.clone();
        let pid = self.pid;
        let control = self.control.clone();
        let reader = spawn_thread(alive_tx, "vr-term-reader", move || {
            let read = panic::catch_unwind(AssertUnwindSafe(|| {
                read_loop(&reader, &reader_wake, &shared, root)
            }));
            if read.is_err() {
                end_after_panic(&reader, &reader_wake, &shared, pid, control.as_deref());
            }
        })?;
        self.threads.push(reader);
        let wake = self.wake.clone();
        let pending = self.pending.clone();
        let writer = spawn_thread(alive_tx, "vr-term-writer", move || {
            write_loop(&writer, &wake, input_rx, &pending)
        })?;
        self.threads.push(writer);
        Ok(())
    }

    /// The shell itself is the terminal's foreground process group (`tcgetpgrp` on the PTY
    /// equals its pid): no program it started (an editor, a pager, `sudo`) holds the
    /// keyboard. False when that cannot be told (exited, closed, no pid).
    pub fn shell_in_foreground(&self) -> bool {
        if let Some(control) = &self.control {
            return control.foreground().is_some_and(|f| f.shell);
        }
        match (&self.master, self.pid) {
            (Some(m), Some(pid)) => m.process_group_leader() == Some(pid.as_raw_nonzero().get()),
            _ => false,
        }
    }

    /// The terminal's foreground process group id (`tcgetpgrp`); `None` when it cannot be told.
    pub fn foreground_pgid(&self) -> Option<u32> {
        if let Some(control) = &self.control {
            return control.foreground().map(|f| f.pgid).filter(|p| *p > 0);
        }
        let pgid = self.master.as_ref()?.process_group_leader()?;
        u32::try_from(pgid).ok().filter(|p| *p > 0)
    }

    /// The shell started through vr-ide's shell integration scripts ([`SpawnExtras::shell_integration`]),
    /// so its prompts and commands are marked.
    pub fn shell_integration(&self) -> bool {
        self.integrated
    }

    /// The child's pid (also its process group id).
    pub fn pid(&self) -> Option<u32> {
        if let Some(control) = &self.control {
            return control.pid();
        }
        self.pid.map(|p| p.as_raw_nonzero().get() as u32)
    }

    /// Current size as (cols, rows).
    pub fn size(&self) -> (u16, u16) {
        *lock(&self.size)
    }

    /// The cell size in pixels last given with [`Terminal::resize_with_pixels`] (0 x 0 at spawn).
    pub fn cell_pixels(&self) -> (u16, u16) {
        *lock(&self.cell_px)
    }

    /// Bytes queued for the program (typed input and emulator replies) and not yet written.
    pub fn pending_input(&self) -> usize {
        self.pending.load(Ordering::SeqCst)
    }

    /// Queues bytes for the program (use the `encode_*` helpers). Never blocks.
    pub fn write(&self, bytes: &[u8]) -> Result<(), TermError> {
        if self.status() != TermStatus::Running {
            return Err(TermError::Closed);
        }
        if bytes.is_empty() {
            return Ok(());
        }
        // Keys after a program the terminal's program ran left the alternate screen mean the
        // terminal's program went on in the main screen (`alt::Left::holds`); keys to the
        // terminal's own program while it shuts down change nothing.
        if let Some(left) = lock(&self.shared.alt_left).as_mut() {
            left.input = true;
        }
        // Input starts the jumps between commands from the bottom again.
        *lock(&self.shared.nav) = Nav::Bottom;
        reserve(&self.pending, bytes.len()).map_err(TermError::InputBacklog)?;
        self.input.send(Input::Bytes(bytes.to_vec())).map_err(|_| {
            self.pending.fetch_sub(bytes.len(), Ordering::SeqCst);
            TermError::Closed
        })
    }

    /// Resizes the emulator and the PTY (the program gets SIGWINCH); the PTY reports 0 pixels.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), TermError> {
        self.resize_with_pixels(cols, rows, 0, 0)
    }

    /// Like `resize`, and the PTY reports `cols * cell_w` by `rows * cell_h` pixels (saturating).
    pub fn resize_with_pixels(
        &self,
        cols: u16,
        rows: u16,
        cell_w: u16,
        cell_h: u16,
    ) -> Result<(), TermError> {
        if cols == 0 || rows == 0 {
            return Err(TermError::BadSize { cols, rows });
        }
        let mut size = lock(&self.size);
        let exited = self.status() != TermStatus::Running;
        // Emulator first, so what the program redraws after SIGWINCH lands on the new grid.
        let mut term = self.term();
        self.shared.keep_shown(&term);
        if term.columns() != usize::from(cols) {
            self.keep_left_across_width(&term, exited);
        }
        term.resize(Size {
            cols: usize::from(cols),
            rows: usize::from(rows),
        });
        drop(term);
        if let Some(master) = &self.master {
            master
                .resize(pty_size(cols, rows, cell_w, cell_h))
                .map_err(|e| TermError::Pty(e.to_string()))?;
        }
        // An ended program's PTY is gone (or out of reach); only the view changes then.
        if let Some(control) = &self.control
            && !exited
        {
            let px = pty_size(cols, rows, cell_w, cell_h);
            control.resize(cols, rows, px.pixel_width, px.pixel_height)?;
        }
        *size = (cols, rows);
        *lock(&self.cell_px) = (cell_w, cell_h);
        Ok(())
    }

    /// Before a width change, which re-wraps the main screen and so moves the line the program
    /// left the alternate screen at: an exited program's view is fixed as it is now; a running
    /// program may still print after leaving, so its copy is dropped.
    fn keep_left_across_width(&self, term: &Term<Listener>, exited: bool) {
        let mut slot = lock(&self.shared.alt_left);
        let Some(left) = slot.as_mut() else { return };
        if left.frozen.is_some() {
            return;
        }
        let at_bottom =
            term.grid().display_offset() == 0 && !term.mode().contains(TermMode::ALT_SCREEN);
        if exited && at_bottom {
            let main = snapshot::capture(term).into_grid(None);
            if left.holds(&main, self.shared.scrollback) {
                left.frozen = alt::content(left, &main);
            }
        }
        if left.frozen.is_none() {
            *slot = None;
        }
    }

    /// Running, exited with its code once the child is reaped, or (attached only) the link lost.
    pub fn status(&self) -> TermStatus {
        *lock(&self.shared.status)
    }

    /// Waits up to `timeout` for the child to exit; returns the status at that point.
    pub fn wait_exit(&self, timeout: Duration) -> TermStatus {
        let deadline = Instant::now() + timeout;
        let mut status = lock(&self.shared.status);
        while *status == TermStatus::Running {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            status = self
                .shared
                .status_changed
                .wait_timeout(status, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *status
    }

    /// Sends SIGHUP to the child's process group, then SIGKILL after [`KILL_GRACE`] if it is
    /// still running, and returns once it is reaped (or after a second grace period, so at
    /// most `2 * KILL_GRACE`). A no-op once the child has exited.
    pub fn kill(&self) {
        for signal in [PtySignal::Hup, PtySignal::Kill] {
            if !self.signal_group(signal) {
                return;
            }
            if self.wait_exit(KILL_GRACE) != TermStatus::Running {
                return;
            }
        }
    }

    /// Sends SIGHUP to the child's process group and returns at once: the caller watches
    /// [`Terminal::status`] and decides how long the child gets (a restart that must not overlap
    /// the old run). False once the child has exited.
    pub fn hang_up(&self) -> bool {
        self.signal_group(PtySignal::Hup)
    }

    /// Sends SIGKILL to the child's process group and returns at once (for a child that outlived
    /// its time after [`Terminal::hang_up`]). False once the child has exited.
    pub fn force_kill(&self) -> bool {
        self.signal_group(PtySignal::Kill)
    }

    fn signal_group(&self, signal: PtySignal) -> bool {
        signal_group(&self.shared, self.pid, self.control.as_deref(), signal)
    }

    /// The emulator, taken ahead of the reader so a flood cannot hold the UI thread up.
    fn term(&self) -> MutexGuard<'_, Term<Listener>> {
        self.shared.snapshot_waiting.fetch_add(1, Ordering::SeqCst);
        let term = lock(&self.shared.term);
        self.shared.snapshot_waiting.fetch_sub(1, Ordering::SeqCst);
        term
    }

    /// Moves the view `lines` up into the history (negative: down), clamped to the history;
    /// returns the new offset. The emulator keeps a scrolled-back view on the same lines while
    /// output arrives: the offset grows with every line pushed into the history (up to the
    /// scrollback cap, where the oldest lines drop out), so new output never pulls it down.
    /// At offset 0 the view follows the output.
    pub fn scroll(&self, lines: isize) -> usize {
        // Far beyond any history, and safe from overflow inside the emulator's i32 maths.
        const FAR: isize = 1 << 30;
        let mut term = self.term();
        term.scroll_display(Scroll::Delta(lines.clamp(-FAR, FAR) as i32));
        term.grid().display_offset()
    }

    /// Back to the bottom: the view follows the output again.
    pub fn scroll_to_bottom(&self) {
        self.term().scroll_display(Scroll::Bottom);
    }

    /// The screen at the view's offset into the history (see [`Terminal::scroll`]), with
    /// cursor, title and modes. Also re-arms `Notify`. A program that exited right after
    /// leaving the alternate screen shows that screen at the bottom of the view (see [`alt`]).
    pub fn snapshot(&self) -> Grid {
        self.snapshot_marked().0
    }

    /// [`Terminal::snapshot`] with the commands shell integration marked on it (OSC 133, see
    /// [`marks`]): one per prompt that starts on the view, empty command lines left out.
    pub fn snapshot_marked(&self) -> (Grid, Vec<CommandMark>) {
        let exited = self.status() != TermStatus::Running;
        let mut term = self.term();
        self.keep_held(&mut term, true);
        if let Some(held) = lock(&self.shared.held).as_mut() {
            held.shown = Shown::Live;
        }
        self.shared.dirty.store(false, Ordering::SeqCst);
        let captured = snapshot::capture(&term);
        let at_bottom =
            term.grid().display_offset() == 0 && !term.mode().contains(TermMode::ALT_SCREEN);
        // The title lives beside the emulator but is written under its lock (by the listener).
        let title = lock(&self.shared.title).clone();
        let prompts = captured.prompt_rows();
        let commands = if prompts.is_empty() {
            Vec::new()
        } else {
            let log = lock(&self.shared.marks);
            let nav = *lock(&self.shared.nav);
            prompts
                .into_iter()
                .filter_map(|(row, seq)| {
                    let s = log.shown(seq)?;
                    Some(CommandMark {
                        row,
                        state: s.state,
                        started: s.started,
                        took: s.took,
                        current: nav == Nav::Command(seq),
                    })
                })
                .collect()
        };
        drop(term);
        let grid = captured.into_grid(title);
        let left = if exited && at_bottom {
            lock(&self.shared.alt_left)
                .as_ref()
                .filter(|left| left.holds(&grid, self.shared.scrollback))
                .cloned()
        } else {
            None
        };
        self.shared.composed.store(left.is_some(), Ordering::SeqCst);
        match left {
            // The kept screen covers the rows the marks were found on.
            Some(left) => (alt::compose(&left, grid), Vec::new()),
            None => (grid, commands),
        }
    }

    /// Scrolls to the previous (`up`) or next command as VS Code's "Scroll to Previous / Next
    /// Command" does (`markNavigationAddon.ts`): only commands that ran count; from the bottom
    /// the last one; with the view away from the last target, the one above / below the view's
    /// top line; past the first / last, the top / bottom of the history. The view moves only
    /// when the command is off screen, to put it a quarter of the view from the top. Returns
    /// the new offset.
    pub fn scroll_to_command(&self, up: bool) -> usize {
        let mut term = self.term();
        let g = term.grid();
        let (history, rows, cols) = (g.history_size(), g.screen_lines(), g.columns());
        let offset = g.display_offset();
        let log = lock(&self.shared.marks);
        // Prompt lines counted from the top of the history, oldest first.
        let mut commands: Vec<(usize, u64)> = Vec::new();
        let mut prev = None;
        for line in 0..history + rows {
            let row = &g[Line(line as i32 - history as i32)];
            let seq = marks::row_seq((0..cols).map(|c| &row[Column(c)]));
            if let Some(s) = seq
                && prev != Some(s)
                && log.shown(s).is_some_and(|s| s.ran)
            {
                commands.push((line, s));
            }
            prev = seq;
        }
        drop(log);
        let top = history - offset;
        let shown = |line: usize| line >= top && line < top + rows;
        let mut nav = lock(&self.shared.nav);
        let at = match *nav {
            Nav::Command(seq) => commands
                .iter()
                .position(|&(line, s)| s == seq && shown(line)),
            _ => None,
        };
        let len = commands.len() as isize;
        let index: isize = match (*nav, at) {
            (Nav::Command(_), Some(i)) => i as isize + if up { -1 } else { 1 },
            (Nav::Bottom, _) if offset == 0 => {
                if up {
                    len - 1
                } else {
                    len
                }
            }
            (Nav::Top, _) if top == 0 => {
                if up {
                    -1
                } else {
                    0
                }
            }
            // The view is elsewhere: go from its top line.
            _ if up => commands.iter().filter(|&&(l, _)| l < top).count() as isize - 1,
            _ => commands.iter().filter(|&&(l, _)| l <= top).count() as isize,
        };
        let target = if index < 0 {
            *nav = Nav::Top;
            history
        } else if index >= len {
            *nav = Nav::Bottom;
            0
        } else {
            let (line, seq) = commands[index as usize];
            *nav = Nav::Command(seq);
            if shown(line) {
                offset
            } else {
                history - line.saturating_sub(rows / 4).min(history)
            }
        };
        drop(nav);
        term.scroll_display(Scroll::Delta(target as i32 - offset as i32));
        term.grid().display_offset()
    }

    /// Starts a selection of `kind` at cell (`row`, `col`) of the view (clamped to it), in
    /// place of any other. A simple one selects nothing until [`Terminal::select_to`] reaches
    /// another cell; a word or line one holds its word or line at once. The emulator keeps it
    /// on its text while output scrolls the screen or the view moves through the history. It is
    /// held until [`Terminal::select_end`] or [`Terminal::select_release`]: when the program
    /// draws its lines again meanwhile, every snapshot selects them again. A new size or another
    /// screen drops it. Nothing is selected on the kept screen of an exited program (see [`alt`]).
    pub fn select_start(&self, kind: SelectionKind, row: usize, col: usize) {
        let mut term = self.term();
        if self.shared.composed.load(Ordering::SeqCst) {
            term.selection = None;
            *lock(&self.shared.held) = None;
            return;
        }
        let point = view_point(&term, row, col);
        let ty = match kind {
            SelectionKind::Simple => SelectionType::Simple,
            SelectionKind::Word => SelectionType::Semantic,
            SelectionKind::Line => SelectionType::Lines,
        };
        term.selection = Some(Selection::new(ty, point, Side::Left));
        let (size, alt) = screen_of(&term);
        *lock(&self.shared.held) = Some(Held {
            ty,
            start: Place::new(&term, point),
            end: None,
            pointer: (row, col),
            size,
            alt,
            dropped: false,
            shown: Shown::Not,
        });
        self.shared.mark_dirty();
    }

    /// Moves the selection's end to cell (`row`, `col`) of the view (clamped to it): the cells
    /// from its start to there are selected, both ends included, whichever way it goes. A
    /// simple selection back on its first cell selects nothing again. A pointer still on the
    /// cell it was on last leaves the selection on its text, wherever output moved that.
    /// No-op without a selection.
    pub fn select_to(&self, row: usize, col: usize) {
        self.move_end(&mut self.term(), row, col);
    }

    /// [`Terminal::select_to`], then lets go as [`Terminal::select_release`] does and returns the
    /// selected text: what the last snapshot highlighted when the pointer has not moved since. A
    /// program that changed that text meanwhile loses the selection, as it now covers another.
    pub fn select_end(&self, row: usize, col: usize) -> Option<String> {
        let mut term = self.term();
        self.move_end(&mut term, row, col);
        let now = selected_text(&term);
        let held = lock(&self.shared.held).take();
        let Some(Shown::Kept(shown)) = held.map(|h| h.shown) else {
            return now;
        };
        if shown != now {
            term.selection = None;
            self.shared.mark_dirty();
        }
        shown
    }

    /// The button is up: the selection stays, but a program that draws its lines again drops it.
    pub fn select_release(&self) {
        *lock(&self.shared.held) = None;
    }

    /// Selects the held selection again when the program dropped it by drawing its lines again.
    /// `anew`: also when it was put back before. The screen may have been half drawn then.
    fn keep_held(&self, term: &mut Term<Listener>, anew: bool) {
        let mut held = lock(&self.shared.held);
        let Some(held) = held.as_mut() else { return };
        let lost = term.selection.is_none() || (anew && held.dropped);
        if !lost || self.shared.composed.load(Ordering::SeqCst) {
            return;
        }
        held.dropped = true;
        term.selection = held.selection(term, term.history_size() >= self.shared.scrollback);
    }

    fn move_end(&self, term: &mut Term<Listener>, row: usize, col: usize) {
        self.keep_held(term, false);
        let mut held = lock(&self.shared.held);
        if held.as_ref().is_some_and(|h| h.pointer == (row, col)) {
            return;
        }
        let Some(mut sel) = term.selection.clone() else {
            return;
        };
        let point = view_point(term, row, col);
        sel.update(point, Side::Right);
        sel.include_all();
        let one_cell =
            sel.ty == SelectionType::Simple && sel.to_range(term).is_some_and(|r| r.start == r.end);
        if one_cell {
            sel = Selection::new(SelectionType::Simple, point, Side::Left);
        }
        if let Some(held) = held.as_mut() {
            held.end = (!one_cell).then(|| Place::new(term, point));
            held.pointer = (row, col);
            held.shown = Shown::Not;
        }
        term.selection = Some(sel);
        self.shared.mark_dirty();
    }

    /// What the program copied with OSC 52 since the last call, each text at most [`MAX_COPY`]
    /// bytes. A query for the clipboard is never answered.
    pub fn take_copies(&self) -> Copies {
        std::mem::take(&mut *lock(&self.shared.listener.copies))
    }

    /// Drops the selection.
    pub fn clear_selection(&self) {
        let mut term = self.term();
        *lock(&self.shared.held) = None;
        if term.selection.take().is_some() {
            self.shared.mark_dirty();
        }
    }

    /// The selected text as the emulator reads it: a line that wrapped at the edge joins the
    /// next without a newline, a wide character comes once, trailing blanks of a line are
    /// left out. A line selection comes without its final newline, so pasting it never runs it.
    /// `None` when nothing is selected.
    pub fn selection_text(&self) -> Option<String> {
        let mut term = self.term();
        self.keep_held(&mut term, false);
        selected_text(&term)
    }
}

/// See [`Terminal::selection_text`].
fn selected_text(term: &Term<Listener>) -> Option<String> {
    let mut text = term.selection_to_string()?;
    let is_line = term
        .selection
        .as_ref()
        .is_some_and(|sel| sel.ty == SelectionType::Lines);
    if is_line && text.ends_with('\n') {
        text.pop();
    }
    Some(text).filter(|text| !text.is_empty())
}

/// Signals the child's process group (`pid`, or through `control` when attached) while the child
/// is unreaped; false once it has exited (attached: also once the link is lost, or when the
/// control says so).
fn signal_group(
    shared: &Shared,
    pid: Option<rustix::process::Pid>,
    control: Option<&dyn PtyControl>,
    signal: PtySignal,
) -> bool {
    // The waiter reaps under this lock, so while it reads Running the pid cannot have been
    // recycled and the group is still ours.
    let status = lock(&shared.status);
    if *status != TermStatus::Running {
        return false;
    }
    if let Some(control) = control {
        // A control may block on its link: not under the status lock. A signal that races the
        // end of the program is answered false by the control.
        drop(status);
        return control.signal(signal);
    }
    if let Some(pid) = pid {
        let signal = match signal {
            PtySignal::Hup => rustix::process::Signal::HUP,
            PtySignal::Kill => rustix::process::Signal::KILL,
        };
        let _ = rustix::process::kill_process_group(pid, signal);
    }
    true
}

/// The emulator's point for cell (`row`, `col`) of the view, clamped to the screen.
fn view_point(term: &Term<Listener>, row: usize, col: usize) -> Point {
    let g = term.grid();
    let row = row.min(g.screen_lines().saturating_sub(1));
    let col = col.min(g.columns().saturating_sub(1));
    let line = i64::try_from(row).unwrap_or(0) - g.display_offset() as i64;
    Point::new(Line(line as i32), Column(col))
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        self.kill();
        self.shared.waiter_stop.store(true, Ordering::SeqCst);
        let _ = self.input.send(Input::Stop);
        // Wake the reader and writer: they return and close their master fds (an attached
        // terminal: its pipes, which tells the link's owner we are gone), so with ours
        // gone the master is closed and the kernel hangs up whatever still holds the slave.
        let _ = rustix::io::write(&*self.wake, &1u64.to_ne_bytes());
        self.master.take();
        // Normally both are gone within microseconds; a thread stuck anyway (never seen) is
        // detached after JOIN_WAIT instead of holding up the caller.
        let deadline = Instant::now() + JOIN_WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.alive.recv_timeout(left) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Disconnected | RecvTimeoutError::Timeout) => break,
            }
        }
        for handle in self.threads.drain(..) {
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
    }
}

fn pty_size(cols: u16, rows: u16, cell_w: u16, cell_h: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: cols.saturating_mul(cell_w),
        pixel_height: rows.saturating_mul(cell_h),
    }
}

/// Our own non-blocking, close-on-exec copies of the master for the reader and the writer, and
/// the wake eventfd. portable-pty's reader / writer block in read/write, which `Drop` could not
/// interrupt.
fn pty_io(master: &(dyn MasterPty + Send)) -> std::io::Result<(OwnedFd, OwnedFd, Arc<OwnedFd>)> {
    use rustix::event::{EventfdFlags, eventfd};
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    use rustix::io::fcntl_dupfd_cloexec;
    let raw = master
        .as_raw_fd()
        .ok_or_else(|| std::io::Error::other("pty master has no fd"))?;
    // SAFETY: `master` owns `raw` and outlives this borrow; it is only duplicated here.
    let fd = unsafe { BorrowedFd::borrow_raw(raw) };
    // CLOEXEC: another terminal spawned later must not inherit (and so keep alive) this PTY.
    let reader = fcntl_dupfd_cloexec(fd, 0)?;
    let writer = fcntl_dupfd_cloexec(fd, 0)?;
    // O_NONBLOCK lives on the shared open file description: one call covers every copy.
    fcntl_setfl(&reader, fcntl_getfl(&reader)? | OFlags::NONBLOCK)?;
    let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
    Ok((reader, writer, Arc::new(wake)))
}

/// Makes an attached terminal's pipes non-blocking and close-on-exec, and creates the wake
/// eventfd. Each pipe end is its own open file description, so both get `O_NONBLOCK`.
fn pipe_io(output: &OwnedFd, input: &OwnedFd) -> std::io::Result<Arc<OwnedFd>> {
    use rustix::event::{EventfdFlags, eventfd};
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    use rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};
    for fd in [output, input] {
        fcntl_setfl(fd, fcntl_getfl(fd)? | OFlags::NONBLOCK)?;
        fcntl_setfd(fd, fcntl_getfd(fd)? | FdFlags::CLOEXEC)?;
    }
    let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
    Ok(Arc::new(wake))
}

/// Whose foreground group counts as the terminal's own program for the alternate-screen copy.
enum Root {
    /// A program that hosts others (`SpawnExtras::hosts_programs`), or no pid: none of the
    /// leaves it shows counts as its own.
    None,
    /// A local child: its pid is also its process group.
    Pid(rustix::process::Pid),
    /// An attached PTY: the control's last known foreground.
    Link(Arc<dyn PtyControl>),
}

/// Waits until `fd` is ready for `events` or `wake` fires; false on wake or a poll error.
fn ready(fd: &OwnedFd, events: PollFlags, wake: &OwnedFd) -> bool {
    loop {
        let mut fds = [PollFd::new(fd, events), PollFd::new(wake, PollFlags::IN)];
        match poll(&mut fds, None) {
            Ok(_) if !fds[1].revents().is_empty() => return false,
            Ok(_) if !fds[0].revents().is_empty() => return true,
            Ok(_) | Err(Errno::INTR) => continue,
            Err(_) => return false,
        }
    }
}

/// Feeds the emulator, copying the alternate screen just before each sequence that leaves it.
struct Feed<'a> {
    shared: &'a Shared,
    parser: Processor,
    /// The end of the last output when it may be the start of such a sequence.
    held: Vec<u8>,
    /// The reader's copy of the master, for the terminal's foreground process group.
    master: &'a OwnedFd,
    root: Root,
    /// Whether the child's own process group held the terminal when the alternate screen was
    /// last entered.
    entered_by_root: Option<bool>,
}

impl Feed<'_> {
    fn parse(&mut self, bytes: &[u8]) {
        for slice in bytes.chunks(PARSE_SLICE) {
            while self.shared.snapshot_waiting.load(Ordering::SeqCst) > 0 {
                thread::yield_now();
            }
            let parser = &mut self.parser;
            change_term(self.shared, |term| parser.advance(term, slice));
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        let joined;
        let mut rest = if self.held.is_empty() {
            bytes
        } else {
            let mut held = std::mem::take(&mut self.held);
            held.extend_from_slice(bytes);
            joined = held;
            &joined[..]
        };
        // The next mark and the next screen switch, as offsets into `rest`. Each is kept while
        // `rest` is cut from the front past the other, so every byte is scanned once per kind.
        let mut mark = marks::find_mark(rest);
        let mut switch = alt::find_switch(rest);
        loop {
            let switch_at = match &switch {
                Found::Switch { start, .. } | Found::Partial(start) => Some(*start),
                Found::None => None,
            };
            if let Some(at) = mark.start()
                && switch_at.is_none_or(|s| at < s)
            {
                let marks::Found::Mark {
                    start,
                    end,
                    mark: m,
                } = mark
                else {
                    self.parse(&rest[..at]);
                    self.held = rest[at..].to_vec();
                    return;
                };
                self.parse(&rest[..start]);
                if let Some(m) = m {
                    self.mark(m);
                }
                rest = &rest[end..];
                mark = marks::find_mark(rest);
                switch = match switch {
                    Found::Switch {
                        start,
                        end: e,
                        enter,
                    } if start >= end => Found::Switch {
                        start: start - end,
                        end: e - end,
                        enter,
                    },
                    Found::Partial(start) if start >= end => Found::Partial(start - end),
                    Found::None => Found::None,
                    _ => alt::find_switch(rest),
                };
                continue;
            }
            let shift = |mark: marks::Found, by: usize, rest: &[u8]| match mark {
                marks::Found::Mark { start, end, mark } if start >= by => marks::Found::Mark {
                    start: start - by,
                    end: end - by,
                    mark,
                },
                marks::Found::Partial(start) if start >= by => marks::Found::Partial(start - by),
                marks::Found::None => marks::Found::None,
                _ => marks::find_mark(rest),
            };
            match switch {
                Found::Switch { start, end, enter } => {
                    self.parse(&rest[..start]);
                    if enter {
                        // A job-control shell gives a program the terminal before starting it,
                        // so whoever enters holds it; by a leave a quitting program may already
                        // be gone and its shell holding the terminal again.
                        self.entered_by_root = Some(self.root_in_foreground());
                        self.parse(&rest[start..end]);
                    } else {
                        let root = match self.entered_by_root.take() {
                            Some(root) => root,
                            None => self.root_in_foreground(),
                        };
                        self.leave(&rest[start..end], root);
                    }
                    rest = &rest[end..];
                    mark = shift(mark, end, rest);
                    switch = alt::find_switch(rest);
                }
                Found::Partial(start) => {
                    self.parse(&rest[..start]);
                    self.held = rest[start..].to_vec();
                    return;
                }
                Found::None => {
                    self.parse(rest);
                    return;
                }
            }
        }
    }

    /// Applies a shell integration mark at this point of the output.
    fn mark(&mut self, m: Mark) {
        let shared = self.shared;
        change_term(shared, |term| {
            marks::apply(term, &mut lock(&shared.marks), m, Instant::now());
        });
    }

    /// The child's own process group holds the terminal (`tcgetpgrp`): no program it started
    /// (vim from a shell with job control) is in the foreground. False when it cannot be told
    /// and for a program that hosts others.
    fn root_in_foreground(&self) -> bool {
        match &self.root {
            Root::None => false,
            Root::Pid(pid) => rustix::termios::tcgetpgrp(self.master).ok() == Some(*pid),
            Root::Link(control) => control.foreground().is_some_and(|f| f.shell),
        }
    }

    /// Parses `seq` (a mode reset that leaves the alternate screen), keeping the screen it left;
    /// `root`: the terminal's own program wrote it.
    fn leave(&mut self, seq: &[u8], root: bool) {
        let shared = self.shared;
        let parser = &mut self.parser;
        change_term(shared, |term| {
            let before = term
                .mode()
                .contains(TermMode::ALT_SCREEN)
                .then(|| snapshot::capture(term));
            parser.advance(term, seq);
            let Some(before) = before else { return };
            if term.mode().contains(TermMode::ALT_SCREEN) {
                return;
            }
            let g = term.grid();
            let line = g.history_size() + usize::try_from(g.cursor.point.line.0).unwrap_or(0);
            let history = g.history_size();
            // Stored before the emulator lock is released: a snapshot never sees the main screen
            // of an exited program without the copy.
            *lock(&shared.alt_left) = Some(alt::Left {
                grid: before.into_grid(None),
                line,
                history,
                cols: g.columns(),
                root,
                input: false,
                frozen: None,
            });
        });
    }

    /// The held bytes turned out to be the end of the output: plain output after all.
    fn flush(&mut self) {
        let held = std::mem::take(&mut self.held);
        self.parse(&held);
    }
}

/// Lowers the calling thread's CPU priority by [`READER_NICE`] steps (capped at the lowest).
/// On Linux `setpriority(PRIO_PROCESS, 0)` acts on the calling thread alone.
fn lower_own_priority() {
    use rustix::process::{getpriority_process, setpriority_process};
    if let Ok(nice) = getpriority_process(None) {
        let _ = setpriority_process(None, (nice + READER_NICE).min(19));
    }
}

fn read_loop(reader: &OwnedFd, wake: &OwnedFd, shared: &Shared, root: Root) {
    lower_own_priority();
    let mut feed = Feed {
        shared,
        parser: Processor::new(),
        held: Vec::new(),
        master: reader,
        root,
        entered_by_root: None,
    };
    let mut buf = vec![0u8; READ_BUF];
    let mut parse = |bytes: &[u8]| feed.feed(bytes);
    loop {
        // A holder of the slave that writes faster than we parse would never let the read hit
        // EAGAIN (where the wake fd is polled), so look at the close flag on every round too.
        if shared.closed.load(Ordering::SeqCst) {
            return;
        }
        let n = match rustix::io::read(reader, &mut buf[..]) {
            Ok(n) if n > 0 => n,
            Err(Errno::INTR) => continue,
            Err(Errno::AGAIN) if ready(reader, PollFlags::IN, wake) => continue,
            // EOF, or EIO once every holder of the slave side has gone, or `Drop`'s wake.
            Ok(_) | Err(_) => break,
        };
        parse(&buf[..n]);
        shared.mark_dirty();
    }
    if !feed.held.is_empty() && !shared.closed.load(Ordering::SeqCst) {
        feed.flush();
        shared.mark_dirty();
    }
}

/// Runs on the reader thread once `read_loop` unwinds, when nothing shows the program's output:
/// ends the program as closing its tab does (SIGHUP, then SIGKILL after [`KILL_GRACE`]) while
/// reading and dropping its output, so it never blocks on a full PTY. The waiter then marks the
/// terminal exited. Returns at EOF / EIO, or on `Drop`'s wake.
fn end_after_panic(
    reader: &OwnedFd,
    wake: &OwnedFd,
    shared: &Shared,
    pid: Option<rustix::process::Pid>,
    control: Option<&dyn PtyControl>,
) {
    // A `Notify` that unwound left `dirty` set without the UI having been told.
    shared.dirty.store(false, Ordering::SeqCst);
    let _ = panic::catch_unwind(AssertUnwindSafe(|| shared.mark_dirty()));
    signal_group(shared, pid, control, PtySignal::Hup);
    let kill_at = Instant::now() + KILL_GRACE;
    let mut killed = false;
    let mut buf = vec![0u8; READ_BUF];
    while !shared.closed.load(Ordering::SeqCst) {
        let now = Instant::now();
        if !killed && now >= kill_at {
            signal_group(shared, pid, control, PtySignal::Kill);
            killed = true;
        }
        match rustix::io::read(reader, &mut buf[..]) {
            Ok(n) if n > 0 => {}
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => {
                let left = (!killed)
                    .then(|| Timespec::try_from(kill_at.saturating_duration_since(now)).ok())
                    .flatten();
                let mut fds = [
                    PollFd::new(reader, PollFlags::IN),
                    PollFd::new(wake, PollFlags::IN),
                ];
                match poll(&mut fds, left.as_ref()) {
                    Ok(_) if !fds[1].revents().is_empty() => return,
                    Ok(_) | Err(Errno::INTR) => {}
                    Err(_) => return,
                }
            }
            Ok(_) | Err(_) => return,
        }
    }
}

fn write_loop(writer: &OwnedFd, wake: &OwnedFd, rx: Receiver<Input>, pending: &AtomicUsize) {
    while let Ok(Input::Bytes(bytes)) = rx.recv() {
        let mut rest = &bytes[..];
        let ok = loop {
            if rest.is_empty() {
                break true;
            }
            match rustix::io::write(writer, rest) {
                Ok(n) => rest = &rest[n..],
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => {
                    if !ready(writer, PollFlags::OUT, wake) {
                        break false;
                    }
                }
                Err(_) => break false,
            }
        };
        pending.fetch_sub(bytes.len(), Ordering::SeqCst);
        if !ok {
            return;
        }
    }
}

fn wait_loop(
    mut child: Box<dyn portable_pty::Child + Send + Sync>,
    pid: Option<rustix::process::Pid>,
    shared: &Shared,
) {
    use rustix::process::{WaitId, WaitIdOptions, waitid};
    // Wait without reaping: the pid (= process group) stays ours until the reap below, which
    // happens under the status lock that `signal_group` takes.
    let code = pid.and_then(|pid| {
        loop {
            match waitid(
                WaitId::Pid(pid),
                WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
            ) {
                Ok(Some(st)) => {
                    break st
                        .exit_status()
                        .or_else(|| st.terminating_signal().map(|sig| 128 + sig));
                }
                Ok(None) | Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break None,
            }
        }
    });
    let mut status = lock(&shared.status);
    let reaped = child.wait();
    let code = code
        .or_else(|| reaped.ok().map(|s| s.exit_code() as i32))
        .unwrap_or(-1);
    *status = TermStatus::Exited(code);
    drop(status);
    shared.status_changed.notify_all();
    shared.mark_dirty();
}

/// The attached terminal's waiter: asks the control until the program ended or the link was
/// lost, or until `Drop` stops it once its signals are sent.
fn link_wait_loop(control: &dyn PtyControl, shared: &Shared) {
    const ASK: Duration = Duration::from_millis(100);
    loop {
        if let Some(end) = control.wait(ASK) {
            *lock(&shared.status) = end;
            shared.status_changed.notify_all();
            shared.mark_dirty();
            return;
        }
        if shared.waiter_stop.load(Ordering::SeqCst) {
            return;
        }
    }
}

#[cfg(test)]
mod pixel_tests {
    use super::pty_size;

    #[test]
    fn pty_size_multiplies_and_saturates() {
        let s = pty_size(80, 24, 9, 18);
        assert_eq!((s.pixel_width, s.pixel_height), (720, 432));
        let s = pty_size(80, 24, 0, 0);
        assert_eq!((s.pixel_width, s.pixel_height), (0, 0));
        let s = pty_size(1000, 1000, 200, 200);
        assert_eq!((s.pixel_width, s.pixel_height), (u16::MAX, u16::MAX));
    }
}

#[cfg(test)]
mod pixel_pty_tests {
    use super::{SpawnOptions, Terminal};
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::Arc;

    #[test]
    fn resize_with_pixels_reaches_the_pty_and_resize_clears_them() {
        let term = Terminal::spawn_with(
            SpawnOptions {
                shell: PathBuf::from("/bin/sh"),
                args: vec![OsString::from("-c"), OsString::from("read x")],
                cwd: PathBuf::from("/"),
                env: Vec::new(),
                cols: 80,
                rows: 24,
                scrollback: 100,
            },
            Default::default(),
            Arc::new(|| {}),
        )
        .expect("spawn /bin/sh");
        let size = |t: &Terminal| t.master.as_ref().unwrap().get_size().unwrap();
        term.resize_with_pixels(100, 30, 9, 18).unwrap();
        let s = size(&term);
        assert_eq!(
            (s.cols, s.rows, s.pixel_width, s.pixel_height),
            (100, 30, 900, 540)
        );
        term.resize(80, 24).unwrap();
        let s = size(&term);
        assert_eq!((s.pixel_width, s.pixel_height), (0, 0));
    }
}

#[cfg(test)]
mod reader_panic_tests {
    use super::*;

    fn cell(shared: &Shared, line: i32, col: usize) -> char {
        lock(&shared.term).grid()[Point::new(Line(line), Column(col))].c
    }

    #[test]
    fn a_panic_while_the_reader_changes_the_emulator_leaves_an_empty_one_and_no_poisoned_lock() {
        let Parts { shared, .. } = Parts::new(40, 10, 100, Arc::new(|| {}));
        let mut parser: Processor = Processor::new();
        change_term(&shared, |term| parser.advance(term, b"KEPT"));
        assert_eq!(cell(&shared, 0, 0), 'K');
        let grid = snapshot::capture(&lock(&shared.term)).into_grid(None);
        *lock(&shared.alt_left) = Some(alt::Left {
            grid,
            line: 0,
            history: 0,
            cols: 40,
            root: true,
            input: false,
            frozen: None,
        });

        let caught = panic::catch_unwind(AssertUnwindSafe(|| {
            change_term(&shared, |term| {
                parser.advance(term, b"\r\nHALF");
                panic!("inside the emulator (expected by this test)");
            })
        }));

        assert!(caught.is_err(), "the panic goes on to the reader's handler");
        assert!(!shared.term.is_poisoned());
        assert_eq!((cell(&shared, 0, 0), cell(&shared, 1, 0)), (' ', ' '));
        let term = lock(&shared.term);
        assert_eq!((term.columns(), term.screen_lines()), (40, 10));
        assert_eq!(term.grid().history_size(), 0);
        drop(term);
        assert!(
            lock(&shared.alt_left).is_none(),
            "the copy of the old screen is dropped"
        );
        let _ = snapshot::capture(&lock(&shared.term)).into_grid(None);
    }
}
