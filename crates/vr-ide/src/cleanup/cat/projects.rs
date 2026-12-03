//! Build output of the user's projects (02_plan-cleanup.md §2 rows `cargo_targets` and
//! `node_modules`, AC-C1', AC-C3, D128, D129).
//!
//! The scan looks for projects below the start folders (`cleanup.code_roots`, else the recent
//! and open workspace folders and their parents; never the home folder or `/`), at most
//! [`DEPTH`] levels down, without following a link or leaving the start's file system:
//!
//! - `cargo_targets`: a folder holding `.git`, `Cargo.toml` and a real `target/` folder with a
//!   `CACHEDIR.TAG`; its age is the newest change (mtime or ctime) of `target/` and anything
//!   below it, read by the size walk ([`SIZE_BUDGET`] entries; a walk that cannot finish
//!   blocks the item). Cargo's layout changes between versions (`deps/` and `.fingerprint/`,
//!   or `build/<pkg>/<hash>/{fingerprint,out}`), so no folder of it is relied on;
//! - `node_modules`: a folder holding `package.json` and a real `node_modules/` folder inside a
//!   git repo; its age is the newest change of `package.json`, the lockfiles, npm's or pnpm's
//!   own record in `node_modules/` and the repo's `.git/index`.
//!
//! Times are [`fsx::changed_at`]: the later of mtime and ctime, so a project copied with its
//! times kept (`cp -a`, `rsync -a`) does not look old.
//!
//! vr-ide code decides every step (USER-13). An item in or around a folder open in any vr-ide
//! window is never listed (both ways). An item is listed but blocked (never checkable) when it
//! is younger than the age setting or its age is unknown, holds anything changed within
//! [`FRESH`], is owned by another user or holds a file of another user, sits on another mount
//! than its project, is not ignored by git or holds tracked files, is too large to check, a
//! running process uses it, or one of [`BUILD_TOOLS`] works in its project or hides its cwd
//! (an incomplete process scan uses everything).
//!
//! A confirmed item is removed by vr-ide itself, never by a tool: every check above runs again
//! right before the removal, the item must still be the folder the scan saw (dev/ino in its
//! key), and it is moved aside and drained by the engine ([`fsx::aside`], [`fsx::drain`]), which
//! never follows a link, never leaves the file system or mount and never removes a file of
//! another user. `cargo clean` is not used for targets: it cannot hold the dev/ino check at the
//! moment of removal (SEC-C4), it does not pause for input or pressure, and it would also clear
//! a `build.build-dir` set in the user's cargo configuration. Project items therefore carry no
//! argv: their action is "move aside, then remove".

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::{
    Category, Cx, Item, Listing, Outcome, Reading, Row, display, exec, listed, log_listings,
    preselected, resolve,
};
use crate::cleanup::fsx::{self, Drained, Expect, WalkOpts};
use crate::cleanup::log::{Log, escape};
use crate::cleanup::prio::ChildEnd;
use crate::cleanup::procscan::{self, InUse};
use crate::cleanup::registry::OpenRoots;
use crate::cleanup::throttle::{BATCH, Gate, Pace, Throttle};
use crate::cleanup::{ITEM_PROBE, child_wall, now_secs};

pub const CARGO: &str = "cargo_targets";
pub const NODE: &str = "node_modules";

/// The ids this module owns, in the registry's order.
pub const IDS: [&str; 2] = [CARGO, NODE];

/// Levels below a start folder the project search goes down to.
pub const DEPTH: usize = 4;
/// Entries the project search looks at over every start folder; past it the search ends.
pub const FIND_BUDGET: usize = 200_000;
/// Entries sized (and, for a cargo target, dated) below one item; more blocks it ("too large
/// to check").
pub const SIZE_BUDGET: usize = 2_000_000;
/// Nothing in an item may have changed within this (the quiet window of project items).
pub const FRESH: Duration = Duration::from_secs(24 * 3600);
/// The file that marks a real cargo target folder.
pub const CACHEDIR_TAG: &str = "CACHEDIR.TAG";
/// Lockfiles next to `package.json` that date a `node_modules`.
pub const LOCKFILES: [&str; 6] = [
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "bun.lockb",
];
/// Records npm and pnpm keep inside `node_modules` of the last install.
pub const NODE_RECORDS: [&str; 2] = [".package-lock.json", ".modules.yaml"];
/// Programs that write build output: one whose cwd is at or below a project keeps its items
/// (a build just started may hold no file in `target/` yet), and so does one whose cwd cannot
/// be read.
pub const BUILD_TOOLS: [&str; 6] = ["cargo", "rustc", "npm", "pnpm", "node", "yarn"];

