//! Language tool caches (02_plan-cleanup.md §2 rows `cargo_registry` .. `yarn_cache`, AC-C3,
//! D128, D129, USER-4 exception 3).
//!
//! Only each tool's own command runs, and only these: `cargo clean gc`, `go clean -cache`,
//! `pip cache purge`, `npm cache verify`, `pnpm store prune`, `yarn cache clean`. Gradle has no
//! such command: its cache is listed with its size for information and never removed. vr-ide
//! deletes no cache file itself. A tool that is not installed hides its category and nothing
//! runs for it; sudo is never used ([`super::resolve`], [`FORBIDDEN_ARGS`]).
//!
//! Probes are read-only: the tool names its cache folder (`go env GOCACHE`, `pip cache dir`,
//! `npm config get cache`, `pnpm store path`, `yarn cache dir`) and vr-ide sizes it with
//! [`fsx::walk`]; cargo sizes what gc would remove (`cargo clean gc --dry-run`, "up to"). An
//! item is blocked while its tool runs; a running `cargo clean gc` is ended when a cargo or
//! rustc process starts (Rev 2.1 m9: the cache is regenerable, the build wins).
//!
//! npm and pnpm drop only unreferenced data and start checked; whole-cache wipes (go, pip,
//! yarn) and cargo gc start unchecked (D128). Nothing runs before the user's confirm (D129).

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::{
    Category, Cx, Item, Listing, Outcome, ProbeErr, Row, ToolEnv, act_halting, display, listed,
    log_listings, preselected, probe_for, probe_stderr_for, resolve,
};
use crate::cleanup::fsx::{self, WalkOpts};
use crate::cleanup::log::{Log, quote_argv};
use crate::cleanup::throttle::{Gate, Throttle};
use crate::cleanup::{ITEM_CACHE, ITEM_PROBE, now_secs, procscan};

pub const CARGO_REGISTRY: &str = "cargo_registry";
pub const GRADLE: &str = "gradle";
pub const GO_CACHE: &str = "go_cache";
pub const PIP_CACHE: &str = "pip_cache";
pub const NPM_CACHE: &str = "npm_cache";
pub const PNPM_STORE: &str = "pnpm_store";
pub const YARN_CACHE: &str = "yarn_cache";

/// The ids this module owns, in the registry's order.
pub const IDS: [&str; 7] = [
    CARGO_REGISTRY,
    GRADLE,
    GO_CACHE,
    PIP_CACHE,
    NPM_CACHE,
    PNPM_STORE,
    YARN_CACHE,
];

/// The key of a tool row: every row stands for the tool's whole cache command.
pub const WHOLE: &str = "all";

/// Arguments no tool command of vr-ide ever carries: privilege tools, forced or global wipes,
/// removal of installed programs or downloaded sources (SEC-C1, SEC-C2).
pub const FORBIDDEN_ARGS: [&str; 18] = [
    "sudo",
    "doas",
    "pkexec",
    "su",
    "run0",
    "--force",
    "-f",
    "--all",
    "-a",
    "-g",
    "--global",
    "-i",
    "-r",
    "-modcache",
    "-fuzzcache",
    "uninstall",
    "remove",
    "rm",
];

/// Why the gradle row cannot be checked.
pub const GRADLE_INFO: &str = "listed for information: gradle has no command that cleans its \
                               cache, and vr-ide never deletes it itself";

/// How one tool category is found, sized and cleaned.
struct Tool {
    id: &'static str,
    /// Program names tried in order on `PATH`.
    programs: &'static [&'static str],
    /// The read-only probe's arguments.
    probe: &'static [&'static str],
    /// The part of the named folder that is sized (npm keeps its cache in `_cacache`).
    sub: Option<&'static str>,
    /// The confirmed command's arguments (02_plan-cleanup.md §2, exactly).
    action: &'static [&'static str],
    /// The command empties the whole cache (the size is what goes); otherwise it drops only
    /// what is unused and the size is "up to".
    whole: bool,
    /// Programs that block the item while they run.
    busy: &'static [&'static str],
}

const TOOLS: [Tool; 6] = [
    Tool {
        id: CARGO_REGISTRY,
        programs: &["cargo"],
        probe: &["clean", "gc", "--dry-run"],
        sub: None,
        action: &["clean", "gc"],
        whole: false,
        busy: &["cargo", "rustc"],
    },
    Tool {
        id: GO_CACHE,
        programs: &["go"],
        probe: &["env", "GOCACHE"],
        sub: None,
        action: &["clean", "-cache"],
        whole: true,
        busy: &["go"],
    },
    Tool {
        id: PIP_CACHE,
        programs: &["pip", "pip3"],
        probe: &["cache", "dir"],
        sub: None,
        action: &["cache", "purge"],
        whole: true,
        busy: &["pip", "pip3"],
    },
    Tool {
        id: NPM_CACHE,
        programs: &["npm"],
        probe: &["config", "get", "cache"],
        sub: Some("_cacache"),
        action: &["cache", "verify"],
        whole: false,
        busy: &["npm"],
    },
    Tool {
        id: PNPM_STORE,
        programs: &["pnpm"],
        probe: &["store", "path"],
        sub: None,
        action: &["store", "prune"],
        whole: false,
        busy: &["pnpm"],
    },
    Tool {
        id: YARN_CACHE,
        programs: &["yarn"],
        probe: &["cache", "dir"],
        sub: None,
        action: &["cache", "clean"],
        whole: true,
        busy: &["yarn"],
    },
];

fn tool(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id)
}

fn os(prog: &Path, args: &[&str]) -> Vec<OsString> {
    let mut v = vec![prog.as_os_str().to_owned()];
    v.extend(args.iter().map(OsString::from));
    v
}

/// The exact command that cleans item `key` of category `id`; None for anything else (gradle
/// included: it has no command).
pub fn action_argv(prog: &Path, id: &str, key: &str) -> Option<Vec<OsString>> {
    let t = tool(id)?;
    (key == WHOLE).then(|| os(prog, t.action))
}

/// The last check before a tool command runs: every argument plain text, none of
/// [`FORBIDDEN_ARGS`].
pub fn argv_safe(argv: &[OsString]) -> Result<(), String> {
    for a in argv.iter().skip(1) {
        let Some(s) = a.to_str() else {
            return Err("an argument is not text".into());
        };
        if FORBIDDEN_ARGS.contains(&s) {
            return Err(format!("refused argument {s}"));
        }
    }
    Ok(())
}

/// The first of the tool's programs found on `PATH`. A program refused there (sudo behind it,
/// set-id) refuses the tool: the next name is tried only when one is not installed.
fn resolve_tool(env: &ToolEnv, t: &Tool) -> Result<PathBuf, String> {
    for name in t.programs {
        match resolve(env, name) {
            Ok(p) => return Ok(p),
            Err(e) if e.ends_with("is not installed") => {}
            Err(e) => return Err(e),
        }
    }
    Err(format!("{} is not installed", t.programs.join(" or ")))
}

/// The one folder a tool printed: a single line holding an absolute path below `/`, without
/// `..`.
pub fn parse_dir(out: &[u8]) -> Result<PathBuf, String> {
    let mut lines = out.split(|b| *b == b'\n').filter(|l| !l.is_empty());
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return Err("no single folder line".into());
    };
    let p = PathBuf::from(OsStr::from_bytes(line));
    let ok = !line.contains(&b'\r')
        && line.len() <= 4096
        && p.is_absolute()
        && p.parent().is_some()
        && !p.components().any(|c| c == Component::ParentDir);
    if ok {
        Ok(p)
    } else {
        Err(format!(
            "not a cache folder: {}",
            display(&String::from_utf8_lossy(line))
        ))
    }
}

