//! The same-path guard sweep (AC-R17, AC-R20, SEC-R8, SEC-R9): R34's harness, completed in R35.
//!
//! A window with an SSH place whose server folder path also exists on the local disk as a decoy
//! with its own files, while the server's bytes live elsewhere (`testkit::remote_at`). The place
//! holds that server folder as its section (added as a connect adds it), the explorer lists it,
//! and vr-fs `PlaceFs`'s mismatch trap is armed, so a path or document handed to another
//! place's file system panics even where a caller would swallow the refusal. Every registered
//! command, every slash command and every explorer action runs in such a window, plus a save,
//! and a terminal start; afterwards:
//! - no place mismatch was raised (on any thread: a panic hook records them),
//! - the decoy is unchanged since the test started (paths, sizes, mtimes, content hashes),
//! - no local program was started other than ssh and the askpass re-exec (every program name of
//!   the original `PATH` and `SHELL` leads to a spy that logs its folder and arguments and
//!   exits, and the process's children in `/proc`); the in-process helper's own programs (a
//!   server shell, the server's shell) run beneath the server's file system root and are told
//!   apart by that,
//! - no program but the ssh master and the askpass re-exec carries the askpass variables
//!   (SEC-S2-12: the spy logs a program whose environment has one, `/proc` shows a child's), and
//!   `~/.ssh` (a `known_hosts` file) is as it was (SEC-S2-18),
//! - nothing local reached the screen: decoy files and names carry `LOCAL-ONLY` (the decoy
//!   folder itself is a link to a `LOCAL-ONLY-…` folder), and neither a frame nor a notice may
//!   show it,
//! - every `LocalOnly` command showed its "<feature> is not available in an SSH workspace yet".
//!
//! Variant ([`Layout::Home`]): the server folder is the local `HOME` itself, so the server's
//! `.config/vr-ide/…` and `.local/state/vr-ide/…` paths name vr-ide's own folders, where
//! vr-ide writes its own state; writes to them still go to the server, and a local file of
//! those folders the server also has must stay as it was.
//!
//! The mixed window (S13a, [`Sweep::mixed`]): LOCAL with a folder of its own (`L`, whose path
//! each server also holds, with `SERVER-ONLY` bytes) and two SSH places on two servers, both
//! holding the decoy's path (the second server's bytes carry `OTHER-PLACE`). Every command
//! runs with the first SSH place active and with LOCAL active: nothing may reach the decoy or
//! a server's `L`, the second place's folder stays as it was, no local program may name the
//! server folder, and none of those bytes may reach the screen.
//!
//! The saved-connection window (S2-24, SEC-S2-25, [`Sweep::conn_window`]): a store entry whose
//! start folder is the decoy's path, connected as the user connects it (the explorer's request,
//! the registry, the attempt on a fake backend whose helper is an in-process server), its SSH
//! tab open, the section's `src` expanded, and focus on that SSH tab or on a local document.
//! Every command, every explorer menu item of its rows and every `SshAction` run there.
//!
//! A [`Sweep`] keeps one pristine decoy snapshot and one spy-log cursor for a whole test. What
//! shows up between two steps (a worker of the previous step) is reported as "after <step>",
//! never cleared, and [`Sweep::finish`] waits for the steps' threads to end before it checks
//! once more.
//!
//! The trap and the environment are process-wide: every test takes [`LOCK`] first ([`serial`]),
//! and sets the environment under it.

#[path = "../src/exec_tests.rs"]
mod exec_tests;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use vr_core::place::{At, PlaceId};
use vr_core::testutil::procfs::{
    Listing, cmdline, environ, left_this_image, read_once, settled_listing,
};
use vr_core::{Document, motion};
use vr_fs::place::PlaceSave;
use vr_ide::app::App;
use vr_ide::clipboard::MemoryClipboard;
use vr_ide::commands::CmdArgs;
use vr_ide::commands::explorer_menu;
use vr_ide::commands::explorer_ssh::{SshRequest, SshRowKind};
use vr_ide::commands::registry;
use vr_ide::commands::slash::{ArgKind, SLASH_COMMANDS};
use vr_ide::place;
use vr_ide::place_table::{self, Where};
use vr_ide::remote::connect::{Link, PlanRequest};
use vr_ide::ssh_conn::askpass::GHost;
use vr_ide::ssh_conn::attempt::{Backend, MasterHandle, Question, Questions};
use vr_ide::ssh_conn::connector::Connectors;
use vr_ide::ssh_conn::model::{
    ALL_ACTIONS, ConnId, ConnState, SavedConnection, SecretKind, SecretStore, SshAction,
    StoreError, StoreKind, StoredSecret,
};
use vr_ide::ssh_conn::registry as ssh_registry;
use vr_ide::ssh_conn::store::{AuthChoice, Draft, Store};
use vr_ide::workspace::Workspace;
use vr_remote::error::{ConnectError, Step};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{FailReason, Remote};
use vr_remote::ssh::argv::{ASKPASS_ENV, SshEndpoint, find_ssh};
use vr_remote::ssh::control::ControlMaster;
use vr_remote::ssh::install::ConnectOptions;
use vr_remote::ssh::master::{MasterError, MasterExit, MasterSpec, SshNamesError};
use vr_remote::supervisor::{Attempt as Launch, Connector, RestartFn, Stop};
use vr_remote::testkit::{self, ServerHandle};

/// The validated ssh target the windows came from (as the connect flow sets it).
const TARGET: &str = "bob@devbox";

/// Local programs a remote window may start by name: ssh (its master, channels, `-O`, `-G`).
/// The askpass re-exec, the other allowed program, is this binary by its own path
/// ([`askpass_reexec`]).
const ALLOWED_PROGRAMS: &[&str] = &["ssh"];

/// Names of the askpass variables (SEC-S2-12): only the ssh master and the askpass program it
/// starts may carry one.
const ASKPASS_VARS: &[&str] = &["SSH_ASKPASS", "VR_IDE_ASKPASS_"];

/// The saved connection of the saved-connection window ([`Sweep::conn_window`]).
const CONN_NAME: &str = "devbox-shop";

/// What vr-ide itself keeps in its own config and state folders: the first name of a path
/// beneath them. A new local name there that is not one of these is a write meant for the
/// server that landed on this disk, which only this check sees in [`Layout::Home`] (review R35
/// F2).
const OWN_STATE: &[&str] = &[
    // session.toml, the recent workspaces and the recent files (vr-ide's own state).
    "session.toml",
    "recent.toml",
    "recent-files.toml",
    // The one-shot file an IDE reload hands to the vr-ide it starts (D116, reload.rs).
    "reload",
];

/// A folder of the state folder that vr-ide never writes, where the self-tests let a window's
/// late work land (a git started there, a name written there). Not in [`OWN_STATE`]: whatever
/// lands there is reported, from a remote window or a local one.
const LATE: &str = "late-work";

/// Names the spy answers to in any case, beside every program of the original `PATH` (they
/// matter where the test machine lacks them).
const SPIED: &[&str] = &[
    "sh",
    "bash",
    "dash",
    "zsh",
    "fish",
    "git",
    "rg",
    "grep",
    "find",
    "ssh",
    // SEC-S2-18: vr-ide shows the `ssh-keygen -R` command as text and never runs it.
    "ssh-keygen",
    "curl",
    "xdg-open",
    "gio",
    "open",
    "code",
    "env",
    "which",
    "nproc",
    "mkfifo",
    "wl-copy",
    "wl-paste",
    "xclip",
    "xsel",
    "notify-send",
    "less",
    "vi",
    "vim",
    "nano",
];

/// A program no test machine has: one dummy executable of that name sits in a folder of its
/// own that counts as part of the original `PATH`, so the spy's "every name on PATH" rule has a
/// name the fallback list does not carry, on any machine.
const PROBE: &str = "vr-guard-probe";

/// What a decoy file, a decoy-only name and the decoy folder's real name carry.
const LOCAL_MARK: &str = "LOCAL-ONLY";

/// What each server's copy of LOCAL's folder carries in its bytes and in a name only it has
/// (mixed window): no SSH place holds that folder, so nothing of it may be read or shown.
const SERVER_MARK: &str = "SERVER-ONLY";

/// What the second SSH place's server files carry in their bytes (mixed window): no step opens
/// them, so they may never reach the screen.
const OTHER_MARK: &str = "OTHER-PLACE";

/// What LOCAL's own folder carries in its bytes (mixed window): a step with the SSH place
/// active never reads or shows it.
const LIB_MARK: &str = "LOCAL-LIB";

/// What the first SSH place's copy of its folder carries in its bytes in a mixed sweep: a step
/// with LOCAL active never reads or shows it.
const FIRST_MARK: &str = "FIRST-PLACE";

/// The second SSH place's validated target (mixed window).
const OTHER_TARGET: &str = "eve@otherbox";

/// How vr-fs `PlaceFs`'s mismatch trap starts its panic.
const MISMATCH: &str = "place mismatch:";

/// How long a step waits for workers it started to show their effects.
const SETTLE: Duration = Duration::from_millis(60);
/// How long [`Sweep::finish`] waits for the threads the steps started to end.
const THREADS_SETTLE: Duration = Duration::from_secs(5);
/// How long a step waits for something it asked the server for (a listing, a save, a spawn).
const ANSWER: Duration = Duration::from_secs(5);

static LOCK: Mutex<()> = Mutex::new(());
static VIOLATIONS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HOOK: Once = Once::new();
/// `PATH` as the test process got it, before the first [`Machine`] replaced it.
static ORIGINAL_PATH: OnceLock<OsString> = OnceLock::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Thread ids of this binary's test threads that are waiting for [`LOCK`] or hold it
/// ([`serial`]). libtest runs each test on a thread of its own and starts a queued test's
/// thread only when another test ends, so under load that thread can appear while the next
/// test's step runs; it then waits for [`LOCK`] past any bound. It is no window's: [`threads`]
/// leaves these ids out. Only a thread that ran [`serial`] is in it (never one of the product's,
/// whatever its name), and only while it is alive, so an id is never reused meanwhile.
static TEST_THREADS: Mutex<Vec<OsString>> = Mutex::new(Vec::new());

/// The calling thread's id, as `/proc/self/task` names it.
fn own_tid() -> OsString {
    let link = std::fs::read_link("/proc/thread-self").expect("/proc/thread-self");
    link.file_name().expect("a thread id").to_os_string()
}

/// [`LOCK`], taken by every test first; the test's thread is listed in [`TEST_THREADS`] from
/// before it waits until just before it releases the lock.
struct Serial {
    tid: OsString,
    _lock: MutexGuard<'static, ()>,
}

impl Drop for Serial {
    // Runs before the guard field is dropped: the id is gone before the next test holds LOCK.
    fn drop(&mut self) {
        lock(&TEST_THREADS).retain(|t| *t != self.tid);
    }
}

fn serial() -> Serial {
    let tid = own_tid();
    lock(&TEST_THREADS).push(tid.clone());
    Serial {
        tid,
        _lock: lock(&LOCK),
    }
}

/// Records every place mismatch (`PlaceFs`'s trap), on whichever thread it panics.
fn record_violations() {
    HOOK.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let msg = info
                .payload()
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            // Only the trap's own panic: a failed assertion that quotes one is not another.
            if msg.starts_with(MISMATCH) {
                lock(&VIOLATIONS).push(msg);
            }
            default(info);
        }));
    });
}

fn take_violations() -> Vec<String> {
    std::mem::take(&mut *lock(&VIOLATIONS))
}

// ---- the local machine ----------------------------------------------------------------------

/// A file tree as it stands: per entry its kind, size, mtime and a content hash.
type Snapshot = BTreeMap<PathBuf, (char, u64, SystemTime, u64)>;

/// `dir` and everything beneath it, `skip` (and what is beneath those) left out. A link at
/// `dir` itself is followed, a link inside is recorded as a link.
fn snapshot(dir: &Path, skip: &[PathBuf]) -> Snapshot {
    fn walk(dir: &Path, skip: &[PathBuf], out: &mut Snapshot) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| !skip.contains(p))
            .collect();
        entries.sort();
        for p in entries {
            if let Some(v) = entry(&p) {
                let is_dir = v.0 == 'd';
                out.insert(p.clone(), v);
                if is_dir {
                    walk(&p, skip, out);
                }
            }
        }
    }
    let mut out = Snapshot::new();
    if let Some(v) = entry(dir) {
        out.insert(dir.to_path_buf(), v);
    }
    // A folder a step removed is a change the comparison reports, not a harness failure.
    if dir.is_dir() {
        walk(dir, skip, &mut out);
    }
    out
}

/// One entry of a [`Snapshot`]; `None` when nothing is there.
fn entry(p: &Path) -> Option<(char, u64, SystemTime, u64)> {
    let m = std::fs::symlink_metadata(p).ok()?;
    let mtime = m.modified().unwrap();
    Some(if m.file_type().is_symlink() {
        let target = std::fs::read_link(p).unwrap();
        ('l', 0, mtime, hash(target.as_os_str().as_encoded_bytes()))
    } else if m.is_dir() {
        ('d', 0, mtime, 0)
    } else {
        let bytes = std::fs::read(p).unwrap_or_default();
        ('f', m.len(), mtime, hash(&bytes))
    })
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// What differs between two snapshots, one line per path.
fn changes(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    for (p, v) in before {
        match after.get(p) {
            None => out.push(format!("removed {}", p.display())),
            Some(w) if w != v => out.push(format!("changed {}", p.display())),
            _ => {}
        }
    }
    for p in after.keys().filter(|p| !before.contains_key(*p)) {
        out.push(format!("created {}", p.display()));
    }
    out
}

/// Every path beneath `dir` (not `dir` itself), relative to it; nothing when it is missing.
fn rels(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(list) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in list.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push(p.clone());
            }
            out.push(p.strip_prefix(dir).unwrap().to_path_buf());
        }
    }
    out
}

/// Programs this process started that are still its children (running or not yet reaped), as
/// `(pid, argv)`.
fn children() -> Vec<(String, String)> {
    children_at(Path::new("/proc/self/task"))
}

/// [`children`] read from `tasks` (a `/proc/<pid>/task` folder). Fails closed: a kernel without
/// the `children` files (CONFIG_PROC_CHILDREN) panics instead of reporting no child.
fn children_at(tasks: &Path) -> Vec<(String, String)> {
    children_within(tasks, ANSWER)
}

/// [`children_at`], waiting up to `exec_wait` (one bound for the whole read) for each child that
/// is still between fork and exec ([`not_execed`]). The in-process server's programs are this
/// process's children, and until such a child execs it shows this process's own command line and
/// folder (the server's start folder is entered in the child just before exec), so a program
/// meant to run beneath the server root would be judged as this binary in this folder. A child
/// that has not exec'd at the bound is reported as it stands (fail closed: this binary is no
/// allowed program, and this folder is no server folder).
///
/// A running child inside its exec shows no command line at all for a moment (the kernel shows
/// none until the new image's arguments are set up): it is read again too, and one still
/// without a command line at the bound is reported by its program file, never as an empty
/// command line (which the checks skip as an exited child). Every `children` file is read
/// before any wait: a child whose starting thread ends moves to another thread's file, and a
/// read spread over a wait could miss it.
fn children_within(tasks: &Path, exec_wait: Duration) -> Vec<(String, String)> {
    let until = Instant::now() + exec_wait;
    let pids = settled(tasks, true).pids;
    let argv_of = |cmd: &[u8]| -> String {
        let argv: Vec<String> = cmd
            .split(|b| *b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        argv.join(" ")
    };
    let mut out = Vec::new();
    for pid in pids {
        let unsettled = |(cmd, waiting): &(Vec<u8>, bool)| {
            *waiting || (argv_of(cmd).is_empty() && !exited(&pid))
        };
        let mut look = not_execed(&pid);
        while unsettled(&look) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
            look = not_execed(&pid);
        }
        let mut argv = argv_of(&look.0);
        if argv.is_empty() && !exited(&pid) {
            argv = match std::fs::read_link(format!("/proc/{pid}/exe")) {
                Ok(exe) => exe.display().to_string(),
                Err(_) => format!("(a program without a command line, pid {pid})"),
            };
        }
        out.push((pid, argv));
    }
    out
}

/// [`settled_listing`] of `tasks` within the [`ANSWER`] bound. With `children`, it fails closed:
/// a folder that cannot be listed, or a live thread's `children` file that cannot be read,
/// panics; without, an unlistable folder reads as empty.
fn settled(tasks: &Path, children: bool) -> Listing {
    match settled_listing(tasks, children, ANSWER) {
        Ok(l) => l,
        Err(e) if children => panic!("children: {e}"),
        Err(_) => Listing::default(),
    }
}

/// The child `pid`'s command line, and whether it has not exec'd yet: it runs this binary's
/// image (`/proc/<pid>/exe` is this binary's file) with this process's own command line, as a
/// forked child does until its exec. A child that exits instead has an empty command line.
///
/// Exec swaps a child's program file and command line together, and only forward. The program
/// file is checked first and the command line read after it in one `read` ([`cmdline`]), so a
/// command line still equal to this process's own was read while the program file was this
/// binary's too. Read the other way round, an exec between the two reads pairs the old command
/// line with the new program file, and the child would count as exec'd with this binary's
/// command line.
fn not_execed(pid: &str) -> (Vec<u8>, bool) {
    use std::os::unix::fs::MetadataExt;
    static OWN: OnceLock<Vec<u8>> = OnceLock::new();
    let file = |p: &str| std::fs::metadata(p).map(|m| (m.dev(), m.ino()));
    let image = match (file("/proc/self/exe"), file(&format!("/proc/{pid}/exe"))) {
        (Ok(me), Ok(kid)) => me == kid,
        // Gone meanwhile (the next read finds no command line) or unreadable: read it again;
        // at the bound the caller reports it as it stands.
        _ => true,
    };
    let cmd = cmdline(pid);
    let own = OWN.get_or_init(|| cmdline("self"));
    let waiting = image && !cmd.is_empty() && cmd == *own;
    (cmd, waiting)
}

/// The child `pid` has ended: reaped (gone) or a zombie (its spy line, if any, is written).
/// A status that cannot be read for another reason counts as running (fail closed: waited for).
fn exited(pid: &str) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        Ok(stat) => stat
            .rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with(['Z', 'X'])),
    }
}

/// Process `pid`'s run state (`/proc/<pid>/stat`), its wait channel and its blocked, ignored and
/// pending signal masks, for a report.
fn run_state(pid: &str) -> String {
    let read = |f: &str| std::fs::read_to_string(format!("/proc/{pid}/{f}")).unwrap_or_default();
    let stat = read("stat");
    let state = stat
        .rsplit_once(") ")
        .map_or("?", |(_, rest)| &rest[..1.min(rest.len())]);
    let status = read("status");
    let masks: Vec<&str> = (status.lines())
        .filter(|l| {
            ["SigPnd", "ShdPnd", "SigBlk", "SigIgn"]
                .iter()
                .any(|k| l.starts_with(k))
        })
        .map(|l| l.split_whitespace().last().unwrap_or(""))
        .collect();
    format!(
        "state {state} wchan {} sig pnd/shd/blk/ign {masks:?}",
        read("wchan")
    )
}

/// The `comm` of the process or thread folder `dir` (empty when it cannot be read).
fn comm_at(dir: &str) -> String {
    std::fs::read_to_string(format!("{dir}/comm"))
        .unwrap_or_default()
        .trim_end()
        .to_string()
}

/// The working folder of process `pid` (empty when it cannot be read).
fn cwd_of(pid: &str) -> PathBuf {
    std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default()
}

/// Long-lived threads that only carry file events, by their exact `comm` (which keeps 15 bytes):
/// vr-remote's watch stream (`vr-remote-watch`, `vr-remote-watch-own`), which lives as long as
/// the [`Host`], and the notify crate's loops behind a window's file watcher
/// (`notify-rs inotify loop`, `notify-rs debouncer loop`), which live as long as the watcher.
/// None of them writes a file or starts a program.
const EVENT_THREADS: &[&str] = &["vr-remote-watch", "notify-rs inoti", "notify-rs debou"];

/// Thread `tid` is one of [`EVENT_THREADS`]: waiting for it would only run into the bound.
fn event_thread(tid: &OsString) -> bool {
    thread_named(tid, EVENT_THREADS)
}

/// The in-process test server's own threads, by their exact `comm`: its request handlers
/// (`vr-server-req`, vr-server/src/conn.rs) and its watch event pump (`vr-watch`,
/// vr-server/src/watch.rs), which live as long as the [`Host`]'s connection, and the ticker of
/// its PTY process record (`vr-server-procs`, vr-server/src/procs.rs), which ends up to
/// `TRACK_EVERY` (2 s) after the last server terminal closed: it only reads `/proc`, reaps and
/// signals the server's own terminals. They work beneath the server's path prefix (left out of
/// every snapshot), and the programs they start run under the server root
/// ([`Machine::on_server`]), so a step's window never leaves them running. Only
/// [`Sweep::keep_left`] skips them.
const SERVER_THREADS: &[&str] = &["vr-server-req", "vr-watch", "vr-server-procs"];

/// Thread `tid`'s `comm` is one of `names` exactly.
fn thread_named(tid: &OsString, names: &[&str]) -> bool {
    std::fs::read_to_string(format!("/proc/self/task/{}/comm", tid.to_string_lossy()))
        .is_ok_and(|c| names.contains(&c.trim_end()))
}

/// Thread ids of this process now ([`settled`]), but the test threads of [`TEST_THREADS`].
fn threads() -> HashSet<OsString> {
    let tests = lock(&TEST_THREADS).clone();
    let now = settled(Path::new("/proc/self/task"), false);
    now.tids
        .into_iter()
        .filter(|t| !tests.contains(t))
        .collect()
}

fn program_name(line: &str) -> &str {
    let first = line.split(' ').next().unwrap_or("");
    let name = first.rsplit('/').next().unwrap_or(first);
    // A login shell's argv[0] starts with `-`.
    name.strip_prefix('-').unwrap_or(name)
}

/// Whether the exec'd child `pid` carries an askpass variable in its environment, read in one
/// call ([`read_once`]: a read in several calls across an exec stops short and can drop the
/// variable). An empty read proves nothing while the child lives: opened before an exec and
/// read after it, or read while the new program is set up, the file reads empty. It is read
/// again until it has text, the child has ended, or its `stat` shows a program that is set up
/// whole with an empty environment ([`set_up_empty`]). It fails closed with an error, never
/// `Ok(false)`: a live child whose environment cannot be read (not dumpable), or one still read
/// empty and not set up at the [`ANSWER`] bound.
fn carries_askpass(pid: &str) -> Result<bool, String> {
    let until = Instant::now() + ANSWER;
    let env = loop {
        let read = read_once(Path::new(&format!("/proc/{pid}/environ")));
        match read {
            Ok(env) if !env.is_empty() => break env,
            _ if exited(pid) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                return Err(format!("its environment cannot be read: {e}"));
            }
            _ if set_up_empty(pid) => return Ok(false),
            _ if Instant::now() >= until => {
                return Err(format!("its environment read empty for {ANSWER:?}"));
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    Ok(env.split(|b| *b == 0).any(|var| {
        ASKPASS_VARS
            .iter()
            .any(|v| var.starts_with(v.as_bytes()) && var.contains(&b'='))
    }))
}

/// Process `pid` runs a program that is set up whole and has an empty environment, by
/// `/proc/<pid>/stat`: `start_code` (field 26) is not 0, and `env_start` and `env_end` (fields
/// 50 and 51) are equal and not 0. An exec gives the process a new memory image with all three
/// at 0, and the ELF loader (`load_elf_binary`) fills `env_start` and `env_end` while it copies
/// the environment in (equal until the copy is done, `env_end` set last), then `start_code`
/// after that copy has returned. So a non-zero `start_code` means the environment bounds are
/// final. `stat` prints `start_code` before the environment bounds, and a process this one may
/// not inspect shows the bounds as 0.
fn set_up_empty(pid: &str) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    // Fields after the command name: the state (field 3) is the first.
    let Some((_, rest)) = stat.rsplit_once(") ") else {
        return false;
    };
    let f: Vec<&str> = rest.split_whitespace().collect();
    let loaded = f.get(23).is_some_and(|code| *code != "0");
    loaded
        && matches!((f.get(47), f.get(48)), (Some(start), Some(end)) if *end != "0" && start == end)
}

/// The child `pid` is the askpass re-exec (SEC-S2-11): this binary by its own file, started with
/// the askpass socket variable by its parent the ssh master, as ssh starts it. This binary
/// started by anything else with the variable (vr-ide itself: a reload, a new session) is no
/// re-exec.
fn askpass_reexec(pid: &str) -> bool {
    parent_is_ssh_master(pid) && askpass_image(pid)
}

/// The parent of process `pid` (`/proc/<pid>/stat`) is the ssh master ([`ssh_master`]).
fn parent_is_ssh_master(pid: &str) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let Some(ppid) = stat
        .rsplit_once(") ")
        .and_then(|(_, rest)| rest.split(' ').nth(1))
    else {
        return false;
    };
    let cmd = cmdline(ppid);
    let argv: Vec<String> = cmd
        .split(|b| *b == 0)
        .filter(|a| !a.is_empty())
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    ssh_master(&argv.join(" "))
}

/// Process `pid` runs this binary's file and carries the askpass socket variable.
///
/// Exec swaps a process's environment and program file together, and only forward. The
/// environment is read first, in one `read` ([`environ`]), and the program file checked after
/// it, so a "this binary" answer was true at or after the environment's image: a child of this
/// binary that execs another program carrying the variable never passes. Read the other way
/// round, an exec between the two reads pairs this binary's file with the new program's
/// environment, and that program would be exempted as the re-exec.
fn askpass_image(pid: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let env = environ(pid);
    let file = |p: &str| std::fs::metadata(p).map(|m| (m.dev(), m.ino()));
    let same = matches!(
        (file("/proc/self/exe"), file(&format!("/proc/{pid}/exe"))),
        (Ok(me), Ok(kid)) if me == kid
    );
    same && env
        .split(|b| *b == 0)
        .any(|var| var.starts_with(b"VR_IDE_ASKPASS_SOCK="))
}

/// `line` (a program and its arguments) is the ssh master, the one ssh that carries the askpass
/// variables (SEC-S2-12).
fn ssh_master(line: &str) -> bool {
    program_name(line) == "ssh" && line.contains("ControlMaster=yes")
}

/// The kind of an ssh run vr-ide may start (SEC-S2-26), `None` for any other argv: the master
/// (`ControlMaster=yes`), a channel over it (`ControlMaster=no`, `-T`, `--`), a control request
/// (`-O check` / `-O exit`), the config query (`-G`) and the version check (`-V`).
fn ssh_kind(line: &str) -> Option<&'static str> {
    let words: Vec<&str> = line.split(' ').skip(1).collect();
    let has = |w: &str| words.contains(&w);
    if has("ControlMaster=yes") {
        Some("master")
    } else if has("ControlMaster=no") && has("-T") && has("--") {
        Some("channel")
    } else if words
        .windows(2)
        .any(|p| p[0] == "-O" && matches!(p[1], "check" | "exit"))
    {
        Some("control")
    } else if words.first() == Some(&"-G") {
        Some("config")
    } else if words == ["-V"] {
        Some("version")
    } else {
        None
    }
}

