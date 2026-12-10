//! The cleanup categories of the Disk Cleanup view (02_plan-cleanup.md §2, D128, D129,
//! USER-4 exception 3).
//!
//! Every category id lives in [`REGISTRY`] with the module that owns it; the janitor owns
//! `team` (USER-14), the view's categories own the rest. A [`Category`] scans read-only and
//! cleans one confirmed item at a time; vr-ide code decides every step (USER-13):
//!
//! - which categories are listed (`off` never is) and which items are preselected
//!   ([`preselected`]: `auto` checked, `ask` unchecked, D128/D129);
//! - which program runs: only an absolute file found on an absolute `PATH` entry, never
//!   sudo, doas, pkexec, su or a set-id file ([`resolve`]), never a shell;
//! - the child's environment, cwd (`<state>/cleanup`), stdin (`/dev/null`), priority (nice
//!   19 / idle IO through [`super::prio`]) and wall limit (the item limit inside the pass's box).
//!
//! A probe that fails, times out or prints more than [`OUT_CAP`] hides its category; one cut
//! short by Stop or the scan box leaves it "not measured".

pub mod docker;
pub mod projects;
pub mod tools;

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use vr_config::CleanupMode;

use super::log::Log;
use super::prio::{self, ChildEnd};
use super::throttle::Throttle;
use super::{Ctx, child_wall};
use crate::supervise::watchdog::Shimmed;

/// Who owns a category id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// The team janitor (`cleanup/janitor.rs`, row DC2): the only unattended work.
    Janitor,
    /// [`docker`] (row DC3).
    Docker,
    /// [`tools`] (row DC4).
    Tools,
    /// [`projects`] (row DC5).
    Projects,
}

/// Every category id in the view's order (= `vr_config::CLEANUP_CATEGORIES`) with its owner.
pub const REGISTRY: [(&str, Owner); 14] = [
    ("team", Owner::Janitor),
    ("docker_dangling", Owner::Docker),
    ("docker_build_cache", Owner::Docker),
    ("docker_stopped", Owner::Docker),
    ("docker_tagged", Owner::Docker),
    ("cargo_targets", Owner::Projects),
    ("node_modules", Owner::Projects),
    ("cargo_registry", Owner::Tools),
    ("gradle", Owner::Tools),
    ("go_cache", Owner::Tools),
    ("pip_cache", Owner::Tools),
    ("npm_cache", Owner::Tools),
    ("pnpm_store", Owner::Tools),
    ("yarn_cache", Owner::Tools),
];

/// The owner of category `id`; None for an id vr-ide does not know.
pub fn owner(id: &str) -> Option<Owner> {
    REGISTRY.iter().find(|(i, _)| *i == id).map(|(_, o)| *o)
}

/// The categories of the Disk Cleanup view, in [`REGISTRY`] order.
pub fn view_categories() -> [&'static dyn Category; 3] {
    [&docker::DOCKER, &projects::Projects, &tools::Tools]
}

/// The category that owns `id` in the view (None for `team` and unknown ids).
pub fn category_of(id: &str) -> Option<&'static dyn Category> {
    view_categories()
        .into_iter()
        .find(|c| c.ids().contains(&id))
}

/// Whether the view lists category `id` at all: `off` never is (D129).
pub fn listed(mode: Option<CleanupMode>) -> bool {
    matches!(mode, Some(CleanupMode::Auto | CleanupMode::Ask))
}

/// Whether items of a category in `mode` start checked (D128/D129: `auto` → checked, `ask` →
/// unchecked). Nothing is removed before the user's confirm either way.
pub fn preselected(mode: Option<CleanupMode>) -> bool {
    mode == Some(CleanupMode::Auto)
}

/// One thing the view lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The category id.
    pub category: &'static str,
    /// What the item is to its category (a docker id; a fixed word for a category-wide row).
    pub key: String,
    /// Display-sanitized text from the tool (names, tags); empty for a category-wide row.
    pub label: String,
    /// How many things the row stands for (images of a category-wide row; 1 otherwise).
    pub count: usize,
    pub bytes: u64,
    /// `bytes` is an estimate ("up to").
    pub up_to: bool,
    /// Seconds since it was last used or made, when the category knows it (the view's age
    /// column, D218): docker's CreatedAt, a project's newest change, a walked cache's newest
    /// change. None when nothing reliable says.
    pub age: Option<u64>,
    /// The exact command that removes it; empty when it is blocked.
    pub argv: Vec<OsString>,
    /// Checked when the view opens.
    pub selected: bool,
    /// Why it cannot be checked.
    pub blocked: Option<String>,
}

/// What a scan found for one category id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// The items (none: nothing to reclaim).
    Items(Vec<Item>),
    /// The category is hidden, with the reason that goes to the log.
    Unavailable(String),
    /// Stop or the scan box came first ("not measured — Rescan").
    NotMeasured,
}