/// `<n> file(s)` / `<n> director(y|ies)` of a cargo summary.
fn count_ok(s: &str) -> bool {
    s.split_once(' ').is_some_and(|(n, word)| {
        !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
            && matches!(word, "file" | "files" | "directory" | "directories")
    })
}

/// The size of cargo's `Summary <count>[, <size> total]` status line (stderr of
/// `cargo clean gc --dry-run`); no size is nothing to remove.
pub fn parse_gc_summary(err: &[u8]) -> Result<u64, String> {
    let text = std::str::from_utf8(err).map_err(|_| "output is not UTF-8".to_string())?;
    let mut found = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Summary "));
    let (Some(rest), None) = (found.next(), found.next()) else {
        return Err("no single Summary line".into());
    };
    let bad = || format!("bad summary {}", display(rest));
    let (count, size) = match rest.split_once(", ") {
        Some((c, s)) => (c, Some(s)),
        None => (rest, None),
    };
    if !count_ok(count) {
        return Err(bad());
    }
    match size {
        None => Ok(0),
        Some(s) => s
            .strip_suffix(" total")
            .and_then(super::docker::parse_size)
            .ok_or_else(bad),
    }
}

// ---- running programs -----------------------------------------------------------------------

/// One process of the user as the busy check sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub comm: String,
    pub args: Vec<OsString>,
}

/// Processes read at most; more makes the check incomplete.
pub const PROC_CAP: usize = 65_536;
/// Bytes read of one `comm` or `cmdline`.
const PROC_FILE_CAP: u64 = 64 * 1024;