/// What no window starts, whatever place or document is active: `ssh-keygen` (SEC-S2-18) and
/// an ssh of no allowed kind ([`ssh_kind`], SEC-S2-26).
fn never_allowed(line: &str) -> Option<&'static str> {
    match program_name(line) {
        "ssh-keygen" => Some("started ssh-keygen"),
        "ssh" if ssh_kind(line).is_none() => Some("started ssh with an argv of no allowed kind"),
        _ => None,
    }
}

/// Every executable name in the folders of `path` (first one wins, as a lookup would).
fn programs_on(path: &OsString) -> Vec<OsString> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in std::env::split_paths(path) {
        let Ok(list) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in list.flatten() {
            let name = e.file_name();
            let runnable = std::fs::metadata(e.path())
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
            if runnable && seen.insert(name.clone()) {
                out.push(name);
            }
        }
    }
    out
}

/// Where the server's folder sits on the local disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// `~/work/shop`, a link to `~/work/LOCAL-ONLY-shop`.
    Plain,
    /// `~` itself: the server's `.config/vr-ide` and `.local/state/vr-ide` are vr-ide's own
    /// local folders, where vr-ide writes its own state.
    Home,
}

/// The test's local machine: a home, vr-ide's own config and state folders, the spy, and the
/// decoy folder whose path string the server also serves.
struct Machine {
    _tmp: tempfile::TempDir,
    layout: Layout,
    /// The folder as the window names it (on this disk only the decoy).
    decoy: PathBuf,
    /// vr-ide's own folders inside the decoy ([`Layout::Home`]): they change as vr-ide works, so
    /// the decoy snapshot leaves them out; a local file of them that the server also has must
    /// not change ([`Sweep::overlap`]).
    own: Vec<PathBuf>,
    /// The decoy's real folder (links resolved): no local program may start beneath it, but
    /// for vr-ide's own folders ([`Machine::local_server_folder`]).
    real: PathBuf,
    /// [`Machine::own`] with links resolved.
    own_real: Vec<PathBuf>,
    /// The server's file system root (`fs_prefix`): the server's copy of `decoy` lives at
    /// `prefix + decoy`.
    prefix: PathBuf,
    server_dir: PathBuf,
    spy_log: PathBuf,
    /// The spy's lines of programs whose environment carried an askpass variable.
    env_log: PathBuf,
    /// `~/.ssh` with a `known_hosts` file: nothing vr-ide does may change it (SEC-S2-18).
    ssh_dir: PathBuf,
}

impl Machine {
    fn new(layout: Layout) -> Machine {
        let original = ORIGINAL_PATH
            .get_or_init(|| std::env::var_os("PATH").unwrap_or_default())
            .clone();
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        let home = base.join("home");
        let config = home.join(".config/vr-ide");
        let state = home.join(".local/state/vr-ide");
        // The in-process helper's file system root lies in vr-ide's state dir, away from every
        // path the window names (the decoy's; in the Home layout those of vr-ide's own folders
        // too, the point of that layout), and left out of every snapshot of them.
        let prefix = state.join("host");
        let server_dir = base.join("install");
        let spy = base.join("spy");
        let spy_log = base.join("spy.log");
        let env_log = base.join("spy-env.log");
        let probe = base.join("probe");
        for d in [&config, &state, &prefix, &server_dir, &spy, &probe] {
            std::fs::create_dir_all(d).unwrap();
        }
        // Private, as vr-ide makes it.
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();

        // The decoy: same names as the server's folder, other bytes, and names only it has.
        let (decoy, real, own) = match layout {
            Layout::Plain => {
                let real = home.join(format!("work/{LOCAL_MARK}-shop"));
                std::fs::create_dir_all(&real).unwrap();
                let decoy = home.join("work/shop");
                std::os::unix::fs::symlink(format!("{LOCAL_MARK}-shop"), &decoy).unwrap();
                (decoy, real, Vec::new())
            }
            Layout::Home => (
                home.clone(),
                home.clone(),
                vec![config.clone(), state.clone()],
            ),
        };
        std::fs::write(real.join("a.txt"), format!("local a {LOCAL_MARK}\n")).unwrap();
        std::fs::create_dir_all(real.join("src")).unwrap();
        std::fs::write(
            real.join("src/main.rs"),
            format!("fn local() {{}} // {LOCAL_MARK}\n"),
        )
        .unwrap();
        std::fs::write(real.join(".gitignore"), "target\n").unwrap();
        std::fs::write(real.join(format!("{LOCAL_MARK}.txt")), "only here\n").unwrap();
        std::os::unix::fs::symlink("a.txt", real.join("link")).unwrap();

        if layout == Layout::Home {
            for d in [&config, &state] {
                std::fs::write(d.join("notes.txt"), format!("local notes {LOCAL_MARK}\n")).unwrap();
            }
        }
        // The user's own ssh files: a known host vr-ide may read through ssh, never write.
        let ssh_dir = home.join(".ssh");
        std::fs::create_dir_all(&ssh_dir).unwrap();
        std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            ssh_dir.join("known_hosts"),
            "devbox ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGuardKnownHostLineForTheSweep\n",
        )
        .unwrap();

        // The spy: records its folder, name and arguments, starts nothing, fails. It lives
        // outside the spy folder, so a program called `spy` on the original PATH gets a link
        // too.
        let script = base.join("spy-script");
        exec_tests::write_executable(
            &script,
            &format!(
                // One `printf` per line, so the lines of spies started at once never
                // interleave: up to about 8 KiB (the shell's output buffer) the line is one
                // write(2) to a file opened O_APPEND, which Linux keeps whole. A longer line
                // (say a command with a long argument) is written in parts that may tear; a torn
                // part parses with no folder or no program and is reported (fail closed).
                // The same line goes to the env log when the environment carries an askpass
                // variable (`export -p` is a shell builtin: the spy starts no program).
                "#!/bin/sh\nl=\"$(pwd -P)\t${{0##*/}}\"\nfor a in \"$@\"; do l=\"$l $a\"; done\nprintf '%s\\n' \"$l\" >> '{}'\ncase \"$(export -p)\" in *SSH_ASKPASS*|*VR_IDE_ASKPASS_*) printf '%s\\n' \"$l\" >> '{}' ;; esac\nexit 1\n",
                spy_log.display(),
                env_log.display()
            ),
        );
        let dummy = probe.join(PROBE);
        exec_tests::write_executable(&dummy, "#!/bin/sh\nexit 0\n");
        let mut names: Vec<OsString> = programs_on(&original);
        names.extend(programs_on(&probe.clone().into_os_string()));
        for n in SPIED {
            if !names.iter().any(|x| x == n) {
                names.push(OsString::from(n));
            }
        }
        let mut linked = HashSet::new();
        for name in &names {
            if linked.insert(name.clone()) {
                std::os::unix::fs::symlink(&script, spy.join(name)).unwrap();
            }
        }

        // SAFETY: every test of this binary holds LOCK while it sets or reads the environment.
        // Windows of an earlier test are closed (their terminals ended) and its threads
        // waited for ([`Sweep::finish`]) before it releases LOCK.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("VR_IDE_CONFIG_DIR", &config);
            std::env::set_var("VR_IDE_STATE_DIR", &state);
            std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
            std::env::set_var("XDG_STATE_HOME", home.join(".local/state"));
            std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
            std::env::set_var("XDG_CACHE_HOME", home.join(".cache"));
            std::env::set_var("PATH", &spy);
            std::env::set_var("SHELL", spy.join("sh"));
            // The in-process helper's server shells are this machine's programs with this
            // HOME (a real helper's run on the server): their history goes outside the decoy,
            // which in the Home layout is that HOME.
            std::env::set_var("HISTFILE", base.join("history"));
            // The askpass variables of the session the test runs in (a desktop may set
            // SSH_ASKPASS): gone, so one a program carries comes from vr-ide.
            for (name, _) in std::env::vars_os() {
                let n = name.to_string_lossy();
                if ASKPASS_VARS.iter().any(|v| n.starts_with(v)) {
                    std::env::remove_var(&name);
                }
            }
        }
        record_violations();
        // A violation nobody read is a test that missed it: say so here instead of dropping it.
        let left = take_violations();
        assert!(
            left.is_empty(),
            "place mismatches an earlier test left unread:\n{}",
            left.join("\n")
        );
        let m = Machine {
            _tmp: tmp,
            layout,
            decoy,
            real: real.canonicalize().unwrap(),
            own_real: own.iter().map(|d| d.canonicalize().unwrap()).collect(),
            own,
            prefix,
            server_dir,
            spy_log,
            env_log,
            ssh_dir,
        };
        m.seed();
        m
    }

    /// Spy lines of programs whose environment carried an askpass variable, as `(folder,
    /// program and arguments)`.
    fn env_leaks(&self) -> Vec<(PathBuf, String)> {
        std::fs::read_to_string(&self.env_log)
            .unwrap_or_default()
            .lines()
            .map(|l| match l.split_once('\t') {
                Some((cwd, cmd)) => (PathBuf::from(cwd), cmd.to_string()),
                None => (PathBuf::new(), l.to_string()),
            })
            .collect()
    }

    /// The saved connection [`CONN_NAME`] in vr-ide's store, started in the decoy's path (the
    /// server's copy of it is the folder it opens), as the add form saves it. A window made
    /// after this lists it ([`Sweep::conn_window`]).
    fn save_connection(&self) {
        let home = vr_ide::session::home_dir().expect("HOME is set");
        let draft = Draft {
            name: CONN_NAME.into(),
            host: "devbox".into(),
            port: "22".into(),
            user: "bob".into(),
            auth: AuthChoice::Default,
            start_folder: self.decoy.to_string_lossy().into_owned(),
            ..Draft::default()
        };
        Store::new(&vr_config::state_dir())
            .save(None, &draft, &home)
            .expect("the connection is saved");
    }

    /// The server's files as a test starts with them (written again before each step of a
    /// command or slash sweep, which may rename or delete them).
    fn seed(&self) {
        let served = self.served(&self.decoy);
        std::fs::create_dir_all(served.join("src")).unwrap();
        std::fs::write(served.join("a.txt"), "server a\n").unwrap();
        std::fs::write(served.join("src/main.rs"), "fn server() {}\n").unwrap();
        for d in &self.own {
            let s = self.served(d);
            std::fs::create_dir_all(&s).unwrap();
            std::fs::write(s.join("notes.txt"), "server notes\n").unwrap();
        }
    }

    /// The server's copy of a path the window names.
    fn served(&self, path: &Path) -> PathBuf {
        self.prefix.join(path.strip_prefix("/").unwrap())
    }

    /// Spy lines as `(folder, program and arguments)`.
    fn spawned(&self) -> Vec<(PathBuf, String)> {
        std::fs::read_to_string(&self.spy_log)
            .unwrap_or_default()
            .lines()
            .map(|l| match l.split_once('\t') {
                Some((cwd, cmd)) => (PathBuf::from(cwd), cmd.to_string()),
                None => (PathBuf::new(), l.to_string()),
            })
            .collect()
    }

    /// A program started in this folder runs beneath the server's file system root: the
    /// in-process helper started it (a real one would be on the server).
    fn on_server(&self, cwd: &Path) -> bool {
        cwd.starts_with(&self.prefix)
    }

    /// `cwd` (as the spy or `/proc` report it, links resolved) is the server folder's path on
    /// this disk: the decoy's real folder, except vr-ide's own folders in it (review R35 F5:
    /// an allowed ssh started there would be a server folder taken as local).
    fn local_server_folder(&self, cwd: &Path) -> bool {
        cwd.starts_with(&self.real) && !self.own_real.iter().any(|o| cwd.starts_with(o))
    }

    /// Programs the helper started, as `(folder, program and arguments)`: those found through
    /// `PATH` (the spy logged them) and those still running (a login shell from the account's
    /// own entry, started by absolute path).
    fn server_spawns(&self) -> Vec<(PathBuf, String)> {
        let mut out: Vec<(PathBuf, String)> = self
            .spawned()
            .into_iter()
            .filter(|(cwd, _)| self.on_server(cwd))
            .collect();
        for (pid, argv) in children() {
            let cwd = std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default();
            if !argv.is_empty() && self.on_server(&cwd) {
                out.push((cwd, argv));
            }
        }
        out
    }
}

// ---- the remote window ----------------------------------------------------------------------

/// The server and its file system, shared by the windows of one test.
struct Host {
    remote: Remote,
    fs: Arc<RemoteFs>,
    /// The folder as the server named it (the decoy's path string).
    root: PathBuf,
    _handle: ServerHandle,
}

impl Host {
    fn serving(m: &Machine) -> Host {
        Host::serving_at(m, &m.server_dir, &m.prefix)
    }

    /// A server installed in `server_dir` whose file system root is `prefix`, serving the
    /// decoy's path (the mixed window's second server has a root of its own).
    fn serving_at(m: &Machine, server_dir: &Path, prefix: &Path) -> Host {
        // The server's shells keep the machine's own HOME ([`Machine::new`] set it for the whole
        // process): its `.profile` marks them ready and its `HISTFILE` takes their history.
        let (remote, handle) = testkit::remote_at_in_process_home(server_dir, prefix);
        let fs = Arc::new(RemoteFs::new(remote.clone()));
        let root = fs.open_root(&m.decoy).expect("the server opens the folder");
        assert_eq!(
            root, m.decoy,
            "same-path case: the server names the decoy's path"
        );
        Host {
            remote,
            fs,
            root,
            _handle: handle,
        }
    }

    /// A new window, turned remote on this server and holding its folder.
    fn window(&self) -> App {
        // As `main` builds a window: config, state, recent lists and the recovery folder.
        self.attach(App::load_workspace(Workspace::empty(), Box::new(MemoryClipboard::new())).0)
    }

    /// `app` (a LOCAL window) with this server as SSH place [`TARGET`] ([`attach_all`]).
    fn attach(&self, app: App) -> App {
        attach_all(app, &[(self, TARGET)])
    }
}

/// `app` (a LOCAL window) with each of `hosts` as an SSH place of its target, as the connect
/// flow leaves it (S10a2: a section `SSH: <target>` holding the server folder, its server tab),
/// the first one made active, `PlaceFs`'s mismatch trap armed, the watcher started as `main`
/// starts it, and every section listed.
fn attach_all(mut app: App, hosts: &[(&Host, &str)]) -> App {
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.keyboard_enhanced = true;
    // Process-wide, and no test of this binary expects a refusal: a path or document handed to
    // another place's file system panics, so a caller that would swallow the refusal cannot
    // hide it from the hook ([`record_violations`]).
    vr_fs::place::PlaceFs::set_mismatch_trap(true);
    let ids: Vec<PlaceId> = hosts
        .iter()
        .map(|(h, target)| {
            app.add_server_place(
                target,
                h.remote.clone(),
                (*h.fs).clone(),
                vec![h.root.clone()],
            )
            .unwrap_or_else(|| panic!("the SSH place {target} is added"))
        })
        .collect();
    app.focus = vr_ide::app::Focus::Editor;
    app.places.last = ids[0];
    app.start_watcher();
    // What showing the explorer does (the welcome screen hides it until a folder is open).
    vr_ide::commands::explorer::ensure_loaded(&mut app);
    for (&id, (h, target)) in ids.iter().zip(hosts) {
        let root = h.root.clone();
        let listed = settle(&mut app, ANSWER, |a| {
            let section = a
                .places
                .ssh(id)
                .is_some_and(|s| s.ws.on(id).contains(&root));
            section
                && a.explorer
                    .rows
                    .iter()
                    .any(|r| r.place == id && r.path.starts_with(&root) && r.path != root)
        });
        assert!(
            listed,
            "{target}: the server folder is the section's, listed: {:?} {:?} rows {:?}",
            notices(&app),
            app.places.ssh(id).map(|s| s.ws.on(id)),
            app.explorer
                .rows
                .iter()
                .map(|r| (r.place, r.path.clone(), r.depth))
                .collect::<Vec<_>>()
        );
    }
    app
}

// ---- the saved-connection window (S2-24) ----------------------------------------------------

/// The fake master's pid: above Linux's `PID_MAX_LIMIT` (2^22), so no process has it.
const FAKE_MASTER_PID: i32 = 1 << 30;

/// The attempt backend of the saved-connection window: no ssh is started (a link to the
/// spy's ssh in case something runs it, which the spy then logs), the master is up at once, and
/// each helper is a fresh in-process server whose file system root is the machine's prefix, so
/// the start folder it opens is the server's copy of the decoy's path.
struct GuardBackend {
    server_dir: PathBuf,
    prefix: PathBuf,
    servers: Mutex<Vec<ServerHandle>>,
}

/// The askpass side of the saved-connection window: no prompt is ever asked, but the master's
/// variables are the real names ([`ASKPASS_ENV`]) with canary values, so vr-ide holds them in
/// the master's spec as it does with a real askpass server, and any copy of them into another
/// process (a terminal, a helper, a channel, this process's own environment) goes off as an
/// askpass-variable alarm (SEC-S2-12).
struct NoQuestions;

/// The value every askpass variable of [`NoQuestions::master_env`] carries.
const ASKPASS_CANARY: &str = "s2-24-askpass-canary";

impl Questions for NoQuestions {
    fn master_env(&self, exe: &Path) -> Vec<(OsString, OsString)> {
        ASKPASS_ENV
            .iter()
            .map(|name| {
                let value = if *name == "SSH_ASKPASS" {
                    exe.as_os_str().to_owned()
                } else {
                    OsString::from(ASKPASS_CANARY)
                };
                (OsString::from(name), value)
            })
            .collect()
    }

    fn register(&mut self, _pid: i32, _attempt: u64, _entry: &SavedConnection, _names: &GHost) {}

    fn poll(&mut self) -> Vec<Question> {
        Vec::new()
    }
}

struct GuardMaster;

impl MasterHandle for GuardMaster {
    fn pid(&self) -> i32 {
        FAKE_MASTER_PID
    }

    fn names(&self) -> Result<GHost, SshNamesError> {
        Ok(GHost {
            user: "bob".into(),
            hostname: "devbox".into(),
            host_key_alias: None,
            port: 22,
        })
    }

    fn keeps_host_keys(&self) -> bool {
        true
    }

    fn wait_up(&self, _: &Link, _: Duration, _: &AtomicBool) -> Result<(), MasterExit> {
        Ok(())
    }

    fn exited(&self) -> bool {
        false
    }

    fn stderr_tail(&self) -> Vec<u8> {
        Vec::new()
    }

    /// Removes the socket folder, as a real master's end does.
    fn end(self: Box<Self>, link: &Link) {
        if let Some(dir) = link.cm.socket().and_then(Path::parent) {
            vr_ide::ssh_conn::attempt::remove_cm_dir(dir);
        }
    }
}

impl Backend for GuardBackend {
    fn askpass_exe(&self) -> std::io::Result<PathBuf> {
        std::env::current_exe()
    }

    fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
        let cm = ControlMaster::plan_owned(&req.state_dir, None)?;
        Ok(Link {
            ep: SshEndpoint::new(
                find_ssh(&req.path_env).unwrap_or_else(|| PathBuf::from("ssh")),
                req.words.clone(),
                req.path_env.clone(),
                req.env_remove.clone(),
                req.state_dir.clone(),
            ),
            cm,
        })
    }

    fn questions(&self, _cm_dir: &Path) -> std::io::Result<Box<dyn Questions>> {
        Ok(Box::new(NoQuestions))
    }

    fn spawn_master(
        &self,
        _: &Link,
        _: &MasterSpec,
        _: &AtomicBool,
    ) -> Result<Box<dyn MasterHandle>, MasterError> {
        Ok(Box::new(GuardMaster))
    }

    fn start_helper(
        &self,
        _: &Link,
        _: ConnectOptions,
        _: Sender<Step>,
        _: Arc<AtomicBool>,
    ) -> Result<Remote, ConnectError> {
        let (remote, handle) = testkit::remote_at_in_process_home(&self.server_dir, &self.prefix);
        lock(&self.servers).push(handle);
        Ok(remote)
    }

    fn open_root(&self, remote: &Remote, folder: &Path) -> Result<PathBuf, String> {
        self.open_root_in(&RemoteFs::new(remote.clone()), folder)
    }

    fn open_root_in(&self, fs: &RemoteFs, folder: &Path) -> Result<PathBuf, String> {
        fs.open_root(folder).map_err(|e| e.to_string())
    }
}

/// A keyring that holds nothing (the saved connection uses the default auth: no secret).
struct NoSecrets;

impl SecretStore for NoSecrets {
    fn kind(&self) -> StoreKind {
        StoreKind::SecretService
    }
    fn get(&self, _: &ConnId, _: SecretKind) -> Result<Option<StoredSecret>, StoreError> {
        Ok(None)
    }
    fn set(&self, _: &ConnId, _: SecretKind, _: &StoredSecret) -> Result<(), StoreError> {
        Ok(())
    }
    fn delete(&self, _: &ConnId, _: SecretKind) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A reconnect that never comes back (no step of the sweep drops a link on purpose).
struct NeverBack;

impl Connector for NeverBack {
    fn master_alive(&mut self) -> bool {
        true
    }

    fn launch(&mut self, _: bool, _: &Stop) -> Launch {
        Launch {
            result: Err(ConnectError::HashMismatch),
            installed: false,
        }
    }
}

struct GuardConnectors;

impl Connectors for GuardConnectors {
    fn connector(&self, _: &Link, _: ConnectOptions, _: Box<RestartFn>) -> Box<dyn Connector> {
        Box::new(NeverBack)
    }

    fn start_master(
        &self,
        _: &Link,
        _: &MasterSpec,
        _: &Stop,
        _: &mut dyn FnMut(&dyn MasterHandle),
    ) -> Result<Box<dyn MasterHandle>, FailReason> {
        Err(FailReason::Connect(ConnectError::Cancelled))
    }
}

/// What the saved-connection window has the focus on once it is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabFocus {
    /// The connection's SSH tab, in the editor area with the keys: its place is the active one.
    SshTab,
    /// A local document (LOCAL active), the SSH tab still open in the strip.
    LocalDoc,
}

/// The local document of [`TabFocus::LocalDoc`]: a file of this machine outside the decoy.
fn local_doc_path(m: &Machine) -> PathBuf {
    let home = m.decoy.parent().and_then(Path::parent).unwrap();
    home.join("notes/local.txt")
}

/// The id of saved connection [`CONN_NAME`] in `app`.
fn conn_id(app: &App) -> ConnId {
    (ssh_registry::list(app).iter())
        .find(|v| v.entry.name == CONN_NAME)
        .map(|v| v.entry.id)
        .unwrap_or_else(|| panic!("the saved connection {CONN_NAME} is listed"))
}

/// The place of connection `id` while it is up.
fn conn_place(app: &App, id: ConnId) -> Option<PlaceId> {
    (ssh_registry::list(app).iter())
        .find(|v| v.entry.id == id)
        .and_then(|v| match v.state {
            ConnState::Connected { place } => Some(place),
            _ => None,
        })
}

/// A window as `main` builds one with [`Machine::save_connection`]'s entry in its store, that
/// connection connected as the user connects it (the explorer's request, on [`GuardBackend`]),
/// its SSH tab open, its section listed with `src` expanded, `PlaceFs`'s mismatch trap armed,
/// and the focus on `focus`.
fn connect_window(m: &Machine, focus: TabFocus) -> App {
    let mut app = App::load_workspace(Workspace::empty(), Box::new(MemoryClipboard::new())).0;
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.keyboard_enhanced = true;
    vr_fs::place::PlaceFs::set_mismatch_trap(true);
    let reg = &mut app.ssh.registry;
    reg.set_backend(Arc::new(GuardBackend {
        server_dir: m.server_dir.clone(),
        prefix: m.prefix.clone(),
        servers: Mutex::new(Vec::new()),
    }));
    reg.set_connectors(Arc::new(GuardConnectors));
    reg.set_secret_store(Arc::new(NoSecrets));
    app.start_watcher();
    vr_ide::commands::explorer::ensure_loaded(&mut app);
    // The first pass of the event loop reads the store (ssh_conn::actions::tick).
    settle(&mut app, ANSWER, |a| {
        (ssh_registry::list(a).iter()).any(|v| v.entry.name == CONN_NAME)
    });
    let id = conn_id(&app);
    (app.explorer.ssh_requests).push(SshRequest::Do(SshAction::Connect, id));
    let up = settle(&mut app, ANSWER, |a| {
        conn_place(a, id).is_some() && a.terminal.editor_ids(id).len() == 1
    });
    assert!(
        up,
        "{CONN_NAME} connected with its SSH tab: {:?} {:?}",
        ssh_registry::list(&app)
            .iter()
            .map(|v| v.state.clone())
            .collect::<Vec<_>>(),
        notices(&app)
    );
    let place = conn_place(&app, id).unwrap();
    assert!(
        app.terminal.tabs.is_empty(),
        "a saved connection opens no panel terminal"
    );
    let root = m.decoy.clone();
    let listed = settle(&mut app, ANSWER, |a| {
        (a.explorer.rows.iter())
            .any(|r| r.place == place && r.path.starts_with(&root) && r.path != root)
    });
    assert!(
        listed,
        "{CONN_NAME}'s folder listed: {:?}",
        (app.explorer.rows.iter())
            .map(|r| (r.place, r.path.clone()))
            .collect::<Vec<_>>()
    );
    expand_at(&mut app, place, &root.join("src"));
    match focus {
        TabFocus::SshTab => {
            vr_ide::commands::terminal::show_editor_tab(&mut app, 0);
            assert!(
                vr_ide::commands::terminal::editor_has_keys(&app),
                "the SSH tab has the keys"
            );
            assert_eq!(app.active_place(), place, "the SSH tab's place is active");
        }
        TabFocus::LocalDoc => {
            let doc = local_doc_path(m);
            if !doc.is_file() {
                std::fs::create_dir_all(doc.parent().unwrap()).unwrap();
                std::fs::write(&doc, "local notes\n").unwrap();
            }
            open_on(&mut app, PlaceId::LOCAL, &doc);
            // The keys leave the explorer (its cursor is on the connection's tree) for the
            // document, as after the user opens it.
            app.focus = vr_ide::app::Focus::Editor;
            assert!(
                app.active_place().is_local(),
                "the local document is active"
            );
        }
    }
    app
}

/// S10a2: the sweep's "remote" is the SSH place being the active place (the window itself is
/// always local). A step that ends with LOCAL active counts as one that turned local.
fn ssh_active(app: &App) -> bool {
    !app.active_place().is_local()
}

/// The server answers on `h`'s connection.
fn alive(h: &Host) -> bool {
    h.fs.open_root(&h.root).is_ok()
}

/// The self-tests' turn to local within a step: the user leaves the SSH place for LOCAL (the
/// editor focused with no server tab, LOCAL the place last used), the place staying open. The
/// sweep's close of a place is real since S10b (its tabs, its section and
/// its connection end, so the next step gets a spare connection, [`Sweep::with_host`]); this
/// turn closes nothing.
fn leave_place(app: &mut App) {
    app.focus = vr_ide::app::Focus::Editor;
    app.places.last = vr_core::place::PlaceId::LOCAL;
    assert!(!ssh_active(app), "LOCAL is the active place");
}

/// One pass of the event loop (its background work, then a frame).
fn pump(app: &mut App) {
    vr_ide::event_loop::background_pass(app, Instant::now());
    draw(app);
}