/// One category id's scan result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub id: &'static str,
    pub row: Row,
}

/// How cleaning one item ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The tool's command exited 0.
    Done,
    /// It ran and failed (exit code and the first line of its error output).
    Failed(String),
    /// vr-ide did not run it, and why.
    Refused(String),
    /// Stop came first (before it started, or it was ended).
    Stopped,
    /// The run's box came first.
    NoTime,
}

/// What a category gets for a scan or a run: the pass's context and the environment tools are
/// found in.
#[derive(Clone, Copy)]
pub struct Cx<'a> {
    pub ctx: &'a Ctx,
    pub env: &'a ToolEnv,
}

/// A cleanup category of the view.
pub trait Category: Sync {
    /// The category ids it owns, in [`REGISTRY`] order.
    fn ids(&self) -> &'static [&'static str];
    /// The read-only scan of every listed id it owns, inside the throttle's box.
    fn scan(&self, cx: &Cx, th: &mut Throttle, log: &mut Log) -> Vec<Listing>;
    /// Removes one item the user confirmed, inside the throttle's box.
    fn clean(&self, cx: &Cx, item: &Item, th: &mut Throttle, log: &mut Log) -> Outcome;
    /// A read-only reading taken right before and right after `item` is cleaned (`when`), so
    /// the run reports what really went ([`freed`], AC-D3) rather than the scan's estimate.
    /// None: the category cannot measure it now, or Stop came (the item then reads "not
    /// measured").
    fn reading(
        &self,
        _cx: &Cx,
        _item: &Item,
        _deadline: Instant,
        _when: Moment,
    ) -> Option<Reading> {
        None
    }
    /// The reading runs a tool (seconds, up to a probe's time limit when it hangs): after its
    /// first failure a run takes no more readings of this category.
    fn costly_reading(&self) -> bool {
        false
    }
}

/// When a [`Category::reading`] is taken: right before or right after the item's clean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    Before,
    After,
}

/// A free-space reading at the folder `at`. After the removal the file system is asked first
/// to commit what was deleted (btrfs and ZFS give space back only at a commit); the reading
/// before needs no commit, since [`freed`]'s cap bounds what an uncommitted earlier deletion
/// could add. Stop is never held up by it: the commit ends at Stop, and a reading Stop cut
/// measures nothing.
pub(crate) fn free_reading(cx: &Cx, at: &Path, when: Moment) -> Option<Reading> {
    let stopped = || cx.ctx.stop.load(Ordering::Relaxed);
    if when == Moment::After && !stopped() {
        cx.ctx.probes.commit_frees(at, &cx.ctx.stop);
    }
    if stopped() {
        return None;
    }
    cx.ctx.probes.free_bytes(at).map(Reading::Free)
}

/// What [`Category::reading`] measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// Free bytes of the file system that holds the item: it grows by what was freed.
    Free(u64),
    /// Bytes the tool itself reports for the item's kind (`docker system df`), and the endpoint
    /// that reported them: it shrinks by what was freed.
    Used(u64, String),
}

/// What removing `item` freed, from two readings of the same kind (a tool's report: from the
/// same endpoint); None when either is missing or they do not match. The difference is capped
/// at what the item holds (its exact or "up to" size), since space something else freed on the
/// same disk or daemon meanwhile is not the item's; a docker item docker could not size has no
/// cap. A reading that went the wrong way (another writer) reads 0, never a negative or wrapped
/// size. Space a file system gives back after the reading (past the commit the reading asks
/// for) can still make it smaller than what went.
pub fn freed(item: &Item, before: Option<&Reading>, after: Option<&Reading>) -> Option<u64> {
    let delta = match (before?, after?) {
        (Reading::Free(b), Reading::Free(a)) => a.saturating_sub(*b),
        (Reading::Used(b, x), Reading::Used(a, y)) if x == y => b.saturating_sub(*a),
        _ => return None,
    };
    Some(if size_unknown(item) {
        delta
    } else {
        delta.min(item.bytes)
    })
}

/// A docker item docker could not size (listed "size unknown", 0 bytes).
pub fn size_unknown(item: &Item) -> bool {
    item.bytes == 0 && owner(item.category) == Some(Owner::Docker)
}

// ---- children -------------------------------------------------------------------------------

/// Most a probe may print; more hides its category.
pub const OUT_CAP: usize = 1 << 20;
/// Error output of an action kept for the log.
pub const ERR_CAP: usize = 4096;
/// A shim wall a little past the waiter's deadline, so the waiter (which knows why it ended
/// the child) always acts first.
const SHIM_SLACK: Duration = Duration::from_secs(1);

/// Programs never run, whatever they are called through (SEC-C2).
pub const REFUSED_PROGRAMS: [&str; 5] = ["sudo", "doas", "pkexec", "su", "run0"];

