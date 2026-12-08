//! The team janitor (DC2 = P4-5; USER-14, D127, D129, AC-T12): the one cleanup that runs
//! without the user, on the engine of this module's parent. It removes only what the AI team's
//! own finished work left in the team repos the window has open (a local root inside a repo
//! that holds `.ai-dev-team/`), in this order:
//!
//! - (a) the `target*` folders of a git worktree under `<repo>/.claude/worktrees/` on a
//!   `team/*` branch (D157) whose work is merged ([`Pass::check_worktree`]: ≥ 1 commit made on
//!   its branch, merged into the branch the main worktree has checked out, every commit its
//!   own HEAD log names held by a branch or tag, nothing changed for 2 h, no file of another
//!   user, no process and no open window in it);
//! - (b) `target` / `target-*` folders of `<repo>/.ai-dev-team/workspace/qa-artifacts/<task>/`
//!   (and of its `qc/` and `merge/`) older than 2 h, of any age below the disk floor;
//! - (c) leftover plugin clones under `<state>/team` (the team's own cleanup rules, with the
//!   team lock held only for the scan and the moves aside);
//! - (d) the merged worktree itself (`git worktree remove`, never `--force`) once nothing but
//!   the removed targets was there.
//!
//! vr-ide code decides every step (USER-13); a check that cannot be made keeps the item. The
//! process scan and the list of open windows are taken anew right before every removal. Items
//! owned by another user, or holding a file of another user, are left and reported. Removal is
//! the engine's move aside + drain; git runs below the supervision shim at nice 19, with hooks
//! and fsmonitor off and no optional lock.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::fsx::{self, Drained, Expect, WalkOpts, WalkSum};
use super::log::{self, Log};
use super::procscan::{self, InUse};
use super::registry::OpenRoots;
use super::throttle::{Gate, Throttle};
use super::{Ctx, child_wall, prio};
use crate::ai::team;

#[cfg(test)]
#[path = "janitor_tests.rs"]
mod tests;

/// A worktree or QA target must have been left alone this long.
pub const QUIET: Duration = Duration::from_secs(2 * 3600);
/// Entries the quiet check of a worktree looks at; more counts as changed (M8).
pub const QUIET_BUDGET: usize = 20_000;
/// Entries sized below one item; past it the size is a lower bound.
pub const SIZE_BUDGET: usize = 2_000_000;
/// Wall limit of one git call.
pub const GIT_WALL: Duration = Duration::from_secs(10);
/// Output kept of one git call; more is a failed call.
pub const OUT_CAP: usize = 1 << 20;
/// Where team worktrees live, below the repo.
pub const WORKTREES: &str = ".claude/worktrees";
/// The QA scratch folder, below the repo (also skipped by a worktree's quiet check).
pub const QA: &str = ".ai-dev-team/workspace/qa-artifacts";
/// The folder that marks a team repo.
pub const TEAM_DIR: &str = ".ai-dev-team";
/// The only branches whose worktrees are team output (D157).
pub const TEAM_BRANCHES: &str = "refs/heads/team/";
/// Commits a worktree's HEAD log may name before it is too long to check.
pub const HEAD_LOG_COMMITS: usize = 10_000;
/// Time the pass must still have for (c) to start.
pub const LEFTOVERS_MIN: Duration = Duration::from_secs(3);

/// What one janitor pass did (the notice and [`super::PassReport`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    /// Bytes of the items removed in full.
    pub freed: u64,
    /// Items removed in full.
    pub removed: usize,
    /// Items it tried to remove and left (another user's files, a drain that failed or
    /// stopped); a stopped drain is finished by the next pass.
    pub left: usize,
    /// The log of the pass, when a team repo was looked at.
    pub log: Option<PathBuf>,
}

/// Takes one plugin leftover away: `(team fd, team folder, name)`, true when it went.
pub(crate) type RemoveOne<'r> = dyn FnMut(BorrowedFd, &Path, &str) -> bool + 'r;

/// The team's cleanup of `<state>`, given `go` and `remove` ([`Env::plugin_tmp`]).
pub(crate) type PluginTmp<'a> = dyn Fn(&Path, &dyn Fn(Duration) -> bool, &mut RemoveOne) + 'a;

/// What the janitor reads of the machine besides files and git (fakes in tests).
pub(crate) struct Env<'a> {
    /// The user's processes ([`procscan::scan`]); called anew before every removal.
    pub in_use: &'a dyn Fn() -> InUse,
    /// The roots open in vr-ide windows ([`Ctx::open_roots`]); called anew before every removal.
    pub open_roots: &'a dyn Fn() -> OpenRoots,
    /// The team's cleanup of `<state>/team` ([`team::cleanup_by`]): `go` gets how long the team
    /// lock has been held, `remove` takes one name away while it is held.
    pub plugin_tmp: &'a PluginTmp<'a>,
}