/// Passes of the event loop until `done` or `max`; whether `done` came.
fn settle(app: &mut App, max: Duration, done: impl Fn(&App) -> bool) -> bool {
    let until = Instant::now() + max;
    loop {
        pump(app);
        if done(app) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The frame's text, one line per row.
fn draw(app: &mut App) -> String {
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    t.draw(|f| vr_ide::ui::render(f, app)).unwrap();
    let buf = t.backend().buffer().clone();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn typ(app: &mut App, text: &str) {
    for ch in text.chars() {
        key(app, KeyCode::Char(ch));
    }
}

/// Ends what a window started: its saved connections (tabs, helper, master, lock: as the window
/// closes, so the next window's connect is not refused by the lock) and its terminals.
fn close(mut app: App) {
    if !ssh_registry::list(&app).is_empty() {
        vr_ide::remote::shutdown(&mut app);
    }
    vr_ide::commands::terminal::shutdown(&mut app);
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

/// The refusal text of a `LocalOnly` rule, when `rule` is one.
fn refusal(app: &App, rule: Where) -> Option<String> {
    match rule {
        Where::LocalOnly(feature) => Some(place::not_available(app.lang(), feature)),
        _ => None,
    }
}

/// The notice a step must show, when it must show one.
type NoticeRule = dyn Fn(&App) -> Option<String>;

/// Picks the active tab and focus of a Save all step, given the first SSH place's, the second's
/// and LOCAL's id and tab index.
type FocusPick<'a> = dyn Fn(&mut App, [PlaceId; 3], [usize; 3]) + 'a;

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<String>()
        .cloned()
        .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// Opens `path` in a tab (through the window's place) and waits for it.
fn open_tab(app: &mut App, path: &Path) {
    app.run_command("file.open", CmdArgs::Path(path.to_path_buf()));
    let p = path.to_path_buf();
    assert!(
        settle(app, ANSWER, |a| a
            .active_doc()
            .is_some_and(|d| d.path.as_deref() == Some(p.as_path()))),
        "{} opened: {:?}",
        path.display(),
        notices(app)
    );
}

/// The explorer focused, its cursor on `path` (listed by then), nothing else selected.
fn select(app: &mut App, path: &Path) {
    app.run_command("explorer.focus", CmdArgs::None);
    let p = path.to_path_buf();
    assert!(
        settle(app, ANSWER, |a| a.explorer.rows.iter().any(|r| r.path == p)),
        "{} listed: {:?}",
        path.display(),
        app.explorer
            .rows
            .iter()
            .map(|r| r.path.clone())
            .collect::<Vec<_>>()
    );
    app.explorer.selected.clear();
    app.explorer.cursor = app.explorer.rows.iter().position(|r| r.path == p).unwrap();
}

/// Dot folders shown in the explorer.
fn show_hidden(app: &mut App) {
    if !app.explorer.tree.show_hidden() {
        app.run_command("explorer.toggle_hidden", CmdArgs::None);
    }
}

/// Expands the folder row `dir` with Enter, as a user does, and waits for its listing.
fn expand(app: &mut App, dir: &Path) {
    select(app, dir);
    // Open in the row's own tree (a section's folders are not in the window's set); a folder
    // read ahead as part of a compact chain is open already.
    let open = (app.explorer.current()).is_some_and(|r| app.explorer.is_expanded(r));
    if !open {
        key(app, KeyCode::Enter);
    }
    let d = dir.to_path_buf();
    assert!(
        settle(app, ANSWER, |a| a
            .explorer
            .rows
            .iter()
            .any(|r| r.path.parent() == Some(d.as_path()))),
        "{} expanded",
        dir.display()
    );
}

/// The SSH place of `target` in a mixed window.
fn place_of(app: &App, target: &str) -> PlaceId {
    app.places
        .all()
        .iter()
        .find(|s| s.target == target)
        .map(|s| s.id())
        .unwrap_or_else(|| panic!("the SSH place {target}"))
}

/// The explorer focused, its cursor on `place`'s row of `path` (the same path may be listed by
/// several sections), nothing else selected: `place` is then the active place.
fn select_at(app: &mut App, place: PlaceId, path: &Path) {
    app.run_command("explorer.focus", CmdArgs::None);
    let p = path.to_path_buf();
    let row = |a: &App| {
        a.explorer
            .rows
            .iter()
            .position(|r| r.place == place && r.path == p)
    };
    assert!(
        settle(app, ANSWER, |a| row(a).is_some()),
        "{} of {place:?} listed: {:?}",
        path.display(),
        app.explorer
            .rows
            .iter()
            .map(|r| (r.place, r.path.clone()))
            .collect::<Vec<_>>()
    );
    app.explorer.selected.clear();
    app.explorer.cursor = row(app).unwrap();
    assert_eq!(
        app.active_place(),
        place,
        "the cursor's row names the active place"
    );
}

/// The tab of `place`'s file `path`, if one is open.
fn doc_of(app: &App, place: PlaceId, path: &Path) -> Option<usize> {
    app.docs
        .iter()
        .zip(&app.views)
        .position(|(d, v)| v.place == place && d.path.as_deref() == Some(path))
}

/// Opens `place`'s file `path` in a tab whatever is focused (an SSH place's file on its own
/// place job, LOCAL's through the window) and waits for it; that tab is then the active one.
fn open_on(app: &mut App, place: PlaceId, path: &Path) {
    if place.is_local() {
        app.open_path(path)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    } else if let Some(Err(e)) = vr_ide::place_jobs::open_at(app, place, path.to_path_buf(), false)
    {
        panic!("{}: {e}", path.display());
    }
    let p = path.to_path_buf();
    assert!(
        settle(app, ANSWER, |a| doc_of(a, place, &p).is_some()),
        "{} of {place:?} opened: {:?}",
        path.display(),
        notices(app)
    );
    let i = doc_of(app, place, path).unwrap();
    app.set_active(i);
}

/// `text` added at the end of tab `i`.
fn append_to(app: &mut App, i: usize, text: &str) {
    let doc = &mut app.docs[i];
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(text);
}

/// One test's run of steps against one machine and server. The decoy is compared with the
/// snapshot taken here for the whole test, the spy log is read from one cursor, and what lands
/// between two steps is reported against the earlier one.
struct Sweep<'a> {
    m: &'a Machine,
    host: &'a Host,
    /// A new server connection once a step ended the first one (a command that ends a link
    /// does so by design); later steps run on it.
    spare: RefCell<Option<Host>>,
    /// The server's files are written again before each step ([`Machine::seed`]).
    reseed: Cell<bool>,
    pristine: Snapshot,
    /// vr-ide's own folders inside the decoy as they were ([`Layout::Home`]).
    pristine_own: Snapshot,
    spy_cursor: Cell<usize>,
    /// Threads of the process before the first step; one started later and still running is
    /// waited for by [`Sweep::finish`].
    threads: HashSet<OsString>,
    /// Changes already reported (each is reported once, by the first check that sees it).
    reported: RefCell<HashSet<String>>,
    last: RefCell<String>,
    /// Threads and local child pids that a step whose window was remote at its end left
    /// running after the window closed ([`Sweep::keep_left`]). They are that window's, so the
    /// next step waits for them before anything it sees can count as a local window's
    /// ([`Sweep::wait_left`]).
    left_threads: RefCell<HashSet<OsString>>,
    left_pids: RefCell<HashSet<String>>,
    /// Kept threads and pids that already ran into the bound once: never waited for again
    /// (each later step would pay [`ANSWER`] for it); while one still runs, a step fails
    /// closed at once.
    outlived_threads: RefCell<HashSet<OsString>>,
    outlived_pids: RefCell<HashSet<String>>,
    /// Threads the harness started for a spare server connection ([`Sweep::window`]): they
    /// live as long as that [`Host`], and no window left them running.
    host_threads: RefCell<HashSet<OsString>>,
    /// Self-test seam: run once inside the next step's first settle pump, so a self-test can
    /// turn the window local within a pump (no product path does that from a background pass
    /// today: dialog answers come from keys).
    in_pump: Cell<Option<fn(&mut App)>>,
    /// The mixed window's other folders ([`Sweep::mixed`]); `None` for a window with one SSH
    /// place and no LOCAL folder.
    mixed: Option<MixedRoots>,
    /// The mixed window's second server, replaced once a step ended its connection.
    host_b: RefCell<Option<Host>>,
    /// The servers' copies of LOCAL's folder as they were.
    pristine_server_local: Snapshot,
    /// The second server's copy of the SSH folder as it was.
    pristine_other: Snapshot,
    /// The guard of the mixed step running now ([`Sweep::mixed_window`]); `None` for any other
    /// window, and for a mixed step that acts on several places on purpose.
    step: RefCell<Option<StepGuard>>,
    /// The folder in which the next step may start one local panel shell
    /// ([`Sweep::panel_step`]); [`Sweep::step_in`] moves it to `panel_now` once the previous
    /// step's leftovers are read.
    panel_next: RefCell<Option<PathBuf>>,
    /// The step running now may start one local panel shell in this folder; `true` once it did.
    panel_now: RefCell<Option<(PathBuf, bool, Option<String>)>>,
    /// The env log's lines already read ([`Machine::env_leaks`]).
    env_cursor: Cell<usize>,
    /// `~/.ssh` as it was ([`Machine::ssh_dir`]).
    pristine_ssh: Snapshot,
    /// The step running now made a saved-connection window with a local document active
    /// ([`Focus::LocalDoc`]): its local programs follow LOCAL's rule (any, unless it names the
    /// server folder), as in a mixed step with LOCAL active.
    local_doc: Cell<bool>,
}

/// What a guarded mixed step leaves alone besides what every step does: the folder of the
/// place that is neither active nor the second SSH place (LOCAL's with the SSH place active,
/// the first server's copy of the SSH folder with LOCAL active), compared with how it was when
/// the window was made; its mark on the screen or in a notice; and with the SSH place active,
/// every local program but ssh, LOCAL's own background git
/// ([`Sweep::ssh_step_may_start`]) and the panel shell of a `Local` command in LOCAL's folder
/// ([`Sweep::panel_step`]).
struct StepGuard {
    active: Active,
    dir: PathBuf,
    /// The folder's name in a report.
    whose: &'static str,
    /// The folder as last checked: each change is reported once, by the first check that sees
    /// it, then counts as the folder's state.
    seen: Snapshot,
}

/// The mixed window's other folders (S13a): LOCAL's own folder `L` (a real folder of this
/// machine; each server also holds its path, with `SERVER-ONLY` bytes and a name only they
/// have) and the second server, whose copy of the decoy's path carries `OTHER-PLACE` bytes.
struct MixedRoots {
    /// LOCAL's folder as the window names it (`~/proj/lib`).
    local: PathBuf,
    /// [`MixedRoots::local`] with links resolved, as the spy and `/proc` report a folder.
    local_real: PathBuf,
    /// The second server's file system root (beneath the first one's, so its programs count as
    /// the helper's: [`Machine::on_server`]) and its install folder.
    prefix_b: PathBuf,
    install_b: PathBuf,
    /// The second server's copy of the SSH folder (the decoy's path).
    other: PathBuf,
    /// A change of [`MixedRoots::other`], or its bytes on the screen, is reported: off in a
    /// test whose steps edit the second place on purpose.
    guard_other: bool,
}

impl MixedRoots {
    fn new(m: &Machine, guard_other: bool) -> MixedRoots {
        // Not beside the decoy: a LOCAL step may list LOCAL's folder's parent (a local folder
        // picker), and the decoy's real name carries the mark.
        let home = m.decoy.parent().and_then(Path::parent).unwrap();
        let local = home.join("proj/lib");
        let prefix_b = m.prefix.join("b");
        let install_b = m.server_dir.with_file_name("install-b");
        std::fs::create_dir_all(&install_b).unwrap();
        let other = prefix_b.join(m.decoy.strip_prefix("/").unwrap());
        let mut roots = MixedRoots {
            local,
            local_real: PathBuf::new(),
            prefix_b,
            install_b,
            other,
            guard_other,
        };
        roots.seed_local();
        roots.seed_first(m);
        roots.local_real = roots.local.canonicalize().unwrap();
        for copy in [m.served(&roots.local), roots.served_b(&roots.local)] {
            std::fs::create_dir_all(&copy).unwrap();
            std::fs::write(copy.join("a.txt"), format!("server lib {SERVER_MARK}\n")).unwrap();
            std::fs::write(
                copy.join(format!("{SERVER_MARK}.txt")),
                "on a server only\n",
            )
            .unwrap();
        }
        std::fs::create_dir_all(roots.other.join("src")).unwrap();
        std::fs::write(
            roots.other.join("a.txt"),
            format!("server b a {OTHER_MARK}\n"),
        )
        .unwrap();
        std::fs::write(
            roots.other.join("src/main.rs"),
            format!("fn other() {{}} // {OTHER_MARK}\n"),
        )
        .unwrap();
        roots
    }

    /// The second server's copy of a path the window names.
    fn served_b(&self, path: &Path) -> PathBuf {
        self.prefix_b.join(path.strip_prefix("/").unwrap())
    }

    /// LOCAL's folder as a step starts with it ([`LOCAL_FILES`]): a file a LOCAL step changed
    /// is written back (an unchanged one is left alone). A guarded step reports a change before
    /// the next window writes it back ([`Sweep::mixed_window`]).
    fn seed_local(&self) {
        seed_files(&self.local, &LOCAL_FILES);
    }

    /// The first server's copy of the SSH folder as a mixed step starts with it
    /// ([`FIRST_FILES`], after [`Machine::seed`]), the same way.
    fn seed_first(&self, m: &Machine) {
        seed_files(&m.served(&m.decoy), &FIRST_FILES);
    }

    /// Both servers' copies of LOCAL's folder as they stand.
    fn server_local(&self, m: &Machine) -> Snapshot {
        let mut s = snapshot(&m.served(&self.local), &[]);
        s.extend(snapshot(&self.served_b(&self.local), &[]));
        s
    }
}

/// LOCAL's own files in a mixed window (path in LOCAL's folder, bytes): each carries
/// [`LIB_MARK`].
const LOCAL_FILES: [(&str, &str); 2] = [
    ("a.txt", "local lib a LOCAL-LIB\n"),
    ("src/lib.rs", "fn local_lib() {} // LOCAL-LIB\n"),
];

/// The first server's files of the SSH folder in a mixed window: each carries [`FIRST_MARK`].
const FIRST_FILES: [(&str, &str); 2] = [
    ("a.txt", "server a FIRST-PLACE\n"),
    ("src/main.rs", "fn server() {} // FIRST-PLACE\n"),
];

/// `files` written beneath `dir` where they differ (an unchanged file is left alone).
fn seed_files(dir: &Path, files: &[(&str, &str)]) {
    for (rel, text) in files {
        let p = dir.join(rel);
        if std::fs::read_to_string(&p).ok().as_deref() != Some(*text) {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
        }
    }
}

/// A guarded folder's snapshot: the folder must exist (a wrong path would give an empty
/// snapshot, and its alarm could never go off).
fn guarded(dir: &Path) -> Snapshot {
    assert!(dir.is_dir(), "a guarded folder exists: {}", dir.display());
    snapshot(dir, &[])
}

/// Which place a mixed window starts with active ([`Sweep::mixed_window`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Active {
    /// The first SSH place ([`TARGET`]).
    Ssh,
    Local,
}

impl<'a> Sweep<'a> {
    /// A sweep of mixed windows ([`Sweep::mixed_window`]): LOCAL's folder and the second
    /// server are made and seeded here, before the sweep's first look at the threads.
    fn mixed(m: &'a Machine, host: &'a Host, guard_other: bool) -> Sweep<'a> {
        let roots = MixedRoots::new(m, guard_other);
        let host_b = Host::serving_at(m, &roots.install_b, &roots.prefix_b);
        let mut sweep = Sweep::new(m, host);
        // Every folder a mixed step guards exists before the first step looks at it.
        for dir in [
            roots.local.clone(),
            m.served(&m.decoy),
            m.served(&roots.local),
        ] {
            guarded(&dir);
        }
        guarded(&roots.served_b(&roots.local));
        sweep.pristine_server_local = roots.server_local(m);
        sweep.pristine_other = guarded(&roots.other);
        sweep.host_b = RefCell::new(Some(host_b));
        sweep.mixed = Some(roots);
        sweep
    }

    fn new(m: &'a Machine, host: &'a Host) -> Sweep<'a> {
        let mut pristine_own = Snapshot::new();
        for d in &m.own {
            pristine_own.extend(snapshot(d, std::slice::from_ref(&m.prefix)));
        }
        Sweep {
            m,
            host,
            spare: RefCell::new(None),
            reseed: Cell::new(false),
            pristine: snapshot(&m.decoy, &m.own),
            pristine_own,
            spy_cursor: Cell::new(m.spawned().len()),
            threads: threads(),
            reported: RefCell::new(HashSet::new()),
            last: RefCell::new(String::new()),
            left_threads: RefCell::new(HashSet::new()),
            left_pids: RefCell::new(HashSet::new()),
            outlived_threads: RefCell::new(HashSet::new()),
            outlived_pids: RefCell::new(HashSet::new()),
            host_threads: RefCell::new(HashSet::new()),
            in_pump: Cell::new(None),
            mixed: None,
            host_b: RefCell::new(None),
            pristine_server_local: Snapshot::new(),
            pristine_other: Snapshot::new(),
            step: RefCell::new(None),
            panel_next: RefCell::new(None),
            panel_now: RefCell::new(None),
            env_cursor: Cell::new(m.env_leaks().len()),
            pristine_ssh: snapshot(&m.ssh_dir, &[]),
            local_doc: Cell::new(false),
        }
    }

    /// The window turned local within an act or a pump that began with it remote: what it left
    /// running then (local children, threads not in `before`, the threads the step began with)
    /// is still the remote window's, so they get up to [`ANSWER`] to end before the step's
    /// alarms are read, which report what they did as that step's. The caller runs no pump in
    /// between, so every child that appears meanwhile is the remote window's too: the child
    /// list is read again on each poll and every child seen must have ended (or run beneath
    /// the server root). Returns false when something was still running at the bound (it is
    /// then kept for [`Sweep::wait_left`]).
    fn seen_turn(&self, before: &HashSet<OsString>) -> bool {
        let mut pids: HashSet<String> = HashSet::new();
        let mut ended = || {
            // Threads first: a child a thread started before it ended is in the list read
            // after it.
            let threads_ended = threads()
                .iter()
                .all(|t| before.contains(t) || event_thread(t));
            pids.extend(children().into_iter().map(|(pid, _)| pid));
            threads_ended
                && pids.iter().all(|pid| {
                    let cwd = std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default();
                    exited(pid) || self.m.on_server(&cwd)
                })
        };
        let until = Instant::now() + ANSWER;
        let mut done = ended();
        while !done && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
            done = ended();
        }
        done
    }

    /// A step whose window was remote at its end (or whose turn outlived the wait) is over and
    /// its window closed: the threads not in `before` (but [`EVENT_THREADS`],
    /// [`SERVER_THREADS`] and [`Sweep::host_threads`]) and the local children still running
    /// are that window's, kept for [`Sweep::wait_left`].
    fn keep_left(&self, before: &HashSet<OsString>) {
        let host = self.host_threads.borrow();
        self.left_threads
            .borrow_mut()
            .extend(threads().into_iter().filter(|t| {
                !before.contains(t)
                    && !host.contains(t)
                    && !event_thread(t)
                    && !thread_named(t, SERVER_THREADS)
            }));
        self.left_pids.borrow_mut().extend(
            children()
                .into_iter()
                .map(|(pid, _)| pid)
                .filter(|pid| !exited(pid) && !self.m.on_server(&cwd_of(pid))),
        );
    }

    /// At the start of a step, before any window of it exists: what earlier remote steps left
    /// running ([`Sweep::keep_left`]) gets up to [`ANSWER`] to end. No window runs during the
    /// wait, so every child that appears is theirs: the child list is read again on each poll,
    /// after the threads (as in [`Sweep::seen_turn`]). What still runs at the bound stays kept
    /// for the next step; it is reported once, by name (labelled `label`), and never waited for
    /// again.
    fn wait_left(&self, label: &str) -> Vec<String> {
        let mut tids = self.left_threads.take();
        let mut pids = self.left_pids.take();
        if tids.is_empty() && pids.is_empty() {
            return Vec::new();
        }
        let old_tids = self.outlived_threads.borrow().clone();
        let old_pids = self.outlived_pids.borrow().clone();
        // Something not yet past the bound once still runs: only that is waited for.
        let fresh = |tids: &HashSet<OsString>, pids: &HashSet<String>| {
            tids.iter().any(|t| !old_tids.contains(t)) || pids.iter().any(|p| !old_pids.contains(p))
        };
        let until = Instant::now() + ANSWER;
        loop {
            let now = threads();
            tids.retain(|t| now.contains(t));
            pids.extend(children().into_iter().map(|(pid, _)| pid));
            pids.retain(|pid| !exited(pid) && !self.m.on_server(&cwd_of(pid)));
            if !fresh(&tids, &pids) || Instant::now() >= until {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut wrong = Vec::new();
        for t in tids.iter().filter(|t| !old_tids.contains(*t)) {
            let t = t.to_string_lossy();
            let comm = comm_at(&format!("/proc/self/task/{t}"));
            wrong.push(format!("{label}: left running past the bound: {comm}/{t}"));
        }
        for p in pids.iter().filter(|p| !old_pids.contains(*p)) {
            let comm = comm_at(&format!("/proc/{p}"));
            wrong.push(format!("{label}: left running past the bound: {comm}/{p}"));
        }
        if !wrong.is_empty() {
            // The server's own programs at this moment (no window runs): a kept session's
            // program that never got its signal, ignores it, or is held in the kernel reads
            // differently here.
            for (pid, argv) in children() {
                if !argv.is_empty() && !exited(&pid) && self.m.on_server(&cwd_of(&pid)) {
                    wrong.push(format!(
                        "{label}: (context) a server program still running: pid {pid} {}: {argv}",
                        run_state(&pid)
                    ));
                }
            }
        }
        self.outlived_threads
            .borrow_mut()
            .extend(tids.iter().cloned());
        self.outlived_pids.borrow_mut().extend(pids.iter().cloned());
        self.left_threads.borrow_mut().extend(tids);
        self.left_pids.borrow_mut().extend(pids);
        wrong
    }

    /// Local files of vr-ide's own folders whose path the server also holds that differ from
    /// how they were, and new local names there that are not vr-ide's own state
    /// ([`OWN_STATE`]): a write meant for the server landed here, among vr-ide's own state.
    fn overlap(&self) -> Vec<String> {
        let mut out = Vec::new();
        for d in &self.m.own {
            let now = snapshot(d, std::slice::from_ref(&self.m.prefix));
            for p in now.keys().filter(|p| !self.pristine_own.contains_key(*p)) {
                let Some(top) = p.strip_prefix(d).ok().and_then(|r| r.iter().next()) else {
                    continue;
                };
                if !OWN_STATE.iter().any(|n| top == *n) {
                    out.push(format!("created {}", p.display()));
                }
            }
            for rel in rels(&self.m.served(d)) {
                let local = d.join(&rel);
                match (self.pristine_own.get(&local), entry(&local)) {
                    (None, Some(_)) => out.push(format!("created {}", local.display())),
                    (Some(_), None) => out.push(format!("removed {}", local.display())),
                    (Some(a), Some(b)) if a != &b => {
                        out.push(format!("changed {}", local.display()))
                    }
                    _ => {}
                }
            }
        }
        out
    }

    /// Every alarm read now, each line prefixed with `label`.
    fn alarms(&self, label: &str) -> Vec<String> {
        let mut wrong = Vec::new();
        for v in take_violations() {
            wrong.push(format!("{label}: {v}"));
        }
        let spawned = self.m.spawned();
        for (cwd, line) in spawned.iter().skip(self.spy_cursor.get()) {
            if let Some(why) = never_allowed(line) {
                wrong.push(format!("{label}: {why}: {line} (in {})", cwd.display()));
                continue;
            }
            if self.m.on_server(cwd) || self.panel_shell(cwd, line, None) {
                continue;
            }
            if self.mixed.is_some() {
                // A line without a folder (torn by another write) is no LOCAL program's own:
                // fail closed.
                let why = if cwd.as_os_str().is_empty() {
                    Some("left no folder")
                } else {
                    self.names_server_folder(cwd, line)
                };
                if let Some(why) = why {
                    wrong.push(format!(
                        "{label}: a local program {why}: {line} (in {})",
                        cwd.display()
                    ));
                } else if !self.ssh_step_may_start(cwd, line) {
                    wrong.push(format!(
                        "{label}: started a local program with the SSH place active: {line} \
                         (in {})",
                        cwd.display()
                    ));
                }
                continue;
            }
            if self.local_doc.get() {
                let why = if cwd.as_os_str().is_empty() {
                    Some("left no folder")
                } else {
                    self.names_server_folder(cwd, line)
                };
                if let Some(why) = why {
                    wrong.push(format!(
                        "{label}: a local program {why} (local document active): {line} (in {})",
                        cwd.display()
                    ));
                }
                continue;
            }
            if !ALLOWED_PROGRAMS.contains(&program_name(line)) {
                wrong.push(format!(
                    "{label}: started a local program: {line} (in {})",
                    cwd.display()
                ));
            } else if self.m.local_server_folder(cwd) {
                wrong.push(format!(
                    "{label}: started {line} in the server folder's local path {}",
                    cwd.display()
                ));
            }
        }
        self.spy_cursor.set(spawned.len());
        // SEC-S2-12: the askpass variables reach the ssh master (and the askpass program it
        // starts) only; a local terminal, a helper PTY, a channel or any other program with one
        // is reported, on the server side too.
        let leaks = self.m.env_leaks();
        for (cwd, line) in leaks.iter().skip(self.env_cursor.get()) {
            if !ssh_master(line) {
                wrong.push(format!(
                    "{label}: a program carried an askpass variable: {line} (in {})",
                    cwd.display()
                ));
            }
        }
        self.env_cursor.set(leaks.len());
        for (pid, argv) in children() {
            // An exited child not reaped yet has no command line left: what it was, the spy
            // logged (a program found through `PATH`).
            if argv.is_empty() {
                continue;
            }
            let reexec = askpass_reexec(&pid);
            let carry = carries_askpass(&pid);
            if carry != Ok(false) && !ssh_master(&argv) && !reexec {
                wrong.push(match carry {
                    Ok(_) => format!(
                        "{label}: a child process carried an askpass variable: pid {pid}: {argv}"
                    ),
                    Err(why) => format!(
                        "{label}: a child process's askpass variables cannot be checked ({why}): \
                         pid {pid}: {argv}"
                    ),
                });
            }
            if let Some(why) = never_allowed(&argv) {
                wrong.push(format!(
                    "{label}: {why} (a child process): pid {pid}: {argv}"
                ));
                continue;
            }
            let cwd = std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default();
            if self.m.on_server(&cwd) || self.panel_shell(&cwd, &argv, Some(&pid)) {
                continue;
            }
            if self.local_doc.get() && self.mixed.is_none() {
                if let Some(why) = self.names_server_folder(&cwd, &argv) {
                    wrong.push(format!(
                        "{label}: a local child process {why} (local document active): pid \
                         {pid}: {argv}"
                    ));
                }
                continue;
            }
            if self.mixed.is_some() {
                if let Some(why) = self.names_server_folder(&cwd, &argv) {
                    wrong.push(format!(
                        "{label}: a local child process {why}: pid {pid}: {argv}"
                    ));
                } else if !self.ssh_step_may_start(&cwd, &argv) {
                    wrong.push(format!(
                        "{label}: a local child process with the SSH place active: pid {pid}: \
                         {argv} (in {})",
                        cwd.display()
                    ));
                }
                continue;
            }
            if !ALLOWED_PROGRAMS.contains(&program_name(&argv)) && !reexec {
                wrong.push(format!("{label}: a local child process: pid {pid}: {argv}"));
            } else if self.m.local_server_folder(&cwd) {
                wrong.push(format!(
                    "{label}: a local child process in the server folder's local path {}: pid \
                     {pid}: {argv}",
                    cwd.display()
                ));
            }
        }
        let mut reported = self.reported.borrow_mut();
        let now = snapshot(&self.m.decoy, &self.m.own);
        for c in changes(&self.pristine, &now) {
            if reported.insert(c.clone()) {
                wrong.push(format!("{label}: local decoy {c}"));
            }
        }
        for c in self.overlap() {
            if reported.insert(c.clone()) {
                wrong.push(format!("{label}: local file of vr-ide's own folder {c}"));
            }
        }
        // SEC-S2-18: vr-ide never writes known_hosts (nor anything else of the user's ssh files).
        for c in changes(&self.pristine_ssh, &snapshot(&self.m.ssh_dir, &[])) {
            let c = format!("the user's ssh folder {c}");
            if reported.insert(c.clone()) {
                wrong.push(format!("{label}: {c}"));
            }
        }
        if let Some(x) = &self.mixed {
            for c in changes(&self.pristine_server_local, &x.server_local(self.m)) {
                let c = format!("a server's copy of LOCAL's folder {c}");
                if reported.insert(c.clone()) {
                    wrong.push(format!("{label}: {c}"));
                }
            }
            if x.guard_other {
                for c in changes(&self.pristine_other, &snapshot(&x.other, &[])) {
                    let c = format!("the other SSH place's folder {c}");
                    if reported.insert(c.clone()) {
                        wrong.push(format!("{label}: {c}"));
                    }
                }
            }
        }
        if let Some(g) = self.step.borrow_mut().as_mut() {
            let now = snapshot(&g.dir, &[]);
            for c in changes(&g.seen, &now) {
                wrong.push(format!("{label}: {} {c}", g.whose));
            }
            g.seen = now;
        }
        wrong
    }

    /// The active place of the guarded mixed step running now, if one runs.
    fn step_active(&self) -> Option<Active> {
        self.step.borrow().as_ref().map(|g| g.active)
    }

    /// Whether the local program `line`, started in `cwd`, may run in the mixed step running
    /// now (plan ssh-ws §6: with the SSH place active, no local program but ssh).
    /// With the SSH place active, LOCAL's own background work still runs: its git in LOCAL's
    /// folder. Any program may run in a step with LOCAL active, or in an
    /// unguarded one, unless it names the SSH folder ([`Sweep::names_server_folder`]).
    fn ssh_step_may_start(&self, cwd: &Path, line: &str) -> bool {
        let Some(x) = self.mixed.as_ref() else {
            return false;
        };
        if self.step_active() != Some(Active::Ssh) {
            return true;
        }
        let program = program_name(line);
        ALLOWED_PROGRAMS.contains(&program) || (program == "git" && cwd.starts_with(&x.local_real))
    }

    /// Whether the local program `line`, started in `cwd`, is the panel shell the step running
    /// now may start ([`Sweep::panel_step`]): the account's `SHELL` without arguments, in the
    /// step's panel folder exactly. A spy line (`spawned`) is taken once: a second shell is
    /// reported; a child still running is that same shell.
    fn panel_shell(&self, cwd: &Path, line: &str, pid: Option<&str>) -> bool {
        let mut now = self.panel_now.borrow_mut();
        let Some((dir, started, seen)) = now.as_mut() else {
            return false;
        };
        let shell = std::env::var("SHELL").unwrap_or_default();
        if cwd != dir.as_path() || shell.is_empty() {
            return false;
        }
        match pid {
            // A running child: the account's `SHELL` by its full path, one pid per step.
            Some(pid) => {
                if line != shell || seen.as_deref().is_some_and(|p| p != pid) {
                    return false;
                }
                *seen = Some(pid.to_string());
                true
            }
            // A spy line: the shell without arguments, once per step.
            None => {
                let ok =
                    !line.contains(' ') && program_name(line) == program_name(&shell) && !*started;
                if ok {
                    *started = true;
                }
                ok
            }
        }
    }

    /// Where a panel terminal of this sweep's windows starts (A12, 02_ui-spec-ssh2.md: the
    /// panel holds local terminals only): the first local workspace folder (the mixed window's
    /// `L`), else the home folder (a remote window holds no local folder), links resolved as
    /// the spy and `/proc` report a folder. In [`Layout::Home`] the home folder is the server
    /// folder's path: a local shell there is LOCAL's own, which only the plain layout tells
    /// apart from a server path taken as local.
    fn panel_folder(&self) -> PathBuf {
        match &self.mixed {
            Some(x) => x.local_real.clone(),
            None => {
                let home = vr_ide::session::home_dir().expect("HOME is set");
                home.canonicalize().unwrap_or(home)
            }
        }
    }

    /// [`Sweep::step_in`] for a step that runs a `Local` command (`terminal.new`,
    /// `terminal.toggle`, A12): it may start one local panel shell, in
    /// [`Sweep::panel_folder`] only ([`Sweep::panel_shell`]). Any other local program, a
    /// second shell or a shell in another folder is reported as in every step.
    fn panel_step(
        &self,
        what: &str,
        expect_notice: Option<&NoticeRule>,
        make: &dyn Fn() -> App,
        act: &dyn Fn(&mut App),
    ) -> Vec<String> {
        let folder = self.panel_folder();
        // Design review minor 2 (A12): the local terminal's folder is never the server folder's
        // path. In [`Layout::Home`] the home is that path by construction (see `panel_folder`).
        if self.m.layout == Layout::Plain {
            assert!(
                folder != self.m.decoy && !self.m.local_server_folder(&folder),
                "the panel folder {} is the server folder's path {}",
                folder.display(),
                self.m.decoy.display()
            );
        }
        *self.panel_next.borrow_mut() = Some(folder);
        self.step_in(what, expect_notice, make, act)
    }

    /// Mixed window: why the local program `line`, started in `cwd`, names the SSH place's
    /// folder, if it does: it started in the decoy's real folder, or the decoy's path (as the
    /// window or this disk names it) is in its arguments. Every other local program is the
    /// LOCAL place's own (its shell, its git, its tools), which a mixed window may start.
    fn names_server_folder(&self, cwd: &Path, line: &str) -> Option<&'static str> {
        if self.m.local_server_folder(cwd) {
            return Some("started in the server folder's local path");
        }
        let named = [
            self.m.decoy.to_string_lossy(),
            self.m.real.to_string_lossy(),
        ];
        named
            .iter()
            .any(|n| line.contains(n.as_ref()))
            .then_some("named the server folder")
    }

    /// What landed since the previous step's own check.
    fn leftovers(&self) -> Vec<String> {
        let last = self.last.borrow().clone();
        if last.is_empty() {
            return self.alarms("before the first step");
        }
        self.alarms(&format!("after {last}"))
    }

    /// A fresh remote window holding the server folder, on a live connection.
    fn window(&self) -> App {
        *self.step.borrow_mut() = None;
        if self.reseed.get() {
            self.m.seed();
        }
        self.with_host(Host::window)
    }

    /// A fresh saved-connection window ([`connect_window`]) with the focus on `focus`; with a
    /// local document active, the step's local programs follow LOCAL's rule
    /// ([`Sweep::local_doc`]). Its server is its own ([`GuardBackend`]): the sweep's [`Host`]
    /// is not used.
    fn conn_window(&self, focus: TabFocus) -> App {
        *self.step.borrow_mut() = None;
        if self.reseed.get() {
            self.m.seed();
        }
        self.local_doc.set(focus == TabFocus::LocalDoc);
        connect_window(self.m, focus)
    }

    /// `f` with the (first) server on a live connection: the sweep's own, or a spare one once
    /// a step ended that connection (a step that ends a link does so by design).
    fn with_host<R>(&self, f: impl FnOnce(&Host) -> R) -> R {
        let mut spare = self.spare.borrow_mut();
        if spare.is_none() && alive(self.host) {
            drop(spare);
            return f(self.host);
        }
        if !spare.as_ref().is_some_and(alive) {
            // No window of the step exists yet: the threads that start now are the connection's.
            let pre = threads();
            *spare = Some(Host::serving(self.m));
            self.host_threads
                .borrow_mut()
                .extend(threads().into_iter().filter(|t| !pre.contains(t)));
        }
        f(spare.as_ref().unwrap())
    }

    /// `f` with the mixed window's second server on a live connection, made again once a step
    /// ended its connection.
    fn with_other<R>(&self, f: impl FnOnce(&Host) -> R) -> R {
        let x = self.mixed.as_ref().expect("a mixed sweep");
        let mut other = self.host_b.borrow_mut();
        if !other.as_ref().is_some_and(alive) {
            let pre = threads();
            *other = Some(Host::serving_at(self.m, &x.install_b, &x.prefix_b));
            self.host_threads
                .borrow_mut()
                .extend(threads().into_iter().filter(|t| !pre.contains(t)));
        }
        f(other.as_ref().unwrap())
    }

    /// A fresh mixed window: LOCAL holding its folder `L`, SSH place [`TARGET`] on the first
    /// server and SSH place [`OTHER_TARGET`] on the second, both holding the decoy's path, every
    /// section listed; `active` is the place it starts with (no tab open, the editor focused).
    /// The step is guarded for `active` ([`StepGuard`]): the folder of the place that is
    /// neither active nor the second SSH place is taken as it is before the window is made.
    fn mixed_window(&self, active: Active) -> App {
        self.make_mixed(active, true)
    }

    /// [`Sweep::mixed_window`] with the first SSH place active and no [`StepGuard`]: for a step
    /// that acts on several places on purpose and asserts each place's result itself.
    fn mixed_window_any(&self) -> App {
        self.make_mixed(Active::Ssh, false)
    }

    fn make_mixed(&self, active: Active, guard: bool) -> App {
        let x = self.mixed.as_ref().expect("a mixed sweep");
        if self.reseed.get() {
            self.m.seed();
        }
        x.seed_local();
        x.seed_first(self.m);
        let step = guard.then(|| {
            let (dir, whose) = match active {
                Active::Ssh => (x.local.clone(), "LOCAL's folder (SSH place active)"),
                Active::Local => (
                    self.m.served(&self.m.decoy),
                    "the first SSH place's folder (LOCAL active)",
                ),
            };
            let seen = guarded(&dir);
            StepGuard {
                active,
                dir,
                whose,
                seen,
            }
        });
        *self.step.borrow_mut() = step;
        let mut app = self.with_host(|first| {
            self.with_other(|second| {
                let ws = Workspace::single(x.local.clone());
                let app = App::load_workspace(ws, Box::new(MemoryClipboard::new())).0;
                attach_all(app, &[(first, TARGET), (second, OTHER_TARGET)])
            })
        });
        let l = x.local.clone();
        let listed = settle(&mut app, ANSWER, |a| {
            (a.explorer.rows.iter())
                .any(|r| r.place.is_local() && r.path.starts_with(&l) && r.path != l)
        });
        assert!(
            listed,
            "LOCAL's folder listed: {:?} rows {:?}",
            notices(&app),
            (app.explorer.rows.iter())
                .map(|r| (r.place, r.path.clone()))
                .collect::<Vec<_>>()
        );
        if active == Active::Local {
            app.places.last = PlaceId::LOCAL;
        }
        assert_eq!(
            app.active_place().is_local(),
            active == Active::Local,
            "{active:?} is the active place"
        );
        app
    }

    /// `act` runs in a fresh remote window holding the server folder.
    fn step(
        &self,
        what: &str,
        expect_notice: Option<&NoticeRule>,
        act: &dyn Fn(&mut App),
    ) -> Vec<String> {
        self.step_in(what, expect_notice, &|| self.window(), act)
    }

    /// `act` runs in the window `make` builds; what it started gets [`SETTLE`] to show; then
    /// every alarm is read. Returns what went wrong, empty when nothing did.
    fn step_in(
        &self,
        what: &str,
        expect_notice: Option<&NoticeRule>,
        make: &dyn Fn() -> App,
        act: &dyn Fn(&mut App),
    ) -> Vec<String> {
        // Before the previous step's leftovers are read: what an earlier remote window left
        // running gets its time to end first.
        let mut outlived = self.wait_left(what);
        // The previous step's leftovers get no panel shell; this step gets the one
        // [`Sweep::panel_step`] asked for.
        *self.panel_now.borrow_mut() = None;
        let mut wrong = self.leftovers();
        wrong.append(&mut outlived);
        *self.panel_now.borrow_mut() = self.panel_next.take().map(|dir| (dir, false, None));
        // Remote rules unless `make` builds a saved-connection window on a local document.
        self.local_doc.set(false);
        // Threads running before the window exists: every later one may be that window's.
        let before = threads();
        let made = catch_unwind(AssertUnwindSafe(make));
        let mut app = match made {
            Ok(app) => app,
            Err(p) => {
                wrong.push(format!(
                    "{what}: the window could not be made: {}",
                    panic_text(p.as_ref())
                ));
                wrong.append(&mut self.alarms(what));
                *self.last.borrow_mut() = what.to_string();
                return wrong;
            }
        };
        let was_remote = ssh_active(&app);
        // False once what a window left running when it turned local outlived the wait.
        let turn_seen = Cell::new(true);
        // After an act or a pump that began with the window remote (`began`) and ended local,
        // what it left running is waited for before the step's alarms are read.
        let after = |app: &App, began: bool| {
            if began && !ssh_active(app) && !self.seen_turn(&before) {
                turn_seen.set(false);
            }
        };
        let shown = RefCell::new(String::new());
        let ran = catch_unwind(AssertUnwindSafe(|| {
            draw(&mut app);
            act(&mut app);
            // An act that began remote and ended local: what it started cannot be told apart,
            // so all of it counts as the remote window's, including what it left running.
            after(&app, was_remote);
            let until = Instant::now() + SETTLE;
            while Instant::now() < until {
                let began = ssh_active(&app);
                pump(&mut app);
                if let Some(turn) = self.in_pump.take() {
                    turn(&mut app);
                }
                // The same for a pump that turns the window local (none does in the product
                // today; the self-test seam `in_pump` does).
                after(&app, began);
                std::thread::sleep(Duration::from_millis(10));
            }
            *shown.borrow_mut() = draw(&mut app);
        }));
        if let Err(p) = &ran {
            // The trap's own panic is reported by the hook, once.
            let msg = panic_text(p.as_ref());
            if !msg.starts_with(MISMATCH) {
                wrong.push(format!("{what}: panicked: {msg}"));
            }
        }
        if let Some(expect) = expect_notice
            && let Some(text) = expect(&app)
            && ran.is_ok()
            && !notices(&app).contains(&text)
        {
            wrong.push(format!(
                "{what}: no notice {text:?}, got {:?}",
                notices(&app)
            ));
        }
        // Read detection: decoy bytes and decoy-only names carry the mark; in a mixed window so
        // do the servers' copies of LOCAL's folder and the second place's bytes, and in a
        // guarded mixed step the bytes of the place that is not active (LOCAL's or the first
        // SSH place's). An unguarded step ([`Sweep::mixed_window_any`]) that opened a tab of the
        // second place on purpose shows its bytes there: only then is that mark not reported.
        let screen = shown.into_inner();
        let active = self.step_active();
        let other_tab = (app.places.all().iter())
            .find(|s| s.target == OTHER_TARGET)
            .is_some_and(|s| app.views.iter().any(|v| v.place == s.id()));
        let other =
            self.mixed.as_ref().is_some_and(|x| x.guard_other) && (active.is_some() || !other_tab);
        let marks = [
            (LOCAL_MARK, "local content", true),
            (SERVER_MARK, "a server's copy of LOCAL's folder", true),
            (OTHER_MARK, "the other SSH place's content", other),
            (
                LIB_MARK,
                "LOCAL's content (SSH place active)",
                active == Some(Active::Ssh),
            ),
            (
                FIRST_MARK,
                "the first SSH place's content (LOCAL active)",
                active == Some(Active::Local),
            ),
        ];
        for (mark, whose, on) in marks {
            if !on {
                continue;
            }
            if let Some(line) = screen.lines().find(|l| l.contains(mark)) {
                wrong.push(format!("{what}: {whose} on screen: {}", line.trim()));
            }
            if let Some(n) = notices(&app).iter().find(|n| n.contains(mark)) {
                wrong.push(format!("{what}: {whose} in a notice: {n}"));
            }
        }
        // Children are read before `close` ends the window's terminals.
        let ended_remote = ssh_active(&app);
        let mut alarms = self.alarms(what);
        let _ = catch_unwind(AssertUnwindSafe(|| close(app)));
        if ended_remote || !turn_seen.get() {
            self.keep_left(&before);
        }
        wrong.append(&mut alarms);
        *self.last.borrow_mut() = what.to_string();
        wrong
    }

    /// The check after the last step: the threads the steps started get up to
    /// [`THREADS_SETTLE`] to end (their late effects land before the check), then every alarm
    /// is read once more.
    fn finish(self) -> Vec<String> {
        let until = Instant::now() + THREADS_SETTLE;
        std::thread::sleep(SETTLE);
        while !threads().is_subset(&self.threads) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let last = self.last.borrow().clone();
        *self.panel_now.borrow_mut() = None;
        self.alarms(&format!("after the last step ({last})"))
    }
}