const DAY: i64 = 86_400;

/// The project categories.
pub struct Projects;

/// What the scan and the removal read of the machine besides files (fakes in tests).
pub(crate) struct Env<'a> {
    /// The user's processes ([`procscan::scan`]); read anew for every item.
    pub in_use: &'a dyn Fn() -> InUse,
    /// The roots open in vr-ide windows ([`crate::cleanup::Ctx::open_roots`]); read anew for
    /// every item.
    pub open_roots: &'a dyn Fn() -> OpenRoots,
    /// The recent workspace folders (`<state>/recent.toml`).
    pub recent: Vec<PathBuf>,
    /// The user's home folder: never a start folder.
    pub home: Option<PathBuf>,
}

impl Category for Projects {
    fn ids(&self) -> &'static [&'static str] {
        &IDS
    }

    fn scan(&self, cx: &Cx, th: &mut Throttle, log: &mut Log) -> Vec<Listing> {
        let (in_use, open) = sys_probes(cx);
        scan_with(cx, th, log, &sys_env(cx, &in_use, &open))
    }

    fn clean(&self, cx: &Cx, item: &Item, th: &mut Throttle, log: &mut Log) -> Outcome {
        let (in_use, open) = sys_probes(cx);
        clean_with(cx, item, th, log, &sys_env(cx, &in_use, &open))
    }

    /// Free space of the file system the folder is on, read at its parent (the folder itself is
    /// gone afterwards; the move aside stays on that file system).
    fn reading(&self, cx: &Cx, item: &Item, _: Instant) -> Option<Reading> {
        reading_at(cx, item)
    }
}

type InUseFn = Box<dyn Fn() -> InUse>;
type OpenFn<'a> = Box<dyn Fn() -> OpenRoots + 'a>;

fn sys_probes<'a>(cx: &'a Cx) -> (InUseFn, OpenFn<'a>) {
    let in_use: InUseFn =
        Box::new(|| procscan::scan(Path::new("/proc"), fsx::euid(), procscan::DEADLINE));
    let open: OpenFn<'a> = Box::new(move || cx.ctx.open_roots());
    (in_use, open)
}

fn sys_env<'a>(cx: &Cx, in_use: &'a InUseFn, open: &'a OpenFn<'a>) -> Env<'a> {
    // The recent list lives next to the cleanup folder (`<state>/recent.toml`).
    let recent = cx
        .ctx
        .dir
        .parent()
        .map(|state| vr_config::RecentWorkspaces::load(&state.join(vr_config::RECENT_FILE)).0)
        .map(|l| l.entries.into_iter().flat_map(|e| e.roots).collect())
        .unwrap_or_default();
    Env {
        in_use: &**in_use,
        open_roots: &**open,
        recent,
        home: cx.env.get("HOME").map(PathBuf::from),
    }
}

// ---- start folders and the project search ------------------------------------------------------

/// The folders the search starts from: `code_roots` when set, else every recent and open
/// workspace folder and its parent. Each is resolved through links and must be a folder; `/`,
/// the home folder and every folder above it never are one (a search from `/home` would walk
/// the whole home folder). Sorted, without repeats.
pub(crate) fn starts(
    code_roots: &[String],
    recent: &[PathBuf],
    open: &[PathBuf],
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let wanted: Vec<PathBuf> = if code_roots.is_empty() {
        recent
            .iter()
            .chain(open)
            .flat_map(|r| [Some(r.clone()), r.parent().map(Path::to_path_buf)])
            .flatten()
            .collect()
    } else {
        code_roots.iter().map(PathBuf::from).collect()
    };
    let home = home.and_then(|h| h.canonicalize().ok());
    let mut out: Vec<PathBuf> = wanted
        .into_iter()
        .filter(|p| p.is_absolute())
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| {
            p.parent().is_some() && !home.as_ref().is_some_and(|h| h.starts_with(p)) && p.is_dir()
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What the search found: item paths per category, sorted, without repeats.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    pub cargo: Vec<PathBuf>,
    pub node: Vec<PathBuf>,
    /// The search ended at [`FIND_BUDGET`].
    pub over_budget: bool,
}

/// A real (not linked) folder at `p`.
fn real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// A real (not linked) file at `p`.
fn real_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

/// `.git` (a folder, or a worktree's file) at `dir`, not a link.
fn has_git(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir.join(".git")).is_ok_and(|m| m.is_dir() || m.is_file())
}