/// A small /proc file; None when the process is gone.
fn read_small(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut buf = Vec::new();
    match f.take(PROC_FILE_CAP).read_to_end(&mut buf) {
        Ok(_) => Ok(Some(buf)),
        // ESRCH: the process ended while it was read.
        Err(e) if e.raw_os_error() == Some(3) => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// `comm` and arguments of every process of `uid` under `root` (`/proc`). A process that ends
/// meanwhile is left out; any other read error makes the answer incomplete (`Err`).
pub fn read_procs(root: &Path, uid: u32) -> Result<Vec<Proc>, String> {
    let rd = std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut out = Vec::new();
    for e in rd {
        let e = e.map_err(|e| format!("{}: {e}", root.display()))?;
        let name = e.file_name();
        if name.is_empty() || !name.as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        if out.len() >= PROC_CAP {
            return Err(format!("more than {PROC_CAP} processes"));
        }
        let dir = e.path();
        let md = match std::fs::metadata(&dir) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        if md.uid() != uid {
            continue;
        }
        let (Some(comm), Some(cmdline)) = (
            read_small(&dir.join("comm"))?,
            read_small(&dir.join("cmdline"))?,
        ) else {
            continue;
        };
        out.push(Proc {
            comm: String::from_utf8_lossy(&comm).trim_end().to_string(),
            args: cmdline
                .split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| OsStr::from_bytes(a).to_owned())
                .collect(),
        });
    }
    Ok(out)
}

/// [`read_procs`] on its own thread, waited for at most `wait` (a read of a process stuck in D
/// state can block); a late answer is incomplete.
fn procs_within(root: &Path, uid: u32, wait: Duration) -> Result<Vec<Proc>, String> {
    let root = root.to_path_buf();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("vr-cleanup-procs".into())
        .spawn(move || {
            let _ = tx.send(read_procs(&root, uid));
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(wait)
        .unwrap_or_else(|_| Err(format!("no answer within {wait:?}")))
}

/// The file name of `a` without a script extension and a `-cli` suffix (`npm-cli.js` → `npm`).
fn stem(a: &OsStr) -> String {
    let name = Path::new(a)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = [".js", ".cjs", ".mjs", ".py"]
        .iter()
        .find_map(|x| name.strip_suffix(x))
        .unwrap_or(name.as_str());
    name.strip_suffix("-cli").unwrap_or(name).to_string()
}

/// The program names a process runs as: its comm, the first word of a process title
/// (`npm install`), its program's file name and, under an interpreter (node, python, bun,
/// deno), its script's.
fn names_of(p: &Proc) -> Vec<String> {
    let mut v = vec![p.comm.clone()];
    if let Some(w) = p.comm.split_whitespace().next() {
        v.push(w.to_string());
    }
    if let Some(a0) = p.args.first() {
        let prog = stem(a0);
        let interp = ["node", "python", "bun", "deno"]
            .iter()
            .any(|i| prog.starts_with(i));
        if let (true, Some(script)) = (interp, p.args.get(1)) {
            v.push(stem(script));
        }
        v.push(prog);
    }
    v
}

/// The first of `names` some process runs, leaving out a process whose arguments are exactly
/// `own` (the confirmed command itself).
pub fn busy_with(procs: &[Proc], names: &[&str], own: Option<&[&str]>) -> Option<String> {
    procs
        .iter()
        .filter(|p| {
            own.is_none_or(|own| {
                p.args.len() != own.len() + 1 || p.args[1..].iter().zip(own).any(|(a, o)| a != o)
            })
        })
        .find_map(|p| {
            let names_p = names_of(p);
            names
                .iter()
                .find(|n| names_p.iter().any(|m| m == *n))
                .map(|n| n.to_string())
        })
}

// ---- the categories -------------------------------------------------------------------------

/// The tool cache categories of the view.
pub struct Tools;

/// The tool cache categories with their seams (system values in [`Caches::system`]).
pub struct Caches {
    /// The wall limit of one read-only probe.
    pub probe_limit: Duration,
    /// Where processes are looked up (`/proc`).
    pub proc_root: PathBuf,
    /// How often a running `cargo clean gc` looks for a cargo or rustc that started.
    pub watch_every: Duration,
    /// Entries a cache walk looks at, at most (more: the size is counted in part).
    pub walk_max: usize,
}

impl Caches {
    pub fn system() -> Caches {
        Caches {
            probe_limit: ITEM_PROBE,
            proc_root: PathBuf::from("/proc"),
            watch_every: Duration::from_secs(1),
            walk_max: 2_000_000,
        }
    }

    fn procs(&self) -> Result<Vec<Proc>, String> {
        procs_within(&self.proc_root, fsx::euid(), procscan::DEADLINE)
    }
}

/// A cache the scan sized.
struct Measured {
    prog: PathBuf,
    /// The folder sized (none for cargo, which sizes itself).
    folder: Option<PathBuf>,
    bytes: u64,
    /// The walk stopped at its budget: `bytes` is a lower bound.
    partial: bool,
}

/// A folder [`Caches::size`] walked.
struct Sized {
    dir: PathBuf,
    bytes: u64,
    partial: bool,
}

fn unavailable(id: &str) -> impl Fn(String) -> Row + '_ {
    move |e| Row::Unavailable(format!("{id}: {e}"))
}

impl Caches {
    /// The size of `dir` (followed when it is a link, as the tool would); None when it does not
    /// exist. A folder that is the home folder or above it is refused.
    fn size(&self, cx: &Cx, th: &mut Throttle, id: &str, dir: &Path) -> Result<Option<Sized>, Row> {
        let real = match dir.canonicalize() {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(unavailable(id)(display(&format!("{}: {e}", dir.display()))));
            }
        };
        let home = cx.env.get("HOME").map(Path::new);
        let home = home.map(|h| h.canonicalize().unwrap_or_else(|_| h.to_path_buf()));
        if real.parent().is_none() || home.is_some_and(|h| h.starts_with(&real)) {
            return Err(unavailable(id)(display(&format!(
                "{} is the home folder or above it, not a cache",
                real.display()
            ))));
        }
        if !real.is_dir() {
            return Err(unavailable(id)(display(&format!(
                "{} is not a folder",
                real.display()
            ))));
        }
        let opts = WalkOpts {
            max_entries: self.walk_max,
            skip: None,
        };
        let sum = fsx::walk(&real, &opts, th)
            .map_err(|e| unavailable(id)(display(&format!("{}: {e}", real.display()))))?;
        if sum.partial && th.ended() {
            return Err(Row::NotMeasured);
        }
        Ok(Some(Sized {
            dir: real,
            bytes: sum.bytes,
            partial: sum.partial,
        }))
    }

    /// The tool's program and what its cleaning would free; None when there is nothing.
    fn measure(
        &self,
        cx: &Cx,
        th: &mut Throttle,
        t: &Tool,
        deadline: Instant,
    ) -> Result<Option<Measured>, Row> {
        let prog = resolve_tool(cx.env, t).map_err(Row::Unavailable)?;
        let argv = os(&prog, t.probe);
        if t.id == CARGO_REGISTRY {
            let err =
                probe_stderr_for(cx, &argv, self.probe_limit, deadline).map_err(ProbeErr::row)?;
            let bytes = parse_gc_summary(&err).map_err(unavailable(t.id))?;
            return Ok((bytes > 0).then_some(Measured {
                prog,
                folder: None,
                bytes,
                partial: false,
            }));
        }
        let out = probe_for(cx, &argv, self.probe_limit, deadline).map_err(ProbeErr::row)?;
        let named = parse_dir(&out).map_err(unavailable(t.id))?;
        let dir = match t.sub {
            Some(s) => named.join(s),
            None => named,
        };
        Ok(self
            .size(cx, th, t.id, &dir)?
            .filter(|s| s.bytes > 0)
            .map(|s| Measured {
                prog,
                folder: Some(s.dir),
                bytes: s.bytes,
                partial: s.partial,
            }))
    }

    fn item(&self, cx: &Cx, t: &Tool, m: Measured, procs: &Result<Vec<Proc>, String>) -> Item {
        let argv = action_argv(&m.prog, t.id, WHOLE);
        let blocked = match procs {
            Err(e) => Some(format!(
                "running programs could not be checked: {}",
                display(e)
            )),
            Ok(p) => busy_with(p, t.busy, Some(t.action)).map(|n| format!("{n} is running")),
        }
        .or_else(|| {
            argv.is_none()
                .then(|| "no command for this item".to_string())
        });
        let mut label = m
            .folder
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        if t.whole {
            label.push_str(" (whole cache)");
        }
        if m.partial {
            label.push_str(" (counted in part)");
        }
        Item {
            category: t.id,
            key: WHOLE.into(),
            label: display(&label),
            count: 1,
            bytes: m.bytes,
            up_to: !t.whole,
            selected: blocked.is_none() && preselected(cx.ctx.settings.mode(t.id)),
            argv: if blocked.is_none() {
                argv.unwrap_or_default()
            } else {
                Vec::new()
            },
            blocked,
        }
    }

    /// `GRADLE_USER_HOME/caches` (or `~/.gradle/caches`): size and reason, never selectable.
    fn gradle(&self, cx: &Cx, th: &mut Throttle) -> Row {
        let abs = |v: &OsStr| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
        let home = cx
            .env
            .get("GRADLE_USER_HOME")
            .and_then(abs)
            .or_else(|| cx.env.get("HOME").and_then(abs).map(|h| h.join(".gradle")));
        let Some(home) = home else {
            return Row::Unavailable("gradle: no GRADLE_USER_HOME or HOME".into());
        };
        match self.size(cx, th, GRADLE, &home.join("caches")) {
            Err(row) => row,
            Ok(Some(s)) if s.bytes > 0 => {
                let mut label = s.dir.to_string_lossy().into_owned();
                if s.partial {
                    label.push_str(" (counted in part)");
                }
                Row::Items(vec![Item {
                    category: GRADLE,
                    key: WHOLE.into(),
                    label: display(&label),
                    count: 1,
                    bytes: s.bytes,
                    up_to: false,
                    argv: Vec::new(),
                    selected: false,
                    blocked: Some(GRADLE_INFO.into()),
                }])
            }
            Ok(_) => Row::Items(Vec::new()),
        }
    }

    /// The folder whose free space is logged around a command.
    fn free_path(cx: &Cx, t: &Tool) -> Option<PathBuf> {
        let var = if t.id == CARGO_REGISTRY {
            cx.env.get("CARGO_HOME").or_else(|| cx.env.get("HOME"))
        } else {
            cx.env.get("HOME")
        };
        var.map(PathBuf::from).filter(|p| p.is_absolute())
    }
}

impl Category for Tools {
    fn ids(&self) -> &'static [&'static str] {
        &IDS
    }

    fn scan(&self, cx: &Cx, th: &mut Throttle, log: &mut Log) -> Vec<Listing> {
        Caches::system().scan(cx, th, log)
    }

    fn clean(&self, cx: &Cx, item: &Item, th: &mut Throttle, log: &mut Log) -> Outcome {
        Caches::system().clean(cx, item, th, log)
    }
}