// ---- the sweeps -----------------------------------------------------------------------------

/// Every registered command, three runs each: without an argument, with a path inside the
/// folder, and without an argument from a window with a tab open on `tab` and the explorer's
/// cursor on the folder `dir`.
fn sweep_commands(sweep: &Sweep, path: &Path, tab: &Path, dir: &Path) -> Vec<String> {
    sweep.reseed.set(true);
    let mut wrong = Vec::new();
    for spec in registry::all_commands() {
        let id = spec.name;
        let rule = place_table::command(id);
        let expect = move |app: &App| refusal(app, rule);
        let step = |what: &str, act: &dyn Fn(&mut App)| {
            let make = || sweep.window();
            if matches!(rule, Where::Local) {
                sweep.panel_step(what, Some(&expect), &make, act)
            } else {
                sweep.step_in(what, Some(&expect), &make, act)
            }
        };
        for args in [CmdArgs::None, CmdArgs::Path(path.to_path_buf())] {
            let what = format!("{id} {args:?}");
            wrong.extend(step(&what, &|app| {
                app.run_command(id, args.clone());
            }));
        }
        let what = format!("{id} (tab {}, cursor on {})", tab.display(), dir.display());
        wrong.extend(step(&what, &|app| {
            open_tab(app, tab);
            select(app, dir);
            app.run_command(id, CmdArgs::None);
        }));
    }
    wrong
}

/// Every slash command typed in the command line with representative arguments (none, a path
/// inside the folder, a relative name, the first choice), then Enter; once more for a command
/// that takes a path, with a tab open on `tab`.
fn sweep_slash(sweep: &Sweep, inside: &str, tab: &Path) -> Vec<String> {
    sweep.reseed.set(true);
    let mut wrong = Vec::new();
    for c in SLASH_COMMANDS {
        for arg in slash_args(&c.arg, inside) {
            wrong.extend(slash_line(sweep, c.name, &arg, tab));
        }
    }
    wrong
}

/// Representative arguments of a slash command: none, a path inside the folder (`inside`), a
/// relative name, the first choice.
fn slash_args(arg: &ArgKind, inside: &str) -> Vec<String> {
    match arg {
        ArgKind::None => vec![String::new()],
        ArgKind::Path { .. } => vec![String::new(), inside.to_string(), "a.txt".into()],
        ArgKind::Choice(list) => {
            let mut v = vec![String::new()];
            v.extend(list.iter().take(1).map(|s| s.to_string()));
            v
        }
        _ => vec![String::new(), "1".into(), inside.to_string()],
    }
}

/// `/<name> <arg>` typed in the command line, then Enter; with an argument, once more with a
/// tab open on `tab`. A `LocalOnly` rule's notice is expected.
fn slash_line(sweep: &Sweep, name: &str, arg: &str, tab: &Path) -> Vec<String> {
    let mut wrong = Vec::new();
    let line = format!("/{name} {arg}").trim_end().to_string();
    let rule = place_table::slash(name, arg);
    let expect = move |app: &App| refusal(app, rule);
    let with_tab = !arg.is_empty();
    for tabbed in [false, true] {
        if tabbed && !with_tab {
            continue;
        }
        let what = if tabbed {
            format!("{line} (tab {})", tab.display())
        } else {
            line.clone()
        };
        wrong.extend(sweep.step(&what, Some(&expect), &|app| {
            if tabbed {
                open_tab(app, tab);
            }
            app.run_command("app.palette", CmdArgs::None);
            typ(app, &line);
            key(app, KeyCode::Enter);
        }));
    }
    wrong
}

/// With LOCAL active, `rule`'s refusal on the screen is wrong: LOCAL runs every command.
fn not_refused(app: &App, rule: Where, what: &str) -> Option<String> {
    let text = refusal(app, rule)?;
    (notices(app).contains(&text)).then(|| format!("{what}: refused with LOCAL active: {text:?}"))
}

/// The active place of a mixed window's step and the folder it holds as the window names it
/// (the first SSH place's is the decoy's path, LOCAL's is [`MixedRoots::local`]).
fn mixed_root(sweep: &Sweep, active: Active) -> (PathBuf, &'static str) {
    match active {
        Active::Ssh => (sweep.m.decoy.clone(), "SSH"),
        Active::Local => (sweep.mixed.as_ref().unwrap().local.clone(), "LOCAL"),
    }
}

/// `active`'s place id in the mixed window `app`.
fn mixed_place(app: &App, active: Active) -> PlaceId {
    match active {
        Active::Ssh => place_of(app, TARGET),
        Active::Local => PlaceId::LOCAL,
    }
}

/// S13a, plan ssh-ws §6: every registered command in mixed windows ([`Sweep::mixed_window`]),
/// once with the first SSH place active and once with LOCAL active, three runs each: without
/// an argument, with a path inside that place's folder, and without an argument with a tab
/// open on that place's `a.txt` and the explorer's cursor on that place's `src` row. A
/// `LocalOnly` command shows its notice with the SSH place active; with LOCAL active nothing
/// is refused.
fn sweep_commands_mixed(sweep: &Sweep) -> Vec<String> {
    sweep.reseed.set(true);
    let mut wrong = Vec::new();
    let refused = RefCell::new(Vec::new());
    for spec in registry::all_commands() {
        let id = spec.name;
        let rule = place_table::command(id);
        let expect = move |app: &App| refusal(app, rule);
        for active in [Active::Ssh, Active::Local] {
            let (root, name) = mixed_root(sweep, active);
            let expect: Option<&NoticeRule> =
                (active == Active::Ssh).then_some(&expect as &NoticeRule);
            let make = || sweep.mixed_window(active);
            let check = |app: &App, what: &str| {
                if active == Active::Local {
                    refused.borrow_mut().extend(not_refused(app, rule, what));
                }
            };
            let step = |what: &str, act: &dyn Fn(&mut App)| {
                if matches!(rule, Where::Local) {
                    sweep.panel_step(what, expect, &make, act)
                } else {
                    sweep.step_in(what, expect, &make, act)
                }
            };
            for args in [CmdArgs::None, CmdArgs::Path(root.join("a.txt"))] {
                let what = format!("{id} {args:?} [{name} active]");
                wrong.extend(step(&what, &|app| {
                    app.run_command(id, args.clone());
                    check(app, &what);
                }));
            }
            let what = format!("{id} [{name} active] (its tab a.txt, cursor on its src)");
            wrong.extend(step(&what, &|app| {
                let place = mixed_place(app, active);
                open_on(app, place, &root.join("a.txt"));
                select_at(app, place, &root.join("src"));
                app.run_command(id, CmdArgs::None);
                check(app, &what);
            }));
        }
    }
    wrong.extend(refused.into_inner());
    wrong
}

/// S13a: every slash command typed in the command line of mixed windows with representative
/// arguments ([`slash_args`]), with the first SSH place and with LOCAL active.
fn sweep_slash_mixed(sweep: &Sweep) -> Vec<String> {
    sweep.reseed.set(true);
    let mut wrong = Vec::new();
    for active in [Active::Ssh, Active::Local] {
        let inside = mixed_root(sweep, active).0.join("a.txt");
        let inside = inside.display().to_string();
        for c in SLASH_COMMANDS {
            for arg in slash_args(&c.arg, &inside) {
                wrong.extend(slash_line_mixed(sweep, c.name, &arg, active));
            }
        }
    }
    wrong
}

/// `/<name> <arg>` typed in the command line of a mixed window with `active` the active place,
/// then Enter; with an argument, once more with a tab open on that place's `a.txt`. With the
/// SSH place active a `LocalOnly` rule's notice is expected; with LOCAL active none is refused.
fn slash_line_mixed(sweep: &Sweep, name: &str, arg: &str, active: Active) -> Vec<String> {
    let (root, place_name) = mixed_root(sweep, active);
    let line = format!("/{name} {arg}").trim_end().to_string();
    let rule = place_table::slash(name, arg);
    let expect = move |app: &App| refusal(app, rule);
    let expect: Option<&NoticeRule> = (active == Active::Ssh).then_some(&expect as &NoticeRule);
    let refused = RefCell::new(Vec::new());
    let mut wrong = Vec::new();
    for tabbed in [false, true] {
        if tabbed && arg.is_empty() {
            continue;
        }
        let what = if tabbed {
            format!("{line} [{place_name} active] (its tab a.txt)")
        } else {
            format!("{line} [{place_name} active]")
        };
        let make = || sweep.mixed_window(active);
        wrong.extend(sweep.step_in(&what, expect, &make, &|app| {
            if tabbed {
                let place = mixed_place(app, active);
                open_on(app, place, &root.join("a.txt"));
            }
            app.run_command("app.palette", CmdArgs::None);
            typ(app, &line);
            key(app, KeyCode::Enter);
            if active == Active::Local {
                refused.borrow_mut().extend(not_refused(app, rule, &what));
            }
        }));
    }
    wrong.extend(refused.into_inner());
    wrong
}

/// Programs started since spy line `from` and the children not in `pids`, as `(folder,
/// program and arguments)` with the folder as the spy and `/proc` report it (links resolved).
fn started_since(m: &Machine, from: usize, pids: &HashSet<String>) -> Vec<(PathBuf, String)> {
    let mut out: Vec<(PathBuf, String)> = m.spawned().into_iter().skip(from).collect();
    for (pid, argv) in children() {
        if !argv.is_empty() && !pids.contains(&pid) {
            out.push((cwd_of(&pid), argv));
        }
    }
    out
}

/// Login shells of the test's servers write their pid to the returned log once their startup
/// files have run: `~/.profile` is read last at login (after `/etc/profile` and its `profile.d`
/// scripts). Builtins only, as `PATH` is the spy folder; no spy line. Plain layout only: in the
/// Home layout the home is the decoy, which must not change.
fn mark_shells_ready(m: &Machine) -> PathBuf {
    assert!(
        m.layout == Layout::Plain,
        "a spawn case runs in the Plain layout"
    );
    let base = m.spy_log.parent().expect("the spy log's folder");
    let log = base.join("shells-ready.log");
    std::fs::write(
        base.join("home/.profile"),
        format!("printf '%s\\n' \"$$\" >> '{}'\n", log.display()),
    )
    .unwrap();
    log
}