/// Searches `starts` breadth first, [`DEPTH`] levels down, never through a link, never onto
/// another file system, never into hidden folders, `target` or `node_modules`. None when Stop
/// or the box ended it.
pub(crate) fn find(starts: &[PathBuf], pace: &mut dyn Pace, log: &mut Log) -> Option<Found> {
    let mut found = Found::default();
    let mut seen = 0usize;
    'starts: for start in starts {
        let Ok(meta) = std::fs::symlink_metadata(start) else {
            continue;
        };
        let dev = meta.dev();
        let mut level = vec![start.clone()];
        for depth in 0..=DEPTH {
            let mut next = Vec::new();
            for dir in level {
                let Ok(rd) = std::fs::read_dir(&dir) else {
                    continue;
                };
                for entry in rd.flatten() {
                    if seen >= FIND_BUDGET {
                        found.over_budget = true;
                        break 'starts;
                    }
                    if seen.is_multiple_of(BATCH) && pace.batch() == Gate::Stop {
                        return None;
                    }
                    seen += 1;
                    let name = entry.file_name();
                    let b = name.as_bytes();
                    // file_type never follows a link.
                    let Ok(ft) = entry.file_type() else {
                        continue;
                    };
                    if !ft.is_dir() || b.starts_with(b".") || b == b"node_modules" || b == b"target"
                    {
                        continue;
                    }
                    if depth < DEPTH
                        && std::fs::symlink_metadata(entry.path()).is_ok_and(|m| m.dev() == dev)
                    {
                        next.push(entry.path());
                    }
                }
                if has_git(&dir)
                    && real_file(&dir.join("Cargo.toml"))
                    && real_dir(&dir.join("target"))
                    && real_file(&dir.join("target").join(CACHEDIR_TAG))
                {
                    found.cargo.push(dir.join("target"));
                }
                if real_file(&dir.join("package.json")) && real_dir(&dir.join("node_modules")) {
                    found.node.push(dir.join("node_modules"));
                }
            }
            level = next;
        }
    }
    if found.over_budget {
        log.line(
            now_secs(),
            &format!("projects: the search stopped after {FIND_BUDGET} entries"),
        );
    }
    for v in [&mut found.cargo, &mut found.node] {
        v.sort();
        v.dedup();
    }
    Some(found)
}

// ---- one item ---------------------------------------------------------------------------------

/// What the checks saw of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen {
    pub expect: Expect,
    pub bytes: u64,
    /// Seconds since it was last used (its age rule's input).
    pub age: Option<i64>,
}

/// Why an item is not offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Not {
    /// Not an item of the category (or gone): not listed.
    Item(String),
    /// In or around a folder open in a vr-ide window: never listed.
    Open,
    /// Listed, never checkable.
    Blocked(Option<Seen>, String),
    /// Stop or the box came first.
    Cut,
}

fn block(seen: Seen, why: impl Into<String>) -> Not {
    Not::Blocked(Some(seen), why.into())
}

/// The mount id of `p` (not followed when it is a link); tests may fake it per inode.
fn mount_id(p: &Path) -> std::io::Result<u64> {
    #[cfg(test)]
    {
        let ino = std::fs::symlink_metadata(p)?.ino();
        if let Some(id) = fsx::seam::MOUNTS.with(|m| m.borrow().get(&ino).copied()) {
            return Ok(id);
        }
    }
    use rustix::fs::{AtFlags, StatxFlags};
    let st = rustix::fs::statx(
        rustix::fs::CWD,
        p,
        AtFlags::SYMLINK_NOFOLLOW,
        StatxFlags::MNT_ID,
    )?;
    if st.stx_mask & StatxFlags::MNT_ID.bits() == 0 {
        return Err(std::io::Error::other("the kernel gives no mount id"));
    }
    Ok(st.stx_mnt_id)
}