/// The janitor body of every window ([`super::JanitorBody`]).
pub fn run(ctx: &Ctx, th: &mut Throttle, log: &mut Log) -> Done {
    let scan = || procscan::scan(Path::new("/proc"), fsx::euid(), procscan::DEADLINE);
    let open = || ctx.open_roots();
    let tmp = |state: &Path, go: &dyn Fn(Duration) -> bool, remove: &mut RemoveOne| {
        team::cleanup_by(
            state,
            Box::new(team::running_plugin_dirs),
            team::now_secs(),
            &team::pid_alive,
            go,
            remove,
        );
    };
    run_with(
        ctx,
        th,
        log,
        &Env {
            in_use: &scan,
            open_roots: &open,
            plugin_tmp: &tmp,
        },
    )
}

pub(crate) fn run_with(ctx: &Ctx, th: &mut Throttle, log: &mut Log, env: &Env) -> Done {
    let repos = team_repos(&ctx.roots);
    if repos.is_empty() {
        return Done::default();
    }
    let mut p = Pass {
        ctx,
        th,
        log,
        env,
        git: None,
        said_incomplete: false,
        done: Done::default(),
        ended: false,
    };
    p.done.log = Some(p.log.path().to_path_buf());
    p.git = find_git();
    if p.git.is_none() {
        p.say("janitor: no git program on an absolute PATH entry; worktrees are kept");
    }
    // (a), and the worktrees (d) may remove once (b) and (c) are done.
    let mut merged = Vec::new();
    for repo in &repos {
        if p.ended {
            break;
        }
        merged.extend(p.worktrees(repo));
    }
    // (b)
    for repo in &repos {
        if p.ended {
            break;
        }
        p.qa(repo);
    }
    // (c)
    if !p.ended
        && p.go()
        && let Some(state) = ctx.dir.parent()
    {
        p.leftovers(state);
    }
    // (d)
    for m in merged {
        if p.ended {
            break;
        }
        p.remove_worktree(&m);
    }
    p.done
}

/// The team repos holding `roots`: for each root, the nearest folder at or above it with a
/// `.git` folder (a linked worktree's or submodule's `.git` file is passed over) when that
/// folder also holds `.ai-dev-team/`. Neither may be a link. Sorted, without repeats.
pub(crate) fn team_repos(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        let start = root.canonicalize().unwrap_or_else(|_| root.clone());
        for dir in start.ancestors() {
            let Ok(meta) = std::fs::symlink_metadata(dir.join(".git")) else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            let team = std::fs::symlink_metadata(dir.join(TEAM_DIR)).is_ok_and(|m| m.is_dir());
            let real = dir.canonicalize().is_ok_and(|c| c == dir);
            if team && real {
                out.push(dir.to_path_buf());
            }
            break;
        }
    }
    out.sort();
    out.dedup();
    out
}

// ---------------------------------------------------------------------------------------------
// git