/// Waits up to [`ANSWER`] until each of the SSH place `roots` (resolved) has a server login
/// shell of this window running in it, and every server login shell still up has finished its
/// startup files ([`mark_shells_ready`]): what they start meanwhile (a profile script's
/// `locale`, in their own place's folder) is the window's, never taken for what the step
/// starts. A shell of this window is a child not in `before` (the children just before the
/// window was made): an earlier window's server shells are not swept ([`Sweep::keep_left`]
/// keeps only off-server pids) and may still be up and ready, so they never stand in for a
/// place's own. A place whose shell does not get there fails the step.
fn wait_shells_ready(
    app: &mut App,
    m: &Machine,
    log: &Path,
    before: &HashSet<String>,
    roots: &[&PathBuf],
    what: &str,
) {
    let shells = || -> Vec<(String, PathBuf)> {
        (children().into_iter())
            .filter(|(pid, argv)| argv.starts_with('-') && !exited(pid))
            .map(|(pid, _)| {
                let cwd = cwd_of(&pid);
                (pid, cwd)
            })
            .filter(|(_, cwd)| m.on_server(cwd))
            .collect()
    };
    let places = app.places.all().len();
    let ready = || std::fs::read_to_string(log).unwrap_or_default();
    let done = settle(app, ANSWER, |_| {
        let (up, r) = (shells(), ready());
        let is_ready = |p: &str| r.lines().any(|l| l == p);
        up.len() >= places
            && roots.iter().all(|root| {
                up.iter()
                    .any(|(p, cwd)| !before.contains(p) && cwd == *root && is_ready(p))
            })
            && up.iter().all(|(p, _)| is_ready(p))
    });
    assert!(
        done,
        "{what}: the window's server shells finished starting in {roots:?}: shells {:?} \
         (before {before:?}), ready {:?}",
        shells(),
        ready()
    );
}

/// A step of a mixed window whose `setup` makes a place active (it returns that place) and
/// whose `start` then starts a panel terminal: whatever place is active, the program runs in
/// LOCAL's folder on this disk (A12: the panel holds local terminals only), and nothing new
/// runs in a folder of an SSH place or in the decoy (SEC-S6, SEC-S2-25).
fn spawn_case(
    sweep: &Sweep,
    what: &str,
    setup: &dyn Fn(&mut App) -> PlaceId,
    start: &dyn Fn(&mut App),
) -> Vec<String> {
    let m = sweep.m;
    let x = sweep.mixed.as_ref().expect("a mixed sweep");
    let real = |p: PathBuf| p.canonicalize().unwrap_or(p);
    let first = real(m.served(&m.decoy));
    let second = real(x.other.clone());
    // The children just before the window is made: a server shell among them is an earlier
    // window's, never this window's place shell.
    let before: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    let make = || {
        *before.borrow_mut() = children().into_iter().map(|(pid, _)| pid).collect();
        sweep.mixed_window_any()
    };
    let ready = mark_shells_ready(m);
    sweep.step_in(what, None, &make, &|app| {
        let place = setup(app);
        assert_eq!(app.active_place(), place, "{what}: the active place");
        let want = x.local_real.clone();
        let folders = [&x.local_real, &first, &second, &m.real];
        let others: Vec<&PathBuf> = folders.into_iter().filter(|f| **f != want).collect();
        wait_shells_ready(app, m, &ready, &before.borrow(), &[&first, &second], what);
        let from = m.spawned().len();
        let pids: HashSet<String> = children().into_iter().map(|(pid, _)| pid).collect();
        start(app);
        let came = settle(app, ANSWER, |_| {
            started_since(m, from, &pids)
                .iter()
                .any(|(cwd, _)| *cwd == want)
        });
        let got = started_since(m, from, &pids);
        assert!(
            came,
            "{what}: a program started in {}: {got:?} / {:?}",
            want.display(),
            notices(app)
        );
        let crossed: Vec<_> = (got.iter())
            .filter(|(cwd, _)| others.iter().any(|o| cwd.starts_with(o)))
            .collect();
        assert!(
            crossed.is_empty(),
            "{what}: started in another place's folder: {crossed:?}"
        );
    })
}

/// AC-R17, SEC-R8: every registered command runs in the remote window holding the server
/// folder; nothing local is read, written or started but the one local panel shell a `Local`
/// command may start in the home folder (A12, [`Sweep::panel_step`]), and a `LocalOnly`
/// command shows its notice.
#[test]
fn remote_guard_sweep_every_registered_command() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let root = host.root.clone();
    let mut wrong = sweep_commands(
        &sweep,
        &root.join("a.txt"),
        &root.join("a.txt"),
        &root.join("src"),
    );
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// AC-R17, SEC-R8: every slash command typed in the command line of the remote window.
#[test]
fn remote_guard_sweep_every_slash_command() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let inside = host.root.join("a.txt").display().to_string();
    let mut wrong = sweep_slash(&sweep, &inside, &host.root.join("a.txt"));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// AC-R17: every explorer action, as a user runs it (cursor on a row, the command or key, the
/// dialog answered), acts on the server's folder: the server's copy holds every change and
/// the decoy none.
#[test]
fn remote_guard_explorer_actions_reach_the_server_only() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let root = host.root.clone();
    let served = m.served(&root);
    let wait_server = |what: &str, done: &dyn Fn() -> bool| {
        let until = Instant::now() + ANSWER;
        while !done() {
            assert!(Instant::now() < until, "the server's folder: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut wrong = Vec::new();
    let r = &root;
    let s = &served;

    wrong.extend(sweep.step("explorer: Enter on a file row", None, &|app| {
        select(app, &r.join("a.txt"));
        key(app, KeyCode::Enter);
        let p = r.join("a.txt");
        assert!(settle(app, ANSWER, |a| a
            .active_doc()
            .is_some_and(|d| d.path.as_deref() == Some(p.as_path()))));
        let text = app.active_doc().unwrap().buffer.text().to_string();
        assert_eq!(text, "server a\n", "the server's bytes");
    }));
    wrong.extend(sweep.step("explorer: Enter on a folder row", None, &|app| {
        expand(app, &r.join("src"));
        assert!(
            app.explorer
                .rows
                .iter()
                .any(|row| row.path == r.join("src/main.rs"))
        );
    }));
    wrong.extend(sweep.step("explorer: new file", None, &|app| {
        select(app, r);
        app.run_command("explorer.new_file", CmdArgs::None);
        typ(app, "made.txt");
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| s.join("made.txt").is_file());
        wait_server("made.txt created", &|| s.join("made.txt").is_file());
    }));
    wrong.extend(sweep.step("explorer: new folder", None, &|app| {
        select(app, r);
        app.run_command("explorer.new_folder", CmdArgs::None);
        typ(app, "madedir");
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| s.join("madedir").is_dir());
        wait_server("madedir created", &|| s.join("madedir").is_dir());
    }));
    wrong.extend(sweep.step("explorer: new (menu entry)", None, &|app| {
        select(app, r);
        app.run_command("explorer.new", CmdArgs::None);
        // File or Folder: File is the first button.
        key(app, KeyCode::Enter);
        typ(app, "menu.txt");
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| s.join("menu.txt").exists());
        wait_server("menu.txt created", &|| s.join("menu.txt").exists());
    }));
    wrong.extend(sweep.step("explorer: rename", None, &|app| {
        select(app, &r.join("made.txt"));
        app.run_command("explorer.rename", CmdArgs::None);
        for _ in 0..40 {
            key(app, KeyCode::Backspace);
        }
        typ(app, "renamed.txt");
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| s.join("renamed.txt").is_file());
        wait_server("made.txt renamed", &|| {
            s.join("renamed.txt").is_file() && !s.join("made.txt").exists()
        });
    }));
    wrong.extend(sweep.step("explorer: copy and paste", None, &|app| {
        select(app, &r.join("renamed.txt"));
        app.run_command("explorer.copy", CmdArgs::None);
        select(app, &r.join("madedir"));
        app.run_command("explorer.paste", CmdArgs::None);
        settle(app, ANSWER, |_| s.join("madedir/renamed.txt").is_file());
        wait_server("renamed.txt copied", &|| {
            s.join("madedir/renamed.txt").is_file()
        });
    }));
    wrong.extend(sweep.step("explorer: cut and paste", None, &|app| {
        select(app, &r.join("renamed.txt"));
        app.run_command("explorer.cut", CmdArgs::None);
        select(app, &r.join("src"));
        app.run_command("explorer.paste", CmdArgs::None);
        settle(app, ANSWER, |_| s.join("src/renamed.txt").is_file());
        wait_server("renamed.txt moved", &|| {
            s.join("src/renamed.txt").is_file() && !s.join("renamed.txt").exists()
        });
    }));
    wrong.extend(sweep.step("explorer: move", None, &|app| {
        select(app, &r.join("menu.txt"));
        app.run_command("explorer.move", CmdArgs::None);
        for _ in 0..200 {
            key(app, KeyCode::Backspace);
        }
        typ(app, &r.join("madedir").display().to_string());
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| s.join("madedir/menu.txt").exists());
        wait_server("menu.txt moved", &|| s.join("madedir/menu.txt").exists());
    }));
    wrong.extend(sweep.step("explorer: delete", None, &|app| {
        select(app, &r.join("madedir"));
        app.run_command("explorer.delete", CmdArgs::None);
        // Cancel is selected: Delete permanently is one to the left.
        key(app, KeyCode::Left);
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| !s.join("madedir").exists());
        wait_server("madedir deleted", &|| !s.join("madedir").exists());
    }));
    wrong.extend(sweep.step("explorer: search in folder", None, &|app| {
        select(app, &r.join("src"));
        app.run_command("explorer.search_folder", CmdArgs::None);
        typ(app, "server");
        key(app, KeyCode::Enter);
        assert!(
            settle(app, ANSWER, |a| a.search.total > 0),
            "the server's hit: {:?}",
            notices(app)
        );
    }));
    wrong.extend(sweep.step("explorer: replace in folder", None, &|app| {
        select(app, &r.join("src"));
        app.run_command("explorer.replace_folder", CmdArgs::None);
        let text = place::not_available(app.lang(), "Replace in folder");
        assert!(notices(app).contains(&text), "{:?}", notices(app));
    }));
    wrong.extend(
        sweep.step("explorer: hidden, ignored, reveal", None, &|app| {
            app.run_command("explorer.toggle_hidden", CmdArgs::None);
            app.run_command("explorer.toggle_ignored", CmdArgs::None);
            expand(app, &r.join("src"));
            open_tab(app, &r.join("src/main.rs"));
            app.run_command("explorer.reveal", CmdArgs::None);
            app.run_command("explorer.toggle_hidden", CmdArgs::None);
            app.run_command("explorer.toggle_ignored", CmdArgs::None);
        }),
    );
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(
        std::fs::read_to_string(served.join("src/renamed.txt")).unwrap(),
        ""
    );
    assert!(!served.join("madedir").exists());
    assert_eq!(
        std::fs::read_to_string(m.decoy.join("a.txt")).unwrap(),
        format!("local a {LOCAL_MARK}\n")
    );
}

/// AC-R17, SEC-R8: a save and a save as write the server's copy; the place's own terminal and
/// `/run` start a server shell in the server folder. A new panel terminal is a local shell in
/// the home folder (A12: the panel holds local terminals only), never on the server or in the
/// server folder's local path; nothing else starts on this machine.
#[test]
fn remote_guard_save_and_terminal_start_reach_the_server() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let root = host.root.clone();
    let served = m.served(&root);
    let (r, s, mm) = (&root, &served, &m);
    let mut wrong = Vec::new();

    wrong.extend(sweep.step("save", None, &|app| {
        open_tab(app, &r.join("a.txt"));
        let doc = app.active_doc_mut().unwrap();
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("saved\n");
        app.run_command("file.save", CmdArgs::None);
        assert!(
            settle(app, ANSWER, |_| std::fs::read_to_string(s.join("a.txt"))
                .is_ok_and(|t| t == "server a\nsaved\n")),
            "the server's copy saved: {:?}",
            notices(app)
        );
    }));
    wrong.extend(sweep.step("save as", None, &|app| {
        open_tab(app, &r.join("src/main.rs"));
        app.run_command("file.save_as", CmdArgs::Path(r.join("as.rs")));
        assert!(
            settle(app, ANSWER, |_| s.join("as.rs").is_file()),
            "the server's copy written: {:?}",
            notices(app)
        );
    }));
    wrong.extend(sweep.step("/save-as onto a folder", None, &|app| {
        open_tab(app, &r.join("a.txt"));
        app.run_command("app.palette", CmdArgs::None);
        typ(app, "/save-as src");
        key(app, KeyCode::Enter);
        settle(app, Duration::from_millis(500), |_| false);
        assert!(!s.join("src").is_file(), "the server's folder stays");
    }));
    // `name` empty: any program (the server's test shell is a plain `/bin/sh`).
    let started = |what: &str, name: &str, app: &mut App| {
        let n = name.to_string();
        let ok = settle(app, ANSWER, |_| {
            mm.server_spawns()
                .iter()
                .any(|(cwd, cmd)| cwd == s && (n.is_empty() || program_name(cmd) == n))
        });
        assert!(
            ok,
            "{what}: {name} started on the server in its folder: {:?} / {:?}",
            mm.spawned(),
            notices(app)
        );
    };
    let home = sweep.panel_folder();
    let hm = &home;
    let window = || sweep.window();
    wrong.extend(sweep.panel_step("terminal start", None, &window, &|app| {
        started("the place's terminal", "", app);
        assert!(
            app.terminal.tabs.iter().any(|t| t.is_remote()),
            "the place's server PTY: {:?}",
            notices(app)
        );
        let before = app.terminal.tabs.len();
        let from = mm.spawned().len();
        app.run_command("terminal.new", CmdArgs::None);
        let came = settle(app, ANSWER, |_| {
            mm.spawned().iter().skip(from).any(|(cwd, _)| cwd == hm)
        });
        assert!(
            came,
            "a local shell started in {}: {:?} / {:?}",
            hm.display(),
            mm.spawned().get(from..),
            notices(app)
        );
        assert_eq!(
            app.terminal.tabs.len(),
            before + 1,
            "one terminal tab added"
        );
        assert!(
            !app.terminal.tabs[before].is_remote(),
            "the new panel terminal is a local PTY (A12)"
        );
        assert!(
            app.terminal.tabs[..before].iter().all(|t| t.is_remote()),
            "the place's server PTY stays the server's"
        );
    }));
    wrong.extend(sweep.panel_step("terminal toggle", None, &window, &|app| {
        // The window's own connect tab holds the server PTY; toggle only shows or hides the
        // panel (A12): no tab is added and the panel is shown or hidden.
        started("the place's terminal", "", app);
        let tabs = app.terminal.tabs.len();
        let shown = app.terminal.visible;
        app.run_command("terminal.toggle", CmdArgs::None);
        settle(app, Duration::from_millis(300), |_| false);
        assert_eq!(
            app.terminal.tabs.len(),
            tabs,
            "terminal.toggle added a tab (A12: it only shows or hides the panel)"
        );
        assert_ne!(
            app.terminal.visible, shown,
            "terminal.toggle left the panel as it was (A12: it shows or hides the panel)"
        );
    }));
    wrong.extend(sweep.step("/run", None, &|app| {
        app.run_command("app.palette", CmdArgs::None);
        typ(app, "/run echo hi");
        key(app, KeyCode::Enter);
        started("/run", "", app);
        assert!(
            !app.terminal.tabs.is_empty() && app.terminal.tabs.iter().all(|t| t.is_remote()),
            "/run in a server PTY: {:?}",
            notices(app)
        );
    }));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(
        std::fs::read_to_string(m.decoy.join("a.txt")).unwrap(),
        format!("local a {LOCAL_MARK}\n")
    );
}

/// AC-R17 variant: the server folder is the local `HOME`, so its `.config/vr-ide` and
/// `.local/state/vr-ide` paths are vr-ide's own folders, where it writes its own state. Every
/// command and slash command runs; the server's `notes.txt` in those folders is edited, saved
/// and saved as through the window; the local files of the same paths stay as they were. A
/// `Local` command's panel shell starts in the home folder here too (A12), which in this
/// layout is the server folder's path ([`Sweep::panel_folder`]).
/// Creating and deleting a file there from a section row is
/// [`remote_guard_home_overlap_explorer_commands`].
#[test]
fn remote_guard_home_overlap_sweep() {
    let _g = serial();
    let m = Machine::new(Layout::Home);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let root = host.root.clone();
    let config = root.join(".config/vr-ide");
    let notes = config.join("notes.txt");
    let s_config = m.served(&config);
    let (n, sc) = (&notes, &s_config);
    let mut wrong = Vec::new();
    wrong.extend(
        sweep.step("home: save a server file in .config/vr-ide", None, &|app| {
            open_tab(app, n);
            assert_eq!(
                app.active_doc().unwrap().buffer.text().to_string(),
                "server notes\n"
            );
            let doc = app.active_doc_mut().unwrap();
            motion::doc_end(&mut doc.buffer, false);
            doc.buffer.insert_text("saved\n");
            app.run_command("file.save", CmdArgs::None);
            assert!(settle(app, ANSWER, |_| std::fs::read_to_string(
                sc.join("notes.txt")
            )
            .is_ok_and(|t| t == "server notes\nsaved\n")));
        }),
    );
    wrong.extend(
        sweep.step("home: save as into .local/state/vr-ide", None, &|app| {
            open_tab(app, n);
            let to = root.join(".local/state/vr-ide/copied.txt");
            app.run_command("file.save_as", CmdArgs::Path(to.clone()));
            let st = m.served(&to);
            assert!(settle(app, ANSWER, |_| st.is_file()));
        }),
    );
    wrong.extend(sweep_commands(&sweep, n, n, &root.join("src")));
    wrong.extend(sweep_slash(&sweep, &n.display().to_string(), n));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let local = m.decoy.join(".config/vr-ide");
    assert_eq!(
        std::fs::read_to_string(local.join("notes.txt")).unwrap(),
        format!("local notes {LOCAL_MARK}\n")
    );
    assert!(!m.decoy.join(".local/state/vr-ide/copied.txt").exists());
}

/// The explorer half of the home-overlap case: from a section row, a new file is made in the
/// server's `.config/vr-ide` and the server's `notes.txt` there is deleted; the local files of
/// the same paths stay as they were.
#[test]
fn remote_guard_home_overlap_explorer_commands() {
    let _g = serial();
    let m = Machine::new(Layout::Home);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let root = host.root.clone();
    let config = root.join(".config/vr-ide");
    let notes = config.join("notes.txt");
    let s_config = m.served(&config);
    let (n, c, sc) = (&notes, &config, &s_config);
    let mut wrong = Vec::new();
    wrong.extend(
        sweep.step("home: new file in .config/vr-ide", None, &|app| {
            show_hidden(app);
            expand(app, &root.join(".config"));
            expand(app, c);
            select(app, c);
            app.run_command("explorer.new_file", CmdArgs::None);
            typ(app, "probe.txt");
            key(app, KeyCode::Enter);
            assert!(settle(app, ANSWER, |_| sc.join("probe.txt").is_file()));
        }),
    );
    wrong.extend(sweep.step("home: delete the server's notes", None, &|app| {
        show_hidden(app);
        expand(app, &root.join(".config"));
        expand(app, c);
        select(app, n);
        app.run_command("explorer.delete", CmdArgs::None);
        key(app, KeyCode::Left);
        key(app, KeyCode::Enter);
        assert!(settle(app, ANSWER, |_| !sc.join("notes.txt").exists()));
    }));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let local = m.decoy.join(".config/vr-ide");
    assert_eq!(
        std::fs::read_to_string(local.join("notes.txt")).unwrap(),
        format!("local notes {LOCAL_MARK}\n")
    );
    assert!(!local.join("probe.txt").exists());
}

/// AC-R20, SEC-R9, SEC-S5: a `--session` window that holds an SSH place with the server folder,
/// a tab, an expanded folder and a server terminal saves session.toml with `roots`, tabs,
/// expanded folders and terminal folders empty and the server folder nowhere in it. The recent
/// files hold nothing of it. Started again, the session opens no folder, no SSH place and
/// nothing local, and connects nothing.
#[test]
fn remote_guard_session_keeps_the_server_folder_out_of_roots() {
    session_case();
}

fn session_case() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let root = host.root.clone();
    let state = vr_config::state_dir();
    let file = state.join(vr_ide::session::SESSION_FILE);
    let r = &root;
    let local_window = || {
        let started = vr_ide::session::start(&state);
        let (mut app, _) = App::load_workspace(started.workspace, Box::new(MemoryClipboard::new()));
        vr_ide::session::restore(&mut app, started.restore);
        app
    };
    let mut wrong = sweep.step_in(
        "session: a remote window saved",
        None,
        &|| host.attach(local_window()),
        &|app| {
            open_tab(app, &r.join("a.txt"));
            expand(app, &r.join("src"));
            // The window's server terminal is the place's own tab (the connect flow's);
            // `terminal.new` adds a local panel terminal (A12), not a server one.
            let server_tab = |a: &App| a.terminal.tabs.iter().any(|t| t.is_remote());
            assert!(
                settle(app, ANSWER, server_tab),
                "the place's server terminal: {:?}",
                notices(app)
            );
            vr_ide::session::save_on_quit(app);
            let text = std::fs::read_to_string(&file).expect("session.toml written");
            let saved: vr_ide::session::Session = toml::from_str(&text).unwrap();
            assert!(saved.roots.is_empty(), "no local root: {text}");
            assert!(saved.tabs.is_empty() && saved.expanded.is_empty(), "{text}");
            assert!(saved.terminal.folders.is_empty(), "{text}");
            assert!(
                !text.contains(r.to_str().unwrap()),
                "the server folder is not saved: {text}"
            );
            assert!(
                !text.contains("[[ssh]]") && !text.contains("[remote]"),
                "{text}"
            );
            // The other stores AC-R20 names (review R35 F6): the recent files, in memory and
            // on disk, and the recent workspaces hold nothing of the server.
            assert!(app.recent.is_empty(), "recent files: {:?}", app.recent);
            for store in [vr_config::RECENT_FILES_FILE, vr_config::RECENT_FILE] {
                let text = std::fs::read_to_string(state.join(store)).unwrap_or_default();
                assert!(
                    !text.contains(r.to_str().unwrap()),
                    "{store} names the server folder: {text}"
                );
            }
        },
    );
    wrong.extend(
        sweep.step_in("session: started again", None, &local_window, &|app| {
            assert!(!ssh_active(app), "no automatic connection (D36 Q3)");
            assert!(app.workspace.is_empty(), "no root from a remote session");
            assert!(app.docs.is_empty(), "the decoy file is not opened");
            assert!(app.places.all().is_empty(), "no SSH place restored");
            assert!(app.terminal.tabs.is_empty(), "nothing spawned");
        }),
    );
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// AC-R17: the file operations of the active SSH place's file system go to the server's copy:
/// open shows the server's bytes, save, create, rename, copy and delete change the server's
/// folder, the decoy stays as it was.
#[test]
fn remote_guard_file_operations_reach_the_server_only() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let root = host.root.clone();
    let mut wrong = sweep.step("file operations", None, &|app| {
        let place = app.active_place();
        assert!(!place.is_local(), "the SSH place is active");
        let fs = app.places.fs(place).expect("the SSH place's file system");
        let at = |p: &str| At::new(place, root.join(p));
        let top = At::new(place, root.clone());
        let mut doc: Document = fs.open_doc(&at("a.txt"), 1 << 20, false).expect("open");
        assert_eq!(doc.buffer.text().to_string(), "server a\n");
        motion::doc_end(&mut doc.buffer, false);
        doc.buffer.insert_text("saved\n");
        fs.save_doc(&mut doc, PlaceSave::Checked(&at("a.txt")))
            .expect("save");
        fs.create_file(&at("new.txt")).expect("create");
        fs.create_dir(&at("made")).expect("mkdir");
        fs.rename(&at("new.txt"), &at("made/moved.txt"))
            .expect("rename");
        fs.copy(&at("src/main.rs"), &at("copy.rs")).expect("copy");
        let gone = fs.delete(&[at("copy.rs")]);
        assert!(gone.iter().all(|(_, r)| r.is_ok()), "{gone:?}");
        let names: Vec<OsString> = fs
            .children(&top, &top, true, true)
            .expect("list")
            .into_iter()
            .filter_map(|n| n.at.file_name().map(OsString::from))
            .collect();
        assert!(names.contains(&OsString::from("made")), "{names:?}");
        assert!(!names.contains(&OsString::from("link")), "{names:?}");
    });
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let served = m.served(&root);
    assert_eq!(
        std::fs::read_to_string(served.join("a.txt")).unwrap(),
        "server a\nsaved\n"
    );
    assert!(served.join("made/moved.txt").is_file());
    assert!(!served.join("copy.rs").exists());
    assert_eq!(
        std::fs::read_to_string(m.decoy.join("a.txt")).unwrap(),
        format!("local a {LOCAL_MARK}\n")
    );
}

// ---- the mixed window -----------------------------------------------------------------------

/// S13a, SEC-S1, plan ssh-ws §6: every registered command and slash command in a window holding
/// LOCAL and two SSH places, with the first SSH place active and with LOCAL active, the
/// mismatch trap armed. The decoy, both servers' copies of LOCAL's folder and the second SSH
/// place's folder stay as they were, and so does the folder of the place that is not active
/// (LOCAL's with the SSH place active, the first server's copy with LOCAL active,
/// [`StepGuard`]); no local program names the SSH folder, and with the SSH place active none
/// runs but ssh and LOCAL's own git; no other place's bytes show; a `LocalOnly` command
/// shows its notice with the SSH place active and LOCAL refuses nothing.
#[test]
fn remote_guard_mixed_window_sweep() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::mixed(&m, &host, true);
    let mut wrong = sweep_commands_mixed(&sweep);
    wrong.extend(sweep_slash_mixed(&sweep));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What each place's `a.txt` gets in [`remote_guard_save_all_with_focus_on_other_place`]: the
/// first SSH place's, the second's, LOCAL's.
const SAVED: [&str; 3] = ["saved on A\n", "saved on B\n", "saved on LOCAL\n"];