/// `p` is absolute and plain: no `.`, `..` or empty part.
fn plain_abs(p: &Path) -> bool {
    let mut c = p.components();
    c.next() == Some(Component::RootDir) && c.all(|c| matches!(c, Component::Normal(_)))
}

/// The newest change ([`fsx::changed_at`]) of `package.json`, the lockfiles, the install
/// records in `node_modules` and the repo's `.git/index`.
pub(crate) fn node_age(project: &Path, repo: &Path) -> Option<i64> {
    let files = std::iter::once(project.join("package.json"))
        .chain(LOCKFILES.iter().map(|f| project.join(f)))
        .chain(NODE_RECORDS.iter().map(|f| project.join(NODE).join(f)))
        .chain(std::iter::once(repo.join(".git").join("index")));
    files
        .filter_map(|f| std::fs::symlink_metadata(f).ok())
        .filter(|m| m.is_file())
        .map(|m| fsx::changed_at(m.mtime(), m.ctime()))
        .max()
}

/// The nearest folder at or above `dir` holding `.git`.
fn repo_of(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|a| has_git(a)).map(Path::to_path_buf)
}

/// Runs git read-only in `repo` (hooks and fsmonitor off, no optional lock);
/// cwd `<state>/cleanup`, fixed environment, low priority, at most [`ITEM_PROBE`] and never
/// past `deadline` (the pass's box).
fn git(
    cx: &Cx,
    deadline: Instant,
    git: &Path,
    repo: &Path,
    args: &[&OsStr],
) -> Result<(i32, Vec<u8>), Not> {
    let mut argv: Vec<OsString> = vec![
        git.into(),
        "-c".into(),
        "core.hooksPath=/dev/null".into(),
        "-c".into(),
        "core.fsmonitor=false".into(),
        "--no-optional-locks".into(),
        "-C".into(),
        repo.into(),
    ];
    argv.extend(args.iter().map(|a| a.to_os_string()));
    let cut =
        || cx.ctx.stop.load(Ordering::Relaxed) || child_wall(Instant::now(), deadline).is_none();
    let ran = exec(cx, &argv, ITEM_PROBE, deadline, true).map_err(|e| {
        if cut() {
            Not::Cut
        } else {
            Not::Blocked(None, format!("git: {e}"))
        }
    })?;
    match ran.end {
        ChildEnd::Exited(c) if !ran.open && !ran.over => Ok((c, ran.out)),
        ChildEnd::Exited(_) if cut() => Err(Not::Cut),
        ChildEnd::Exited(_) => Err(Not::Blocked(None, "git: odd output".into())),
        ChildEnd::Ended { by_stop: true, .. } => Err(Not::Cut),
        ChildEnd::Ended { .. } if ran.boxed => Err(Not::Cut),
        ChildEnd::Ended { .. } => Err(Not::Blocked(None, "git: timed out".into())),
    }
}

/// The item at `rel` of `repo` is ignored by git and holds no tracked file; else the reason
/// (`Not::Blocked(None, ..)`) or `Not::Cut`.
fn git_ok(cx: &Cx, deadline: Instant, repo: &Path, rel: &Path) -> Result<(), Not> {
    let blocked = |why: String| Not::Blocked(None, why);
    let prog = resolve(cx.env, "git").map_err(|e| blocked(format!("cannot ask git: {e}")))?;
    let mut dir = rel.as_os_str().to_os_string();
    dir.push("/");
    let args = [
        OsStr::new("check-ignore"),
        OsStr::new("-q"),
        OsStr::new("--"),
        &dir,
    ];
    match git(cx, deadline, &prog, repo, &args)? {
        (0, _) => {}
        (1, _) => return Err(blocked("not ignored by git".into())),
        (c, _) => return Err(blocked(format!("git check-ignore exited with {c}"))),
    }
    // check-ignore refuses pathspec magic outright; ls-files gets every path literally.
    let args = [
        OsStr::new("--literal-pathspecs"),
        OsStr::new("ls-files"),
        OsStr::new("-z"),
        OsStr::new("--cached"),
        OsStr::new("--"),
        rel.as_os_str(),
    ];
    match git(cx, deadline, &prog, repo, &args)? {
        (0, out) if out.is_empty() => Ok(()),
        (0, _) => Err(blocked("git tracks files inside it".into())),
        (c, _) => Err(blocked(format!("git ls-files exited with {c}"))),
    }
}