/// `git` from the first absolute PATH entry that has it (relative entries are never used).
fn find_git() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join("git"))
        .find(|g| {
            std::fs::metadata(g).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// The argv of one git call: hooks and fsmonitor off, no optional lock (m12, SEC-C6).
pub(crate) fn git_argv(git: &Path, args: &[OsString]) -> Vec<OsString> {
    let mut v: Vec<OsString> = vec![
        git.as_os_str().to_os_string(),
        "-c".into(),
        "core.hooksPath=/dev/null".into(),
        "-c".into(),
        "core.fsmonitor=false".into(),
        "--no-optional-locks".into(),
    ];
    v.extend(args.iter().cloned());
    v
}

/// Environment names a git child must not inherit (02_plan-cleanup.md §2).
fn dropped_env(name: &OsStr) -> bool {
    let n = name.as_bytes();
    n.starts_with(b"GIT_")
        || [
            b"CARGO_TARGET_DIR".as_slice(),
            b"CARGO_BUILD_TARGET_DIR",
            b"RUSTUP_TOOLCHAIN",
            b"GOFLAGS",
            b"RUSTC_WRAPPER",
            b"CARGO_BUILD_RUSTC_WRAPPER",
        ]
        .contains(&n)
}

fn os<S: AsRef<OsStr>>(s: S) -> OsString {
    s.as_ref().to_os_string()
}

/// A git call's end: its exit code and stdout.
type GitOut = Result<(i32, Vec<u8>), String>;

/// How a git call ended, for the log (never its output).
fn ended(r: &GitOut) -> String {
    match r {
        Ok((code, _)) => format!("exit {code}"),
        Err(e) => e.clone(),
    }
}

// ---------------------------------------------------------------------------------------------
// worktree list

/// One entry of `git worktree list --porcelain -z`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Wt {
    pub path: PathBuf,
    pub head: String,
    /// `refs/heads/<name>`; None when detached.
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
}

pub(crate) fn parse_worktrees(out: &[u8]) -> Vec<Wt> {
    let mut v = Vec::new();
    let mut cur: Option<Wt> = None;
    for field in out.split(|b| *b == 0) {
        if field.is_empty() {
            v.extend(cur.take());
            continue;
        }
        let (key, val) = match field.iter().position(|b| *b == b' ') {
            Some(i) => (&field[..i], &field[i + 1..]),
            None => (field, &b""[..]),
        };
        if key == b"worktree" {
            v.extend(cur.take());
            cur = Some(Wt {
                path: PathBuf::from(OsString::from_vec(val.to_vec())),
                ..Wt::default()
            });
            continue;
        }
        let Some(w) = cur.as_mut() else { continue };
        match key {
            b"HEAD" => w.head = String::from_utf8_lossy(val).into_owned(),
            b"branch" => w.branch = Some(String::from_utf8_lossy(val).into_owned()),
            b"detached" => w.detached = true,
            b"bare" => w.bare = true,
            b"locked" => w.locked = true,
            b"prunable" => w.prunable = true,
            _ => {}
        }
    }
    v.extend(cur);
    v
}

fn is_sha(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn lines(out: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(out)
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// the pass

/// Short size text for the log and the notice.
pub fn size_label(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut u = 0;
    // Moves up at the rounded 1000 so the label never grows past "999.9 GiB" (9 cells).
    while (v * 10.0).round() / 10.0 >= 1000.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

fn wall_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// mtime in seconds, without following a link.
fn mtime(p: &Path) -> Option<i64> {
    rustix::fs::lstat(p).ok().map(|st| st.st_mtime)
}

/// The real folders in `dir` (links and files left out), sorted by name.
fn real_dirs(dir: &Path) -> Vec<OsString> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<OsString> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name())
        .collect();
    v.sort();
    v
}

/// How an item ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Removed,
    /// Not removed by a rule (in use, young): normal.
    Kept,
    /// Tried and not removed (another user, a failed or stopped drain).
    Left,
}

struct Pass<'a, 'b> {
    ctx: &'a Ctx,
    th: &'b mut Throttle,
    log: &'b mut Log,
    env: &'a Env<'a>,
    git: Option<PathBuf>,
    /// An incomplete process scan was logged once.
    said_incomplete: bool,
    done: Done,
    /// Stop or the box ended the pass.
    ended: bool,
}

/// A worktree whose targets all went, for (d).
struct Merged {
    repo: PathBuf,
    wt: PathBuf,
    admin: PathBuf,
    /// Size of what is not a target.
    bytes: u64,
    /// Its HEAD as checked in (a); any change meanwhile keeps the worktree.
    head: HeadState,
}

/// The admin `HEAD` file and the length of `logs/HEAD`: a commit, switch or reset changes one.
type HeadState = Option<(Vec<u8>, u64)>;

fn head_state(admin: &Path) -> HeadState {
    let head = std::fs::read(admin.join("HEAD")).ok()?;
    let log = std::fs::symlink_metadata(admin.join("logs/HEAD")).ok()?;
    Some((head, log.len()))
}

impl Pass<'_, '_> {
    fn say(&mut self, text: &str) {
        self.log.line(wall_secs(), text);
    }

    /// Waits as the throttle says before an item; false when the pass ends.
    fn go(&mut self) -> bool {
        if self.th.before_item() == Gate::Stop {
            self.ended = true;
        }
        !self.ended
    }

    /// Whether a running process uses `p`, from a process scan taken now: a build started
    /// since the last check counts (an incomplete scan uses everything).
    fn used(&mut self, p: &Path) -> bool {
        let s = (self.env.in_use)();
        if !s.complete && !self.said_incomplete {
            self.said_incomplete = true;
            let why = s.unread.join("; ");
            self.say(&format!(
                "janitor: the process scan is incomplete, so every item is kept ({why})"
            ));
        }
        s.uses(p)
    }

    /// Why `dir` must stay, from the open windows and the processes read now; None when
    /// neither uses it. Called right before every removal.
    fn busy(&mut self, dir: &Path) -> Option<&'static str> {
        let open = (self.env.open_roots)();
        if !open.complete {
            return Some("the list of open vr-ide windows could not be read in full");
        }
        if open.roots.iter().any(|r| within(r, dir)) {
            return Some("open in a vr-ide window");
        }
        if self.used(dir) {
            return Some("in use by a running process (or the process scan is incomplete)");
        }
        None
    }

    /// Runs git with `args` (cwd the cleanup folder, stdin closed, stdout read up to
    /// [`OUT_CAP`]) at nice 19 below the shim, within the pass's box.
    fn git(&mut self, args: &[OsString]) -> GitOut {
        let Some(bin) = self.git.clone() else {
            return Err("no git".into());
        };
        let Some(wall) = child_wall(self.ctx.clock.now(), self.th.deadline()) else {
            return Err("no time left in the pass".into());
        };
        let wall = wall.min(GIT_WALL);
        let argv = git_argv(&bin, args);
        let mut cmd = prio::command(&argv, wall);
        for (k, _) in std::env::vars_os() {
            if dropped_env(&k) {
                cmd.env_remove(k);
            }
        }
        cmd.env("LC_ALL", "C")
            .env("NO_COLOR", "1")
            .env("TERM", "dumb")
            .current_dir(&self.ctx.dir)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        let (mut r, w) = std::io::pipe().map_err(|e| e.to_string())?;
        cmd.stdout(w);
        let reader = std::thread::Builder::new()
            .name("vr-cleanup-git-out".into())
            .spawn(move || {
                let mut out = Vec::new();
                let mut over = false;
                let mut buf = [0u8; 8192];
                loop {
                    match r.read(&mut buf) {
                        Ok(0) => break,
                        // Read on past the cap so the child never blocks on a full pipe.
                        Ok(n) if out.len() + n > OUT_CAP => over = true,
                        Ok(n) => out.extend_from_slice(&buf[..n]),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                (out, over)
            })
            .map_err(|e| e.to_string())?;
        let stop = Ordering::Relaxed;
        let end = prio::run(&self.ctx.dog, &mut cmd, Instant::now() + wall, &|| {
            self.ctx.stop.load(stop)
        });
        // The write end lives in the command until it goes.
        drop(cmd);
        let (out, over) = reader.join().map_err(|_| "the output reader failed")?;
        match end.map_err(|e| e.to_string())? {
            prio::ChildEnd::Exited(_) if over => Err("more output than expected".into()),
            prio::ChildEnd::Exited(code) => Ok((code, out)),
            prio::ChildEnd::Ended { by_stop, .. } => Err(if by_stop {
                "stopped".into()
            } else {
                "out of time".into()
            }),
        }
    }

    // ---- (a) worktrees and their targets ------------------------------------------------

    /// Removes the targets of every merged worktree of `repo`; returns the worktrees whose
    /// targets all went, for (d).
    fn worktrees(&mut self, repo: &Path) -> Vec<Merged> {
        let mut out = Vec::new();
        if self.git.is_none() {
            return out;
        }
        let main = match self.git(&[os("-C"), os(repo), os("symbolic-ref"), os("-q"), os("HEAD")]) {
            Ok((0, o)) => String::from_utf8_lossy(&o).trim().to_owned(),
            _ => String::new(),
        };
        if !main.starts_with("refs/heads/") {
            // m13: no branch to judge "merged" against.
            self.say(&format!(
                "janitor: {}: the main worktree is on a detached HEAD (no branch); every worktree is kept",
                repo.display()
            ));
            return out;
        }
        let list = match self.git(&[
            os("-C"),
            os(repo),
            os("worktree"),
            os("list"),
            os("--porcelain"),
            os("-z"),
        ]) {
            Ok((0, o)) => parse_worktrees(&o),
            other => {
                self.say(&format!(
                    "janitor: {}: git worktree list failed ({}); every worktree is kept",
                    repo.display(),
                    ended(&other)
                ));
                return out;
            }
        };
        let Some((first, rest)) = list.split_first() else {
            return out;
        };
        if first.path != repo {
            self.say(&format!(
                "janitor: {}: git names {} as the main worktree; every worktree is kept",
                repo.display(),
                first.path.display()
            ));
            return out;
        }
        for wt in rest {
            if !self.go() {
                break;
            }
            match self.check_worktree(repo, &main, wt) {
                Err(why) => self.say(&format!(
                    "janitor: kept worktree {}: {why}",
                    wt.path.display()
                )),
                Ok((admin, bytes, head)) => {
                    if self.targets_of(&wt.path) {
                        out.push(Merged {
                            repo: repo.to_path_buf(),
                            wt: wt.path.clone(),
                            admin,
                            bytes,
                            head,
                        });
                    }
                }
            }
        }
        out
    }

    /// Every rule of B2 and D157 for the worktree `wt` of `repo`; Ok with its admin folder, the
    /// size of what is not a target and its HEAD as checked, or why it stays.
    fn check_worktree(
        &mut self,
        repo: &Path,
        main: &str,
        wt: &Wt,
    ) -> Result<(PathBuf, u64, HeadState), String> {
        if wt.bare {
            return Err("bare".into());
        }
        if wt.locked {
            return Err("locked".into());
        }
        if wt.prunable {
            return Err("its folder is gone (prunable)".into());
        }
        let home = repo.join(WORKTREES);
        let confined = wt.path.parent() == Some(home.as_path())
            && home.canonicalize().is_ok_and(|c| c == home)
            && wt.path.canonicalize().is_ok_and(|c| c == wt.path)
            && std::fs::symlink_metadata(&wt.path).is_ok_and(|m| m.is_dir());
        if !confined {
            return Err(format!(
                "not under {} (or reached through a link)",
                home.display()
            ));
        }
        // D157: only a worktree on a team branch is the team's; Claude Code's own
        // (`worktree-*`), any other branch and a detached HEAD are the user's.
        let branch = match &wt.branch {
            Some(b) if b.starts_with(TEAM_BRANCHES) && b.len() > TEAM_BRANCHES.len() => b,
            Some(b) => return Err(format!("not on a team/ branch ({b}): the user's own")),
            None => return Err("detached, not on a team/ branch: the user's own".into()),
        };
        if !is_sha(&wt.head) {
            return Err("no commit checked out".into());
        }
        let admin = admin_dir(repo, &wt.path)?;
        let head = head_state(&admin);
        if head.is_none() {
            return Err("its HEAD or HEAD log cannot be read".into());
        }
        self.has_own_commit(repo, branch, &wt.head)?;
        match self.git(&[
            os("-C"),
            os(repo),
            os("merge-base"),
            os("--is-ancestor"),
            os(&wt.head),
            os(main),
        ]) {
            Ok((0, _)) => {}
            Ok((1, _)) => return Err(format!("not merged into {main}")),
            other => return Err(format!("merge check failed ({})", ended(&other))),
        }
        self.head_log_held(repo, &admin)?;
        self.own_refs_none(&wt.path)?;
        let bytes = quiet(&wt.path, &admin, self.th)?;
        if let Some(why) = self.busy(&wt.path) {
            return Err(why.into());
        }
        Ok((admin, bytes, head))
    }

    /// Every commit the worktree's own HEAD log names (both columns) is held by a branch or
    /// tag: `git worktree remove` deletes that log, the only thing that still reaches a
    /// commit made while detached and left behind.
    fn head_log_held(&mut self, repo: &Path, admin: &Path) -> Result<(), String> {
        let shas = head_log_commits(admin)?;
        if shas.is_empty() {
            return Err("its HEAD log names no commit".into());
        }
        let mut args = vec![os("-C"), os(repo), os("rev-list"), os("--max-count=1")];
        args.extend(shas.iter().map(os));
        args.extend([os("--not"), os("--branches"), os("--tags"), os("--")]);
        match self.git(&args) {
            Ok((0, o)) if o.iter().all(u8::is_ascii_whitespace) => Ok(()),
            Ok((0, _)) => Err("its HEAD log names a commit no branch or tag holds".into()),
            other => Err(format!(
                "the check of its HEAD log failed ({})",
                ended(&other)
            )),
        }
    }

    /// The worktree has no ref of its own (`refs/worktree`, `refs/bisect`): `git worktree
    /// remove` deletes its admin folder and those refs with it.
    fn own_refs_none(&mut self, wt: &Path) -> Result<(), String> {
        match self.git(&[
            os("-C"),
            os(wt),
            os("for-each-ref"),
            os("refs/worktree"),
            os("refs/bisect"),
        ]) {
            Ok((0, o)) if o.iter().all(u8::is_ascii_whitespace) => Ok(()),
            Ok((0, _)) => Err("it holds a ref of its own (refs/worktree or refs/bisect)".into()),
            other => Err(format!(
                "the check of its own refs failed ({})",
                ended(&other)
            )),
        }
    }

    /// A commit was made on the branch `branch` and it moved past where it was created (B2,
    /// m11); a branch only fast-forwarded holds no work of its own.
    fn has_own_commit(&mut self, repo: &Path, branch: &str, tip: &str) -> Result<(), String> {
        if !branch.starts_with("refs/heads/") {
            return Err(format!("odd branch {branch}"));
        }
        let log = match self.git(&[
            os("-C"),
            os(repo),
            os("reflog"),
            os("show"),
            os("--format=%H%x09%gs"),
            os(branch),
            os("--"),
        ]) {
            Ok((0, o)) => lines(&o),
            _ => Vec::new(),
        };
        let Some(oldest) = log.last() else {
            return Err("its branch has no reflog".into());
        };
        let (base, subject) = oldest.split_once('\t').unwrap_or((oldest, ""));
        if !subject.starts_with("branch: Created from") {
            return Err("its branch's reflog no longer reaches the branch's creation".into());
        }
        let made = log.iter().any(|l| {
            l.split_once('\t')
                .is_some_and(|(_, s)| s.starts_with("commit"))
        });
        if base == tip || !made {
            return Err("no commit made on its branch".into());
        }
        Ok(())
    }

    /// Removes the `target*` folders at the top of the worktree; true when none is left.
    fn targets_of(&mut self, wt: &Path) -> bool {
        let mut all = true;
        for name in real_dirs(wt) {
            if !name.as_bytes().starts_with(b"target") {
                continue;
            }
            if self.remove_item(wt, &name, None, wt) != Outcome::Removed {
                all = false;
            }
            if self.ended {
                return false;
            }
        }
        all
    }

    // ---- (b) QA targets -----------------------------------------------------------------

    fn qa(&mut self, repo: &Path) {
        let qa = repo.join(QA);
        if !qa.canonicalize().is_ok_and(|c| c == qa) {
            return;
        }
        let low = self
            .ctx
            .probes
            .free_bytes(repo)
            .is_some_and(|f| f < self.ctx.floor);
        let now = wall_secs();
        for task in real_dirs(&qa) {
            let task = qa.join(task);
            let mut places = vec![task.clone()];
            for sub in ["qc", "merge"] {
                if std::fs::symlink_metadata(task.join(sub)).is_ok_and(|m| m.is_dir()) {
                    places.push(task.join(sub));
                }
            }
            for at in places {
                for name in real_dirs(&at) {
                    let b = name.as_bytes();
                    if b != b"target" && !b.starts_with(b"target-") {
                        continue;
                    }
                    if !self.go() {
                        return;
                    }
                    let path = at.join(&name);
                    let opts = WalkOpts {
                        max_entries: SIZE_BUDGET,
                        skip: None,
                    };
                    let sum = match fsx::walk(&path, &opts, self.th) {
                        Ok(s) => s,
                        Err(e) => {
                            self.say(&format!("janitor: kept {}: {e}", path.display()));
                            continue;
                        }
                    };
                    let newest = sum.newest.max(mtime(&path)).unwrap_or(now);
                    let young = sum.partial || now.saturating_sub(newest) < QUIET.as_secs() as i64;
                    if young && !low {
                        self.say(&format!(
                            "janitor: kept {}: changed within 2 h (or too large to tell)",
                            path.display()
                        ));
                        continue;
                    }
                    self.remove_item(&at, &name, Some(sum), &path);
                    if self.ended {
                        return;
                    }
                }
            }
        }
    }

    // ---- removal ------------------------------------------------------------------------

    /// Moves `<parent>/<name>` aside and drains it, unless it is not ours, holds a file of
    /// another user, or a process or an open window uses `guard` (the item, or the worktree it
    /// belongs to) right before the move. `sum` is its walk when the caller took one.
    fn remove_item(
        &mut self,
        parent: &Path,
        name: &OsStr,
        sum: Option<WalkSum>,
        guard: &Path,
    ) -> Outcome {
        let path = parent.join(name);
        let st = match rustix::fs::lstat(&path) {
            Ok(st) => st,
            Err(e) => {
                self.say(&format!("janitor: kept {}: {e}", path.display()));
                return Outcome::Kept;
            }
        };
        let me = fsx::euid();
        if fsx::owner(&st) != me {
            self.say(&format!(
                "janitor: left {}: owned by another user",
                path.display()
            ));
            self.done.left += 1;
            return Outcome::Left;
        }
        let sum = match sum {
            Some(s) => s,
            None => {
                let opts = WalkOpts {
                    max_entries: SIZE_BUDGET,
                    skip: None,
                };
                match fsx::walk(&path, &opts, self.th) {
                    Ok(s) => s,
                    Err(e) => {
                        self.say(&format!("janitor: kept {}: {e}", path.display()));
                        return Outcome::Kept;
                    }
                }
            }
        };
        if sum.foreign {
            self.say(&format!(
                "janitor: left {}: it holds files of another user",
                path.display()
            ));
            self.done.left += 1;
            return Outcome::Left;
        }
        if !self.go() {
            return Outcome::Kept;
        }
        // Nothing but this check stands between here and the move aside.
        if let Some(why) = self.busy(guard) {
            self.say(&format!("janitor: kept {}: {why}", path.display()));
            return Outcome::Kept;
        }
        self.say(&format!(
            "janitor: remove {} ({}): move aside, then drain",
            path.display(),
            size_label(sum.bytes)
        ));
        let expect = Expect {
            dev: st.st_dev,
            ino: st.st_ino as u64,
            uid: me,
        };
        let aside = match fsx::aside(&self.ctx.dir, parent, name, expect) {
            Ok(p) => p,
            Err(e) => {
                self.say(&format!("janitor: left {}: {e}", path.display()));
                self.done.left += 1;
                return Outcome::Left;
            }
        };
        self.drain_aside(&path, &aside, expect, sum.bytes)
    }

    /// Drains `aside`, the item once at `path` moved aside as `expect`, of `bytes`.
    fn drain_aside(&mut self, path: &Path, aside: &Path, expect: Expect, bytes: u64) -> Outcome {
        match fsx::drain(aside, expect.dev, expect.ino, self.th) {
            Drained::Done { .. } => {
                if let Err(e) = fsx::unlist(&self.ctx.dir, aside) {
                    self.say(&format!("janitor: trash list: {e}"));
                }
                self.say(&format!(
                    "janitor: removed {}: freed {}",
                    path.display(),
                    size_label(bytes)
                ));
                self.done.freed += bytes;
                self.done.removed += 1;
                Outcome::Removed
            }
            Drained::Stopped { .. } => {
                self.say(&format!(
                    "janitor: left {} (moved aside to {}): the pass ended; the next pass finishes it",
                    path.display(),
                    aside.display()
                ));
                self.done.left += 1;
                self.ended = true;
                Outcome::Left
            }
            Drained::Failed { why, .. } => {
                self.say(&format!(
                    "janitor: left {} (moved aside to {}): {why}",
                    path.display(),
                    aside.display()
                ));
                self.done.left += 1;
                Outcome::Left
            }
        }
    }

    // ---- (c) plugin leftovers -----------------------------------------------------------

    /// The team's own cleanup of `<state>/team` (old copies and clones no process uses). Under
    /// the team lock each leftover is only moved aside, while the time the lock is held stays
    /// below [`team::ASIDE_HOLD`] and the pass is not stopped, so a `/team` launch waiting for
    /// the lock still gets it; the drains run after the lock is released.
    fn leftovers(&mut self, state: &Path) {
        let left = self
            .th
            .deadline()
            .saturating_duration_since(self.ctx.clock.now());
        if left < LEFTOVERS_MIN {
            self.say("janitor: plugin leftovers skipped: less than 3 s left in this pass");
            return;
        }
        let team_dir = state.join(team::TEAM_DIR);
        self.say(&format!(
            "janitor: plugin leftovers: old team copies in {} that no running process uses are moved aside, then drained",
            team_dir.display()
        ));
        let ctx = self.ctx;
        let deadline = self.th.deadline();
        let go = |held: Duration| {
            held < team::ASIDE_HOLD
                && !ctx.stop.load(Ordering::Relaxed)
                && ctx.clock.now() < deadline
        };
        let log = &mut *self.log;
        let mut moved = Vec::new();
        let mut refused = 0;
        let mut remove = |_: BorrowedFd, team: &Path, name: &str| {
            let path = team.join(name);
            let Ok(expect) = fsx::Expect::of(&path) else {
                return false;
            };
            if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
                log.line(
                    wall_secs(),
                    &format!("janitor: kept {}: not a folder", path.display()),
                );
                return false;
            }
            log.line(
                wall_secs(),
                &format!(
                    "janitor: remove plugin leftover {}: move aside, then drain",
                    path.display()
                ),
            );
            match fsx::aside(&ctx.dir, team, OsStr::new(name), expect) {
                Ok(aside) => {
                    moved.push((path, aside, expect));
                    true
                }
                Err(e) => {
                    log.line(
                        wall_secs(),
                        &format!("janitor: left {}: {e}", path.display()),
                    );
                    refused += 1;
                    false
                }
            }
        };
        (self.env.plugin_tmp)(state, &go, &mut remove);
        self.done.left += refused;
        for (path, aside, expect) in moved {
            let opts = WalkOpts {
                max_entries: SIZE_BUDGET,
                skip: None,
            };
            let bytes = fsx::walk(&aside, &opts, self.th).map_or(0, |s| s.bytes);
            self.drain_aside(&path, &aside, expect, bytes);
            if self.ended {
                // The rest stays in the trash list; the next pass drains it.
                break;
            }
        }
    }

    // ---- (d) the worktree itself --------------------------------------------------------

    fn remove_worktree(&mut self, m: &Merged) {
        let (repo, wt, bytes) = (m.repo.as_path(), m.wt.as_path(), m.bytes);
        if !self.go() {
            return;
        }
        if head_state(&m.admin) != m.head {
            self.say(&format!(
                "janitor: kept worktree {}: its HEAD changed during this pass",
                wt.display()
            ));
            return;
        }
        if let Err(why) = self.head_log_held(repo, &m.admin) {
            self.say(&format!("janitor: kept worktree {}: {why}", wt.display()));
            return;
        }
        // m8: only when nothing at all is left besides tracked, unchanged files. From here
        // on, only the process and window check stands between the status and the removal.
        match self.git(&[
            os("-C"),
            os(wt),
            os("status"),
            os("--porcelain"),
            os("--ignored"),
            os("-z"),
        ]) {
            Ok((0, o)) if o.is_empty() => {}
            Ok((0, _)) => {
                self.say(&format!(
                    "janitor: kept worktree {}: it holds changed, untracked or ignored files",
                    wt.display()
                ));
                return;
            }
            other => {
                self.say(&format!(
                    "janitor: kept worktree {}: git status failed ({})",
                    wt.display(),
                    ended(&other)
                ));
                return;
            }
        }
        if let Some(why) = self.busy(wt) {
            self.say(&format!("janitor: kept worktree {}: {why}", wt.display()));
            return;
        }
        let args = [os("-C"), os(repo), os("worktree"), os("remove"), os(wt)];
        let shown = git_argv(self.git.as_deref().unwrap_or(Path::new("git")), &args);
        self.say(&format!(
            "janitor: remove worktree {} ({}): {}",
            wt.display(),
            size_label(bytes),
            log::quote_argv(&shown)
        ));
        match self.git(&args) {
            Ok((0, _)) => {
                self.say(&format!(
                    "janitor: removed worktree {}: freed {}",
                    wt.display(),
                    size_label(bytes)
                ));
                self.done.freed += bytes;
                self.done.removed += 1;
            }
            other => {
                self.say(&format!(
                    "janitor: left worktree {}: git worktree remove ended with {}",
                    wt.display(),
                    ended(&other)
                ));
                self.done.left += 1;
            }
        }
    }
}

/// `root` (as given or resolved through links) lies in or is `dir`.
fn within(root: &Path, dir: &Path) -> bool {
    let mut forms = vec![root.to_path_buf()];
    if let Ok(c) = root.canonicalize() {
        forms.push(c);
    }
    forms.iter().any(|r| r.starts_with(dir))
}

/// The git admin folder the worktree's `.git` file names; it must be a real folder below
/// `<repo>/.git/worktrees/` (SEC-C6).
fn admin_dir(repo: &Path, wt: &Path) -> Result<PathBuf, String> {
    let dot = wt.join(".git");
    let meta = std::fs::symlink_metadata(&dot).map_err(|e| format!(".git: {e}"))?;
    if !meta.is_file() || meta.len() > 4096 {
        return Err("its .git is not a small file".into());
    }
    let text = std::fs::read(&dot).map_err(|e| format!(".git: {e}"))?;
    let line = text.split(|b| *b == b'\n').next().unwrap_or_default();
    let Some(p) = line.strip_prefix(b"gitdir: ") else {
        return Err("its .git file names no gitdir".into());
    };
    let p = PathBuf::from(OsStr::from_bytes(p));
    let p = if p.is_absolute() { p } else { wt.join(p) };
    let admin = p.canonicalize().map_err(|e| format!("its gitdir: {e}"))?;
    if admin.parent() != Some(repo.join(".git/worktrees").as_path()) {
        return Err(format!(
            "its gitdir {} is not in {}",
            admin.display(),
            repo.join(".git/worktrees").display()
        ));
    }
    Ok(admin)
}

/// The commits the worktree's own HEAD log names, old and new column, without the zero id and
/// without repeats. A missing, odd or too long log is an error: nothing can be proven.
fn head_log_commits(admin: &Path) -> Result<Vec<String>, String> {
    let p = admin.join("logs/HEAD");
    let meta = std::fs::symlink_metadata(&p).map_err(|_| "it has no HEAD log to check")?;
    if !meta.is_file() || meta.len() > OUT_CAP as u64 {
        return Err("its HEAD log is odd or too long to check".into());
    }
    let text = std::fs::read(&p).map_err(|e| format!("its HEAD log: {e}"))?;
    let mut v: Vec<String> = lines(&text)
        .iter()
        .flat_map(|l| l.split(' ').take(2).map(str::to_owned).collect::<Vec<_>>())
        .filter(|s| is_sha(s) && !s.bytes().all(|b| b == b'0'))
        .collect();
    v.sort();
    v.dedup();
    if v.len() > HEAD_LOG_COMMITS {
        return Err("its HEAD log names too many commits to check".into());
    }
    Ok(v)
}

/// Nothing below the worktree (its `target*` folders and the QA folder left out, M8) nor its
/// admin `HEAD`, `index` and `logs/HEAD` changed for [`QUIET`], and no file there belongs to
/// another user (`git worktree remove` would unlink it); Ok with the size counted.
fn quiet(wt: &Path, admin: &Path, th: &mut Throttle) -> Result<u64, String> {
    let skip = |rel: &[u8], is_dir: bool| {
        (is_dir && !rel.contains(&b'/') && rel.starts_with(b"target")) || rel == QA.as_bytes()
    };
    let opts = WalkOpts {
        max_entries: QUIET_BUDGET,
        skip: Some(&skip),
    };
    let sum = fsx::walk(wt, &opts, th).map_err(|e| e.to_string())?;
    if sum.foreign {
        return Err("it holds files of another user".into());
    }
    if sum.partial {
        return Err(format!(
            "changed within 2 h (more than {QUIET_BUDGET} entries to look at)"
        ));
    }
    let since = wall_secs() - QUIET.as_secs() as i64;
    let admin_newest = ["HEAD", "index", "logs/HEAD"]
        .iter()
        .filter_map(|f| mtime(&admin.join(f)))
        .max();
    if sum.newest.max(admin_newest).is_some_and(|t| t > since) {
        return Err("changed within 2 h".into());
    }
    Ok(sum.bytes)
}