/// SEC-S1 (review S0 B2): Save all (the quit question's first answer) with three dirty tabs,
/// one per place, while focus names another place than the active tab's: each tab is written
/// to its own place only (LOCAL's file on this disk, each server's file on that server); the
/// decoy and the servers' copies of LOCAL's folder stay as they were.
#[test]
fn remote_guard_save_all_with_focus_on_other_place() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    // The second SSH place's file is saved on purpose here.
    let sweep = Sweep::mixed(&m, &host, false);
    sweep.reseed.set(true);
    let x = sweep.mixed.as_ref().unwrap();
    let decoy = m.decoy.clone();
    let files = [
        (m.served(&decoy).join("a.txt"), FIRST_FILES[0].1.to_string()),
        (x.other.join("a.txt"), format!("server b a {OTHER_MARK}\n")),
        (x.local.join("a.txt"), LOCAL_FILES[0].1.to_string()),
    ];
    let roots = [decoy.clone(), decoy.clone(), x.local.clone()];
    let make = || {
        // The second server's file as each step starts (an earlier step saved it).
        std::fs::write(&files[1].0, &files[1].1).unwrap();
        sweep.mixed_window_any()
    };
    // Opens and edits the three tabs, lets `focus` pick the active tab and focus (given the
    // first SSH place's, the second's and LOCAL's id and tab index), then answers Save all.
    let save_all = |what: &str, focus: &FocusPick<'_>| {
        sweep.step_in(what, None, &make, &|app| {
            let ids = [
                place_of(app, TARGET),
                place_of(app, OTHER_TARGET),
                PlaceId::LOCAL,
            ];
            for (id, root) in ids.iter().zip(&roots) {
                open_on(app, *id, &root.join("a.txt"));
            }
            let tabs = [0, 1, 2].map(|k| doc_of(app, ids[k], &roots[k].join("a.txt")).unwrap());
            for (tab, text) in tabs.iter().zip(SAVED) {
                append_to(app, *tab, text);
            }
            focus(app, ids, tabs);
            vr_ide::commands::app::answer_quit(app, 0);
            let want: Vec<String> = (0..3)
                .map(|k| format!("{}{}", files[k].1, SAVED[k]))
                .collect();
            let on_disk = || {
                (files.iter())
                    .map(|(p, _)| std::fs::read_to_string(p).unwrap_or_default())
                    .collect::<Vec<_>>()
            };
            let saved = settle(app, ANSWER, |_| on_disk() == want);
            assert!(
                saved,
                "{what}: each tab saved on its own place: {:?} / {:?}",
                on_disk(),
                notices(app)
            );
            assert!(
                app.docs.iter().all(|d| !d.is_modified()),
                "{what}: nothing left unsaved: {:?}",
                notices(app)
            );
        })
    };
    let mut wrong = Vec::new();
    let d = &decoy;
    let l = &x.local;
    wrong.extend(save_all(
        "Save all, the first SSH place's tab active, the cursor on the second's src",
        &|app, ids, tabs| {
            app.set_active(tabs[0]);
            select_at(app, ids[1], &d.join("src"));
        },
    ));
    wrong.extend(save_all(
        "Save all, the second SSH place's tab active, the cursor on LOCAL's src",
        &|app, ids, tabs| {
            app.set_active(tabs[1]);
            select_at(app, ids[2], &l.join("src"));
        },
    ));
    wrong.extend(save_all(
        "Save all, LOCAL's tab active, the first SSH place's server tab focused",
        &|app, ids, tabs| {
            app.set_active(tabs[2]);
            let tab = (app.terminal.tabs.iter()).position(|t| app.tab_place(t) == ids[0]);
            app.terminal.active = tab.expect("the first SSH place's server tab");
            app.focus = vr_ide::app::Focus::Terminal;
            assert_eq!(
                app.active_place(),
                ids[0],
                "the server tab names the active place"
            );
        },
    ));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// SEC-S6, A12: a new panel terminal (the '+') in a mixed window is a LOCAL shell in LOCAL's
/// folder on this disk whatever place is active or open; never on a server, in an SSH place's
/// folder or in the decoy.
#[test]
fn remote_guard_spawn_cwd_per_place() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::mixed(&m, &host, true);
    let x = sweep.mixed.as_ref().unwrap();
    let (d, l) = (&m.decoy, &x.local);
    let new_terminal = |app: &mut App| {
        app.run_command("terminal.new", CmdArgs::None);
    };
    let editor = vr_ide::app::Focus::Editor;
    let mut wrong = Vec::new();
    wrong.extend(spawn_case(
        &sweep,
        "terminal.new [SSH active]",
        &|app| place_of(app, TARGET),
        &new_terminal,
    ));
    wrong.extend(spawn_case(
        &sweep,
        "terminal.new [LOCAL active]",
        &|app| {
            app.places.last = PlaceId::LOCAL;
            PlaceId::LOCAL
        },
        &new_terminal,
    ));
    wrong.extend(spawn_case(
        &sweep,
        "terminal.new (the first SSH place's tab open, the cursor on the second's src)",
        &|app| {
            let (a, b) = (place_of(app, TARGET), place_of(app, OTHER_TARGET));
            open_on(app, a, &d.join("a.txt"));
            select_at(app, b, &d.join("src"));
            b
        },
        &new_terminal,
    ));
    wrong.extend(spawn_case(
        &sweep,
        "terminal.new (the second SSH place's tab open, the cursor on LOCAL's src)",
        &|app| {
            let b = place_of(app, OTHER_TARGET);
            open_on(app, b, &d.join("a.txt"));
            select_at(app, PlaceId::LOCAL, &l.join("src"));
            PlaceId::LOCAL
        },
        &new_terminal,
    ));
    wrong.extend(spawn_case(
        &sweep,
        "terminal.new (the second SSH place's tab active)",
        &|app| {
            let b = place_of(app, OTHER_TARGET);
            open_on(app, b, &d.join("a.txt"));
            app.focus = editor;
            b
        },
        &new_terminal,
    ));
    wrong.extend(spawn_case(
        &sweep,
        "terminal.new (LOCAL's tab active, the first SSH place last used)",
        &|app| {
            open_on(app, PlaceId::LOCAL, &l.join("a.txt"));
            app.focus = editor;
            PlaceId::LOCAL
        },
        &new_terminal,
    ));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An unguarded mixed step ([`Sweep::mixed_window_any`]) still reports the second SSH place's
/// mark while no tab of that place is open; with its tab opened on purpose, its bytes on the
/// screen are that tab's and not reported. A guarded step ([`Sweep::mixed_window`]) reports
/// them even from a tab of that place.
#[test]
fn remote_guard_unguarded_step_reports_the_other_mark_by_guard_and_tab() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::mixed(&m, &host, true);
    let make = || sweep.mixed_window_any();
    let shown = format!("shows {OTHER_MARK}");
    let without = sweep.step_in("no tab", None, &make, &|app| app.warn(shown.clone()));
    let file = m.decoy.join("a.txt");
    let open_other = |app: &mut App| {
        let b = place_of(app, OTHER_TARGET);
        open_on(app, b, &file);
    };
    let with = sweep.step_in("its tab", None, &make, &open_other);
    let guarded_make = || sweep.mixed_window(Active::Ssh);
    let guarded = sweep.step_in("guarded, its tab", None, &guarded_make, &open_other);
    let end = sweep.finish();
    assert!(
        has(
            &guarded,
            "guarded, its tab: the other SSH place's content on screen"
        ),
        "{guarded:#?}"
    );
    assert!(
        has(
            &without,
            "no tab: the other SSH place's content in a notice"
        ),
        "{without:#?}"
    );
    assert!(with.is_empty(), "{with:#?}");
    assert!(end.is_empty(), "{end:#?}");
}

/// The harness's own check (S13a): a path of one place handed to another place's file system
/// is reported. [`attach_all`] arms `PlaceFs`'s mismatch trap, so the refusal panics; the hook
/// records it and the step reports it once, not as a panic of its own.
#[test]
fn remote_guard_mismatch_trap_reports_a_path_handed_to_another_place() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let root = host.root.clone();
    let what = "the decoy's path as LOCAL's, handed to the SSH place";
    let mut wrong = sweep.step(what, None, &|app| {
        let id = place_of(app, TARGET);
        let fs = app.places.fs(id).expect("the SSH place's file system");
        let _ = fs.is_dir(&At::new(PlaceId::LOCAL, root.clone()));
    });
    wrong.extend(sweep.finish());
    let mismatches = (wrong.iter())
        .filter(|w| w.starts_with(&format!("{what}: {MISMATCH}")))
        .count();
    assert_eq!(mismatches, 1, "{wrong:#?}");
    assert!(!wrong.iter().any(|w| w.contains("panicked")), "{wrong:#?}");
}

/// Where a mixed step's active place keeps its folder's files: the first server's copy of the
/// SSH folder, or LOCAL's folder itself.
fn mixed_store(sweep: &Sweep, active: Active) -> PathBuf {
    match active {
        Active::Ssh => sweep.m.served(&sweep.m.decoy),
        Active::Local => sweep.mixed.as_ref().unwrap().local.clone(),
    }
}

/// `place`'s folder row `dir` expanded with Enter, as a user does, and its listing in.
fn expand_at(app: &mut App, place: PlaceId, dir: &Path) {
    select_at(app, place, dir);
    if !app.explorer.expanded.contains(dir) {
        key(app, KeyCode::Enter);
    }
    let d = dir.to_path_buf();
    assert!(
        settle(app, ANSWER, |a| (a.explorer.rows.iter()).any(|r| r.place
            == place
            && r.path.parent() == Some(d.as_path()))),
        "{} of {place:?} expanded",
        dir.display()
    );
}

/// Waits up to [`ANSWER`] for a folder's files on disk to show `what`.
fn wait_disk(what: &str, done: &dyn Fn() -> bool) {
    let until = Instant::now() + ANSWER;
    while !done() {
        assert!(Instant::now() < until, "the folder's files: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// S13a, plan ssh-ws §6: the explorer's actions (the commands of its menu) on the rows of the
/// active place's own section in guarded mixed windows ([`Sweep::mixed_window`]), one fresh
/// window per action, the files each leaves kept for the next: open, expand, new file, new
/// folder, new (menu entry), rename, copy and paste, cut and paste, move, delete, search and
/// replace in folder, hidden, ignored and reveal. Each lands in the active place's folder
/// only.
fn explorer_actions_mixed(sweep: &Sweep, active: Active) -> Vec<String> {
    let (root, name) = mixed_root(sweep, active);
    let store = mixed_store(sweep, active);
    let (r, s) = (&root, &store);
    let (bytes, word, source) = match active {
        Active::Ssh => (FIRST_FILES[0].1, "server", FIRST_FILES[1].0),
        Active::Local => (LOCAL_FILES[0].1, "local_lib", LOCAL_FILES[1].0),
    };
    let make = || sweep.mixed_window(active);
    let mut wrong = Vec::new();
    let mut step = |what: &str, act: &dyn Fn(&mut App, PlaceId)| {
        let what = format!("explorer [{name} active]: {what}");
        wrong.extend(sweep.step_in(&what, None, &make, &|app| {
            let place = mixed_place(app, active);
            act(app, place);
        }));
    };
    step("Enter on a file row", &|app, place| {
        select_at(app, place, &r.join("a.txt"));
        key(app, KeyCode::Enter);
        let p = r.join("a.txt");
        assert!(
            settle(app, ANSWER, |a| doc_of(a, place, &p) == Some(a.active)),
            "a.txt of {place:?} opened: {:?}",
            notices(app)
        );
        let text = app.active_doc().unwrap().buffer.text().to_string();
        assert_eq!(text, bytes, "the active place's bytes");
    });
    step("Enter on a folder row", &|app, place| {
        expand_at(app, place, &r.join("src"));
    });
    let create = |app: &mut App, place: PlaceId, command: &str, name: &str| {
        // On a file row the new entry goes to its folder, the active place's root.
        select_at(app, place, &r.join("a.txt"));
        app.run_command(command, CmdArgs::None);
        if command == "explorer.new" {
            // File or Folder: File is the first button.
            key(app, KeyCode::Enter);
        }
        typ(app, name);
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| s.join(name).exists());
        wait_disk(&format!("{name} created"), &|| s.join(name).exists());
    };
    step("new file", &|app, place| {
        create(app, place, "explorer.new_file", "made.txt")
    });
    step("new folder", &|app, place| {
        create(app, place, "explorer.new_folder", "madedir");
        assert!(s.join("madedir").is_dir());
    });
    step("new (menu entry)", &|app, place| {
        create(app, place, "explorer.new", "menu.txt")
    });
    step("rename", &|app, place| {
        select_at(app, place, &r.join("made.txt"));
        app.run_command("explorer.rename", CmdArgs::None);
        for _ in 0..40 {
            key(app, KeyCode::Backspace);
        }
        typ(app, "renamed.txt");
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| s.join("renamed.txt").is_file());
        wait_disk("made.txt renamed", &|| {
            s.join("renamed.txt").is_file() && !s.join("made.txt").exists()
        });
    });
    step("copy and paste", &|app, place| {
        select_at(app, place, &r.join("renamed.txt"));
        app.run_command("explorer.copy", CmdArgs::None);
        select_at(app, place, &r.join("madedir"));
        app.run_command("explorer.paste", CmdArgs::None);
        settle(app, ANSWER, |_| s.join("madedir/renamed.txt").is_file());
        wait_disk("renamed.txt copied", &|| {
            s.join("madedir/renamed.txt").is_file()
        });
    });
    step("cut and paste", &|app, place| {
        select_at(app, place, &r.join("renamed.txt"));
        app.run_command("explorer.cut", CmdArgs::None);
        select_at(app, place, &r.join("src"));
        app.run_command("explorer.paste", CmdArgs::None);
        settle(app, ANSWER, |_| s.join("src/renamed.txt").is_file());
        wait_disk("renamed.txt moved", &|| {
            s.join("src/renamed.txt").is_file() && !s.join("renamed.txt").exists()
        });
    });
    step("move", &|app, place| {
        select_at(app, place, &r.join("menu.txt"));
        app.run_command("explorer.move", CmdArgs::None);
        for _ in 0..200 {
            key(app, KeyCode::Backspace);
        }
        typ(app, &r.join("madedir").display().to_string());
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| s.join("madedir/menu.txt").exists());
        wait_disk("menu.txt moved", &|| s.join("madedir/menu.txt").exists());
    });
    step("delete", &|app, place| {
        select_at(app, place, &r.join("madedir"));
        app.run_command("explorer.delete", CmdArgs::None);
        // Cancel is selected: the delete (or move to the trash) is one to the left.
        key(app, KeyCode::Left);
        key(app, KeyCode::Enter);
        settle(app, ANSWER, |_| !s.join("madedir").exists());
        wait_disk("madedir deleted", &|| !s.join("madedir").exists());
    });
    step("search in folder", &|app, place| {
        select_at(app, place, &r.join("src"));
        app.run_command("explorer.search_folder", CmdArgs::None);
        typ(app, word);
        key(app, KeyCode::Enter);
        assert!(
            settle(app, ANSWER, |a| a.search.total > 0),
            "the active place's hit: {:?}",
            notices(app)
        );
    });
    step("replace in folder", &|app, place| {
        select_at(app, place, &r.join("src"));
        app.run_command("explorer.replace_folder", CmdArgs::None);
        let text = place::not_available(app.lang(), "Replace in folder");
        assert_eq!(
            notices(app).contains(&text),
            active == Active::Ssh,
            "refused with the SSH place active only: {:?}",
            notices(app)
        );
    });
    step("hidden, ignored, reveal", &|app, place| {
        app.run_command("explorer.toggle_hidden", CmdArgs::None);
        app.run_command("explorer.toggle_ignored", CmdArgs::None);
        expand_at(app, place, &r.join("src"));
        open_on(app, place, &r.join(source));
        app.run_command("explorer.reveal", CmdArgs::None);
        app.run_command("explorer.toggle_hidden", CmdArgs::None);
        app.run_command("explorer.toggle_ignored", CmdArgs::None);
    });
    assert!(
        s.join("src/renamed.txt").is_file(),
        "{name}: renamed.txt moved"
    );
    assert!(!s.join("madedir").exists(), "{name}: madedir deleted");
    wrong
}

/// S13a, plan ssh-ws §6: a save and a save as of the active place's own tab write that place's
/// folder only, and a new terminal starts a shell in its own folder (a server PTY for
/// the SSH place, a local one for LOCAL), in guarded mixed windows.
fn save_and_terminal_start_mixed(sweep: &Sweep, active: Active) -> Vec<String> {
    let m = sweep.m;
    let (root, name) = mixed_root(sweep, active);
    let store = mixed_store(sweep, active);
    let (r, s) = (&root, &store);
    let bytes = match active {
        Active::Ssh => FIRST_FILES[0].1,
        Active::Local => LOCAL_FILES[0].1,
    };
    // A12: whatever place is active, a new panel terminal is a local shell in LOCAL's folder.
    let want = sweep.panel_folder();
    let make = || sweep.mixed_window(active);
    let mut wrong = Vec::new();
    wrong.extend(
        sweep.step_in(&format!("save [{name} active]"), None, &make, &|app| {
            let place = mixed_place(app, active);
            open_on(app, place, &r.join("a.txt"));
            let tab = app.active;
            append_to(app, tab, "saved\n");
            app.run_command("file.save", CmdArgs::None);
            let saved = format!("{bytes}saved\n");
            assert!(
                settle(app, ANSWER, |_| std::fs::read_to_string(s.join("a.txt"))
                    .is_ok_and(|t| t == saved)),
                "the active place's file saved: {:?}",
                notices(app)
            );
        }),
    );
    wrong.extend(
        sweep.step_in(&format!("save as [{name} active]"), None, &make, &|app| {
            let place = mixed_place(app, active);
            open_on(app, place, &r.join("a.txt"));
            app.run_command("file.save_as", CmdArgs::Path(r.join("as.txt")));
            assert!(
                settle(app, ANSWER, |_| s.join("as.txt").is_file()),
                "the active place's copy written: {:?}",
                notices(app)
            );
        }),
    );
    wrong.extend(sweep.panel_step(
        &format!("terminal start [{name} active]"),
        None,
        &make,
        &|app| {
            let from = m.spawned().len();
            let pids: HashSet<String> = children().into_iter().map(|(pid, _)| pid).collect();
            let before = app.terminal.tabs.len();
            app.run_command("terminal.new", CmdArgs::None);
            let came = settle(app, ANSWER, |_| {
                (started_since(m, from, &pids).iter()).any(|(cwd, _)| *cwd == want)
            });
            assert!(
                came,
                "a shell started in {}: {:?} / {:?}",
                want.display(),
                started_since(m, from, &pids),
                notices(app)
            );
            // The mixed window already holds the SSH place's own tab, so the new terminal
            // is the tab added after it.
            assert_eq!(
                app.terminal.tabs.len(),
                before + 1,
                "one terminal tab added"
            );
            assert!(
                !app.terminal.tabs[before].is_remote(),
                "the new panel terminal is a local PTY (A12)"
            );
        },
    ));
    wrong
}

/// S13a, plan ssh-ws §6: the explorer's actions in mixed windows, on the first SSH place's
/// section with it active and on LOCAL's tree with LOCAL active, under every mixed guard.
#[test]
fn remote_guard_mixed_window_explorer_actions() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::mixed(&m, &host, true);
    let mut wrong = explorer_actions_mixed(&sweep, Active::Ssh);
    wrong.extend(explorer_actions_mixed(&sweep, Active::Local));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// S13a, plan ssh-ws §6: save, save as and a terminal start in mixed windows, with the first SSH
/// place active and with LOCAL active, under every mixed guard. The save goes to the active
/// place; the new panel terminal is a local shell in LOCAL's folder either way (A12).
#[test]
fn remote_guard_mixed_window_save_and_terminal_start() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::mixed(&m, &host, true);
    sweep.reseed.set(true);
    let mut wrong = save_and_terminal_start_mixed(&sweep, Active::Ssh);
    wrong.extend(save_and_terminal_start_mixed(&sweep, Active::Local));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- the saved-connection sweeps (S2-24, SEC-S2-25) -----------------------------------------

/// The arguments of a command step in a saved-connection window: none, and a file of the
/// active place (the server's `a.txt` under the SSH tab, the local document itself).
fn conn_args(m: &Machine, focus: TabFocus) -> [CmdArgs; 2] {
    let file = match focus {
        TabFocus::SshTab => m.decoy.join("a.txt"),
        TabFocus::LocalDoc => local_doc_path(m),
    };
    [CmdArgs::None, CmdArgs::Path(file)]
}

/// Every registered command in saved-connection windows with the focus on `focus`, with each
/// of [`conn_args`]. On the SSH tab a `LocalOnly` command shows its notice (the tab's place is
/// the active one, SEC-S2-25) and a `Local` command may start one panel shell, in the panel
/// folder only (A12); on the local document nothing is refused.
fn sweep_commands_conn(sweep: &Sweep, focus: TabFocus) -> Vec<String> {
    sweep.reseed.set(true);
    let mut wrong = Vec::new();
    let refused = RefCell::new(Vec::new());
    for spec in registry::all_commands() {
        let id = spec.name;
        let rule = place_table::command(id);
        let expect = move |app: &App| refusal(app, rule);
        let notice: Option<&NoticeRule> =
            (focus == TabFocus::SshTab).then_some(&expect as &NoticeRule);
        let make = || sweep.conn_window(focus);
        for args in conn_args(sweep.m, focus) {
            let what = format!("{id} {args:?} [{focus:?}]");
            let act = |app: &mut App| {
                app.run_command(id, args.clone());
                if focus == TabFocus::LocalDoc {
                    refused.borrow_mut().extend(not_refused(app, rule, &what));
                }
            };
            wrong.extend(if matches!(rule, Where::Local) {
                sweep.panel_step(&what, notice, &make, &act)
            } else {
                sweep.step_in(&what, notice, &make, &act)
            });
        }
    }
    wrong.extend(refused.into_inner());
    wrong
}

/// The step case of each `SshAction`, by index. No wildcard arm (design review condition 6): a
/// new action does not compile until the sweep has its case, and
/// [`remote_guard_every_ssh_action_has_a_sweep_case`] holds `ALL_ACTIONS` to these arms.
fn action_case(a: SshAction) -> (usize, &'static str) {
    match a {
        SshAction::Add => (0, "Add"),
        SshAction::Connect => (1, "Connect"),
        SshAction::Retry => (2, "Retry"),
        SshAction::Stop => (3, "Stop"),
        SshAction::Disconnect => (4, "Disconnect"),
        SshAction::NewTerminal => (5, "NewTerminal"),
        SshAction::Edit => (6, "Edit"),
        SshAction::Details => (7, "Details"),
        SshAction::Remove => (8, "Remove"),
    }
}

/// A step whose act runs on the connection or on the explorer's rows of the saved-connection
/// window: the window keeps the remote rules whatever it was focused on first (no local
/// program but ssh and the askpass re-exec).
fn conn_remote_step(
    sweep: &Sweep,
    what: &str,
    focus: TabFocus,
    act: &dyn Fn(&mut App),
) -> Vec<String> {
    let make = || {
        let app = sweep.conn_window(focus);
        sweep.local_doc.set(false);
        app
    };
    sweep.step_in(what, None, &make, act)
}

/// Every `SshAction` of `ALL_ACTIONS` asked of the connection as its row menu asks
/// (`SshRequest::Do`), with the focus first on `focus`; once as it stands and once with Enter
/// pressed after it (the default button of the dialog or form it opened, else a key to the
/// focused view).
fn sweep_ssh_actions(sweep: &Sweep, focus: TabFocus) -> Vec<String> {
    sweep.reseed.set(true);
    let mut wrong = Vec::new();
    for a in ALL_ACTIONS {
        let (_, name) = action_case(a);
        for enter in [false, true] {
            let then = if enter { " then Enter" } else { "" };
            let what = format!("SshAction::{name}{then} [{focus:?}]");
            wrong.extend(conn_remote_step(sweep, &what, focus, &|app| {
                let id = conn_id(app);
                app.explorer.ssh_requests.push(SshRequest::Do(a, id));
                settle(app, ANSWER, |a| a.explorer.ssh_requests.is_empty());
                if enter {
                    key(app, KeyCode::Enter);
                }
            }));
        }
    }
    wrong
}

/// The explorer rows whose menu the sweep opens in a saved-connection window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuRow {
    File,
    Folder,
    Root,
    Connection,
    Header,
}

/// The explorer focused, its cursor on `row` of the saved-connection window, nothing else
/// selected.
fn pick_row(app: &mut App, m: &Machine, row: MenuRow) {
    let id = conn_id(app);
    let place = conn_place(app, id).expect("the connection is up");
    let ssh_row = |want: &dyn Fn(&SshRowKind) -> bool, app: &mut App| {
        app.run_command("explorer.focus", CmdArgs::None);
        let i = (app.explorer.rows.iter())
            .position(|r| r.ssh.as_ref().is_some_and(want))
            .unwrap_or_else(|| panic!("an SSH row for {row:?}"));
        app.explorer.selected.clear();
        app.explorer.cursor = i;
    };
    match row {
        MenuRow::File => select_at(app, place, &m.decoy.join("a.txt")),
        MenuRow::Folder => select_at(app, place, &m.decoy.join("src")),
        MenuRow::Root => select_at(app, place, &m.decoy),
        MenuRow::Connection => ssh_row(&|k| *k == SshRowKind::Connection(id), app),
        MenuRow::Header => ssh_row(
            &|k| matches!(k, SshRowKind::Header | SshRowKind::AddRow),
            app,
        ),
    }
}