/// Every check of item `path` of category `id` (02_plan-cleanup.md §2 per-item blocks), the
/// open windows and the process scan read now, in this order: shape, link, open windows,
/// owner, mount, git repo, size walk, quiet window, age, git, processes, build tools.
pub(crate) fn check(
    cx: &Cx,
    env: &Env,
    th: &mut Throttle,
    id: &str,
    path: &Path,
) -> Result<Seen, Not> {
    let want = if id == CARGO { "target" } else { NODE };
    let (Some(project), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(Not::Item("not a project folder".into()));
    };
    if !plain_abs(path) || name != want {
        return Err(Not::Item(format!("not a {want} folder")));
    }
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => return Err(Not::Item(e.to_string())),
    };
    if meta.file_type().is_symlink() {
        return Err(Not::Item("a link (links are never followed)".into()));
    }
    if !meta.is_dir() {
        return Err(Not::Item("not a folder".into()));
    }
    let marked = if id == CARGO {
        has_git(project)
            && real_file(&project.join("Cargo.toml"))
            && real_file(&path.join(CACHEDIR_TAG))
    } else {
        real_file(&project.join("package.json"))
    };
    if !marked {
        return Err(Not::Item(format!("no longer a {want} folder of a project")));
    }
    if (env.open_roots)().holds(path) {
        return Err(Not::Open);
    }
    let me = fsx::euid();
    let st = rustix::fs::lstat(path).map_err(|e| Not::Item(e.to_string()))?;
    let mut seen = Seen {
        expect: Expect {
            dev: st.st_dev,
            ino: st.st_ino as u64,
            uid: fsx::owner(&st),
        },
        bytes: 0,
        age: None,
    };
    if seen.expect.uid != me {
        return Err(block(seen, "owned by another user"));
    }
    let same_mount = std::fs::symlink_metadata(project).is_ok_and(|p| p.dev() == st.st_dev)
        && matches!((mount_id(path), mount_id(project)), (Ok(a), Ok(b)) if a == b);
    if !same_mount {
        return Err(block(seen, "on another mount than its project"));
    }
    let Some(repo) = repo_of(project) else {
        return Err(block(seen, "not in a git repository"));
    };
    let opts = WalkOpts {
        max_entries: SIZE_BUDGET,
        skip: None,
    };
    let sum = match fsx::walk(path, &opts, th) {
        Ok(s) => s,
        Err(e) => return Err(block(seen, e.to_string())),
    };
    if th.ended() {
        return Err(Not::Cut);
    }
    seen.bytes = sum.bytes;
    if sum.foreign {
        return Err(block(seen, "holds files of another user"));
    }
    if sum.partial {
        return Err(block(seen, "too large to check"));
    }
    let now = now_secs();
    // The whole item, its own folder included (an entry added or removed changes it).
    let changed = sum
        .newest_change
        .max(Some(fsx::changed_at(st.st_mtime, st.st_ctime)));
    if now.saturating_sub(changed.unwrap_or(now)) < FRESH.as_secs() as i64 {
        return Err(block(seen, "something in it changed within 24 h"));
    }
    let (newest, days) = if id == CARGO {
        (changed, cx.ctx.settings.target_age_days)
    } else {
        (
            node_age(project, &repo),
            cx.ctx.settings.node_modules_age_days,
        )
    };
    let Some(newest) = newest else {
        return Err(block(seen, "its age is unknown"));
    };
    let age = now.saturating_sub(newest);
    seen.age = Some(age);
    if age < i64::from(days) * DAY {
        return Err(block(
            seen,
            format!("used {} d ago; stale after {days} d", age.max(0) / DAY),
        ));
    }
    let rel = path.strip_prefix(&repo).unwrap_or(path);
    match git_ok(cx, th.deadline(), &repo, rel) {
        Ok(()) => {}
        Err(Not::Blocked(_, why)) => return Err(block(seen, why)),
        Err(_) => return Err(Not::Cut),
    }
    let procs = (env.in_use)();
    if !procs.complete {
        return Err(block(
            seen,
            "the process scan is incomplete, so it may be in use",
        ));
    }
    if procs.uses(path) {
        return Err(block(seen, "in use by a running process"));
    }
    if procs.tool_in(project, &BUILD_TOOLS) {
        return Err(block(
            seen,
            "a build tool works in its project (or hides where it works)",
        ));
    }
    Ok(seen)
}