impl Category for Caches {
    fn ids(&self) -> &'static [&'static str] {
        &IDS
    }

    fn scan(&self, cx: &Cx, th: &mut Throttle, log: &mut Log) -> Vec<Listing> {
        let wanted: Vec<&'static str> = IDS
            .into_iter()
            .filter(|id| listed(cx.ctx.settings.mode(id)))
            .collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        let deadline = th.deadline();
        // Read once, when the first item needs it.
        let mut procs: Option<Result<Vec<Proc>, String>> = None;
        let mut out = Vec::new();
        for id in wanted {
            let row = if th.before_item() == Gate::Stop {
                Row::NotMeasured
            } else if id == GRADLE {
                self.gradle(cx, th)
            } else if let Some(t) = tool(id) {
                match self.measure(cx, th, t, deadline) {
                    Err(row) => row,
                    Ok(None) => Row::Items(Vec::new()),
                    Ok(Some(m)) => {
                        let procs = procs.get_or_insert_with(|| self.procs());
                        Row::Items(vec![self.item(cx, t, m, procs)])
                    }
                }
            } else {
                Row::Unavailable(format!("{id}: not a tool cache"))
            };
            out.push(Listing { id, row });
        }
        log_listings(log, &out);
        out
    }

    fn clean(&self, cx: &Cx, item: &Item, th: &mut Throttle, log: &mut Log) -> Outcome {
        let refuse = |log: &mut Log, why: String| {
            log.line(now_secs(), &format!("{}: refused: {why}", item.category));
            Outcome::Refused(why)
        };
        let cut = || {
            if cx.ctx.stop.load(Ordering::Relaxed) {
                Outcome::Stopped
            } else {
                Outcome::NoTime
            }
        };
        if !IDS.contains(&item.category) {
            return refuse(log, "not a tool cache category".into());
        }
        if !listed(cx.ctx.settings.mode(item.category)) {
            return refuse(log, "the category is turned off".into());
        }
        if let Some(why) = &item.blocked {
            return refuse(log, why.clone());
        }
        let Some(t) = tool(item.category) else {
            return refuse(log, GRADLE_INFO.into());
        };
        if th.before_item() == Gate::Stop {
            return cut();
        }
        let deadline = th.deadline();
        // The program is looked up again: a tool removed or swapped since the scan runs nothing.
        let prog = match resolve_tool(cx.env, t) {
            Ok(p) => p,
            Err(why) => return refuse(log, why),
        };
        // The command is built again from the item's key, never taken from the item.
        let Some(argv) = action_argv(&prog, t.id, &item.key) else {
            return refuse(log, "unexpected item".into());
        };
        if argv != item.argv {
            return refuse(log, "the command changed since the scan".into());
        }
        if let Err(why) = argv_safe(&argv) {
            return refuse(log, why);
        }
        match self.procs() {
            Err(e) => {
                return refuse(
                    log,
                    format!("running programs could not be checked: {}", display(&e)),
                );
            }
            Ok(p) => {
                // Another run of this very command is not a build or an install.
                if let Some(n) = busy_with(&p, t.busy, Some(t.action)) {
                    return refuse(log, format!("{n} is running"));
                }
            }
        }
        log.line(
            now_secs(),
            &format!(
                "{}: plan: {} ({} bytes{}): {}",
                item.category,
                if item.label.is_empty() {
                    &item.key
                } else {
                    &item.label
                },
                item.bytes,
                if item.up_to { ", up to" } else { "" },
                quote_argv(&argv)
            ),
        );
        let fs = Self::free_path(cx, t);
        let free = || fs.as_deref().and_then(|p| cx.ctx.probes.free_bytes(p));
        let before = free();
        // Rev 2.1 m9: cargo gc gives way to a build that starts while it runs.
        let started: RefCell<Option<String>> = RefCell::new(None);
        let looked = Cell::new(Instant::now());
        let watch = || {
            if started.borrow().is_some() {
                return true;
            }
            if t.id != CARGO_REGISTRY || looked.get().elapsed() < self.watch_every {
                return false;
            }
            looked.set(Instant::now());
            // An incomplete answer does not end the command: the next look decides.
            let hit = self
                .procs()
                .ok()
                .and_then(|p| busy_with(&p, t.busy, Some(t.action)));
            let found = hit.is_some();
            *started.borrow_mut() = hit;
            found
        };
        let end = act_halting(cx, &argv, ITEM_CACHE, deadline, &watch);
        let end = match (end, started.into_inner()) {
            (Outcome::Stopped, Some(n)) if !cx.ctx.stop.load(Ordering::Relaxed) => Outcome::Failed(
                format!("ended: {n} started (the cache is regenerable; clean it again later)"),
            ),
            (end, _) => end,
        };
        let freed = match (before, free()) {
            (Some(b), Some(a)) => format!(", free space +{} bytes", a.saturating_sub(b)),
            _ => String::new(),
        };
        log.line(
            now_secs(),
            &format!("{}: result: {end:?}{freed}", item.category),
        );
        end
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64};

    use vr_config::{CleanupMode, CleanupSettings};

    use super::*;
    use crate::cleanup::probe::{Psi, RealClock};
    use crate::cleanup::tests::FakeProbes;
    use crate::cleanup::{Ctx, SCAN_BOX};
    use crate::orch::watchdog::Watchdog;

    /// One fake for every tool (named by the file it runs as): records the tool and its
    /// arguments, cwd, env and stdin, then answers from `<rec>/<tool>.<probe|action>.{out,err,
    /// code,sleep}`.
    const FAKE: &str = r#"#!/bin/sh
R='@REC@'
T="${0##*/}"
printf '%s %s\n' "$T" "$*" >> "$R/argv.log"
pwd >> "$R/cwd.log"
env > "$R/$T.env"
readlink /proc/$$/fd/0 >> "$R/stdin.log"
case "$*" in
  "clean gc --dry-run"|"env GOCACHE"|"cache dir"|"config get cache"|"store path") r=probe ;;
  *) r=action ;;