/// Variables a child keeps from vr-ide's environment (where tools find the user's own setup).
/// Everything else is dropped: GIT_*, CARGO_TARGET_DIR, CARGO_BUILD_TARGET_DIR,
/// RUSTUP_TOOLCHAIN, GOFLAGS, RUSTC_WRAPPER, CARGO_BUILD_RUSTC_WRAPPER and the rest.
const PASS_VARS: [&str; 24] = [
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_CONFIG",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "GOPATH",
    "GOCACHE",
    "GOMODCACHE",
    "PIP_CACHE_DIR",
    "npm_config_cache",
    "PNPM_HOME",
    "YARN_CACHE_FOLDER",
    "GRADLE_USER_HOME",
];

/// Variables every child gets (02_plan-cleanup.md §2): no prompt, no download, no telemetry,
/// no colour.
const FIXED_VARS: [(&str, &str); 18] = [
    ("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0"),
    ("COREPACK_ENABLE_NETWORK", "0"),
    ("NO_UPDATE_NOTIFIER", "1"),
    ("npm_config_update_notifier", "false"),
    ("npm_config_fund", "false"),
    ("npm_config_audit", "false"),
    ("YARN_ENABLE_TELEMETRY", "0"),
    ("PIP_DISABLE_PIP_VERSION_CHECK", "1"),
    ("PIP_NO_INPUT", "1"),
    ("GOTOOLCHAIN", "local"),
    ("GOPROXY", "off"),
    ("CARGO_NET_OFFLINE", "true"),
    ("RUSTUP_AUTO_INSTALL", "0"),
    ("DOCKER_CLI_HINTS", "false"),
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
    ("LC_MESSAGES", "C"),
    ("PAGER", "cat"),
];

/// Variables only probes get.
const PROBE_VARS: [(&str, &str); 1] = [("npm_config_offline", "true")];

/// The environment tools are found in and children are built from (vr-ide's own, or a fixed
/// one in tests).
#[derive(Debug, Clone, Default)]
pub struct ToolEnv {
    vars: Vec<(OsString, OsString)>,
    /// Values a category pinned for its children (set last, over everything else).
    pinned: Vec<(OsString, OsString)>,
}

impl ToolEnv {
    /// vr-ide's environment.
    pub fn from_process() -> ToolEnv {
        ToolEnv {
            vars: std::env::vars_os().collect(),
            pinned: Vec::new(),
        }
    }

    pub fn from_vars<K: Into<OsString>, V: Into<OsString>>(
        vars: impl IntoIterator<Item = (K, V)>,
    ) -> ToolEnv {
        ToolEnv {
            vars: vars
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
            pinned: Vec::new(),
        }
    }

    /// The same environment with `set` pinned for every child and `unset` never passed.
    pub fn pin(&self, set: &[(&str, &OsStr)], unset: &[&str]) -> ToolEnv {
        let gone = |k: &OsString| set.iter().any(|(s, _)| k == s) || unset.iter().any(|u| k == u);
        let mut pinned: Vec<(OsString, OsString)> = self
            .pinned
            .iter()
            .filter(|(k, _)| !gone(k))
            .cloned()
            .collect();
        pinned.extend(
            set.iter()
                .map(|(k, v)| (OsString::from(k), (*v).to_owned())),
        );
        ToolEnv {
            vars: self
                .vars
                .iter()
                .filter(|(k, _)| !gone(k))
                .cloned()
                .collect(),
            pinned,
        }
    }