/// An item's key: `<dev>:<ino>:<path>` of what the scan saw. None for a path that is not text.
fn key(seen: &Seen, path: &Path) -> Option<String> {
    let p = path.to_str()?;
    Some(format!("{}:{}:{p}", seen.expect.dev, seen.expect.ino))
}

/// [`Category::reading`] of a project item: free bytes where its folder is, read after that
/// file system committed what was deleted (btrfs and ZFS give space back only at a commit).
pub(crate) fn reading_at(cx: &Cx, item: &Item) -> Option<Reading> {
    if !IDS.contains(&item.category) {
        return None;
    }
    let (_, _, path) = parse_key(&item.key)?;
    let at = path.parent()?;
    cx.ctx.probes.commit_frees(at);
    cx.ctx.probes.free_bytes(at).map(Reading::Free)
}

/// The key's dev, ino and path.
fn parse_key(key: &str) -> Option<(u64, u64, PathBuf)> {
    let mut it = key.splitn(3, ':');
    let dev = it.next()?.parse().ok()?;
    let ino = it.next()?.parse().ok()?;
    let path = PathBuf::from(it.next()?);
    plain_abs(&path).then_some((dev, ino, path))
}

fn item(
    cx: &Cx,
    id: &'static str,
    path: &Path,
    seen: &Seen,
    blocked: Option<String>,
) -> Option<Item> {
    let key = key(seen, path)?;
    Some(Item {
        category: id,
        key,
        label: display(&path.to_string_lossy()),
        count: 1,
        bytes: seen.bytes,
        up_to: false,
        age: seen.age.map(|a| u64::try_from(a).unwrap_or(0)),
        argv: Vec::new(),
        selected: blocked.is_none() && preselected(cx.ctx.settings.mode(id)),
        blocked,
    })
}

// ---- scan and clean ---------------------------------------------------------------------------

pub(crate) fn scan_with(cx: &Cx, th: &mut Throttle, log: &mut Log, env: &Env) -> Vec<Listing> {
    let settings = &cx.ctx.settings;
    let wanted: Vec<&'static str> = IDS
        .into_iter()
        .filter(|id| listed(settings.mode(id)))
        .collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let cut = |ids: &[&'static str]| -> Vec<Listing> {
        ids.iter()
            .map(|id| Listing {
                id,
                row: Row::NotMeasured,
            })
            .collect()
    };
    if th.before_item() == Gate::Stop {
        return cut(&wanted);
    }
    let from = starts(
        &settings.code_roots,
        &env.recent,
        &cx.ctx.roots,
        env.home.as_deref(),
    );
    log.line(
        now_secs(),
        &format!("projects: searching {} start folder(s)", from.len()),
    );
    let Some(found) = find(&from, th, log) else {
        return cut(&wanted);
    };
    let mut out = Vec::new();
    for (n, &id) in wanted.iter().enumerate() {
        let paths = if id == CARGO {
            &found.cargo
        } else {
            &found.node
        };
        let mut items = Vec::new();
        let mut ended = false;
        for path in paths {
            if th.before_item() == Gate::Stop {
                ended = true;
                break;
            }
            let shown = escape(&path.to_string_lossy());
            let (seen, blocked) = match check(cx, env, th, id, path) {
                Ok(seen) => (seen, None),
                Err(Not::Blocked(Some(seen), why)) => (seen, Some(why)),
                Err(Not::Blocked(None, why) | Not::Item(why)) => {
                    log.line(now_secs(), &format!("{id}: not listed: {shown}: {why}"));
                    continue;
                }
                Err(Not::Open) => {
                    log.line(
                        now_secs(),
                        &format!(
                            "{id}: not listed: {shown}: in or around a folder open in a vr-ide \
                             window (or the window list could not be read)"
                        ),
                    );
                    continue;
                }
                Err(Not::Cut) => {
                    ended = true;
                    break;
                }
            };
            if let Some(why) = &blocked {
                log.line(now_secs(), &format!("{id}: blocked: {shown}: {why}"));
            }
            match item(cx, id, path, &seen, blocked) {
                Some(it) => items.push(it),
                None => log.line(
                    now_secs(),
                    &format!("{id}: not listed: {shown}: the path is not text"),
                ),
            }
        }
        if ended {
            out.extend(cut(&wanted[n..]));
            break;
        }
        out.push(Listing {
            id,
            row: Row::Items(items),
        });
    }
    log_listings(log, &out);
    out
}