esac
if [ -f "$R/$T.$r.sleep" ]; then sleep "$(cat "$R/$T.$r.sleep")"; fi
if [ -f "$R/$T.$r.out" ]; then cat "$R/$T.$r.out"; fi
if [ -f "$R/$T.$r.err" ]; then cat "$R/$T.$r.err" >&2; fi
if [ -f "$R/$T.$r.code" ]; then exit "$(cat "$R/$T.$r.code")"; fi
exit 0
"#;

    /// A fake `sudo` that only records that it ran.
    const FAKE_SUDO: &str = "#!/bin/sh\necho \"$*\" >> '@REC@/sudo.log'\nexit 0\n";

    const UTILS: [&str; 4] = ["env", "readlink", "cat", "sleep"];

    const FAKES: [&str; 6] = ["cargo", "go", "pip", "npm", "pnpm", "yarn"];

    /// The probes of a full scan, as the fakes record them.
    const PROBES: [&str; 6] = [
        "cargo clean gc --dry-run",
        "go env GOCACHE",
        "pip cache dir",
        "npm config get cache",
        "pnpm store path",
        "yarn cache dir",
    ];

    /// 3.4 MiB, as cargo rounds it.
    const GC_BYTES: u64 = 3_565_158;

    fn write_exec(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn system_util(name: &str) -> PathBuf {
        ["/usr/bin", "/bin"]
            .iter()
            .map(|d| Path::new(d).join(name))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("{name} for the fake tools"))
    }

    struct Rig {
        tmp: tempfile::TempDir,
        bin: PathBuf,
        rec: PathBuf,
        proc_root: PathBuf,
        home: PathBuf,
        caches: PathBuf,
        ctx: Ctx,
        env: ToolEnv,
        probes: Arc<FakeProbes>,
        tools: Caches,
    }

    impl Rig {
        fn new() -> Rig {
            let tmp = tempfile::tempdir().unwrap();
            let p = |n: &str| tmp.path().join(n);
            let (bin, rec, utils, proc_root, home, caches) = (
                p("bin"),
                p("rec"),
                p("utils"),
                p("proc"),
                p("home"),
                p("caches"),
            );
            for d in [&bin, &rec, &utils, &proc_root, &home, &caches] {
                std::fs::create_dir_all(d).unwrap();
            }
            // Only these utilities are on the PATH next to the fakes: no real tool can ever
            // be found.
            for u in UTILS {
                symlink(system_util(u), utils.join(u)).unwrap();
            }
            let rec_s = rec.to_str().unwrap();
            for f in FAKES {
                write_exec(&bin.join(f), &FAKE.replace("@REC@", rec_s));
            }
            let dir = tmp.path().join("state").join(crate::cleanup::DIR);
            fsx::ensure_state_dir(&dir).unwrap();
            let probes = Arc::new(FakeProbes::default());
            let ctx = Ctx {
                dir,
                clock: Arc::new(RealClock),
                probes: probes.clone(),
                input: Arc::new(AtomicU64::new(0)),
                stop: Arc::new(AtomicBool::new(false)),
                last_input: None,
                settings: CleanupSettings::default(),
                floor: 20 << 30,
                roots: Vec::new(),
                dog: Watchdog::new(),
                recheck: false,
            };
            let path = format!("{}:{}", bin.display(), utils.display());
            let env = ToolEnv::from_vars([
                ("PATH", path.as_str()),
                ("HOME", home.to_str().unwrap()),
                ("GIT_DIR", "/elsewhere/.git"),
                ("CARGO_TARGET_DIR", "/elsewhere/target"),
                ("RUSTC_WRAPPER", "sccache"),
                ("GOFLAGS", "-modcacherw"),
            ]);
            let tools = Caches {
                probe_limit: ITEM_PROBE,
                proc_root: proc_root.clone(),
                watch_every: Duration::from_millis(100),
                walk_max: 1_000_000,
            };
            let rig = Rig {
                tmp,
                bin,
                rec,
                proc_root,
                home,
                caches,
                ctx,
                env,
                probes,
                tools,
            };
            for f in FAKES {
                assert_eq!(
                    resolve(&rig.env, f),
                    Ok(rig.bin.join(f)),
                    "only the fake {f} is ever found"
                );
            }
            rig
        }

        /// Caches of every tool (4 files of 10 kB each) and the probes' answers.
        fn fixtures(&self) {
            for (tool, sub) in [
                ("go", "go"),
                ("pip", "pip"),
                ("npm", "npm/_cacache"),
                ("pnpm", "pnpm"),
                ("yarn", "yarn"),
            ] {
                let d = self.caches.join(sub);
                Self::fill(&d);
                let named = self.caches.join(tool);
                self.set(tool, "probe.out", &format!("{}\n", named.display()));
            }
            Self::fill(&self.home.join(".gradle/caches/modules-2"));
            self.set(
                "cargo",
                "probe.err",
                "     Summary 12 files, 3.4MiB total\nwarning: no files deleted due to \
                 --dry-run\n",
            );
        }

        fn fill(d: &Path) {
            std::fs::create_dir_all(d).unwrap();
            for i in 0..4 {
                std::fs::write(d.join(format!("f{i}")), vec![b'x'; 10_000]).unwrap();
            }
        }

        fn set(&self, tool: &str, what: &str, value: &str) {
            std::fs::write(self.rec.join(format!("{tool}.{what}")), value).unwrap();
        }

        fn lines(&self, file: &str) -> Vec<String> {
            std::fs::read_to_string(self.rec.join(file))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        /// A process of the user in the fake /proc.
        fn process(&self, pid: u32, comm: &str, args: &[&str]) {
            let d = self.proc_root.join(pid.to_string());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
            let mut cmdline = Vec::new();
            for a in args {
                cmdline.extend_from_slice(a.as_bytes());
                cmdline.push(0);
            }
            std::fs::write(d.join("cmdline"), cmdline).unwrap();
        }

        fn cx(&self) -> Cx<'_> {
            Cx {
                ctx: &self.ctx,
                env: &self.env,
            }
        }

        fn throttle(&self, deadline: Instant) -> Throttle {
            Throttle::with_baseline(
                Arc::new(RealClock),
                self.probes.clone(),
                Arc::clone(&self.ctx.input),
                Arc::clone(&self.ctx.stop),
                deadline,
                Psi {
                    io: Some(1.0),
                    cpu: Some(5.0),
                },
            )
        }

        fn log(&self) -> Log {
            Log::open(&self.ctx.dir, now_secs(), 0).unwrap()
        }

        fn scan(&self) -> Vec<Listing> {
            let mut th = self.throttle(Instant::now() + SCAN_BOX);
            self.tools.scan(&self.cx(), &mut th, &mut self.log())
        }

        fn clean_in(&self, cx: &Cx, item: &Item) -> Outcome {
            let mut th = self.throttle(Instant::now() + Duration::from_secs(120));
            self.tools.clean(cx, item, &mut th, &mut self.log())
        }

        fn clean(&self, item: &Item) -> Outcome {
            self.clean_in(&self.cx(), item)
        }

        fn log_text(&self) -> String {
            let mut s = String::new();
            for e in std::fs::read_dir(&self.ctx.dir).unwrap().flatten() {
                if e.file_name().to_string_lossy().starts_with("log-") {
                    s += &std::fs::read_to_string(e.path()).unwrap();
                }
            }
            s
        }

        /// Recorded commands that are not the read-only probes.
        fn actions(&self) -> Vec<String> {
            self.lines("argv.log")
                .into_iter()
                .filter(|l| !PROBES.contains(&l.as_str()))
                .collect()
        }

        fn argv(&self, tool: &str, args: &[&str]) -> Vec<OsString> {
            os(&self.bin.join(tool), args)
        }
    }

    fn row<'a>(l: &'a [Listing], id: &str) -> &'a Row {
        &l.iter()
            .find(|x| x.id == id)
            .unwrap_or_else(|| panic!("{id} not listed: {l:?}"))
            .row
    }

    fn items<'a>(l: &'a [Listing], id: &str) -> &'a [Item] {
        match row(l, id) {
            Row::Items(v) => v,
            other => panic!("{id}: {other:?}"),
        }
    }

    fn one<'a>(l: &'a [Listing], id: &str) -> &'a Item {
        match items(l, id) {
            [it] => it,
            other => panic!("{id}: {other:?}"),
        }
    }

    fn unavailable(l: &[Listing], id: &str) -> String {
        match row(l, id) {
            Row::Unavailable(why) => why.clone(),
            other => panic!("{id}: {other:?}"),
        }
    }

    // ---- listing and preselection (AC-C3, D128, D129) -------------------------------------

    #[test]
    fn lists_every_tool_cache_with_its_size_and_preselects_only_npm_and_pnpm() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        assert_eq!(l.iter().map(|x| x.id).collect::<Vec<_>>(), IDS);
        let shapes: [(&str, &str, &[&str], bool); 6] = [
            (CARGO_REGISTRY, "cargo", &["clean", "gc"], false),
            (GO_CACHE, "go", &["clean", "-cache"], false),
            (PIP_CACHE, "pip", &["cache", "purge"], false),
            (NPM_CACHE, "npm", &["cache", "verify"], true),
            (PNPM_STORE, "pnpm", &["store", "prune"], true),
            (YARN_CACHE, "yarn", &["cache", "clean"], false),
        ];
        for (id, prog, args, checked) in shapes {
            let it = one(&l, id);
            assert_eq!(
                it.argv,
                rig.argv(prog, args),
                "{id}: the plan's exact command"
            );
            assert_eq!(it.selected, checked, "{id}: D128 preselection");
            assert_eq!(it.blocked, None, "{id}");
            assert_eq!((it.key.as_str(), it.count), (WHOLE, 1), "{id}");
        }
        assert_eq!(one(&l, CARGO_REGISTRY).bytes, GC_BYTES);
        assert!(one(&l, CARGO_REGISTRY).up_to, "gc dry-run is an estimate");
        for id in [GO_CACHE, PIP_CACHE, YARN_CACHE] {
            let it = one(&l, id);
            assert!(it.bytes >= 40_000 && !it.up_to, "{id}: {it:?}");
            assert!(it.label.ends_with("(whole cache)"), "{id}: {}", it.label);
        }
        for id in [NPM_CACHE, PNPM_STORE] {
            let it = one(&l, id);
            assert!(it.bytes >= 40_000 && it.up_to, "{id}: {it:?}");
        }
        assert!(
            one(&l, NPM_CACHE).label.ends_with("_cacache"),
            "npm sizes its _cacache"
        );
        let g = one(&l, GRADLE);
        assert!(g.bytes >= 40_000);
        assert_eq!(g.blocked.as_deref(), Some(GRADLE_INFO));
        assert!(
            g.argv.is_empty() && !g.selected,
            "gradle is information only"
        );
        // The scan ran only the read-only probes.
        let mut ran = rig.lines("argv.log");
        ran.sort();
        let mut want: Vec<String> = PROBES.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(ran, want);
        assert!(rig.actions().is_empty());
        let log = rig.log_text();
        assert!(log.contains("npm_cache: scan: 1 item(s)"), "{log}");
    }

    #[test]
    fn modes_decide_what_is_listed_and_what_starts_checked() {
        let mut rig = Rig::new();
        rig.fixtures();
        let s = &mut rig.ctx.settings;
        for m in [
            &mut s.cargo_registry,
            &mut s.gradle,
            &mut s.go_cache,
            &mut s.pip_cache,
            &mut s.npm_cache,
            &mut s.pnpm_store,
            &mut s.yarn_cache,
        ] {
            *m = CleanupMode::Off;
        }
        assert!(rig.scan().is_empty(), "off is never listed");
        assert!(rig.lines("argv.log").is_empty(), "nor probed");
        rig.ctx.settings.go_cache = CleanupMode::Auto;
        rig.ctx.settings.npm_cache = CleanupMode::Ask;
        let l = rig.scan();
        assert_eq!(
            l.iter().map(|x| x.id).collect::<Vec<_>>(),
            [GO_CACHE, NPM_CACHE]
        );
        assert!(one(&l, GO_CACHE).selected, "auto starts checked");
        let npm = one(&l, NPM_CACHE);
        assert!(
            !npm.selected && npm.bytes > 0,
            "ask: listed with size, unchecked"
        );
        assert_eq!(
            rig.lines("argv.log"),
            ["go env GOCACHE", "npm config get cache"]
        );
        // An off category is refused at confirm too.
        rig.ctx.settings.npm_cache = CleanupMode::Off;
        assert!(matches!(rig.clean(npm), Outcome::Refused(_)));
        assert!(rig.actions().is_empty());
    }

    // ---- what runs (USER-4 exception 3) ---------------------------------------------------

    #[test]
    fn confirmed_items_run_only_the_tools_own_commands_in_a_fixed_environment() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        for id in [
            CARGO_REGISTRY,
            GO_CACHE,
            PIP_CACHE,
            NPM_CACHE,
            PNPM_STORE,
            YARN_CACHE,
        ] {
            assert_eq!(rig.clean(one(&l, id)), Outcome::Done, "{id}");
        }
        assert_eq!(
            rig.actions(),
            [
                "cargo clean gc",
                "go clean -cache",
                "pip cache purge",
                "npm cache verify",
                "pnpm store prune",
                "yarn cache clean",
            ]
        );
        let dir = rig.ctx.dir.to_str().unwrap().to_string();
        assert!(rig.lines("cwd.log").iter().all(|c| *c == dir));
        assert!(rig.lines("stdin.log").iter().all(|s| s == "/dev/null"));
        for tool in FAKES {
            let env = rig.lines(&format!("{tool}.env"));
            let has = |kv: &str| env.iter().any(|l| l == kv);
            let named = |k: &str| env.iter().any(|l| l.starts_with(&format!("{k}=")));
            for gone in [
                "GIT_DIR",
                "CARGO_TARGET_DIR",
                "RUSTC_WRAPPER",
                "GOFLAGS",
                "npm_config_offline",
            ] {
                assert!(!named(gone), "{tool}: {gone}");
            }
            for kv in [
                "NO_COLOR=1",
                "TERM=dumb",
                "GOTOOLCHAIN=local",
                "GOPROXY=off",
                "COREPACK_ENABLE_NETWORK=0",
                "PIP_NO_INPUT=1",
                "CARGO_NET_OFFLINE=true",
            ] {
                assert!(has(kv), "{tool}: {kv}");
            }
        }
        let log = rig.log_text();
        assert!(log.contains("npm_cache: plan:"), "{log}");
        assert!(
            log.contains("npm_cache: result: Done, free space +0 bytes"),
            "{log}"
        );
    }

    #[test]
    fn argv_safe_refuses_privilege_tools_and_wider_wipes() {
        let prog = Path::new("/opt/t/npm");
        for t in &TOOLS {
            let argv = action_argv(prog, t.id, WHOLE).unwrap();
            assert_eq!(argv_safe(&argv), Ok(()), "{}", t.id);
            for bad in FORBIDDEN_ARGS {
                let mut v = argv.clone();
                v.push(bad.into());
                assert!(argv_safe(&v).is_err(), "{}: {bad}", t.id);
            }
            assert_eq!(action_argv(prog, t.id, "x"), None, "{}", t.id);
        }
        for wider in [
            &["cache", "clean", "--force"][..],
            &["clean", "-modcache"],
            &["clean", "-i", "-r"],
            &["uninstall", "-g", "x"],
        ] {
            assert!(argv_safe(&os(prog, wider)).is_err(), "{wider:?}");
        }
        let bytes = OsStr::from_bytes(b"\xff").to_owned();
        assert!(argv_safe(&[prog.into(), bytes]).is_err());
        assert_eq!(
            action_argv(prog, GRADLE, WHOLE),
            None,
            "gradle has no command"
        );
        assert_eq!(action_argv(prog, "docker_dangling", WHOLE), None);
        let shapes: Vec<(&str, Vec<&str>)> =
            TOOLS.iter().map(|t| (t.id, t.action.to_vec())).collect();
        assert_eq!(
            shapes,
            [
                (CARGO_REGISTRY, vec!["clean", "gc"]),
                (GO_CACHE, vec!["clean", "-cache"]),
                (PIP_CACHE, vec!["cache", "purge"]),
                (NPM_CACHE, vec!["cache", "verify"]),
                (PNPM_STORE, vec!["store", "prune"]),
                (YARN_CACHE, vec!["cache", "clean"]),
            ],
            "02_plan-cleanup.md §2, exactly"
        );
    }

    #[test]
    fn a_tampered_blocked_or_foreign_item_is_refused_and_nothing_runs() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        let npm = one(&l, NPM_CACHE).clone();
        let mut forced = npm.clone();
        forced.argv.push("--force".into());
        let mut swapped = npm.clone();
        swapped.argv[0] = rig.bin.join("pnpm").into_os_string();
        let mut other_key = npm.clone();
        other_key.key = "x".into();
        let mut foreign = npm.clone();
        foreign.category = "docker_dangling";
        let mut gradle = one(&l, GRADLE).clone();
        gradle.blocked = None;
        gradle.argv = rig.argv("npm", &["cache", "verify"]);
        let mut blocked = npm.clone();
        blocked.blocked = Some("npm is running".into());
        for (what, it) in [
            ("forced", forced),
            ("swapped", swapped),
            ("other key", other_key),
            ("foreign", foreign),
            ("gradle", gradle),
            ("blocked", blocked),
        ] {
            assert!(
                matches!(rig.clean(&it), Outcome::Refused(_)),
                "{what} must be refused"
            );
        }
        assert!(rig.actions().is_empty(), "{:?}", rig.actions());
        assert!(
            rig.log_text()
                .contains("npm_cache: refused: the command changed")
        );
    }

    #[test]
    fn a_missing_tool_hides_its_category_and_runs_nothing() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        let npm = one(&l, NPM_CACHE).clone();
        std::fs::remove_file(rig.bin.join("npm")).unwrap();
        // pip falls back to pip3 only when pip is not installed.
        std::fs::rename(rig.bin.join("pip"), rig.bin.join("pip3")).unwrap();
        let named = format!("{}\n", rig.caches.join("pip").display());
        rig.set("pip3", "probe.out", &named);
        std::fs::remove_file(rig.rec.join("argv.log")).unwrap();
        let l = rig.scan();
        assert!(
            unavailable(&l, NPM_CACHE).contains("npm is not installed"),
            "{l:?}"
        );
        assert_eq!(
            one(&l, PIP_CACHE).argv,
            rig.argv("pip3", &["cache", "purge"])
        );
        // Confirmed before the tool went away: still nothing runs.
        assert!(matches!(rig.clean(&npm), Outcome::Refused(w) if w.contains("not installed")));
        // A PATH that no longer holds the tool: the item's stored program is never trusted.
        let elsewhere = rig.tmp.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        write_exec(
            &rig.bin.join("npm"),
            &FAKE.replace("@REC@", rig.rec.to_str().unwrap()),
        );
        let env = ToolEnv::from_vars([
            ("PATH", elsewhere.to_str().unwrap()),
            ("HOME", rig.home.to_str().unwrap()),
        ]);
        let cx = Cx {
            ctx: &rig.ctx,
            env: &env,
        };
        assert!(
            matches!(rig.clean_in(&cx, &npm), Outcome::Refused(w) if w.contains("not installed"))
        );
        assert!(
            rig.lines("argv.log").iter().all(|l| !l.starts_with("npm")),
            "{:?}",
            rig.lines("argv.log")
        );
    }

    #[test]
    fn sudo_is_never_run_behind_a_tool_name_or_a_set_id_file() {
        let rig = Rig::new();
        rig.fixtures();
        write_exec(
            &rig.bin.join("sudo"),
            &FAKE_SUDO.replace("@REC@", rig.rec.to_str().unwrap()),
        );
        std::fs::remove_file(rig.bin.join("npm")).unwrap();
        symlink(rig.bin.join("sudo"), rig.bin.join("npm")).unwrap();
        // A refused pip never falls back to pip3.
        std::fs::remove_file(rig.bin.join("pip")).unwrap();
        symlink(rig.bin.join("sudo"), rig.bin.join("pip")).unwrap();
        write_exec(
            &rig.bin.join("pip3"),
            &FAKE.replace("@REC@", rig.rec.to_str().unwrap()),
        );
        std::fs::set_permissions(
            rig.bin.join("yarn"),
            std::fs::Permissions::from_mode(0o4755),
        )
        .unwrap();
        let l = rig.scan();
        assert!(unavailable(&l, NPM_CACHE).contains("refused"), "{l:?}");
        assert!(unavailable(&l, PIP_CACHE).contains("refused"), "{l:?}");
        assert!(unavailable(&l, YARN_CACHE).contains("set-id"), "{l:?}");
        let mut item = one(&l, PNPM_STORE).clone();
        item.argv = vec![
            rig.bin.join("sudo").into(),
            "pnpm".into(),
            "store".into(),
            "prune".into(),
        ];
        assert!(matches!(rig.clean(&item), Outcome::Refused(_)));
        assert!(!rig.rec.join("sudo.log").exists(), "sudo never ran");
        assert!(rig.lines("argv.log").iter().all(|l| !l.starts_with("pip3")));
    }

    // ---- running tools (per-item blocks, Rev 2.1 m9) --------------------------------------

    #[test]
    fn a_running_tool_blocks_its_item_at_scan_and_at_confirm() {
        let rig = Rig::new();
        rig.fixtures();
        rig.process(101, "npm install", &["npm install"]);
        rig.process(
            102,
            "node",
            &[
                "/usr/bin/node",
                "/usr/lib/node_modules/pnpm/bin/pnpm.cjs",
                "add",
            ],
        );
        rig.process(
            103,
            "python3",
            &["/usr/bin/python3", "/usr/bin/pip", "install", "x"],
        );
        rig.process(104, "vim", &["vim", "/home/u/go"]);
        let l = rig.scan();
        for (id, who) in [(NPM_CACHE, "npm"), (PNPM_STORE, "pnpm"), (PIP_CACHE, "pip")] {
            let it = one(&l, id);
            assert_eq!(it.blocked, Some(format!("{who} is running")), "{id}");
            assert!(!it.selected && it.argv.is_empty(), "{id}");
            assert!(it.bytes > 0, "{id}: still listed with its size");
        }
        let go = one(&l, GO_CACHE).clone();
        assert_eq!(go.blocked, None, "a file named go is not the go tool");
        rig.process(105, "go", &["go", "build", "./..."]);
        assert_eq!(rig.clean(&go), Outcome::Refused("go is running".into()));
        assert!(rig.actions().is_empty());
    }

    #[test]
    fn unreadable_processes_block_every_tool_item() {
        let mut rig = Rig::new();
        rig.fixtures();
        rig.tools.proc_root = rig.tmp.path().join("no-proc");
        let l = rig.scan();
        for id in [
            CARGO_REGISTRY,
            GO_CACHE,
            PIP_CACHE,
            NPM_CACHE,
            PNPM_STORE,
            YARN_CACHE,
        ] {
            let it = one(&l, id);
            assert!(
                it.blocked
                    .as_deref()
                    .is_some_and(|b| b.contains("could not be checked")),
                "{id}: {it:?}"
            );
            assert!(!it.selected);
        }
    }

    #[test]
    fn cargo_gc_waits_for_no_build_and_gives_way_to_one_that_starts() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        let gc = one(&l, CARGO_REGISTRY).clone();
        rig.process(300, "cargo", &["cargo", "build"]);
        assert_eq!(rig.clean(&gc), Outcome::Refused("cargo is running".into()));
        std::fs::remove_dir_all(rig.proc_root.join("300")).unwrap();
        assert!(rig.actions().is_empty());
        // The gc itself (cargo clean gc) never counts as a build.
        rig.process(200, "cargo", &["/x/cargo", "clean", "gc"]);
        rig.set("cargo", "action.sleep", "20");
        let proc_root = rig.proc_root.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            let d = proc_root.join("201");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("comm"), "rustc\n").unwrap();
            std::fs::write(d.join("cmdline"), b"rustc\0--crate-name\0x\0").unwrap();
        });
        let t0 = Instant::now();
        let end = rig.clean(&gc);
        t.join().unwrap();
        let took = t0.elapsed();
        assert!(
            matches!(&end, Outcome::Failed(w) if w.contains("rustc started")),
            "{end:?}"
        );
        assert!(
            took >= Duration::from_millis(500),
            "not ended by its own process"
        );
        assert!(took < Duration::from_secs(8), "{took:?}");
        assert_eq!(rig.actions(), ["cargo clean gc"]);
        assert!(rig.log_text().contains("rustc started"));
    }

    // ---- probes ---------------------------------------------------------------------------

    #[test]
    fn a_failing_malformed_or_too_wide_probe_hides_only_its_category() {
        let rig = Rig::new();
        rig.fixtures();
        rig.set("pnpm", "probe.code", "1");
        rig.set(
            "pnpm",
            "probe.err",
            "Corepack: network access is disabled\n",
        );
        rig.set("yarn", "probe.out", "warning something\n/abs/yarn\n");
        rig.set("go", "probe.out", &format!("{}\n", rig.home.display()));
        rig.set("pip", "probe.out", "/\n");
        rig.set("npm", "probe.out", "rel\u{1b}[2J\n");
        rig.set(
            "cargo",
            "probe.err",
            "error: the `cargo clean gc` command is unstable\n",
        );
        let l = rig.scan();
        assert!(unavailable(&l, PNPM_STORE).contains("exited with 1"));
        assert!(unavailable(&l, YARN_CACHE).contains("no single folder line"));
        assert!(unavailable(&l, GO_CACHE).contains("home folder"));
        assert!(unavailable(&l, PIP_CACHE).contains("not a cache folder"));
        let npm = unavailable(&l, NPM_CACHE);
        assert!(
            npm.contains("^[") && !npm.contains('\u{1b}'),
            "display-safe: {npm}"
        );
        assert!(unavailable(&l, CARGO_REGISTRY).contains("no single Summary line"));
        assert!(!items(&l, GRADLE).is_empty(), "the others stay");
        assert!(rig.actions().is_empty());
    }

    #[test]
    fn empty_or_missing_caches_list_nothing_and_a_capped_walk_says_so() {
        let mut rig = Rig::new();
        rig.fixtures();
        rig.set(
            "go",
            "probe.out",
            &format!("{}\n", rig.caches.join("none").display()),
        );
        std::fs::create_dir_all(rig.caches.join("empty")).unwrap();
        rig.set(
            "yarn",
            "probe.out",
            &format!("{}\n", rig.caches.join("empty").display()),
        );
        rig.set("cargo", "probe.err", "     Summary 0 files\n");
        rig.tools.walk_max = 2;
        let l = rig.scan();
        for id in [GO_CACHE, YARN_CACHE, CARGO_REGISTRY] {
            assert!(items(&l, id).is_empty(), "{id}: {l:?}");
        }
        assert!(one(&l, PIP_CACHE).label.contains("(counted in part)"));
        assert!(one(&l, GRADLE).label.contains("(counted in part)"));
    }

    #[test]
    fn gradle_is_listed_from_its_own_home_and_never_removed() {
        let rig = Rig::new();
        rig.fixtures();
        let gh = rig.tmp.path().join("gradle-home");
        Rig::fill(&gh.join("caches/x"));
        let path = rig.env.get("PATH").unwrap().to_owned();
        let env = ToolEnv::from_vars([
            (OsString::from("PATH"), path),
            (OsString::from("HOME"), rig.home.clone().into_os_string()),
            (
                OsString::from("GRADLE_USER_HOME"),
                gh.clone().into_os_string(),
            ),
        ]);
        let cx = Cx {
            ctx: &rig.ctx,
            env: &env,
        };
        let mut th = rig.throttle(Instant::now() + SCAN_BOX);
        let l = rig.tools.scan(&cx, &mut th, &mut rig.log());
        let g = one(&l, GRADLE).clone();
        assert!(
            g.label
                .starts_with(gh.canonicalize().unwrap().to_str().unwrap()),
            "{g:?}"
        );
        assert_eq!(rig.clean_in(&cx, &g), Outcome::Refused(GRADLE_INFO.into()));
        assert!(rig.actions().is_empty());
    }

    #[test]
    fn stop_before_a_confirmed_item_runs_nothing() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        rig.ctx.stop.store(true, Ordering::Relaxed);
        assert_eq!(rig.clean(one(&l, NPM_CACHE)), Outcome::Stopped);
        assert!(rig.scan().iter().all(|x| x.row == Row::NotMeasured));
        assert!(rig.actions().is_empty());
    }

    // ---- parsers --------------------------------------------------------------------------

    #[test]
    fn folders_summaries_and_process_names_parse_strictly() {
        assert_eq!(parse_dir(b"/a/b\n"), Ok(PathBuf::from("/a/b")));
        assert_eq!(
            parse_dir(b"/a/\xffb\n"),
            Ok(PathBuf::from(OsStr::from_bytes(b"/a/\xffb")))
        );
        for bad in [
            &b""[..],
            b"\n",
            b"a/b\n",
            b"/\n",
            b"//\n",
            b"/a\n/b\n",
            b"/a\r\n",
            b"/a/../b\n",
            b"undefined\n",
        ] {
            assert!(
                parse_dir(bad).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        assert_eq!(
            parse_gc_summary(b"     Summary 12 files, 3.4MiB total\nwarning: x\n"),
            Ok(GC_BYTES)
        );
        assert_eq!(parse_gc_summary(b"Summary 0 files\n"), Ok(0));
        assert_eq!(parse_gc_summary(b"Summary 1 file, 512B total\n"), Ok(512));
        assert_eq!(
            parse_gc_summary(b"Summary 2 directories, 1.0KiB total\n"),
            Ok(1024)
        );
        for bad in [
            &b""[..],
            b"Summary 1 file\nSummary 2 files\n",
            b"Summary lots, 3MiB total\n",
            b"Summary 3 files, 3MiB\n",
            b"Summary 3 files, huge total\n",
            b"Summary 3 files, 99999999999EiB total\n",
            b"Removed 3 files, 3MiB total\n",
            b"\xff",
        ] {
            assert!(
                parse_gc_summary(bad).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        let p = |comm: &str, args: &[&str]| Proc {
            comm: comm.into(),
            args: args.iter().map(OsString::from).collect(),
        };
        let procs = [
            p(
                "node",
                &["node", "/usr/lib/node_modules/npm/bin/npm-cli.js", "ci"],
            ),
            p("bash", &["bash", "/home/u/yarn"]),
        ];
        assert_eq!(busy_with(&procs, &["npm"], None), Some("npm".into()));
        assert_eq!(
            busy_with(&procs, &["yarn"], None),
            None,
            "bash is not an interpreter here"
        );
        let own = [p("cargo", &["/x/cargo", "clean", "gc"])];
        assert_eq!(
            busy_with(&own, &["cargo"], Some(&["clean", "gc"][..])),
            None
        );
        assert_eq!(busy_with(&own, &["cargo"], None), Some("cargo".into()));
    }

    #[test]
    fn process_listing_reads_only_the_users_numbered_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("42");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("comm"), "npm install\n").unwrap();
        std::fs::write(d.join("cmdline"), b"npm install\0").unwrap();
        std::fs::create_dir_all(tmp.path().join("self")).unwrap();
        // Ended while listed: left out.
        std::fs::create_dir_all(tmp.path().join("43")).unwrap();
        let got = read_procs(tmp.path(), fsx::euid()).unwrap();
        assert_eq!(
            got,
            [Proc {
                comm: "npm install".into(),
                args: vec!["npm install".into()],
            }]
        );
        assert!(
            read_procs(tmp.path(), fsx::euid().wrapping_add(1))
                .unwrap()
                .is_empty()
        );
        assert!(read_procs(&tmp.path().join("none"), fsx::euid()).is_err());
    }
}