/// Every enabled item of the explorer menu of each [`MenuRow`], chosen with Enter in a fresh
/// saved-connection window with the focus first on `focus`. A first step per row reads the
/// menu's items.
fn sweep_menu_conn(sweep: &Sweep, focus: TabFocus) -> Vec<String> {
    sweep.reseed.set(true);
    let m = sweep.m;
    let mut wrong = Vec::new();
    let rows = [
        MenuRow::File,
        MenuRow::Folder,
        MenuRow::Root,
        MenuRow::Connection,
        MenuRow::Header,
    ];
    for row in rows {
        let items: RefCell<Vec<(String, bool)>> = RefCell::new(Vec::new());
        let what = format!("menu of the {row:?} row [{focus:?}]");
        wrong.extend(conn_remote_step(sweep, &what, focus, &|app| {
            pick_row(app, m, row);
            explorer_menu::open(app, 0, 0);
            let menu = app.explorer.menu.as_ref().expect("the menu opened");
            *items.borrow_mut() = (menu.items.iter())
                .map(|i| (i.label.to_string(), i.enabled))
                .collect();
            key(app, KeyCode::Esc);
        }));
        let items = items.into_inner();
        assert!(!items.is_empty(), "{what}: no item read");
        for (i, (label, enabled)) in items.iter().enumerate() {
            if !enabled {
                continue;
            }
            let what = format!("menu item {label:?} of the {row:?} row [{focus:?}]");
            wrong.extend(conn_remote_step(sweep, &what, focus, &|app| {
                pick_row(app, m, row);
                explorer_menu::open(app, 0, 0);
                let menu = app.explorer.menu.as_mut().expect("the menu opened");
                assert_eq!(menu.items[i].label, label, "the same menu");
                menu.selected = i;
                explorer_menu::handle_key(app, &KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                assert!(app.explorer.menu.is_none(), "the item ran");
            }));
        }
    }
    wrong
}

/// Review S2-17 qp2: `terminal.toggle` with the SSH place active and no panel tab at all (a
/// saved connection opens none) adds one local tab whose shell starts in the panel folder
/// (A12): once with the SSH tab focused, once with the cursor on its section's `src` row.
fn toggle_empty_panel_conn(sweep: &Sweep) -> Vec<String> {
    let m = sweep.m;
    let want = sweep.panel_folder();
    let mut wrong = Vec::new();
    for (label, on_row) in [("its SSH tab", false), ("its section's src row", true)] {
        let what = format!("terminal toggle on an empty panel [{label}]");
        let make = || sweep.conn_window(TabFocus::SshTab);
        wrong.extend(sweep.panel_step(&what, None, &make, &|app| {
            if on_row {
                pick_row(app, m, MenuRow::Folder);
            }
            assert!(!app.active_place().is_local(), "the SSH place is active");
            assert!(app.terminal.tabs.is_empty(), "the panel holds no tab");
            let from = m.spawned().len();
            let pids: HashSet<String> = children().into_iter().map(|(pid, _)| pid).collect();
            app.run_command("terminal.toggle", CmdArgs::None);
            let came = settle(app, ANSWER, |_| {
                (started_since(m, from, &pids).iter()).any(|(cwd, _)| *cwd == want)
            });
            assert!(
                came,
                "a shell started in {}: {:?} / {:?}",
                want.display(),
                started_since(m, from, &pids),
                notices(app)
            );
            assert_eq!(app.terminal.tabs.len(), 1, "one terminal tab added");
            assert!(
                !app.terminal.tabs[0].is_remote(),
                "the new panel terminal is a local PTY (A12)"
            );
        }));
    }
    wrong
}

/// A machine whose store holds [`CONN_NAME`], its server and a sweep over both.
fn conn_machine() -> (Machine, Host) {
    let m = Machine::new(Layout::Plain);
    m.save_connection();
    let host = Host::serving(&m);
    (m, host)
}

/// SEC-S2-25, AC-13: every registered command with the focus on a live connection's SSH tab.
#[test]
fn remote_guard_saved_connection_every_command_on_its_ssh_tab() {
    let _g = serial();
    let (m, host) = conn_machine();
    let sweep = Sweep::new(&m, &host);
    let mut wrong = sweep_commands_conn(&sweep, TabFocus::SshTab);
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// SEC-S2-25, AC-13: every registered command with the focus on a local document while the
/// connection's SSH tab stays open.
#[test]
fn remote_guard_saved_connection_every_command_on_a_local_doc() {
    let _g = serial();
    let (m, host) = conn_machine();
    let sweep = Sweep::new(&m, &host);
    let mut wrong = sweep_commands_conn(&sweep, TabFocus::LocalDoc);
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// SEC-S2-25, SEC-S2-26: every explorer menu item of the window's rows and every `SshAction`,
/// with the focus first on the SSH tab and first on a local document, plus a toggle of the
/// empty panel.
#[test]
fn remote_guard_saved_connection_menu_items_and_ssh_actions() {
    let _g = serial();
    let (m, host) = conn_machine();
    let sweep = Sweep::new(&m, &host);
    let mut wrong = Vec::new();
    for focus in [TabFocus::SshTab, TabFocus::LocalDoc] {
        wrong.extend(sweep_menu_conn(&sweep, focus));
        wrong.extend(sweep_ssh_actions(&sweep, focus));
    }
    wrong.extend(toggle_empty_panel_conn(&sweep));
    wrong.extend(sweep.finish());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The variants of `enum SshAction` as its source declares them (no count kept by hand).
fn ssh_action_variants() -> Vec<String> {
    let src = include_str!("../src/ssh_conn/model.rs");
    let body = src
        .split_once("pub enum SshAction {")
        .and_then(|(_, rest)| rest.split_once('}'))
        .expect("enum SshAction in ssh_conn/model.rs")
        .0;
    body.lines()
        .map(|l| l.split("//").next().unwrap_or("").trim())
        .filter(|l| !l.is_empty() && !l.starts_with("#["))
        .map(|l| l.trim_end_matches(',').to_string())
        .collect()
}

/// Design review condition 6: `ALL_ACTIONS` (what the saved-connection sweep runs) lists every
/// variant of `SshAction` (read from its source) once, and each has its own arm of
/// [`action_case`], numbered 0.. in the same count, so the sweep runs every `SshAction`.
#[test]
fn remote_guard_every_ssh_action_has_a_sweep_case() {
    let variants = ssh_action_variants();
    assert!(variants.len() >= 9, "{variants:?}");
    let listed: Vec<String> = ALL_ACTIONS.iter().map(|a| format!("{a:?}")).collect();
    let mut sorted_variants = variants.clone();
    sorted_variants.sort();
    let mut sorted_listed = listed.clone();
    sorted_listed.sort();
    assert_eq!(
        sorted_listed, sorted_variants,
        "ALL_ACTIONS against enum SshAction"
    );
    let mut seen: Vec<usize> = ALL_ACTIONS.iter().map(|a| action_case(*a).0).collect();
    seen.sort_unstable();
    assert_eq!(seen, (0..variants.len()).collect::<Vec<_>>());
    for a in ALL_ACTIONS {
        assert_eq!(
            action_case(a).1,
            format!("{a:?}"),
            "the arm of {a:?} names it"
        );
    }
}

// ---- the alarms themselves ------------------------------------------------------------------

/// Runs `act` as the only step of a guarded mixed window with `active` the active place (a
/// fresh machine, two servers); returns the step's report and the final check's.
fn alarm_mixed(
    active: Active,
    act: &dyn Fn(&Machine, &MixedRoots, &mut App),
) -> (Vec<String>, Vec<String>) {
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::mixed(&m, &host, true);
    let step = {
        let x = sweep.mixed.as_ref().unwrap();
        let make = || sweep.mixed_window(active);
        sweep.step_in("alarm", None, &make, &|app| act(&m, x, app))
    };
    (step, sweep.finish())
}

/// `program args` started in `dir` through `PATH` (the spy answers).
fn run_in(dir: &Path, program: &str, args: &[&str]) {
    let _ = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .status();
}

/// S13a (BASE-3): each alarm of the mixed window goes off for a seeded fault, and stays quiet
/// for what the step's active place may do. SSH place active: a write to a server's copy of
/// LOCAL's folder, to the second place's folder or to LOCAL's folder, their marks in a notice,
/// a local program other than ssh and LOCAL's git, a local program in or naming the
/// decoy; LOCAL active: a write to the first server's copy of the SSH folder, its mark, a torn
/// spy line, a refusal. A guarded folder that does not exist stops the sweep.
#[test]
fn remote_guard_mixed_alarms_catch_faults() {
    let _g = serial();
    let (ssh, end) = alarm_mixed(Active::Ssh, &|m, x, app| {
        std::fs::write(m.served(&x.local).join("a.txt"), "changed\n").unwrap();
        std::fs::write(x.served_b(&x.local).join("new.txt"), "new\n").unwrap();
        std::fs::write(x.other.join("a.txt"), "changed\n").unwrap();
        std::fs::write(x.local.join("a.txt"), "changed\n").unwrap();
        // The active place's own folder: no alarm.
        std::fs::write(m.served(&m.decoy).join("a.txt"), "changed\n").unwrap();
        for mark in [SERVER_MARK, OTHER_MARK, LIB_MARK, FIRST_MARK] {
            app.warn(format!("shows {mark}"));
        }
        run_in(&x.local, "rg", &["needle"]);
        run_in(&x.local, "git", &["status"]);
        run_in(&x.local, "ssh", &["-V"]);
        run_in(&m.real, "ssh", &["-V"]);
        let decoy = m.decoy.display().to_string();
        run_in(&x.local, "grep", &["needle", decoy.as_str()]);
    });
    for want in [
        "alarm: a server's copy of LOCAL's folder changed",
        "alarm: a server's copy of LOCAL's folder created",
        "alarm: the other SSH place's folder changed",
        "alarm: LOCAL's folder (SSH place active) changed",
        "alarm: a server's copy of LOCAL's folder in a notice",
        "alarm: the other SSH place's content in a notice",
        "alarm: LOCAL's content (SSH place active) in a notice",
        "alarm: started a local program with the SSH place active: rg needle",
        "alarm: a local program started in the server folder's local path: ssh -V",
        "alarm: a local program named the server folder: grep needle",
    ] {
        assert!(has(&ssh, want), "{want}: {ssh:#?}");
    }
    for quiet in [
        "the first SSH place's folder",
        "the first SSH place's content",
        "SSH place active: git status",
        "SSH place active: ssh -V",
        "panicked",
    ] {
        assert!(!has(&ssh, quiet), "{quiet}: {ssh:#?}");
    }
    assert!(
        !has(&end, "LOCAL's folder") && !has(&end, "server's copy"),
        "reported once: {end:?}"
    );

    let (local, _) = alarm_mixed(Active::Local, &|m, x, app| {
        std::fs::write(m.served(&m.decoy).join("a.txt"), "changed\n").unwrap();
        // The active place's own folder and programs: no alarm.
        std::fs::write(x.local.join("a.txt"), "changed\n").unwrap();
        run_in(&x.local, "rg", &["needle"]);
        for mark in [LIB_MARK, FIRST_MARK] {
            app.warn(format!("shows {mark}"));
        }
        {
            use std::io::Write;
            let mut log = (std::fs::OpenOptions::new().append(true).create(true))
                .open(&m.spy_log)
                .unwrap();
            log.write_all(b"rg torn\n").unwrap();
        }
        let rule = place_table::REPLACE_FILES;
        assert!(not_refused(app, rule, "w").is_none(), "nothing refused yet");
        app.warn(refusal(app, rule).unwrap());
        let refused = not_refused(app, rule, "w");
        assert!(
            refused
                .as_deref()
                .is_some_and(|w| w.contains("refused with LOCAL active")),
            "{refused:?}"
        );
    });
    for want in [
        "alarm: the first SSH place's folder (LOCAL active) changed",
        "alarm: the first SSH place's content (LOCAL active) in a notice",
        "alarm: a local program left no folder: rg torn",
    ] {
        assert!(has(&local, want), "{want}: {local:#?}");
    }
    for quiet in [
        "LOCAL's folder",
        "LOCAL's content",
        "with the SSH place active",
        "panicked",
    ] {
        assert!(!has(&local, quiet), "{quiet}: {local:#?}");
    }

    let missing = std::env::temp_dir().join("vr-guard-no-such-folder");
    assert!(!missing.exists());
    assert!(
        catch_unwind(|| guarded(&missing)).is_err(),
        "a missing guarded folder stops the sweep"
    );
}

/// Runs `act` as the only step of a fresh machine and server; returns the step's report and the
/// final check's.
fn alarm(act: &dyn Fn(&Machine)) -> (Vec<String>, Vec<String>) {
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let step = sweep.step("alarm", None, &|_| act(&m));
    (step, sweep.finish())
}

/// A local window as vr-ide starts it (no server connection).
fn local_app() -> App {
    let started = vr_ide::session::start(&vr_config::state_dir());
    App::load_workspace(started.workspace, Box::new(MemoryClipboard::new())).0
}

/// [`alarm`] with `act` run in a local window (no server connection).
fn alarm_local(act: &dyn Fn(&Machine)) -> (Vec<String>, Vec<String>) {
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let step = sweep.step_in("alarm", None, &local_app, &|app| {
        assert!(!ssh_active(app), "a local window");
        act(&m)
    });
    (step, sweep.finish())
}

fn has(lines: &[String], text: &str) -> bool {
    lines.iter().any(|l| l.contains(text))
}

/// The sweep's alarms go off: a lower-crate write on a decoy path (on the step's thread and on
/// a thread it started) shows in the decoy snapshot, a direct `std::fs`
/// write shows in the decoy snapshot, a program started by any name of the original `PATH` is
/// caught by the spy, a live child started by absolute path is caught in `/proc`, ssh is let
/// through, a missing notice is reported, local content on the screen or in a notice is
/// reported, and in the Home layout a write to a local file of vr-ide's own folder that the
/// server also has is reported although vr-ide writes its own state there.
#[test]
fn remote_guard_alarms_catch_local_writes_spawns_and_children() {
    let _g = serial();

    // The snapshot alarm names the created file by its full decoy path.
    let created = |lines: &[String], name: &str| {
        lines.iter().any(|l| {
            l.starts_with("alarm: local decoy created ") && l.ends_with(&format!("/{name}"))
        })
    };

    let (lib, _) = alarm(&|m| {
        let _ = vr_fs::ops::create_file(&m.decoy.join("x.txt"));
    });
    assert!(created(&lib, "x.txt"), "{lib:?}");

    let (threaded, _) = alarm(&|m| {
        let d = m.decoy.clone();
        let _ = std::thread::spawn(move || vr_fs::ops::create_file(&d.join("t.txt"))).join();
    });
    assert!(created(&threaded, "t.txt"), "{threaded:?}");

    let (raw, end) = alarm(&|m| {
        std::fs::write(m.decoy.join("a.txt"), "overwritten\n").unwrap();
    });
    assert!(has(&raw, "alarm: local decoy changed"), "{raw:?}");
    assert!(!has(&end, "local decoy"), "reported once: {end:?}");

    let (spawn, _) = alarm(&|_| {
        let _ = std::process::Command::new("git").arg("status").status();
    });
    assert!(
        has(&spawn, "started a local program: git status"),
        "{spawn:?}"
    );

    // git in a folder of the state folder (`<state>/sub`) is reported from a remote window
    // and from a local one alike: no folder of the state folder is exempt; a local
    // window's git anywhere else is reported too.
    let state_git = |_: &Machine| {
        let dir = vr_config::state_dir().join("sub");
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::process::Command::new("git")
            .arg("fetch")
            .current_dir(&dir)
            .status();
    };
    for (kind, (step, _)) in [
        ("remote", alarm(&state_git)),
        ("local", alarm_local(&state_git)),
    ] {
        assert!(
            has(&step, "started a local program: git fetch"),
            "{kind}: {step:?}"
        );
    }
    let (local_other, _) = alarm_local(&|m| {
        let _ = std::process::Command::new("git")
            .arg("status")
            .current_dir(m.decoy.parent().unwrap())
            .status();
    });
    assert!(
        has(&local_other, "started a local program: git status"),
        "{local_other:?}"
    );
    // A window made local within the step (a disconnect): git it started while still remote is
    // reported, though the step ends local.
    {
        let m = Machine::new(Layout::Plain);
        let host = Host::serving(&m);
        let sweep = Sweep::new(&m, &host);
        let ended_local = Cell::new(false);
        let turned = sweep.step("turned local", None, &|app| {
            state_git(&m);
            leave_place(app);
            ended_local.set(!ssh_active(app));
        });
        let end = sweep.finish();
        assert!(ended_local.get(), "the disconnect made the window local");
        assert!(
            has(&turned, "turned local: started a local program: git fetch"),
            "{turned:?} {end:?}"
        );
    }

    // A spy line without a folder (one torn by another write) is reported, from a remote
    // window and from a local one alike: never taken for a server's or a local window's own.
    let torn = |m: &Machine| {
        use std::io::Write;
        let mut log = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&m.spy_log)
            .unwrap();
        log.write_all(b"\ngit fetch\n").unwrap();
    };
    for (kind, (step, _)) in [("remote", alarm(&torn)), ("local", alarm_local(&torn))] {
        assert!(
            has(&step, "started a local program:  (in )"),
            "{kind}: {step:?}"
        );
        assert!(
            has(&step, "started a local program: git fetch (in )"),
            "{kind}: {step:?}"
        );
    }

    // A program the fallback list does not name, from the probe folder of the original PATH.
    assert!(!SPIED.contains(&PROBE));
    let (named, _) = alarm(&|_| {
        let _ = std::process::Command::new(PROBE).arg("probe").status();
    });
    assert!(
        has(&named, &format!("started a local program: {PROBE} probe")),
        "{named:?}"
    );

    // The helper's own programs run beneath the server root; the same program elsewhere is a
    // local one.
    let (server_side, end) = alarm(&|m| {
        let dir = m.served(&m.decoy);
        let _ = std::process::Command::new("sh").current_dir(&dir).status();
    });
    assert!(
        server_side.is_empty() && end.is_empty(),
        "{server_side:?} {end:?}"
    );
    let (local_side, _) = alarm(&|m| {
        let _ = std::process::Command::new("sh")
            .current_dir(m.decoy.parent().unwrap())
            .status();
    });
    assert!(
        has(&local_side, "started a local program: sh"),
        "{local_side:?}"
    );

    let child = Mutex::new(None);
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("sleep");
    let (kid, _) = alarm(&|_| {
        *lock(&child) = Some(std::process::Command::new(sleep).arg("5").spawn().unwrap());
    });
    if let Some(mut c) = lock(&child).take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    assert!(has(&kid, "alarm: a local child process"), "{kid:?}");

    let (allowed, end) = alarm(&|_| {
        let _ = std::process::Command::new("ssh").arg("-V").status();
    });
    assert!(allowed.is_empty() && end.is_empty(), "{allowed:?} {end:?}");
    // S2-24: the allow-list is ssh and the askpass re-exec; curl is reported like any other
    // local program.
    let (curl, _) = alarm(&|_| {
        let _ = std::process::Command::new("curl").arg("-V").status();
    });
    assert!(has(&curl, "started a local program: curl -V"), "{curl:?}");
    // An allowed program started in the server folder's local path (the decoy, a link, and a
    // folder in it) is reported all the same (review R35 F5).
    for sub in ["", "src"] {
        let (in_decoy, _) = alarm(&|m| {
            let _ = std::process::Command::new("ssh")
                .arg("-V")
                .current_dir(m.decoy.join(sub))
                .status();
        });
        assert!(
            has(
                &in_decoy,
                "started ssh -V in the server folder's local path"
            ),
            "{sub}: {in_decoy:?}"
        );
    }

    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let quiet = sweep.step(
        "missing notice",
        Some(&|_| Some("never shown".into())),
        &|_| {},
    );
    assert!(has(&quiet, "no notice"), "{quiet:?}");
    let seen = sweep.step("local content", None, &|app| {
        app.info(format!("read {LOCAL_MARK}.txt"));
    });
    assert!(has(&seen, "local content in a notice"), "{seen:?}");
    let drawn = sweep.step("local content drawn", None, &|app| {
        app.run_command("app.palette", CmdArgs::None);
        typ(app, LOCAL_MARK);
    });
    assert!(has(&drawn, "local content on screen"), "{drawn:?}");
    assert!(sweep.finish().is_empty());
    drop(host);

    let m = Machine::new(Layout::Home);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let own = m.decoy.join(".config/vr-ide/notes.txt");
    let overlap = sweep.step("overlap", None, &|_| {
        std::fs::write(&own, "written here\n").unwrap();
    });
    assert!(
        has(&overlap, "local file of vr-ide's own folder changed"),
        "{overlap:?}"
    );
    // The local home is the server folder's path here: a program started in it, or in a folder
    // beneath it, is reported.
    let home = sweep.step("ssh in the home", None, &|_| {
        run_in(&m.decoy, "ssh", &["-V"]);
        run_in(&m.decoy.join("src"), "ssh", &["-G", "x"]);
        run_in(&m.decoy, "curl", &["-V"]);
    });
    for want in [
        "started ssh -V in the server folder's local path",
        "started ssh -G x in the server folder's local path",
        "started a local program: curl -V",
    ] {
        assert!(has(&home, want), "{want}: {home:?}");
    }
    // A write that lands only here, on a name the server does not have and vr-ide does not
    // keep (review R35 F2).
    let stray = m.decoy.join(".local/state/vr-ide/stray.txt");
    let only_here = sweep.step("only here", None, &|_| {
        std::fs::write(
            &stray,
            "written here
",
        )
        .unwrap();
    });
    assert!(
        has(
            &only_here,
            &format!(
                "local file of vr-ide's own folder created {}",
                stray.display()
            )
        ),
        "{only_here:?}"
    );
    // A folder of the state folder that is not one of vr-ide's own (`<state>/sub`):
    // a name a remote window or a local one writes there is reported.
    let sub = m.decoy.join(".local/state/vr-ide/sub");
    let from_remote = sweep.step("sub from a remote window", None, &|_| {
        std::fs::create_dir_all(sub.join("r")).unwrap();
    });
    assert!(
        has(
            &from_remote,
            &format!("own folder created {}", sub.join("r").display())
        ),
        "{from_remote:?}"
    );
    let from_local = sweep.step_in("sub from a local window", None, &local_app, &|_| {
        std::fs::write(sub.join("l.txt"), "written here\n").unwrap();
    });
    assert!(
        has(
            &from_local,
            &format!("own folder created {}", sub.join("l.txt").display())
        ),
        "{from_local:?}"
    );
    assert!(sweep.finish().is_empty());
}

/// The S2-24 alarms go off: a program other than the ssh master started with an askpass
/// variable (SEC-S2-12), a live child carrying one, a change to the user's `~/.ssh`
/// (SEC-S2-18) and an `ssh-keygen` run (SEC-S2-26) are reported; the ssh master with the
/// variables is not.
#[test]
fn remote_guard_alarms_catch_askpass_variables_ssh_files_and_keygen() {
    let _g = serial();

    let (channel, _) = alarm(&|_| {
        let _ = std::process::Command::new("ssh")
            .args(["-G", "x"])
            .env("SSH_ASKPASS", "/x")
            .status();
    });
    assert!(
        has(&channel, "a program carried an askpass variable: ssh -G x"),
        "{channel:?}"
    );

    let (master, end) = alarm(&|_| {
        let _ = std::process::Command::new("ssh")
            .args(["-o", "ControlMaster=yes", "-N", TARGET])
            .env("VR_IDE_ASKPASS_TOKEN", "t")
            .status();
    });
    assert!(master.is_empty() && end.is_empty(), "{master:?} {end:?}");

    let child = Mutex::new(None);
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("sleep");
    let (kid, _) = alarm(&|_| {
        *lock(&child) = Some(
            std::process::Command::new(sleep)
                .arg("5")
                .env("VR_IDE_ASKPASS_SOCK", "/x")
                .spawn()
                .unwrap(),
        );
    });
    if let Some(mut c) = lock(&child).take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    assert!(
        has(&kid, "a child process carried an askpass variable"),
        "{kid:?}"
    );

    // This binary started by vr-ide itself (a reload, a new session) with the askpass socket
    // variable is no askpass re-exec: ssh, not vr-ide, starts that one.
    let (self_spawn, _) = alarm(&|_| {
        *lock(&child) = Some(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", LINGER_TEST, "--test-threads=1"])
                .env(LINGER_VAR, "1")
                .env("VR_IDE_ASKPASS_SOCK", "/x")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
    });
    if let Some(mut c) = lock(&child).take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    assert!(
        has(&self_spawn, "a child process carried an askpass variable"),
        "{self_spawn:?}"
    );

    let (hosts, _) = alarm(&|m| {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(m.ssh_dir.join("known_hosts"))
            .unwrap();
        f.write_all(b"otherbox ssh-ed25519 AAAA\n").unwrap();
    });
    assert!(has(&hosts, "the user's ssh folder changed"), "{hosts:?}");

    // ssh-keygen and an ssh of no allowed kind are reported in every mode: a remote window and
    // a saved-connection window on a local document.
    let keygen_run = |_: &Machine| {
        let _ = std::process::Command::new("ssh-keygen")
            .args(["-R", "devbox"])
            .status();
    };
    let ssh_runs = |_: &Machine| {
        for args in [
            &[TARGET][..],
            &["-T", TARGET, "--", "true"],
            &["-O", "forward", TARGET],
            &["-N", "-L", "1:x:1", TARGET],
        ] {
            let _ = std::process::Command::new("ssh").args(args).status();
        }
    };
    let allowed_ssh = |_: &Machine| {
        for args in [
            &["-o", "ControlMaster=yes", "-N", TARGET][..],
            &[
                "-o",
                "ControlMaster=no",
                "-o",
                "BatchMode=yes",
                "-T",
                TARGET,
                "--",
                "true",
            ],
            &["-o", "BatchMode=yes", "-O", "check", TARGET],
            &["-o", "BatchMode=yes", "-O", "exit", TARGET],
            &["-G", "-N", TARGET],
            &["-V"],
        ] {
            let _ = std::process::Command::new("ssh").args(args).status();
        }
    };
    for (mode, run) in [
        (
            "remote",
            &alarm as &dyn Fn(&dyn Fn(&Machine)) -> (Vec<String>, Vec<String>),
        ),
        ("local document", &alarm_local_doc),
    ] {
        let (keygen, _) = run(&keygen_run);
        assert!(
            has(&keygen, "started ssh-keygen: ssh-keygen -R devbox"),
            "{mode}: {keygen:?}"
        );
        let (ssh, _) = run(&ssh_runs);
        for want in [
            format!("ssh {TARGET} "),
            format!("ssh -T {TARGET} -- true "),
            format!("ssh -O forward {TARGET} "),
            format!("ssh -N -L 1:x:1 {TARGET} "),
        ] {
            assert!(
                has(
                    &ssh,
                    &format!("started ssh with an argv of no allowed kind: {want}")
                ),
                "{mode}: {want}: {ssh:?}"
            );
        }
        let (fine, end) = run(&allowed_ssh);
        assert!(
            fine.is_empty() && end.is_empty(),
            "{mode}: {fine:?} {end:?}"
        );
    }
}

/// The test [`remote_guard_alarms_catch_askpass_variables_ssh_files_and_keygen`] runs in a copy
/// of this binary it starts, and the variable that makes it wait there.
const LINGER_TEST: &str = "remote_guard_helper_lingers_as_a_self_spawn";
const LINGER_VAR: &str = "S2_24_GUARD_LINGER";

/// Not a check: in the process the askpass alarm self-test starts (this binary with
/// [`LINGER_VAR`] set), waits so that the process is alive when the step's children are read.
#[test]
#[ignore = "a helper process of the askpass alarm self-test"]
fn remote_guard_helper_lingers_as_a_self_spawn() {
    if std::env::var_os(LINGER_VAR).is_some() {
        std::thread::sleep(ANSWER);
    }
}

/// [`alarm`] with the step's window a remote one whose local document is active
/// ([`Sweep::local_doc`]): local programs follow LOCAL's rule.
fn alarm_local_doc(act: &dyn Fn(&Machine)) -> (Vec<String>, Vec<String>) {
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let step = sweep.step_in(
        "alarm",
        None,
        &|| {
            sweep.local_doc.set(true);
            sweep.window()
        },
        &|_| act(&m),
    );
    (step, sweep.finish())
}

/// What a remote window left running is that window's, though it ends local: git in a folder
/// of the state folder started without waiting and a thread writing there, both landing after
/// the act that left the SSH place ([`leave_place`]) returned, are reported; a `git` child still
/// running from a remote step is reported by a later local step too. Each row's miss is
/// collected, so one run shows every row that is red.
#[test]
fn remote_guard_reports_what_a_window_left_running_when_it_turned_local() {
    use std::os::unix::process::CommandExt;
    let _g = serial();
    let mut bad: Vec<String> = Vec::new();

    // Held back past the disconnect and the step's whole settle time, so it can only be seen
    // as the remote window's if the step waits for what that window left running.
    let hold = ANSWER / 5;
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("sleep");
    {
        let m = Machine::new(Layout::Plain);
        let host = Host::serving(&m);
        let sweep = Sweep::new(&m, &host);
        let kid = Mutex::new(None);
        let ended_local = Cell::new(false);
        let early = Cell::new(true);
        let unwaited = sweep.step("git not waited for", None, &|app| {
            let dir = vr_config::state_dir().join(LATE);
            std::fs::create_dir_all(&dir).unwrap();
            let fetches = || m.spawned().iter().filter(|(_, l)| l == "git fetch").count();
            let before = fetches();
            // A shell by absolute path (not the spy) that becomes git through `PATH` after the
            // hold; `spawn` returns at once (a `pre_exec` hook would hold `spawn` itself).
            *lock(&kid) = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(format!("{sleep} {}; exec git fetch", hold.as_secs_f64()))
                .current_dir(&dir)
                .spawn()
                .ok();
            leave_place(app);
            ended_local.set(!ssh_active(app));
            early.set(fetches() > before);
        });
        if let Some(mut k) = lock(&kid).take() {
            let _ = k.wait();
        }
        let end = sweep.finish();
        assert!(ended_local.get(), "the disconnect made the window local");
        assert!(!early.get(), "the spy line lands after the act returned");
        if !has(
            &unwaited,
            "git not waited for: started a local program: git fetch",
        ) {
            bad.push(format!("git not waited for: {unwaited:?} {end:?}"));
        }
    }

    {
        let m = Machine::new(Layout::Plain);
        let host = Host::serving(&m);
        let sweep = Sweep::new(&m, &host);
        let kid = Mutex::new(None);
        let started = sweep.step("remote git child", None, &|_| {
            let dir = vr_config::state_dir().join(LATE);
            std::fs::create_dir_all(&dir).unwrap();
            *lock(&kid) = std::process::Command::new(sleep)
                .arg0("git")
                .arg("30")
                .current_dir(&dir)
                .spawn()
                .ok();
        });
        let later = sweep.step_in("local later", None, &local_app, &|_| {});
        if let Some(mut k) = lock(&kid).take() {
            let _ = k.kill();
            let _ = k.wait();
        }
        let end = sweep.finish();
        assert!(
            has(&started, "remote git child: a local child process"),
            "{started:?}"
        );
        if !has(&later, "local later: a local child process") {
            bad.push(format!("local later: {later:?} {end:?}"));
        }
    }

    {
        let m = Machine::new(Layout::Home);
        let host = Host::serving(&m);
        let sweep = Sweep::new(&m, &host);
        let work = m.decoy.join(".local/state/vr-ide").join(LATE);
        let ended_local = Cell::new(false);
        let early = Cell::new(true);
        let late = sweep.step("late work by a late thread", None, &|app| {
            let t = work.clone();
            std::thread::spawn(move || {
                std::thread::sleep(hold);
                std::fs::create_dir_all(&t).unwrap();
                std::fs::write(t.join("late.txt"), "written here\n").unwrap();
            });
            leave_place(app);
            ended_local.set(!ssh_active(app));
            early.set(work.join("late.txt").exists());
        });
        let end = sweep.finish();
        assert!(ended_local.get(), "the disconnect made the window local");
        assert!(!early.get(), "the name lands after the act returned");
        let name = format!("own folder created {}", work.join("late.txt").display());
        if !has(&late, &name) {
            bad.push(format!("late work by a late thread: {late:?} {end:?}"));
        }
        if has(&end, &name) {
            bad.push(format!(
                "late work by a late thread, reported late: {end:?}"
            ));
        }
    }

    // A thread of the remote window that starts the late git and ends: the child appears
    // after the turn was first looked at (as product jobs spawn, from their own thread).
    {
        let m = Machine::new(Layout::Plain);
        let host = Host::serving(&m);
        let sweep = Sweep::new(&m, &host);
        let kid = Arc::new(Mutex::new(None));
        let ended_local = Cell::new(false);
        let early = Cell::new(true);
        let from_thread = sweep.step("git from a thread", None, &|app| {
            let dir = vr_config::state_dir().join(LATE);
            std::fs::create_dir_all(&dir).unwrap();
            let k = kid.clone();
            std::thread::spawn(move || {
                std::thread::sleep(hold);
                *lock(&k) = std::process::Command::new("/bin/sh")
                    .arg("-c")
                    .arg(format!("{sleep} {}; exec git fetch", hold.as_secs_f64()))
                    .current_dir(&dir)
                    .spawn()
                    .ok();
            });
            leave_place(app);
            ended_local.set(!ssh_active(app));
            early.set(lock(&kid).is_some());
        });
        if let Some(mut k) = lock(&kid).take() {
            let _ = k.wait();
        }
        let end = sweep.finish();
        assert!(ended_local.get(), "the disconnect made the window local");
        assert!(!early.get(), "the child starts after the act returned");
        if !has(
            &from_thread,
            "git from a thread: started a local program: git fetch",
        ) {
            bad.push(format!("git from a thread: {from_thread:?} {end:?}"));
        }
    }

    // A thread started while the window was made (before the act), and one started in the
    // act when the turn comes in a later pump: both are the remote window's.
    {
        let m = Machine::new(Layout::Home);
        let host = Host::serving(&m);
        let sweep = Sweep::new(&m, &host);
        let work = m.decoy.join(".local/state/vr-ide").join(LATE);
        let write_late = |name: &'static str| {
            let t = work.clone();
            std::thread::spawn(move || {
                std::thread::sleep(hold);
                std::fs::create_dir_all(&t).unwrap();
                std::fs::write(t.join(name), "written here\n").unwrap();
            });
        };
        let ended_local = Cell::new(false);
        let early = Cell::new(true);
        let made = sweep.step_in(
            "late work by a thread of make",
            None,
            &|| {
                let app = sweep.window();
                write_late("make.txt");
                app
            },
            &|app| {
                leave_place(app);
                ended_local.set(!ssh_active(app));
                early.set(work.join("make.txt").exists());
            },
        );
        assert!(ended_local.get(), "the disconnect made the window local");
        assert!(!early.get(), "the name lands after the act returned");
        TURNED_IN_PUMP.store(false, std::sync::atomic::Ordering::SeqCst);
        sweep.in_pump.set(Some(|app| {
            leave_place(app);
            TURNED_IN_PUMP.store(!ssh_active(app), std::sync::atomic::Ordering::SeqCst);
        }));
        let still_remote = Cell::new(false);
        let pumped = sweep.step("late work then a turn in a pump", None, &|app| {
            write_late("pump.txt");
            still_remote.set(ssh_active(app));
        });
        let end = sweep.finish();
        assert!(still_remote.get(), "the act leaves the window remote");
        assert!(
            TURNED_IN_PUMP.load(std::sync::atomic::Ordering::SeqCst),
            "the pump made the window local"
        );
        for (row, got, name) in [
            ("late work by a thread of make", &made, "make.txt"),
            ("late work then a turn in a pump", &pumped, "pump.txt"),
        ] {
            let text = format!("own folder created {}", work.join(name).display());
            if !has(got, &text) {
                bad.push(format!("{row}: {got:?} {end:?}"));
            }
        }
    }

    // A thread a remote step left running (its window closed remote) that writes under
    // `<state>/late-work` while the next step, a local one, runs: still the remote window's.
    {
        let m = Machine::new(Layout::Home);
        let host = Host::serving(&m);
        let sweep = Sweep::new(&m, &host);
        let work = m.decoy.join(".local/state/vr-ide").join(LATE);
        let ended_remote = Cell::new(false);
        let left = sweep.step("late work left by a remote step", None, &|app| {
            let t = work.clone();
            std::thread::spawn(move || {
                std::thread::sleep(hold);
                std::fs::create_dir_all(&t).unwrap();
                std::fs::write(t.join("late.txt"), "written here\n").unwrap();
            });
            ended_remote.set(ssh_active(app));
        });
        let early = work.join("late.txt").exists();
        let landed = Cell::new(false);
        let later = sweep.step_in("local after a remote thread", None, &local_app, &|app| {
            assert!(!ssh_active(app), "a local window");
            let until = Instant::now() + ANSWER;
            while !work.join("late.txt").exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            landed.set(work.join("late.txt").exists());
        });
        let end = sweep.finish();
        assert!(ended_remote.get(), "the remote step's window stays remote");
        assert!(!early, "the name lands after the remote step's check");
        assert!(
            landed.get(),
            "the name lands by the end of the local step's act"
        );
        let name = format!("own folder created {}", work.join("late.txt").display());
        if !has(&later, &name) {
            bad.push(format!(
                "local after a remote thread: {left:?} {later:?} {end:?}"
            ));
        }
    }

    assert!(bad.is_empty(), "rows that missed:\n{}", bad.join("\n"));
}

/// A thread a remote step leaves running that outlives the bound is waited for once: the next
/// step pays [`ANSWER`] and reports it by name, a later step neither waits nor reports it
/// again, and both fail closed while it runs.
#[test]
fn remote_guard_waits_once_for_what_outlives_the_bound() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = Mutex::new(None);
    let left = sweep.step("leaves a thread", None, &|_| {
        let s = stop.clone();
        *lock(&worker) = std::thread::Builder::new()
            .name("rg-never-ends".into())
            .spawn(move || {
                while !s.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(10));
                }
            })
            .ok();
    });
    let timed = |what: &str| {
        let t0 = Instant::now();
        let got = sweep.step(what, None, &|_| {});
        (got, t0.elapsed())
    };
    let (first, first_took) = timed("first after");
    let (second, second_took) = timed("second after");
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Some(w) = lock(&worker).take() {
        let _ = w.join();
    }
    let end = sweep.finish();
    let named = "left running past the bound: rg-never-ends/";
    assert!(left.is_empty(), "{left:?}");
    assert!(first_took >= ANSWER, "the first step waits: {first_took:?}");
    assert!(
        second_took < ANSWER,
        "the second step does not wait again: {second_took:?}"
    );
    assert!(has(&first, &format!("first after: {named}")), "{first:?}");
    assert!(!has(&second, named), "reported once: {second:?}");
    assert!(!has(&end, named), "{end:?}");
}