pub(crate) fn clean_with(
    cx: &Cx,
    item: &Item,
    th: &mut Throttle,
    log: &mut Log,
    env: &Env,
) -> Outcome {
    let id = item.category;
    let refuse = |log: &mut Log, why: String| {
        log.line(now_secs(), &format!("{id}: refused: {why}"));
        Outcome::Refused(why)
    };
    let cut = || {
        if cx.ctx.stop.load(Ordering::Relaxed) {
            Outcome::Stopped
        } else {
            Outcome::NoTime
        }
    };
    if !IDS.contains(&id) {
        return refuse(log, "not a project category".into());
    }
    if !listed(cx.ctx.settings.mode(id)) {
        return refuse(log, "the category is turned off".into());
    }
    if let Some(why) = &item.blocked {
        return refuse(log, why.clone());
    }
    let Some((dev, ino, path)) = parse_key(&item.key) else {
        return refuse(log, "not an item of this category".into());
    };
    if !item.argv.is_empty() {
        return refuse(log, "project items run no command".into());
    }
    if th.before_item() == Gate::Stop {
        return cut();
    }
    let shown = escape(&path.to_string_lossy());
    // Everything the scan checked is checked again now, processes and open windows last.
    let seen = match check(cx, env, th, id, &path) {
        Ok(s) => s,
        Err(Not::Cut) => return cut(),
        Err(Not::Open) => return refuse(log, format!("{shown}: open in a vr-ide window")),
        Err(Not::Item(why) | Not::Blocked(_, why)) => {
            return refuse(log, format!("{shown}: {why}"));
        }
    };
    if (seen.expect.dev, seen.expect.ino) != (dev, ino) {
        return refuse(log, format!("{shown}: changed since the scan"));
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return refuse(log, "not a project folder".into());
    };
    if let Err(e) = fsx::ensure_state_dir(&cx.ctx.dir) {
        return refuse(log, e.to_string());
    }
    log.line(
        now_secs(),
        &format!(
            "{id}: plan: {shown} ({} bytes): move aside, then remove",
            seen.bytes
        ),
    );
    // Nothing but the move itself (which checks dev/ino/uid again) follows this look.
    if (env.open_roots)().holds(&path) {
        return refuse(log, format!("{shown}: open in a vr-ide window"));
    }
    let aside = match fsx::aside(&cx.ctx.dir, parent, name, seen.expect) {
        Ok(p) => p,
        Err(e) => return refuse(log, format!("{shown}: {e}")),
    };
    let end = match fsx::drain(&aside, seen.expect.dev, seen.expect.ino, th) {
        Drained::Done { .. } => {
            if let Err(e) = fsx::unlist(&cx.ctx.dir, &aside) {
                log.line(now_secs(), &format!("{id}: trash list: {e}"));
            }
            Outcome::Done
        }
        // The rest stays listed in the trash list; the next pass finishes it (M10).
        Drained::Stopped { .. } => cut(),
        Drained::Failed { why, .. } => Outcome::Failed(format!(
            "left in {}: {why}",
            escape(&aside.to_string_lossy())
        )),
    };
    log.line(now_secs(), &format!("{id}: result: {shown}: {end:?}"));
    end
}

#[cfg(test)]
#[path = "projects_tests.rs"]
mod tests;