    /// The value of `key` (a set but empty value counts as unset).
    pub fn get(&self, key: &str) -> Option<&OsStr> {
        self.vars
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_os_str())
            .filter(|v| !v.is_empty())
    }

    /// The absolute `PATH` entries, in order; relative ones are never searched.
    pub fn path_dirs(&self) -> Vec<PathBuf> {
        self.get("PATH")
            .map(|p| {
                std::env::split_paths(p)
                    .filter(|d| d.is_absolute())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A child's whole environment: [`PASS_VARS`] from this one, `PATH` of its absolute
    /// entries, then the fixed values (and the probe-only ones for a probe).
    pub fn child_vars(&self, probe: bool) -> Vec<(OsString, OsString)> {
        let mut out: Vec<(OsString, OsString)> = PASS_VARS
            .iter()
            .filter_map(|k| self.get(k).map(|v| (OsString::from(k), v.to_owned())))
            .collect();
        if let Ok(p) = std::env::join_paths(self.path_dirs()) {
            out.push(("PATH".into(), p));
        }
        let fixed = FIXED_VARS.iter().chain(PROBE_VARS.iter().filter(|_| probe));
        out.extend(fixed.map(|(k, v)| (OsString::from(k), OsString::from(v))));
        out.extend(self.pinned.iter().cloned());
        out
    }
}

/// Whether `name` is a program that raises privileges.
fn refused_name(name: Option<&OsStr>) -> bool {
    name.and_then(OsStr::to_str)
        .is_some_and(|n| REFUSED_PROGRAMS.contains(&n))
}

/// The program `name` on an absolute `PATH` entry of `env`: an executable regular file that is
/// neither set-id nor (through any link) sudo, doas, pkexec, su or run0. The error says why
/// the category is unavailable.
pub fn resolve(env: &ToolEnv, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.contains('/') || refused_name(Some(OsStr::new(name))) {
        return Err(format!("{name}: refused"));
    }
    for dir in env.path_dirs() {
        let p = dir.join(name);
        let Ok(md) = std::fs::metadata(&p) else {
            continue;
        };
        let mode = md.permissions().mode();
        if !md.is_file() || mode & 0o111 == 0 {
            continue;
        }
        let real = std::fs::canonicalize(&p).map_err(|e| format!("{name}: {e}"))?;
        if refused_name(real.file_name()) {
            return Err(format!(
                "{name} runs through {}: refused (sudo is never used)",
                real.display()
            ));
        }
        if mode & 0o6000 != 0 {
            return Err(format!("{name} is a set-id program: refused"));
        }
        return Ok(p);
    }
    Err(format!("{name} is not installed"))
}

/// The argv a child may run: an absolute program that is not a privilege tool, no argument
/// naming one.
fn check_argv(argv: &[OsString]) -> Result<(), String> {
    let Some(prog) = argv.first().map(Path::new) else {
        return Err("no command".into());
    };
    if !prog.is_absolute() {
        return Err("the program is not an absolute path".into());
    }
    if refused_name(prog.file_name()) || argv.iter().any(|a| refused_name(Some(a.as_os_str()))) {
        return Err("a privilege tool is never run".into());
    }
    Ok(())
}

/// `argv` below the shim at low priority with the wall limit `wall`: cwd `<state>/cleanup`,
/// stdin, stdout and stderr `/dev/null`, the environment [`ToolEnv::child_vars`] only.
pub fn command(cx: &Cx, argv: &[OsString], wall: Duration, probe: bool) -> Shimmed {
    let mut cmd = prio::command(argv, wall + SHIM_SLACK);
    // What the shim layer set itself stays (test builds pass the argv this way).
    let own: Vec<(OsString, OsString)> = cmd
        .get_envs()
        .filter_map(|(k, v)| Some((k.to_owned(), v?.to_owned())))
        .collect();
    cmd.env_clear()
        .envs(own)
        .envs(cx.env.child_vars(probe))
        .current_dir(&cx.ctx.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

/// How a child run through [`exec`] went.
#[derive(Debug)]
pub struct Ran {
    pub end: ChildEnd,
    /// Captured output (stdout of a probe, stderr of an action), at most the cap.
    pub out: Vec<u8>,
    /// More than the cap was printed.
    pub over: bool,
    /// The item limit was cut by the pass's box.
    pub boxed: bool,
    /// The output pipe was still open when the wait for it ended (a process the child left
    /// behind holds it); `out` is then empty.
    pub open: bool,
}

/// Reads `r` to its end, keeping the first `cap` bytes (the rest is drained so the child never
/// blocks on a full pipe).
fn read_capped(mut r: impl Read, cap: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut over = false;
    let mut buf = [0u8; 8192];
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let room = cap.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
                over |= n > room;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    (kept, over)
}

/// The reader's result after the child exited. A process the child left behind may hold the
/// pipe open: the reader gets `grace` from the exit (so output of a probe that ended just
/// before its limit is kept), bounded only by the pass `deadline`, then is left behind.
fn collect(
    rx: &std::sync::mpsc::Receiver<(Vec<u8>, bool)>,
    deadline: Instant,
    grace: Duration,
) -> (Vec<u8>, bool, bool) {
    let until = deadline.min(Instant::now() + grace);
    match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        Ok((out, over)) => (out, over, false),
        Err(_) => (Vec::new(), false, true),
    }
}

/// Runs `argv` (see [`command`]) for at most `limit`, never past `deadline` (the pass's box,
/// SIGKILL included), ending it on Stop. A probe's stdout is captured up to [`OUT_CAP`], an
/// action's stderr up to [`ERR_CAP`].
pub fn exec(
    cx: &Cx,
    argv: &[OsString],
    limit: Duration,
    deadline: Instant,
    probe: bool,
) -> Result<Ran, String> {
    exec_with(cx, argv, limit, deadline, probe, !probe, &|| false)
}

/// [`exec`] keeping stderr (`stderr`) or stdout, with `halt` asked next to Stop: true ends the
/// child as Stop does (`ChildEnd::Ended { by_stop: true, .. }`).
fn exec_with(
    cx: &Cx,
    argv: &[OsString],
    limit: Duration,
    deadline: Instant,
    probe: bool,
    stderr: bool,
    halt: &dyn Fn() -> bool,
) -> Result<Ran, String> {
    check_argv(argv)?;
    let now = Instant::now();
    let room = child_wall(now, deadline).ok_or("no time left in the box")?;
    let wall = room.min(limit);
    let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut cmd = command(cx, argv, wall, probe);
    let cap = if probe { OUT_CAP } else { ERR_CAP };
    if stderr {
        cmd.stderr(writer);
    } else {
        cmd.stdout(writer);
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("vr-cleanup-out".into())
        .spawn(move || {
            let _ = tx.send(read_capped(reader, cap));
        })
        .map_err(|e| e.to_string())?;
    let stop = &cx.ctx.stop;
    let end = prio::run(&cx.ctx.dog, &mut cmd, now + wall, &|| {
        stop.load(Ordering::Relaxed) || halt()
    });
    // The command holds the pipe's write end: dropping it lets the reader see the end.
    drop(cmd);
    let (out, over, open) = collect(&rx, deadline, prio::TERM_GRACE);
    Ok(Ran {
        end: end.map_err(|e| e.to_string())?,
        out,
        over,
        boxed: wall < limit,
        open,
    })
}

/// Why a probe gave nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeErr {
    /// Stop or the scan box came first: "not measured".
    Cut,
    /// It failed or printed too much: the category is hidden.
    Failed(String),
    /// It ran past its own limit: the category is hidden unless it has a cheaper probe.
    TimedOut(String),
}

impl ProbeErr {
    /// The row a category gets for this error.
    pub fn row(self) -> Row {
        match self {
            ProbeErr::Cut => Row::NotMeasured,
            ProbeErr::Failed(why) | ProbeErr::TimedOut(why) => Row::Unavailable(why),
        }
    }
}

/// No child fits before `deadline` any more.
fn no_room(deadline: Instant) -> bool {
    child_wall(Instant::now(), deadline).is_none()
}

/// Runs a read-only probe with the item limit [`super::ITEM_PROBE`] (see [`probe_for`]).
pub fn probe(cx: &Cx, argv: &[OsString], deadline: Instant) -> Result<Vec<u8>, ProbeErr> {
    probe_for(cx, argv, super::ITEM_PROBE, deadline)
}

/// Runs a read-only probe for at most `limit` and returns its stdout (exit 0, within the
/// limits).
pub fn probe_for(
    cx: &Cx,
    argv: &[OsString],
    limit: Duration,
    deadline: Instant,
) -> Result<Vec<u8>, ProbeErr> {
    probe_out(cx, argv, limit, deadline, false)
}

/// [`probe_for`] for a tool that prints its answer on stderr (cargo's status lines); stdout
/// is not kept.
pub fn probe_stderr_for(
    cx: &Cx,
    argv: &[OsString],
    limit: Duration,
    deadline: Instant,
) -> Result<Vec<u8>, ProbeErr> {
    probe_out(cx, argv, limit, deadline, true)
}

fn probe_out(
    cx: &Cx,
    argv: &[OsString],
    limit: Duration,
    deadline: Instant,
    stderr: bool,
) -> Result<Vec<u8>, ProbeErr> {
    let what = super::log::quote_argv(argv);
    let cut = || no_room(deadline) || cx.ctx.stop.load(Ordering::Relaxed);
    let ran = exec_with(cx, argv, limit, deadline, true, stderr, &|| false).map_err(|e| {
        if cut() {
            ProbeErr::Cut
        } else {
            ProbeErr::Failed(format!("{what}: {e}"))
        }
    })?;
    match ran.end {
        ChildEnd::Exited(0) if ran.open && cut() => Err(ProbeErr::Cut),
        ChildEnd::Exited(0) if ran.open => Err(ProbeErr::Failed(format!(
            "{what}: its output stayed open after it exited"
        ))),
        ChildEnd::Exited(0) if !ran.over => Ok(ran.out),
        ChildEnd::Exited(0) => Err(ProbeErr::Failed(format!(
            "{what}: printed more than {OUT_CAP} bytes"
        ))),
        ChildEnd::Exited(c) => Err(ProbeErr::Failed(format!("{what}: exited with {c}"))),
        ChildEnd::Ended { by_stop: true, .. } => Err(ProbeErr::Cut),
        ChildEnd::Ended { .. } if ran.boxed => Err(ProbeErr::Cut),
        ChildEnd::Ended { .. } => Err(ProbeErr::TimedOut(format!("{what}: timed out"))),
    }
}

/// Runs a confirmed action for at most `limit` inside `deadline`.
pub fn act(cx: &Cx, argv: &[OsString], limit: Duration, deadline: Instant) -> Outcome {
    act_halting(cx, argv, limit, deadline, &|| false)
}

/// [`act`] that also ends the child when `halt()` turns true (asked with Stop, every 50 ms);
/// such an end reads `Outcome::Stopped`, and the caller that owns `halt` tells why.
pub fn act_halting(
    cx: &Cx,
    argv: &[OsString],
    limit: Duration,
    deadline: Instant,
    halt: &dyn Fn() -> bool,
) -> Outcome {
    let ran = match exec_with(cx, argv, limit, deadline, false, true, halt) {
        Ok(r) => r,
        Err(_) if cx.ctx.stop.load(Ordering::Relaxed) => return Outcome::Stopped,
        Err(_) if no_room(deadline) => return Outcome::NoTime,
        Err(e) => return Outcome::Refused(e),
    };
    match ran.end {
        ChildEnd::Exited(0) => Outcome::Done,
        ChildEnd::Exited(c) => {
            let text = String::from_utf8_lossy(&ran.out);
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            Outcome::Failed(format!("exit {c}: {}", display(first)))
        }
        ChildEnd::Ended { by_stop: true, .. } => Outcome::Stopped,
        ChildEnd::Ended { .. } if ran.boxed => Outcome::NoTime,
        ChildEnd::Ended { code, .. } => Outcome::Failed(format!("timed out (exit {code})")),
    }
}

/// Longest text taken from a tool for display.
pub const LABEL_MAX: usize = 200;

/// Tool text made safe to show: control and direction characters visible, at most
/// [`LABEL_MAX`] characters.
pub fn display(s: &str) -> String {
    let mut out = crate::ui::safe_text::sanitize(s.trim());
    if let Some((i, _)) = out.char_indices().nth(LABEL_MAX) {
        out.truncate(i);
        out.push('…');
    }
    out
}

/// The log line of a listing.
pub fn listing_line(l: &Listing) -> String {
    match &l.row {
        Row::Items(items) => {
            let bytes = items.iter().fold(0u64, |a, i| a.saturating_add(i.bytes));
            format!("{}: scan: {} item(s), {bytes} bytes", l.id, items.len())
        }
        Row::Unavailable(why) => format!("{}: hidden: {why}", l.id),
        Row::NotMeasured => format!("{}: not measured", l.id),
    }
}

/// Writes the log lines of `listings`.
pub fn log_listings(log: &mut Log, listings: &[Listing]) {
    for l in listings {
        log.line(super::now_secs(), &listing_line(l));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sized(category: &'static str, bytes: u64, up_to: bool) -> Item {
        Item {
            category,
            key: "k".into(),
            label: String::new(),
            count: 1,
            bytes,
            up_to,
            age: None,
            argv: Vec::new(),
            selected: false,
            blocked: None,
        }
    }

    /// AC-D3: freed bytes come from two readings of one kind; a reading that went the wrong
    /// way (another writer) reads 0, a missing or mixed pair reads None.
    #[test]
    fn freed_is_the_difference_of_two_readings_of_one_kind() {
        use Reading::{Free, Used};
        let it = sized("pip_cache", u64::MAX, false);
        let f = |b: Reading, a: Reading| freed(&it, Some(&b), Some(&a));
        let at = |n: u64| Used(n, "unix:///run/docker.sock".into());
        assert_eq!(f(Free(100), Free(350)), Some(250));
        assert_eq!(f(at(900), at(400)), Some(500));
        assert_eq!(f(Free(500), Free(100)), Some(0));
        assert_eq!(f(at(100), at(u64::MAX)), Some(0));
        assert_eq!(f(Free(0), Free(u64::MAX)), Some(u64::MAX));
        assert_eq!(freed(&it, None, Some(&Free(1))), None);
        assert_eq!(freed(&it, Some(&at(1)), None), None);
        assert_eq!(f(Free(1), at(1)), None);
    }

    /// Review DC M2: a measured size is never more than the item could free (its exact or "up
    /// to" size), whatever else freed space on the disk or the daemon meanwhile; only a docker
    /// item docker could not size has no cap.
    #[test]
    fn freed_never_exceeds_what_the_item_holds() {
        use Reading::{Free, Used};
        let at = |n: u64| Used(n, "unix:///run/docker.sock".into());
        let exact = sized("cargo_targets", 5 << 30, false);
        assert_eq!(
            freed(&exact, Some(&Free(10 << 30)), Some(&Free(40 << 30))),
            Some(5 << 30),
            "another writer freed 25 GiB more on that disk"
        );
        assert_eq!(
            freed(&exact, Some(&Free(10 << 30)), Some(&Free(12 << 30))),
            Some(2 << 30)
        );
        let up_to = sized("docker_dangling", 300 << 20, true);
        assert_eq!(
            freed(&up_to, Some(&at(2 << 30)), Some(&at(0))),
            Some(300 << 20)
        );
        let unknown = sized("docker_stopped", 0, false);
        assert!(size_unknown(&unknown) && !size_unknown(&sized("pip_cache", 0, false)));
        assert_eq!(freed(&unknown, Some(&at(50)), Some(&at(20))), Some(30));
        // An exact 0 B item frees 0 B, however much the disk gained.
        let empty = sized("pip_cache", 0, false);
        assert_eq!(freed(&empty, Some(&Free(1)), Some(&Free(9))), Some(0));
    }

    /// Review DC minor: two docker reports from different endpoints (a `docker context use`
    /// during the run) never make a difference.
    #[test]
    fn freed_needs_both_reports_from_one_endpoint() {
        let it = sized("docker_tagged", 1 << 30, true);
        let a = Reading::Used(900, "unix:///run/docker.sock".into());
        let b = Reading::Used(100, "unix:///home/u/.docker/desktop/docker.sock".into());
        assert_eq!(freed(&it, Some(&a), Some(&b)), None);
        assert_eq!(freed(&it, Some(&a), Some(&a.clone())), Some(0));
    }

    #[test]
    fn the_registry_holds_every_settings_id_once_with_its_owner() {
        let ids: Vec<&str> = REGISTRY.iter().map(|(i, _)| *i).collect();
        assert_eq!(ids, vr_config::CLEANUP_CATEGORIES, "same ids, same order");
        assert_eq!(owner("team"), Some(Owner::Janitor));
        assert_eq!(owner("docker_volumes"), None);
        assert!(
            category_of("team").is_none(),
            "the janitor is not a view category"
        );
        let mut seen: Vec<&str> = Vec::new();
        for c in view_categories() {
            for id in c.ids() {
                assert!(!seen.contains(id), "{id} owned twice");
                seen.push(id);
                let want = match owner(id) {
                    Some(Owner::Docker) => docker::IDS.contains(id),
                    Some(Owner::Tools) => tools::IDS.contains(id),
                    Some(Owner::Projects) => projects::IDS.contains(id),
                    _ => false,
                };
                assert!(want, "{id} in the wrong module");
                assert_eq!(category_of(id).unwrap().ids(), c.ids());
            }
        }
        let mut all = seen.clone();
        all.push("team");
        all.sort_unstable();
        let mut want = vr_config::CLEANUP_CATEGORIES.to_vec();
        want.sort_unstable();
        assert_eq!(all, want, "every id has exactly one owner");
    }

    #[test]
    fn auto_starts_checked_ask_unchecked_and_off_is_never_listed() {
        use CleanupMode::{Ask, Auto, Off};
        assert!(listed(Some(Auto)) && preselected(Some(Auto)));
        assert!(listed(Some(Ask)) && !preselected(Some(Ask)));
        assert!(!listed(Some(Off)) && !preselected(Some(Off)));
        assert!(!listed(None) && !preselected(None));
        // D128: regenerable categories default to auto, data-holding ones to ask.
        let s = vr_config::CleanupSettings::default();
        for id in ["docker_dangling", "docker_build_cache"] {
            assert!(preselected(s.mode(id)), "{id}");
        }
        for id in ["docker_stopped", "docker_tagged"] {
            assert!(listed(s.mode(id)) && !preselected(s.mode(id)), "{id}");
        }
    }

    #[test]
    fn a_child_gets_a_fixed_environment_and_only_absolute_path_entries() {
        let env = ToolEnv::from_vars([
            ("PATH", "rel/bin:/usr/bin::/bin"),
            ("HOME", "/home/u"),
            ("GIT_DIR", "/x/.git"),
            ("GIT_WORK_TREE", "/x"),
            ("CARGO_TARGET_DIR", "/t"),
            ("CARGO_BUILD_TARGET_DIR", "/t"),
            ("RUSTUP_TOOLCHAIN", "nightly"),
            ("GOFLAGS", "-mod=mod"),
            ("RUSTC_WRAPPER", "sccache"),
            ("LD_PRELOAD", "/evil.so"),
            ("DOCKER_HOST", "unix:///run/docker.sock"),
            ("TERM", "xterm-256color"),
        ]);
        assert_eq!(
            env.path_dirs(),
            [PathBuf::from("/usr/bin"), PathBuf::from("/bin")]
        );
        let vars = env.child_vars(false);
        let get = |k: &str| {
            vars.iter()
                .filter(|(n, _)| n == k)
                .map(|(_, v)| v.to_str().unwrap())
                .collect::<Vec<_>>()
        };
        for gone in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_TARGET_DIR",
            "RUSTUP_TOOLCHAIN",
            "GOFLAGS",
            "RUSTC_WRAPPER",
            "LD_PRELOAD",
            "npm_config_offline",
        ] {
            assert!(get(gone).is_empty(), "{gone}");
        }
        assert_eq!(get("PATH"), ["/usr/bin:/bin"]);
        assert_eq!(get("HOME"), ["/home/u"]);
        assert_eq!(get("DOCKER_HOST"), ["unix:///run/docker.sock"]);
        assert_eq!(get("TERM"), ["dumb"], "one fixed value, never the user's");
        assert_eq!(get("DOCKER_CLI_HINTS"), ["false"]);
        assert_eq!(get("CARGO_NET_OFFLINE"), ["true"]);
        let probe = env.child_vars(true);
        assert!(
            probe
                .iter()
                .any(|(k, v)| k == "npm_config_offline" && v == "true")
        );
    }

    #[test]
    fn pinned_values_replace_the_users_and_unset_ones_are_never_passed() {
        let env = ToolEnv::from_vars([
            ("PATH", "/usr/bin"),
            ("DOCKER_HOST", "unix:///elsewhere.sock"),
            ("DOCKER_CONTEXT", "remote"),
            ("BUILDX_BUILDER", "ci"),
        ]);
        let pinned = env.pin(
            &[
                ("DOCKER_HOST", OsStr::new("unix:///checked.sock")),
                ("BUILDX_BUILDER", OsStr::new("ctx")),
            ],
            &["DOCKER_CONTEXT"],
        );
        let vars = pinned.child_vars(true);
        let get = |k: &str| {
            vars.iter()
                .filter(|(n, _)| n == k)
                .map(|(_, v)| v.to_str().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(get("DOCKER_HOST"), ["unix:///checked.sock"]);
        assert_eq!(get("BUILDX_BUILDER"), ["ctx"]);
        assert!(get("DOCKER_CONTEXT").is_empty());
        assert_eq!(get("PATH"), ["/usr/bin"]);
        assert_eq!(
            pinned.get("DOCKER_HOST"),
            None,
            "only children see pinned values"
        );
        assert!(
            env.child_vars(true)
                .iter()
                .all(|(k, _)| k != "BUILDX_BUILDER")
        );
    }

    #[test]
    fn programs_come_only_from_absolute_path_entries_and_never_raise_privileges() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let (abs, rel) = (tmp.path().join("abs"), tmp.path().join("rel"));
        std::fs::create_dir_all(&abs).unwrap();
        std::fs::create_dir_all(&rel).unwrap();
        let exe = |p: &Path| {
            std::fs::write(p, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        exe(&rel.join("tool"));
        exe(&abs.join("doas"));
        symlink(abs.join("doas"), abs.join("wrapped")).unwrap();
        std::fs::write(abs.join("plain"), "data").unwrap();
        let path = format!("rel:{}", abs.display());
        let env = ToolEnv::from_vars([("PATH", path.as_str())]);
        assert!(resolve(&env, "tool").unwrap_err().contains("not installed"));
        assert!(
            resolve(&env, "plain")
                .unwrap_err()
                .contains("not installed")
        );
        for refused in ["sudo", "doas", "pkexec", "su", "run0", "a/b", ""] {
            assert!(resolve(&env, refused).is_err(), "{refused}");
        }
        assert!(resolve(&env, "wrapped").unwrap_err().contains("refused"));
        exe(&abs.join("ok"));
        assert_eq!(resolve(&env, "ok"), Ok(abs.join("ok")));
        assert!(check_argv(&[OsString::from("ok")]).is_err(), "relative");
        assert!(check_argv(&[OsString::from("/usr/bin/sudo"), "x".into()]).is_err());
        assert!(check_argv(&[OsString::from("/usr/bin/env"), "sudo".into()]).is_err());
        assert!(check_argv(&[OsString::from("/usr/bin/docker"), "ps".into()]).is_ok());
    }

    #[test]
    fn a_reader_gets_the_grace_from_the_exit_bounded_only_by_the_pass_deadline() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let _ = tx.send((b"late".to_vec(), false));
        });
        // The child's own wall is long gone; the pass deadline is far: the late output is kept.
        let far = Instant::now() + Duration::from_secs(60);
        let got = collect(&rx, far, Duration::from_secs(5));
        assert_eq!(got, (b"late".to_vec(), false, false));
        t.join().unwrap();
        // The deadline still bounds the wait.
        let (_tx, rx) = std::sync::mpsc::sync_channel::<(Vec<u8>, bool)>(1);
        let t0 = Instant::now();
        let soon = Instant::now() + Duration::from_millis(100);
        let got = collect(&rx, soon, Duration::from_secs(5));
        assert_eq!(got, (Vec::new(), false, true));
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn captured_output_keeps_the_cap_and_drains_the_rest() {
        let data = vec![b'x'; 10_000];
        assert_eq!(read_capped(&data[..], 4096), (vec![b'x'; 4096], true));
        assert_eq!(read_capped(&data[..100], 4096), (vec![b'x'; 100], false));
        assert_eq!(display("a\u{1b}[2Jb"), "a^[[2Jb");
        assert_eq!(display(&"é".repeat(300)).chars().count(), LABEL_MAX + 1);
    }
}