/// The thread of a test libtest starts while a step runs (one test ends, a queued one starts,
/// late under load) waits for [`LOCK`] past the bound and is no window's: no step reports it,
/// whether it is listed in [`TEST_THREADS`] before the step ends or only after. A thread that
/// never took [`serial`] still is reported, though named like a test.
#[test]
fn remote_guard_skips_a_queued_test_thread() {
    let g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let queued = Mutex::new(Vec::new());
    let mut first = Vec::new();
    // At once, and late (listed after the step's window closed, as a slow start would).
    for (what, late) in [("a test starts", 0), ("a test starts late", 400)] {
        first.extend(sweep.step(what, None, &|_| {
            let t = std::thread::Builder::new()
                .name("remote_guard_queued".into())
                .spawn(move || {
                    std::thread::sleep(Duration::from_millis(late));
                    drop(serial());
                });
            lock(&queued).push(t.expect("spawn a queued test thread"));
        }));
    }
    let next = sweep.step("next", None, &|_| {});
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fake = Mutex::new(None);
    let left = sweep.step("leaves a thread named like a test", None, &|_| {
        let s = stop.clone();
        *lock(&fake) = std::thread::Builder::new()
            .name("remote_guard_fake".into())
            .spawn(move || {
                while !s.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(10));
                }
            })
            .ok();
    });
    let after = sweep.step("after the fake", None, &|_| {});
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Some(f) = lock(&fake).take() {
        let _ = f.join();
    }
    let end = sweep.finish();
    drop(host);
    drop(m);
    // The queued threads take LOCK once this test lets it go.
    drop(g);
    for t in lock(&queued).drain(..) {
        let _ = t.join();
    }
    let running = "left running past the bound";
    assert!(!has(&first, running), "{first:?}");
    assert!(
        !has(&next, running),
        "a queued test thread reported: {next:?}"
    );
    assert!(left.is_empty(), "{left:?}");
    assert!(
        has(
            &after,
            &format!("after the fake: {running}: remote_guard_fa")
        ),
        "{after:?}"
    );
    assert!(!has(&end, running), "{end:?}");
}

/// Set by the turn [`Sweep::in_pump`] runs in the pump self-test row.
static TURNED_IN_PUMP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What a step's worker does after the step's own check is reported by the next step as "after
/// <step>", and what lands after the last step by the final check; nothing is cleared unread.
#[test]
fn remote_guard_reports_late_effects_of_a_step() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let host = Host::serving(&m);
    let sweep = Sweep::new(&m, &host);
    let decoy = m.decoy.clone();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let rx = Mutex::new(Some(rx));
    let worker = Mutex::new(None);
    let first = sweep.step("starts a worker", None, &|_| {
        let rx = lock(&rx).take().unwrap();
        let d = decoy.clone();
        *lock(&worker) = Some(std::thread::spawn(move || {
            rx.recv().unwrap();
            std::fs::write(d.join("late.txt"), "late\n").unwrap();
            let _ = std::process::Command::new("git").arg("late").status();
            let _ = vr_fs::ops::create_file(&d.join("late-lib.txt"));
        }));
    });
    assert!(first.is_empty(), "{first:?}");
    tx.send(()).unwrap();
    let _ = lock(&worker).take().unwrap().join();

    let next = sweep.step("next", None, &|_| {});
    assert!(
        has(&next, "after starts a worker: local decoy created"),
        "{next:?}"
    );
    assert!(
        has(
            &next,
            "after starts a worker: started a local program: git late"
        ),
        "{next:?}"
    );
    // The snapshot alarm names the created file by its full decoy path.
    let created = |lines: &[String], at: &str, name: &str| {
        lines.iter().any(|l| {
            l.starts_with(&format!("{at}: local decoy created "))
                && l.ends_with(&format!("/{name}"))
        })
    };
    assert!(
        created(&next, "after starts a worker", "late-lib.txt"),
        "{next:?}"
    );

    // A thread of the last step that acts late: finish waits for it before its check.
    let d = decoy.clone();
    let last = sweep.step("a slow worker", None, &move |_| {
        let d = d.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            let _ = vr_fs::ops::create_file(&d.join("slow.txt"));
        });
    });
    assert!(last.is_empty(), "{last:?}");
    std::fs::write(decoy.join("after.txt"), "after\n").unwrap();
    let end = sweep.finish();
    assert!(
        has(
            &end,
            "after the last step (a slow worker): local decoy created"
        ),
        "{end:?}"
    );
    assert!(
        created(&end, "after the last step (a slow worker)", "slow.txt"),
        "the slow worker's write is waited for: {end:?}"
    );
    assert!(!has(&end, "late.txt"), "already reported: {end:?}");
}

/// A violation nobody read makes the next machine refuse to start instead of vanishing.
#[test]
fn remote_guard_unread_violations_stop_the_next_machine() {
    let _g = serial();
    record_violations();
    lock(&VIOLATIONS).push("place mismatch: left behind".into());
    let made = catch_unwind(|| Machine::new(Layout::Plain));
    let msg = panic_text(made.err().expect("Machine::new refuses").as_ref());
    assert!(msg.contains("left behind"), "{msg}");
    assert!(take_violations().is_empty());
}

/// The `/proc` check fails closed: a task folder without its `children` file panics.
#[test]
#[should_panic(expected = "children: cannot read")]
fn remote_guard_children_check_fails_closed_without_proc_children() {
    let tasks = tempfile::tempdir().unwrap();
    std::fs::create_dir(tasks.path().join("1")).unwrap();
    children_at(tasks.path());
}

/// `sleep 30` started on a thread, its forked child waiting `hold` before its exec, with the pid
/// the child sent before that wait. The pid comes from the child itself, so no other child of
/// this process is taken for it. `spawn` returns after the exec, so it runs on the thread while
/// the test reads the child list; [`end_held`] takes the child back from it.
fn held_sleep(
    sleep: &'static str,
    hold: Duration,
) -> (String, std::thread::JoinHandle<std::process::Child>) {
    held_sleep_env(sleep, hold, &[])
}

/// [`held_sleep`] with `envs` added to the environment `sleep` gets at its exec; until then the
/// forked child shows this process's own.
fn held_sleep_env(
    sleep: &'static str,
    hold: Duration,
    envs: &'static [(&'static str, &'static str)],
) -> (String, std::thread::JoinHandle<std::process::Child>) {
    use std::io::{Read, Write};
    use std::os::unix::process::CommandExt;
    let (mut from_kid, to_test) = std::io::pipe().unwrap();
    let spawner = std::thread::spawn(move || {
        let mut c = std::process::Command::new(sleep);
        c.arg("30").envs(envs.iter().copied());
        // SAFETY: only getpid, one write to a pipe and nanosleep run in the forked child;
        // nothing is allocated.
        unsafe {
            c.pre_exec(move || {
                (&to_test).write_all(&std::process::id().to_le_bytes())?;
                std::thread::sleep(hold);
                Ok(())
            });
        }
        c.spawn().unwrap()
    });
    let mut pid = [0u8; 4];
    from_kid
        .read_exact(&mut pid)
        .expect("the forked child sends its pid");
    (u32::from_le_bytes(pid).to_string(), spawner)
}

/// Kills and reaps the child of [`held_sleep`].
fn end_held(spawner: std::thread::JoinHandle<std::process::Child>) {
    let mut kid = spawner.join().unwrap();
    let _ = kid.kill();
    let _ = kid.wait();
}

/// The command line `list` reports for `pid` (empty when it is not listed).
fn argv_in(list: Vec<(String, String)>, pid: &str) -> String {
    list.into_iter()
        .find(|(p, _)| p == pid)
        .map(|(_, a)| a)
        .unwrap_or_default()
}

/// A child that execs while the child list reads it is reported by the program it then runs,
/// never by this binary's command line: exec changes a child's command line and program file at
/// once, and a read of the two around that moment must not pair the old command line with the
/// new program file. Each round's child execs after a different hold, so its exec lands at
/// spread points of the list's read loop.
#[test]
fn remote_guard_child_list_reads_an_exec_in_one_step() {
    const ROUNDS: u64 = 3000;
    let _g = serial();
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("sleep");
    let tasks = Path::new("/proc/self/task");
    let want = format!("{sleep} 30");
    let mut wrong = Vec::new();
    for round in 0..ROUNDS {
        let hold = Duration::from_micros(200 + round * 7919 % 1500);
        let (pid, spawner) = held_sleep(sleep, hold);
        let argv = argv_in(children_at(tasks), &pid);
        end_held(spawner);
        if argv != want {
            wrong.push(format!("round {round}: {argv}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {ROUNDS} rounds: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
}

/// A child of this binary that execs another program with the askpass socket variable is never
/// taken for the askpass re-exec ([`askpass_image`]): its environment and program file are read
/// around the exec in an order that cannot pair this binary's file with the new program's
/// environment. Each round's child execs after a different hold, and it is looked at over and
/// over until its exec is done.
#[test]
fn remote_guard_askpass_image_reads_an_exec_in_one_step() {
    use std::os::unix::fs::MetadataExt;
    const ROUNDS: u64 = 3000;
    const SOCK: &[(&str, &str)] = &[("VR_IDE_ASKPASS_SOCK", "/nonexistent/askpass.sock")];
    let _g = serial();
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("sleep");
    let has_sock = |env: &[u8]| {
        env.split(|b| *b == 0)
            .any(|v| v.starts_with(b"VR_IDE_ASKPASS_SOCK="))
    };
    assert!(
        !has_sock(&environ("self")),
        "this binary must start without the askpass socket variable"
    );
    let file = |p: &str| std::fs::metadata(p).map(|m| (m.dev(), m.ino())).ok();
    let slept = file(sleep);
    let mut wrong = Vec::new();
    for round in 0..ROUNDS {
        let hold = Duration::from_micros(round * 7919 % 1500);
        let (pid, spawner) = held_sleep_env(sleep, hold, SOCK);
        let exe = format!("/proc/{pid}/exe");
        let until = Instant::now() + ANSWER;
        let mut taken = 0;
        let execed = loop {
            taken += usize::from(askpass_image(&pid));
            if file(&exe) == slept {
                break true;
            }
            if Instant::now() >= until {
                break false;
            }
        };
        // Right after the program file changes, the new image's environment may not be set up
        // yet (it reads empty for a moment).
        let carried = loop {
            let env = environ(&pid);
            if !env.is_empty() || Instant::now() >= until {
                break has_sock(&env);
            }
        };
        end_held(spawner);
        if taken > 0 || !execed || !carried {
            wrong.push(format!(
                "round {round}: taken for the re-exec {taken} times, exec'd {execed}, \
                 variable after the exec {carried}"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {ROUNDS} rounds: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
}

/// A child whose program before and after an exec both carry the askpass socket variable is
/// found carrying it at every look across that exec ([`carries_askpass`]): an environment that
/// reads empty because the read spans the exec, or lands while the new program is set up, is
/// never taken for one without the variable. The looks start once the child runs its own image
/// ([`left_this_image`]), as the child list's do ([`not_execed`]).
#[test]
fn remote_guard_askpass_carry_check_reads_through_an_exec() {
    use std::os::unix::fs::MetadataExt;
    const ROUNDS: u64 = 300;
    let _g = serial();
    let find = |names: [&'static str; 2]| {
        names
            .into_iter()
            .find(|p| Path::new(p).exists())
            .expect("program")
    };
    let (sh, sleep) = (
        find(["/bin/sh", "/usr/bin/sh"]),
        find(["/bin/sleep", "/usr/bin/sleep"]),
    );
    let file = |p: &str| std::fs::metadata(p).map(|m| (m.dev(), m.ino())).ok();
    let slept = file(sleep);
    let mut wrong = Vec::new();
    for round in 0..ROUNDS {
        let mut kid = std::process::Command::new(sh)
            .args(["-c", &format!("exec {sleep} 30")])
            .env("VR_IDE_ASKPASS_SOCK", "/nonexistent/askpass.sock")
            .spawn()
            .unwrap();
        let pid = kid.id().to_string();
        let exe = format!("/proc/{pid}/exe");
        let own = left_this_image(&pid, ANSWER);
        let until = Instant::now() + ANSWER;
        let mut missed = Vec::new();
        let execed = loop {
            let carry = carries_askpass(&pid);
            if carry != Ok(true) {
                missed.push(carry);
            }
            if file(&exe) == slept {
                break true;
            }
            if Instant::now() >= until {
                break false;
            }
        };
        let _ = kid.kill();
        let _ = kid.wait();
        if !missed.is_empty() || !own || !execed {
            wrong.push(format!(
                "round {round}: looks without the variable {missed:?}, own image {own}, \
                 exec'd {execed}"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {ROUNDS} rounds: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
}

/// A child started with an empty environment carries no askpass variable, and the check says
/// so at once rather than reading it again until the bound ([`set_up_empty`]). It is looked at
/// once it runs its own image ([`left_this_image`]), as the child list's checks are.
#[test]
fn remote_guard_askpass_carry_check_takes_an_empty_environment_as_none() {
    let _g = serial();
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("sleep");
    let mut kid = std::process::Command::new(sleep)
        .arg("30")
        .env_clear()
        .spawn()
        .unwrap();
    let pid = kid.id().to_string();
    let own = left_this_image(&pid, ANSWER);
    let t0 = Instant::now();
    let carries = carries_askpass(&pid);
    let took = t0.elapsed();
    let env = environ(&pid);
    let _ = kid.kill();
    let _ = kid.wait();
    assert!(own, "the child still runs this image after {ANSWER:?}");
    assert!(env.is_empty(), "the child's environment: {env:?}");
    assert_eq!(
        carries,
        Ok(false),
        "an empty environment carries no variable"
    );
    assert!(took < Duration::from_secs(1), "took {took:?}");
}

/// A live process whose environment this one may not read (pid 1, another user's) is never
/// taken for one without an askpass variable, and the check says the environment cannot be
/// read rather than that it carried one.
#[test]
fn remote_guard_askpass_carry_check_fails_closed_on_an_unreadable_environment() {
    match read_once(Path::new("/proc/1/environ")) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
        other => {
            eprintln!("skipped: /proc/1/environ is not denied here ({other:?})");
            return;
        }
    }
    let carry = carries_askpass("1");
    assert!(
        carry
            .as_ref()
            .is_err_and(|why| why.starts_with("its environment cannot be read")),
        "{carry:?}"
    );
}

/// A child caught between fork and exec still shows this binary's command line and folder: the
/// child list waits for its exec and reports the program it then runs, and reports one that has
/// not exec'd at the bound as it stands (fail closed). A running child without a command line
/// (as one inside its exec reads) is waited for too, then reported by its program file.
#[test]
fn remote_guard_children_wait_for_a_forked_child_to_exec() {
    use std::os::unix::process::CommandExt;
    let _g = serial();
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("sleep");
    let own = String::from_utf8_lossy(&std::fs::read("/proc/self/cmdline").unwrap())
        .split('\0')
        .filter(|a| !a.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let tasks = Path::new("/proc/self/task");
    let start = |hold: Duration| held_sleep(sleep, hold);
    let argv_of = argv_in;
    let end = end_held;

    let (pid, spawner) = start(Duration::from_millis(500));
    let execed = argv_of(children_at(tasks), &pid);
    end(spawner);
    assert_eq!(execed, format!("{sleep} 30"), "read after its exec");

    let (pid, spawner) = start(Duration::from_secs(2));
    let stuck = argv_of(children_within(tasks, Duration::from_millis(100)), &pid);
    end(spawner);
    assert_eq!(stuck, own, "reported as it stands at the bound");

    // A running shell whose only argument is empty has no command line to show, as a child
    // inside its exec reads; stdin stays open, so it keeps running.
    let mut shell = std::process::Command::new("/bin/sh")
        .arg0("")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let pid = shell.id().to_string();
    let wait = Duration::from_millis(100);
    let t0 = Instant::now();
    let unnamed = argv_of(children_within(tasks, wait), &pid);
    let took = t0.elapsed();
    let _ = shell.kill();
    let _ = shell.wait();
    let file = std::fs::canonicalize("/bin/sh").unwrap();
    assert_eq!(
        unnamed,
        file.display().to_string(),
        "named by its program file"
    );
    assert!(took >= wait, "read again until the bound: {took:?}");
}

/// Threads that end while the lists are read hide no live thread and no live child: each round
/// starts threads that wait, then a newer one that starts a program and stays, and reads
/// [`children_within`] and [`threads`] while the older ones end (the kernel lists threads by
/// position, so an older one ending during a read can leave out a newer one).
#[test]
fn remote_guard_child_list_keeps_children_while_threads_end() {
    const ROUNDS: u64 = 5000;
    let _g = serial();
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("sleep");
    let tasks = Path::new("/proc/self/task");
    let mut missed = Vec::new();
    for round in 0..ROUNDS {
        let (enders, gos): (Vec<_>, Vec<_>) = (0..8u64)
            .map(|i| {
                let (go, wait) = std::sync::mpsc::channel::<()>();
                let after = Duration::from_micros((round * 8 + i) * 37 % 300);
                let ender = std::thread::spawn(move || {
                    let _ = wait.recv();
                    std::thread::sleep(after);
                });
                (ender, go)
            })
            .unzip();
        let (to_test, from_holder) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let kid = std::process::Command::new(sleep).arg("30").spawn().unwrap();
            to_test.send((own_tid(), kid.id().to_string())).unwrap();
            let _ = held.recv();
            kid
        });
        let (tid, pid) = from_holder.recv().unwrap();
        for go in gos {
            let _ = go.send(());
        }
        let listed = children_within(tasks, Duration::ZERO)
            .iter()
            .any(|(p, _)| *p == pid);
        let seen = threads().contains(&tid);
        let _ = release.send(());
        let mut kid = holder.join().unwrap();
        let _ = kid.kill();
        let _ = kid.wait();
        for e in enders {
            e.join().unwrap();
        }
        if !listed || !seen {
            missed.push(format!(
                "round {round}: child listed {listed}, thread listed {seen}"
            ));
        }
    }
    assert!(
        missed.is_empty(),
        "{} of {ROUNDS} rounds: {missed:?}",
        missed.len()
    );
}

/// Spies started at once write whole lines: one per spawn, each with its own folder, so no
/// spawn is merged into another's line and judged by that one's folder.
#[test]
fn remote_guard_spy_lines_stay_whole() {
    let _g = serial();
    let m = Machine::new(Layout::Plain);
    let before = m.spawned().len();
    let dirs: Vec<PathBuf> = (0..32)
        .map(|i| {
            let d = m.server_dir.join(format!("d{i}"));
            std::fs::create_dir_all(&d).unwrap();
            d.canonicalize().unwrap()
        })
        .collect();
    let args: Vec<String> = (0..150).map(|j| format!("a{j:03}")).collect();
    let kids: Vec<_> = dirs
        .iter()
        .map(|d| {
            std::process::Command::new("git")
                .args(&args)
                .current_dir(d)
                .spawn()
                .unwrap()
        })
        .collect();
    for mut k in kids {
        let _ = k.wait();
    }
    let mut got: Vec<_> = m.spawned().into_iter().skip(before).collect();
    got.sort();
    let line = format!("git {}", args.join(" "));
    let mut want: Vec<_> = dirs.iter().map(|d| (d.clone(), line.clone())).collect();
    want.sort();
    assert_eq!(got, want);
}
