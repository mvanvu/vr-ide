//! Heavy-command slots shared with run-heavy.sh (AC-O5, SEC-O8).
//!
//! A slot is the same `flock` on the same lock files the script uses (`<lock>` for slot 1,
//! `<lock>.N` above), with the same owner line in `<slot lock>.owner`, so a vr-ide holder blocks
//! the script and the script blocks vr-ide. The lock path, slot count, wait and wall limits come
//! from the same environment variables and `local.md` key as the script. [`Heavy::run`] returns a
//! handle at once; [`Heavy::status`] reports queued (with the holders), running or done (exit code,
//! a 16 KiB output tail and the log path). Exit 75 when no slot frees within the wait limit, 124
//! when the command runs past its wall limit, and 75 at once, before any slot is taken, when the
//! cwd's filesystem is below the disk floor (USER-8, `AI_DEV_TEAM_DISK_MIN_GB`, default 5 GB).
//! The command is an argv, never a shell line; where an
//! argv may come from is decided by the caller (`tools.rs`, SEC-O7).

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::fs::FlockOperation;

use super::watchdog::{self, SpawnOpts, Watchdog};

/// Bytes of output a status result carries; the full output stays in the log.
pub const TAIL_BYTES: usize = 16 * 1024;
/// No slot freed within the wait limit (run-heavy.sh).
pub const EXIT_NO_SLOT: i32 = 75;
/// The command ran past its wall limit (run-heavy.sh, `timeout`).
pub const EXIT_TIMEOUT: i32 = 124;

const LOCK_NAME: &str = "ai-dev-team-heavy.lock";
const DEFAULT_WAIT_S: u64 = 1800;
const DEFAULT_WALL_S: u64 = 1800;
const DEFAULT_DISK_MIN_GB: u64 = 5;
const GIB: u64 = 1 << 30;
/// Name prefix of run logs; [`Heavy::prune_logs`] touches only files that carry it.
const LOG_PREFIX: &str = "heavy-";

/// Where the slots are and how long to wait, resolved like run-heavy.sh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeavyConfig {
    /// `AI_DEV_TEAM_LOCK`, else `$TMPDIR` (or /tmp) + `ai-dev-team-heavy.lock`.
    pub lock: PathBuf,
    /// `AI_DEV_TEAM_SLOTS`, else `heavy_slots` in `.ai-dev-team/local.md`, else max(1, threads / 8).
    pub slots: usize,
    /// `AI_DEV_TEAM_LOCK_WAIT` (default 1800 s).
    pub wait: Duration,
    /// `AI_DEV_TEAM_TIMEOUT` (default 1800 s; `0` = none): the limit of [`WallLimit::Default`].
    pub wall: Option<Duration>,
    /// Time between slot attempts (the script's 2 s); also bounds how late a wall limit fires.
    pub poll: Duration,
    /// SIGTERM → SIGKILL grace (the script's `timeout -k 30`).
    pub grace: Duration,
    /// A run without output for this long is marked stalled and its group stopped.
    pub stall_after: Option<Duration>,
    /// `AI_DEV_TEAM_DISK_MIN_GB` (default 5, anything but digits = 5): with less than this many GiB
    /// free on the filesystem of the command's cwd, a run is refused with exit 75 before it takes a
    /// slot (USER-8, same rule as run-heavy.sh).
    pub disk_min_gb: u64,
    /// `AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST` as given: the free GiB to assume instead of asking the
    /// filesystem; a value that is not a number skips the check, as the script's `[ -lt ]` does.
    pub disk_free_gb_for_test: Option<String>,
}

/// Seconds from an env value the way the script's arithmetic would take it; else the default.
fn secs(v: Option<String>, default: u64) -> u64 {
    v.filter(|s| !s.is_empty())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(default)
}

/// The first `heavy_slots: N` line (the script's sed: digits right after the key and blanks).
fn heavy_slots(local_md: &str) -> Option<String> {
    local_md.lines().find_map(|l| {
        let rest = l.strip_prefix("heavy_slots:")?.trim_start();
        let n: String = rest.chars().take_while(char::is_ascii_digit).collect();
        (!n.is_empty()).then_some(n)
    })
}

/// The script's `threads`: `nproc` with the OpenMP variables the script would pass it (nproc
/// honours `OMP_NUM_THREADS` / `OMP_THREAD_LIMIT`), else the CPUs this process may use, else 8.
fn threads(env: &dyn Fn(&str) -> Option<String>) -> usize {
    let mut cmd = Command::new("nproc");
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    for k in ["OMP_NUM_THREADS", "OMP_THREAD_LIMIT"] {
        match env(k) {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
    cmd.output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(8, |n| n.get()))
}

/// Free GiB (rounded down) for an unprivileged writer on the filesystem holding `path`.
fn free_gb(path: &Path) -> io::Result<u64> {
    let st = rustix::fs::statvfs(path)?;
    Ok(st.f_bavail.saturating_mul(st.f_frsize) / GIB)
}

/// The longest [`local_md`] waits for git: it runs on the UI thread at runtime start.
const LOCAL_MD_GIT_LIMIT: Duration = Duration::from_secs(2);

/// local.md of `cwd`, else of the main worktree (a git worktree has no copy of the ignored file).
/// git runs as vr-ide's other reads do ([`super::runtime::git_in`]: outer `GIT_*` removed, so
/// `GIT_DIR` cannot point it at another repo's local.md; no fsmonitor, no hooks) and within
/// [`LOCAL_MD_GIT_LIMIT`] (review_P2-final L5).
fn local_md(cwd: &Path) -> Option<PathBuf> {
    if let Some(here) = local_md_at(cwd) {
        return Some(here);
    }
    let mut cmd = super::runtime::git_in(cwd);
    cmd.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let out = output_within(cmd, LOCAL_MD_GIT_LIMIT)?;
    let common = String::from_utf8(out.stdout).ok()?;
    let common = common.trim();
    if !out.status.success() || common.is_empty() {
        return None;
    }
    local_md_at(Path::new(common).parent()?)
}

/// The output of `cmd` (stdin null, stderr dropped), or None when it cannot start or runs past
/// `limit` (it is killed then). For short reads only: stdout must fit the pipe buffer.
fn output_within(mut cmd: Command, limit: Duration) -> Option<std::process::Output> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// `<root>/.ai-dev-team/local.md` when it is a file. Like run-heavy.sh (T9) there is no fallback to
/// the legacy folder's `local.md` ([`super::LEGACY_STATE_DIR`]).
fn local_md_at(root: &Path) -> Option<PathBuf> {
    let file = root.join(super::STATE_DIR).join("local.md");
    file.is_file().then_some(file)
}

impl HeavyConfig {
    /// The configuration run-heavy.sh would use when started in `cwd` with this process's env.
    pub fn from_env(cwd: &Path) -> HeavyConfig {
        HeavyConfig::resolve(cwd, |k| std::env::var(k).ok())
    }

    /// As [`HeavyConfig::from_env`] with `env` as the environment.
    pub fn resolve(cwd: &Path, env: impl Fn(&str) -> Option<String>) -> HeavyConfig {
        let set = |k: &str| env(k).filter(|v| !v.is_empty());
        let lock = set("AI_DEV_TEAM_LOCK")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(set("TMPDIR").unwrap_or_else(|| "/tmp".into())).join(LOCK_NAME)
            });
        let slots = set("AI_DEV_TEAM_SLOTS")
            .or_else(|| {
                local_md(cwd)
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .and_then(|s| heavy_slots(&s))
            })
            .unwrap_or_else(|| (threads(&env) / 8).to_string());
        // `[ "$slots" -ge 1 ] || slots=1`: anything not a positive number is one slot.
        let slots = slots
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| *n >= 1)
            .unwrap_or(1);
        let wall = secs(env("AI_DEV_TEAM_TIMEOUT"), DEFAULT_WALL_S);
        HeavyConfig {
            lock,
            slots,
            wait: Duration::from_secs(secs(env("AI_DEV_TEAM_LOCK_WAIT"), DEFAULT_WAIT_S)),
            wall: (wall != 0).then(|| Duration::from_secs(wall)),
            poll: Duration::from_secs(2),
            grace: watchdog::DEFAULT_GRACE,
            stall_after: None,
            // `case "$disk_min" in ''|*[!0-9]*) disk_min=5`.
            disk_min_gb: env("AI_DEV_TEAM_DISK_MIN_GB")
                .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|v| v.parse().ok())
                .unwrap_or(DEFAULT_DISK_MIN_GB),
            disk_free_gb_for_test: set("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST"),
        }
    }

    /// USER-8: the one refusal line (the script's, word for word) when `cwd`'s filesystem has
    /// less than `disk_min_gb` GiB free.
    pub fn disk_refusal(&self, cwd: &Path) -> Option<String> {
        let (free, shown) = match &self.disk_free_gb_for_test {
            Some(raw) => (raw.trim().parse::<u64>().ok()?, raw.clone()),
            // Free space that cannot be read does not block a run.
            None => {
                let f = free_gb(cwd).ok()?;
                (f, f.to_string())
            }
        };
        (free < self.disk_min_gb).then(|| {
            format!(
                "run-heavy: only {shown}G free on {} (minimum {}G): free space first \
                 (rule-checks.sh disk <repo> <min> <scratchpad>), then rerun\n",
                cwd.display(),
                self.disk_min_gb
            )
        })
    }

    /// The lock file of slot `n` (1-based).
    pub fn slot_lock(&self, n: usize) -> PathBuf {
        if n == 1 {
            self.lock.clone()
        } else {
            let mut s = self.lock.clone().into_os_string();
            s.push(format!(".{n}"));
            PathBuf::from(s)
        }
    }

    /// The owner file of slot `n`.
    pub fn owner_path(&self, n: usize) -> PathBuf {
        let mut s = self.slot_lock(n).into_os_string();
        s.push(".owner");
        PathBuf::from(s)
    }

    /// What `run-heavy.sh --status` prints: `slot i/N: free` or the owner line.
    pub fn slot_status(&self) -> Vec<String> {
        (1..=self.slots)
            .map(|i| {
                let what = if try_slot(&self.slot_lock(i)).is_some() {
                    "free".to_string()
                } else {
                    std::fs::read_to_string(self.owner_path(i))
                        .ok()
                        .and_then(|s| s.lines().next().map(str::to_string))
                        .unwrap_or_else(|| "unknown".into())
                };
                format!("slot {i}/{}: {what}", self.slots)
            })
            .collect()
    }

    /// The first free slot, held until the returned file is dropped.
    fn acquire(&self) -> Option<(usize, File)> {
        (1..=self.slots).find_map(|i| try_slot(&self.slot_lock(i)).map(|f| (i, f)))
    }
}

/// Opens a slot lock like the script's `exec 9>>lock` and takes the flock without waiting. The
/// descriptor is close-on-exec, so a command's leftover daemons never hold the slot. A symlink at
/// the lock path is refused (the slot counts as busy).
fn try_slot(path: &Path) -> Option<File> {
    let f = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o666)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
        .ok()?;
    rustix::fs::flock(&f, FlockOperation::NonBlockingLockExclusive).ok()?;
    Some(f)
}

/// Writes the owner line like the script's `> owner`, but never through a symlink planted at the
/// path (the write is then skipped, as the script ignores a failed write).
fn write_owner(path: &Path, line: &str) {
    let f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o644)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path);
    if let Ok(mut f) = f {
        let _ = f.write_all(line.as_bytes());
    }
}

/// `HH:MM:SS`, local time (the script's `date +%H:%M:%S`).
fn clock(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let local = (secs + crate::ui::ai_changes::utc_offset(secs)).rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        local / 3600,
        local % 3600 / 60,
        local % 60
    )
}

/// The owner line the script writes: `<args joined by spaces>  [<cwd>, since HH:MM:SS]`.
pub fn owner_line(cmd: &HeavyCommand, at: SystemTime) -> String {
    format!(
        "{}  [{}, since {}]\n",
        cmd.display(),
        cmd.cwd.display(),
        clock(at)
    )
}

/// A heavy command: an argv run directly (no shell) in `cwd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeavyCommand {
    argv: Vec<String>,
    cwd: PathBuf,
}

impl HeavyCommand {
    /// Refuses an empty argv or program, a NUL byte, and a cwd that is not an absolute directory.
    pub fn new(argv: Vec<String>, cwd: PathBuf) -> Result<HeavyCommand, String> {
        match argv.first() {
            None => return Err("empty command".into()),
            Some(p) if p.is_empty() => return Err("empty program name".into()),
            _ => {}
        }
        if argv.iter().any(|a| a.contains('\0')) {
            return Err("NUL byte in an argument".into());
        }
        if !cwd.is_absolute() || !cwd.is_dir() {
            return Err(format!("not an absolute directory: {}", cwd.display()));
        }
        Ok(HeavyCommand { argv, cwd })
    }

    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The arguments joined by spaces (the script's `$*`).
    pub fn display(&self) -> String {
        self.argv.join(" ")
    }
}

/// The wall limit of one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallLimit {
    /// The configured limit ([`HeavyConfig::wall`], `AI_DEV_TEAM_TIMEOUT`).
    Default,
    /// No limit.
    Unlimited,
    After(Duration),
}

/// Names one run of [`Heavy::run`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HeavyHandle(pub u64);

/// How a finished run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeavyResult {
    /// The command's exit code (128 + signal), 75 (no slot), 124 (wall limit), 126/127 (no start).
    pub exit: i32,
    /// The watchdog marked it stalled and stopped its group.
    pub stalled: bool,
    /// The last [`TAIL_BYTES`] of the output (cut at a character boundary).
    pub tail: String,
    pub log: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeavyStatus {
    /// Waiting for a slot; what holds each slot (`slot i/N: <owner line>`).
    Queued {
        holders: Vec<String>,
    },
    Running {
        slot: usize,
        pid: u32,
        log: PathBuf,
    },
    Done(HeavyResult),
}

#[derive(Debug, Default)]
struct Jobs {
    next: u64,
    map: HashMap<u64, HeavyStatus>,
    /// Each known run's log.
    logs: HashMap<u64, PathBuf>,
}

#[derive(Debug)]
struct Shared {
    jobs: Mutex<Jobs>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, id: u64, st: HeavyStatus) {
        self.lock().map.insert(id, st);
        self.changed.notify_all();
    }
}

/// Runs heavy commands in shared slots under the watchdog.
#[derive(Debug, Clone)]
pub struct Heavy {
    cfg: HeavyConfig,
    log_dir: PathBuf,
    dog: Arc<Watchdog>,
    shared: Arc<Shared>,
}

impl Heavy {
    /// Logs go to `log_dir` (created 0700 when missing), one file per run.
    pub fn new(cfg: HeavyConfig, log_dir: PathBuf, dog: Arc<Watchdog>) -> Heavy {
        Heavy {
            cfg,
            log_dir,
            dog,
            shared: Arc::new(Shared {
                jobs: Mutex::new(Jobs::default()),
                changed: Condvar::new(),
            }),
        }
    }

    pub fn config(&self) -> &HeavyConfig {
        &self.cfg
    }

    /// Queues `cmd` and returns at once.
    pub fn run(&self, cmd: HeavyCommand, wall_limit: WallLimit) -> io::Result<HeavyHandle> {
        let wall = match wall_limit {
            WallLimit::Default => self.cfg.wall,
            WallLimit::Unlimited => None,
            WallLimit::After(d) => Some(d),
        };
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.log_dir)?;
        let id = {
            let mut jobs = self.shared.lock();
            jobs.next += 1;
            let id = jobs.next;
            jobs.map.insert(
                id,
                HeavyStatus::Queued {
                    holders: Vec::new(),
                },
            );
            id
        };
        // The start time keeps names unique across restarts that reuse a pid; the directory lives
        // longer than the process.
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let log_path = self.log_dir.join(format!(
            "{LOG_PREFIX}{started}-{}-{id}.log",
            std::process::id()
        ));
        let log = match OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&log_path)
        {
            Ok(f) => f,
            Err(e) => {
                self.shared.lock().map.remove(&id);
                return Err(e);
            }
        };
        self.shared.lock().logs.insert(id, log_path.clone());
        let job = Job {
            id,
            cmd,
            wall,
            log,
            log_path,
            cfg: self.cfg.clone(),
            dog: Arc::clone(&self.dog),
            shared: Arc::clone(&self.shared),
        };
        std::thread::Builder::new()
            .name(format!("heavy-{id}"))
            .spawn(move || job.run())?;
        Ok(HeavyHandle(id))
    }

    /// The run's state; None for an unknown handle.
    pub fn status(&self, h: HeavyHandle) -> Option<HeavyStatus> {
        self.shared.lock().map.get(&h.0).cloned()
    }

    /// Blocks until the run is done or `max` has passed, then returns its state (bounded calls).
    pub fn wait(&self, h: HeavyHandle, max: Duration) -> Option<HeavyStatus> {
        let deadline = Instant::now() + max;
        let mut jobs = self.shared.lock();
        loop {
            let st = jobs.map.get(&h.0)?;
            let left = deadline.saturating_duration_since(Instant::now());
            if matches!(st, HeavyStatus::Done(_)) || left.is_zero() {
                return Some(st.clone());
            }
            jobs = self
                .shared
                .changed
                .wait_timeout(jobs, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Drops a finished run's record and its log; false while it is not done.
    pub fn forget(&self, h: HeavyHandle) -> bool {
        let mut jobs = self.shared.lock();
        if let Some(HeavyStatus::Done(r)) = jobs.map.get(&h.0) {
            let _ = std::fs::remove_file(&r.log);
            jobs.map.remove(&h.0);
            jobs.logs.remove(&h.0);
            return true;
        }
        false
    }

    /// Log retention: removes the oldest run logs in the log directory beyond the newest `keep`.
    /// Only regular `heavy-*.log` files are touched (never through a symlink), and never the log
    /// of a run that is still queued or running. Returns how many were removed.
    pub fn prune_logs(&self, keep: usize) -> usize {
        let jobs = self.shared.lock();
        let busy: Vec<&Path> = jobs
            .map
            .iter()
            .filter(|(_, st)| !matches!(st, HeavyStatus::Done(_)))
            .filter_map(|(id, _)| jobs.logs.get(id).map(PathBuf::as_path))
            .collect();
        let Ok(dir) = std::fs::read_dir(&self.log_dir) else {
            return 0;
        };
        let mut logs: Vec<(SystemTime, PathBuf)> = dir
            .flatten()
            .filter(|e| {
                let n = e.file_name();
                let n = n.to_string_lossy();
                n.starts_with(LOG_PREFIX) && n.ends_with(".log")
            })
            .filter_map(|e| {
                let m = std::fs::symlink_metadata(e.path()).ok()?;
                m.file_type()
                    .is_file()
                    .then(|| (m.modified().unwrap_or(UNIX_EPOCH), e.path()))
            })
            .collect();
        logs.sort();
        let excess = logs.len().saturating_sub(keep);
        let mut removed = 0;
        for (_, p) in logs.into_iter().take(excess) {
            if !busy.contains(&p.as_path())
                && !foreign_live_owner(&p)
                && std::fs::remove_file(&p).is_ok()
            {
                removed += 1;
            }
        }
        removed
    }
}

/// The log names another live process as its writer (`heavy-<start>-<pid>-<id>.log`): another
/// vr-ide sharing the log directory may still be running it, and only this instance knows its
/// own runs (review_P2-5 F8). A dead owner's pid reused by an unrelated process only keeps the
/// log until that process ends. A name without a readable pid is treated as foreign and kept.
fn foreign_live_owner(log: &Path) -> bool {
    let pid = log
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(LOG_PREFIX)?.strip_suffix(".log"))
        .and_then(|n| n.split('-').nth(1))
        .and_then(|p| p.parse::<i32>().ok())
        .and_then(rustix::process::Pid::from_raw);
    let Some(pid) = pid else {
        return true;
    };
    if pid == rustix::process::getpid() {
        return false;
    }
    // EPERM: a live process of another user holds that pid.
    !matches!(
        rustix::process::test_kill_process(pid),
        Err(rustix::io::Errno::SRCH)
    )
}

struct Job {
    id: u64,
    cmd: HeavyCommand,
    wall: Option<Duration>,
    log: File,
    log_path: PathBuf,
    cfg: HeavyConfig,
    dog: Arc<Watchdog>,
    shared: Arc<Shared>,
}

impl Job {
    fn note(&self, text: &str) {
        let _ = (&self.log).write_all(text.as_bytes());
    }

    fn done(&self, exit: i32, stalled: bool) {
        let tail = tail(&self.log_path).unwrap_or_default();
        self.shared.set(
            self.id,
            HeavyStatus::Done(HeavyResult {
                exit,
                stalled,
                tail,
                log: self.log_path.clone(),
            }),
        );
    }

    fn run(self) {
        // USER-8: refuse before taking a slot rather than fail mid-build on a full disk.
        if let Some(line) = self.cfg.disk_refusal(&self.cmd.cwd) {
            self.note(&line);
            self.done(EXIT_NO_SLOT, false);
            return;
        }
        let start = Instant::now();
        let mut announced = false;
        // The script's loop: try every slot, announce the holders once, give up at the wait limit.
        let (slot, held) = loop {
            if let Some(got) = self.cfg.acquire() {
                break got;
            }
            let holders = self.cfg.slot_status();
            if !announced {
                let mut msg = format!(
                    "run-heavy: all {} heavy slot(s) busy, waiting; held by:\n",
                    self.cfg.slots
                );
                for h in &holders {
                    msg.push_str(&format!("  {h}\n"));
                }
                self.note(&msg);
                announced = true;
            }
            self.shared.set(self.id, HeavyStatus::Queued { holders });
            let waited = start.elapsed();
            if waited >= self.cfg.wait {
                self.note(&format!(
                    "run-heavy: waited {}s for a heavy slot\n",
                    self.cfg.wait.as_secs()
                ));
                self.done(EXIT_NO_SLOT, false);
                return;
            }
            std::thread::sleep(self.cfg.poll.min(self.cfg.wait - waited));
        };
        write_owner(
            &self.cfg.owner_path(slot),
            &owner_line(&self.cmd, SystemTime::now()),
        );
        let (exit, stalled) = self.supervise(slot);
        drop(held);
        if exit == EXIT_TIMEOUT {
            self.note(&format!(
                "run-heavy: timed out after {}s and was stopped: {}\n\
                 run-heavy: report it as hung (which test or step was running), do not rerun it unchanged\n",
                self.wall.map_or(0, |w| w.as_secs()),
                self.cmd.display()
            ));
        }
        self.done(exit, stalled);
    }

    /// Runs the command in its slot; (exit code, stalled).
    fn supervise(&self, slot: usize) -> (i32, bool) {
        let (out, err) = match (self.log.try_clone(), self.log.try_clone()) {
            (Ok(o), Ok(e)) => (o, e),
            (Err(e), _) | (_, Err(e)) => {
                self.note(&format!("run-heavy: cannot open the log: {e}\n"));
                return (126, false);
            }
        };
        let argv: Vec<OsString> = self.cmd.argv.iter().map(OsString::from).collect();
        // The shim's own wall limit is the backstop for a vr-ide that can no longer act (the
        // monitor below fires first): it outlasts the monitor's TERM and KILL by one grace.
        let backstop = self.wall.map(|w| w + self.cfg.grace);
        let mut cmd = Watchdog::command(&argv, backstop, self.cfg.grace);
        cmd.current_dir(&self.cmd.cwd)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        // SAFETY: nice(2) is a plain syscall; nothing allocates in the child.
        unsafe {
            cmd.pre_exec(|| {
                // Low CPU priority like the script's `nice -n 10`; failing to lower it is harmless.
                let _ = rustix::process::nice(10);
                Ok(())
            });
        }
        let opts = SpawnOpts {
            stall_after: self.cfg.stall_after,
            grace: self.cfg.grace,
        };
        let sup = match self.dog.spawn_shimmed(&mut cmd, opts) {
            Ok(s) => s,
            Err(e) => {
                self.note(&format!(
                    "run-heavy: cannot start {}: {e}\n",
                    self.cmd.argv[0]
                ));
                let code = if e.kind() == io::ErrorKind::NotFound {
                    127
                } else {
                    126
                };
                return (code, false);
            }
        };
        self.shared.set(
            self.id,
            HeavyStatus::Running {
                slot,
                pid: sup.pid(),
                log: self.log_path.clone(),
            },
        );
        let (stop, stopped) = mpsc::channel::<()>();
        let tracker = sup.tracker();
        let log = self.log_path.clone();
        let wall = self.wall;
        let grace = self.cfg.grace;
        let step = self.cfg.poll.min(Duration::from_millis(500));
        // Wall limit and output activity; ends when the waiter below drops `stop`.
        let monitor = std::thread::spawn(move || {
            let begun = Instant::now();
            let mut size = 0;
            let mut term_at: Option<Instant> = None;
            let mut killed = false;
            loop {
                match stopped.recv_timeout(step) {
                    Err(RecvTimeoutError::Timeout) => {}
                    _ => return term_at.is_some(),
                }
                let now = Instant::now();
                let len = std::fs::metadata(&log).map_or(size, |m| m.len());
                if len != size {
                    size = len;
                    tracker.touch();
                }
                tracker.tick(now);
                if term_at.is_none() && wall.is_some_and(|w| begun.elapsed() >= w) {
                    term_at = Some(now);
                    tracker.terminate();
                }
                if let Some(t) = term_at
                    && !killed
                    && now.saturating_duration_since(t) >= grace
                {
                    killed = true;
                    tracker.kill();
                }
            }
        });
        let exit = sup.wait();
        drop(stop);
        let timed_out = monitor.join().unwrap_or(false);
        match exit {
            Ok(_) if timed_out => (EXIT_TIMEOUT, false),
            Ok(x) => (x.code(), x.stalled),
            Err(e) => {
                self.note(&format!("run-heavy: lost the command: {e}\n"));
                (1, false)
            }
        }
    }
}

/// The last [`TAIL_BYTES`] of `path`, starting at a character boundary.
fn tail(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let from = len.saturating_sub(TAIL_BYTES as u64);
    f.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::with_capacity(TAIL_BYTES);
    f.take(TAIL_BYTES as u64).read_to_end(&mut buf)?;
    let skip = if from > 0 {
        buf.iter()
            .take(3)
            .take_while(|b| (**b & 0xC0) == 0x80)
            .count()
    } else {
        0
    };
    let text = String::from_utf8_lossy(&buf[skip..]);
    // Each invalid byte became a 3-byte U+FFFD: cut again so the tail stays within TAIL_BYTES.
    let mut cut = text.len().saturating_sub(TAIL_BYTES);
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    Ok(text[cut..].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orch::watchdog::tests::{gone_within, proc_stat};

    /// The plugin's `run-heavy.sh` as vr-ide shares its slots: a pinned copy of the script
    /// (the plugin is no longer part of vr-ide), the contract the parity tests below hold
    /// heavy.rs to.
    fn script() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/orch/testdata/run-heavy.sh")
    }

    /// A config on a temp lock; never the machine's real slots.
    fn cfg(dir: &Path, slots: usize) -> HeavyConfig {
        HeavyConfig {
            lock: dir.join("heavy.lock"),
            slots,
            wait: Duration::from_millis(300),
            wall: None,
            poll: Duration::from_millis(50),
            grace: Duration::from_millis(200),
            stall_after: None,
            disk_min_gb: 5,
            // The machine's real free space never decides a test.
            disk_free_gb_for_test: Some("100".into()),
        }
    }

    /// The command's own output: a run may queue for a moment first, because a child forked by
    /// another test thread holds a copy of the slot's fd until its exec closes it.
    fn output(tail: &str) -> String {
        let mut lines: Vec<&str> = tail.split_inclusive('\n').collect();
        if lines
            .first()
            .is_some_and(|l| l.starts_with("run-heavy: all "))
        {
            lines.retain(|l| !l.starts_with("run-heavy: all ") && !l.starts_with("  slot "));
        }
        lines.concat()
    }

    /// `slot_status` once every slot reads free, or after 2 s. A child that another test thread
    /// forks in the same process briefly holds a copy of a released slot's fd, until its exec
    /// closes it (CLOEXEC); a released slot must still read free once that copy is gone.
    fn settled_status(c: &HeavyConfig) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let st = c.slot_status();
            if st.iter().all(|s| s.ends_with(": free")) || Instant::now() >= deadline {
                return st;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn heavy(dir: &Path, c: HeavyConfig) -> Heavy {
        Heavy::new(c, dir.join("logs"), Watchdog::new())
    }

    fn cmd(dir: &Path, argv: &[&str]) -> HeavyCommand {
        HeavyCommand::new(argv.iter().map(|s| s.to_string()).collect(), dir.into()).unwrap()
    }

    fn done(h: &Heavy, id: HeavyHandle) -> HeavyResult {
        match h.wait(id, Duration::from_secs(20)) {
            Some(HeavyStatus::Done(r)) => r,
            other => panic!("not done: {other:?}"),
        }
    }

    fn wait_running(h: &Heavy, id: HeavyHandle) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match h.status(id) {
                Some(HeavyStatus::Running { pid, .. }) => return pid,
                Some(HeavyStatus::Done(r)) => panic!("ended early: {r:?}"),
                _ if Instant::now() > deadline => panic!("never ran"),
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    /// The script, run with an env of only what the test passes plus PATH.
    fn script_cmd(cwd: &Path, env: &[(&str, &str)]) -> Command {
        let mut c = Command::new("bash");
        c.arg(script()).current_dir(cwd).env_clear();
        c.env("PATH", std::env::var_os("PATH").unwrap_or_default());
        // The machine's real free space never decides a test (tests may override this).
        c.env("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST", "100");
        for (k, v) in env {
            c.env(k, v);
        }
        c
    }

    fn script_slots(cwd: &Path, env: &[(&str, &str)]) -> usize {
        let out = script_cmd(cwd, env).arg("--status").output().unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        let first = text.lines().next().unwrap();
        let n = first.split_once('/').unwrap().1.split_once(':').unwrap().0;
        n.parse().unwrap()
    }

    fn lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    /// `<cmd>  [<cwd>, since HH:MM:SS]` → (cmd, cwd).
    fn parse_owner(line: &str) -> (String, String) {
        let line = line.strip_suffix('\n').expect("newline-terminated");
        let (cmd, rest) = line.split_once("  [").unwrap();
        let rest = rest.strip_suffix(']').unwrap();
        let (cwd, since) = rest.rsplit_once(", since ").unwrap();
        let b = since.as_bytes();
        assert!(
            b.len() == 8 && b[2] == b':' && b[5] == b':',
            "time format: {since}"
        );
        assert!(
            since
                .split(':')
                .all(|p| p.len() == 2 && p.parse::<u8>().is_ok())
        );
        (cmd.into(), cwd.into())
    }

    #[test]
    fn slot_count_and_paths_resolve_like_the_script() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lock = root.join("l.lock");
        let lock_s = lock.to_str().unwrap();
        // No local.md, not a git repo: threads / 8, at least 1.
        let base = [("AI_DEV_TEAM_LOCK", lock_s)];
        let c = HeavyConfig::resolve(root, lookup(&base));
        assert_eq!(c.slots, script_slots(root, &base));
        assert_eq!(c.lock, lock);
        assert_eq!(c.slot_lock(2), root.join("l.lock.2"));
        assert_eq!(c.owner_path(1), root.join("l.lock.owner"));
        assert_eq!(c.owner_path(3), root.join("l.lock.3.owner"));
        assert_eq!(c.wait, Duration::from_secs(1800));
        assert_eq!(c.wall, Some(Duration::from_secs(1800)));
        // local.md in the working directory.
        std::fs::create_dir(root.join(".ai-dev-team")).unwrap();
        std::fs::write(
            root.join(".ai-dev-team/local.md"),
            "machine: x\nheavy_slots: 3   # two agents\nheavy_slots: 9\n",
        )
        .unwrap();
        assert_eq!(HeavyConfig::resolve(root, lookup(&base)).slots, 3);
        assert_eq!(script_slots(root, &base), 3);
        // The env wins; junk and 0 mean one slot.
        for (v, want) in [("2", 2), ("0", 1), ("x", 1)] {
            let env = [("AI_DEV_TEAM_LOCK", lock_s), ("AI_DEV_TEAM_SLOTS", v)];
            assert_eq!(HeavyConfig::resolve(root, lookup(&env)).slots, want, "{v}");
            assert_eq!(script_slots(root, &env), want, "script {v}");
        }
        let env = [
            ("TMPDIR", "/var/tmpx"),
            ("AI_DEV_TEAM_LOCK_WAIT", "5"),
            ("AI_DEV_TEAM_TIMEOUT", "0"),
        ];
        let c = HeavyConfig::resolve(root, lookup(&env));
        assert_eq!(c.lock, Path::new("/var/tmpx/ai-dev-team-heavy.lock"));
        assert_eq!(c.wait, Duration::from_secs(5));
        assert_eq!(c.wall, None);
    }

    #[test]
    fn local_md_comes_from_the_main_worktree_in_a_git_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main");
        std::fs::create_dir_all(main.join(".ai-dev-team")).unwrap();
        std::fs::write(main.join(".ai-dev-team/local.md"), "heavy_slots: 4\n").unwrap();
        let git = |args: &[&str], cwd: &Path| {
            let st = Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(st.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "master"], &main);
        git(
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "i",
            ],
            &main,
        );
        let wt = dir.path().join("wt");
        git(&["worktree", "add", "-q", wt.to_str().unwrap()], &main);
        let lock = dir.path().join("l.lock");
        let env = [("AI_DEV_TEAM_LOCK", lock.to_str().unwrap())];
        assert_eq!(HeavyConfig::resolve(&wt, lookup(&env)).slots, 4);
        assert_eq!(script_slots(&wt, &env), 4);
    }

    #[test]
    fn a_vr_ide_holder_blocks_the_script_with_the_same_owner_line() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = heavy(root, cfg(root, 1));
        let id = h
            .run(cmd(root, &["sleep", "2"]), WallLimit::Unlimited)
            .unwrap();
        wait_running(&h, id);
        let owner = std::fs::read_to_string(h.config().owner_path(1)).unwrap();
        let (c, cwd) = parse_owner(&owner);
        assert_eq!(
            (c.as_str(), cwd.as_str()),
            ("sleep 2", root.to_str().unwrap())
        );
        let lock = h.config().lock.to_str().unwrap().to_string();
        let out = script_cmd(
            root,
            &[
                ("AI_DEV_TEAM_LOCK", &lock),
                ("AI_DEV_TEAM_SLOTS", "1"),
                ("AI_DEV_TEAM_LOCK_WAIT", "0"),
            ],
        )
        .args(["echo", "never"])
        .output()
        .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(EXIT_NO_SLOT), "{err}");
        assert!(String::from_utf8_lossy(&out.stdout).is_empty());
        assert!(
            err.contains(&format!("slot 1/1: {}", owner.trim_end())),
            "{err}"
        );
        assert_eq!(done(&h, id).exit, 0);
        // The slot is free again for the script.
        assert_eq!(settled_status(h.config()), vec!["slot 1/1: free"]);
        let out = script_cmd(
            root,
            &[
                ("AI_DEV_TEAM_LOCK", &lock),
                ("AI_DEV_TEAM_SLOTS", "1"),
                ("AI_DEV_TEAM_LOCK_WAIT", "0"),
            ],
        )
        .args(["echo", "ran"])
        .output()
        .unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ran\n");
    }

    #[test]
    fn a_script_holder_queues_vr_ide_then_75() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let c = cfg(root, 1);
        let lock = c.lock.to_str().unwrap().to_string();
        let mut script = script_cmd(
            root,
            &[
                ("AI_DEV_TEAM_LOCK", &lock),
                ("AI_DEV_TEAM_SLOTS", "1"),
                ("AI_DEV_TEAM_TIMEOUT", "0"),
            ],
        )
        .args(["sleep", "2"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
        let owner_path = c.owner_path(1);
        let deadline = Instant::now() + Duration::from_secs(10);
        let owner = loop {
            if let Ok(s) = std::fs::read_to_string(&owner_path)
                && s.ends_with('\n')
            {
                break s;
            }
            assert!(Instant::now() < deadline, "script never took the slot");
            std::thread::sleep(Duration::from_millis(10));
        };
        let (sc, scwd) = parse_owner(&owner);
        assert_eq!(
            (sc.as_str(), scwd.as_str()),
            ("sleep 2", root.to_str().unwrap())
        );
        // vr-ide writes the same line for the same command and directory.
        let ours = owner_line(&cmd(root, &["sleep", "2"]), SystemTime::now());
        assert_eq!(parse_owner(&ours), (sc, scwd));

        let h = heavy(root, c);
        let id = h
            .run(cmd(root, &["echo", "never"]), WallLimit::Unlimited)
            .unwrap();
        let mut saw_queue = false;
        let r = loop {
            match h.status(id).unwrap() {
                HeavyStatus::Queued { holders } if !holders.is_empty() => {
                    assert_eq!(holders, vec![format!("slot 1/1: {}", owner.trim_end())]);
                    saw_queue = true;
                }
                HeavyStatus::Running { .. } => panic!("ran while the script held the slot"),
                HeavyStatus::Done(r) => break r,
                HeavyStatus::Queued { .. } => {}
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(saw_queue);
        assert_eq!(r.exit, EXIT_NO_SLOT);
        assert!(r.tail.contains("all 1 heavy slot(s) busy"), "{}", r.tail);
        assert!(r.tail.contains("waited 0s for a heavy slot"), "{}", r.tail);
        assert!(!r.tail.contains("never"));
        assert!(script.wait().unwrap().success());
        let id = h
            .run(cmd(root, &["echo", "now"]), WallLimit::Unlimited)
            .unwrap();
        assert_eq!(output(&done(&h, id).tail), "now\n");
    }

    #[test]
    fn slots_above_one_use_numbered_locks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = heavy(root, cfg(root, 2));
        let a = h
            .run(cmd(root, &["sleep", "1"]), WallLimit::Unlimited)
            .unwrap();
        let b = h
            .run(cmd(root, &["sleep", "1"]), WallLimit::Unlimited)
            .unwrap();
        wait_running(&h, a);
        wait_running(&h, b);
        let slots: Vec<String> = h.config().slot_status();
        assert!(slots[0].starts_with("slot 1/2: sleep 1  ["), "{slots:?}");
        assert!(slots[1].starts_with("slot 2/2: sleep 1  ["), "{slots:?}");
        assert!(root.join("heavy.lock.2.owner").is_file());
        assert_eq!(done(&h, a).exit, 0);
        assert_eq!(done(&h, b).exit, 0);
        assert_eq!(
            settled_status(h.config()),
            vec!["slot 1/2: free", "slot 2/2: free"]
        );
    }

    #[test]
    fn wall_limit_is_124_and_kills_the_whole_group_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = heavy(root, cfg(root, 1));
        let mut unrelated = Command::new("sleep").arg("30").spawn().unwrap();
        // The forked sleeper ignores SIGTERM (inherited), so the group SIGKILL must reach it.
        let script =
            vr_core::testutil::tie_to_test("trap '' TERM; @TEST_WAIT_MAX@ & echo $!; wait");
        let id = h
            .run(
                cmd(root, &["sh", "-c", &script]),
                WallLimit::After(Duration::from_millis(300)),
            )
            .unwrap();
        let pid = wait_running(&h, id);
        let log = match h.status(id) {
            Some(HeavyStatus::Running { log, .. }) => log,
            other => panic!("{other:?}"),
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let sleeper: u32 = loop {
            let s = std::fs::read_to_string(&log).unwrap_or_default();
            if let Some(l) = s.lines().next() {
                break l.trim().parse().unwrap();
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        };
        let (_, start) = proc_stat(sleeper).unwrap();
        let r = done(&h, id);
        assert_eq!(r.exit, EXIT_TIMEOUT);
        assert!(!r.stalled);
        assert!(r.tail.starts_with(&format!("{sleeper}\n")), "{}", r.tail);
        assert!(
            r.tail
                .contains("run-heavy: timed out after 0s and was stopped: sh -c")
        );
        assert!(gone_within(sleeper, start, Duration::from_secs(5)));
        assert!(proc_stat(pid).is_none_or(|(s, _)| s == 'Z'));
        assert!(
            unrelated.try_wait().unwrap().is_none(),
            "unrelated process untouched"
        );
        unrelated.kill().unwrap();
        unrelated.wait().unwrap();
        assert_eq!(settled_status(h.config()), vec!["slot 1/1: free"]);
    }

    #[test]
    fn a_silent_run_is_marked_stalled_and_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut c = cfg(root, 1);
        c.stall_after = Some(Duration::from_millis(300));
        let h = heavy(root, c);
        let id = h
            .run(cmd(root, &["sleep", "30"]), WallLimit::Unlimited)
            .unwrap();
        let r = done(&h, id);
        assert!(r.stalled);
        assert_eq!(r.exit, 128 + 15);
    }

    #[test]
    fn exit_codes_tail_and_argv_without_a_shell() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = heavy(root, cfg(root, 1));
        let id = h
            .run(
                cmd(root, &["sh", "-c", "echo out; echo err >&2; exit 3"]),
                WallLimit::Unlimited,
            )
            .unwrap();
        let r = done(&h, id);
        assert_eq!(r.exit, 3);
        assert_eq!(output(&r.tail), "out\nerr\n");
        assert!(r.log.starts_with(root.join("logs")));
        // Shell syntax in an argument stays a literal argument.
        let id = h
            .run(cmd(root, &["echo", "$(id); `x` | y"]), WallLimit::Unlimited)
            .unwrap();
        assert_eq!(output(&done(&h, id).tail), "$(id); `x` | y\n");
        let id = h
            .run(cmd(root, &["/nonexistent/prog-p2-5"]), WallLimit::Unlimited)
            .unwrap();
        let r = done(&h, id);
        assert_eq!(r.exit, 127);
        assert!(r.tail.contains("cannot start /nonexistent/prog-p2-5"));
        // 40 KiB of output: the tail keeps the last 16 KiB, at a character boundary.
        let id = h
            .run(
                cmd(
                    root,
                    &[
                        "sh",
                        "-c",
                        "i=0; while [ $i -lt 20000 ]; do printf 'é'; i=$((i+1)); done; echo END",
                    ],
                ),
                WallLimit::Unlimited,
            )
            .unwrap();
        let r = done(&h, id);
        assert!(r.tail.len() <= TAIL_BYTES);
        assert!(r.tail.len() > TAIL_BYTES - 4);
        assert!(r.tail.ends_with("éEND\n"));
        assert!(!r.tail.contains('\u{FFFD}'));
        assert!(std::fs::metadata(&r.log).unwrap().len() > 40_000);
        assert!(h.forget(id));
        assert_eq!(h.status(id), None);
    }

    #[test]
    fn commands_are_validated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        assert!(HeavyCommand::new(vec![], root.clone()).is_err());
        assert!(HeavyCommand::new(vec![String::new()], root.clone()).is_err());
        assert!(HeavyCommand::new(vec!["a\0b".into()], root.clone()).is_err());
        assert!(HeavyCommand::new(vec!["true".into()], "rel".into()).is_err());
        assert!(HeavyCommand::new(vec!["true".into()], root.join("missing")).is_err());
        let c = HeavyCommand::new(vec!["cargo".into(), "test".into()], root.clone()).unwrap();
        assert_eq!(c.display(), "cargo test");
        assert_eq!(c.cwd(), root);
    }

    #[test]
    fn bounded_wait_returns_the_running_state() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = heavy(root, cfg(root, 1));
        let id = h
            .run(cmd(root, &["sleep", "1"]), WallLimit::Unlimited)
            .unwrap();
        let t = Instant::now();
        let st = h.wait(id, Duration::from_millis(200)).unwrap();
        assert!(t.elapsed() < Duration::from_millis(900));
        assert!(!matches!(st, HeavyStatus::Done(_)), "{st:?}");
        assert!(!h.forget(id), "running records stay");
        assert_eq!(done(&h, id).exit, 0);
        assert_eq!(h.status(HeavyHandle(999)), None);
    }

    #[test]
    fn a_symlinked_lock_is_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let target = root.join("target");
        std::os::unix::fs::symlink(&target, root.join("heavy.lock")).unwrap();
        let h = heavy(root, cfg(root, 1));
        let id = h.run(cmd(root, &["true"]), WallLimit::Unlimited).unwrap();
        assert_eq!(done(&h, id).exit, EXIT_NO_SLOT);
        assert!(!target.exists());
    }

    // Round 1 (review_P2-5.md).

    #[test]
    fn log_names_stay_unique_when_a_new_instance_reuses_the_log_dir() {
        // F2: a restart with the same pid used to collide on `heavy-<pid>-1.log` (EEXIST).
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let first = heavy(root, cfg(root, 1));
        let a = first
            .run(cmd(root, &["true"]), WallLimit::Unlimited)
            .unwrap();
        let ra = done(&first, a);
        let second = heavy(root, cfg(root, 1));
        let b = second
            .run(cmd(root, &["true"]), WallLimit::Unlimited)
            .unwrap();
        let rb = done(&second, b);
        assert_eq!((a, b), (HeavyHandle(1), HeavyHandle(1)));
        assert_ne!(ra.log, rb.log);
        assert!(ra.log.is_file() && rb.log.is_file());
        assert!(second.forget(b));
        assert!(!rb.log.exists(), "forget removes the run's log");
    }

    #[test]
    fn prune_logs_keeps_the_newest_and_never_a_running_log_or_foreign_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = heavy(root, cfg(root, 2));
        let mut logs = Vec::new();
        for _ in 0..3 {
            let id = h.run(cmd(root, &["true"]), WallLimit::Unlimited).unwrap();
            logs.push(done(&h, id).log);
            std::thread::sleep(Duration::from_millis(20));
        }
        let running = h
            .run(cmd(root, &["sleep", "1"]), WallLimit::Unlimited)
            .unwrap();
        wait_running(&h, running);
        let other = root.join("logs/notes.txt");
        std::fs::write(&other, "x").unwrap();
        // The running log is the newest: keep 1 leaves it and drops the three finished ones.
        assert_eq!(h.prune_logs(1), 3);
        assert!(logs.iter().all(|l| !l.exists()));
        assert!(other.exists());
        // keep 0 still spares the running log.
        assert_eq!(h.prune_logs(0), 0);
        let r = done(&h, running);
        assert!(r.log.exists());
        assert_eq!(h.prune_logs(0), 1);
        assert!(!r.log.exists());
    }

    #[test]
    fn prune_logs_never_deletes_a_log_of_another_live_instance() {
        // F8: two instances share one log directory; each knows only its own runs.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = heavy(root, cfg(root, 1));
        let id = h.run(cmd(root, &["true"]), WallLimit::Unlimited).unwrap();
        let mine = done(&h, id).log;
        let logs = root.join("logs");
        // A live process that is not this one (our own child), and a pid that is surely free.
        let mut other = Command::new("sleep").arg("30").spawn().unwrap();
        let live = logs.join(format!("{LOG_PREFIX}1-{}-1.log", other.id()));
        let dead = logs.join(format!("{LOG_PREFIX}1-{}-1.log", i32::MAX));
        let odd = logs.join(format!("{LOG_PREFIX}no-pid.log"));
        for p in [&live, &dead, &odd] {
            std::fs::write(p, "x").unwrap();
        }
        assert_eq!(
            h.prune_logs(0),
            2,
            "own finished log and the dead owner's log"
        );
        assert!(!mine.exists() && !dead.exists());
        assert!(live.exists(), "a live instance's log is kept");
        assert!(odd.exists(), "a name without an owner pid is kept");
        other.kill().unwrap();
        other.wait().unwrap();
        assert_eq!(h.prune_logs(0), 1, "kept only while its owner lives");
        assert!(!live.exists());
    }

    #[test]
    fn a_symlinked_owner_file_is_never_followed() {
        // F3: the owner write used to truncate the symlink's target.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let victim = root.join("victim");
        std::fs::write(&victim, "keep me").unwrap();
        std::os::unix::fs::symlink(&victim, root.join("heavy.lock.owner")).unwrap();
        let h = heavy(root, cfg(root, 1));
        let id = h.run(cmd(root, &["true"]), WallLimit::Unlimited).unwrap();
        assert_eq!(done(&h, id).exit, 0);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep me");
    }

    #[test]
    fn the_default_wall_limit_is_the_configured_one() {
        // F4: `run(.., None)` used to mean unlimited even with AI_DEV_TEAM_TIMEOUT set.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut c = cfg(root, 1);
        c.wall = Some(Duration::from_millis(300));
        let h = heavy(root, c);
        let id = h
            .run(cmd(root, &["sleep", "30"]), WallLimit::Default)
            .unwrap();
        assert_eq!(done(&h, id).exit, EXIT_TIMEOUT);
        let id = h
            .run(cmd(root, &["sleep", "1"]), WallLimit::Unlimited)
            .unwrap();
        assert_eq!(done(&h, id).exit, 0);
    }

    #[test]
    fn the_local_md_git_read_is_bounded() {
        // review_P2-final L5: a git that hangs (a stuck filesystem) never holds the UI pass.
        let t0 = Instant::now();
        let mut slow = Command::new("sleep");
        slow.arg("5");
        assert!(output_within(slow, Duration::from_millis(100)).is_none());
        assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
        let mut quick = Command::new("echo");
        quick.arg("hi");
        let out = output_within(quick, Duration::from_secs(5)).unwrap();
        assert_eq!(out.stdout, b"hi\n");
    }

    #[test]
    fn local_md_is_read_from_the_state_folder_only_like_the_script() {
        // D120 / T9: the script reads `.ai-dev-team/local.md` only; a leftover `local.md` in the
        // legacy folder is ignored on both sides.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lock = root.join("l.lock");
        let env = [("AI_DEV_TEAM_LOCK", lock.to_str().unwrap())];
        let none = HeavyConfig::resolve(root, lookup(&env)).slots;
        assert_eq!(none, script_slots(root, &env));
        let legacy = root.join(crate::orch::LEGACY_STATE_DIR);
        std::fs::create_dir(&legacy).unwrap();
        std::fs::write(legacy.join("local.md"), "heavy_slots: 3\n").unwrap();
        assert_eq!(
            HeavyConfig::resolve(root, lookup(&env)).slots,
            none,
            "legacy ignored"
        );
        assert_eq!(script_slots(root, &env), none, "script ignores legacy");
        std::fs::create_dir(root.join(crate::orch::STATE_DIR)).unwrap();
        assert_eq!(HeavyConfig::resolve(root, lookup(&env)).slots, none);
        assert_eq!(script_slots(root, &env), none);
        std::fs::write(root.join(".ai-dev-team/local.md"), "heavy_slots: 6\n").unwrap();
        assert_eq!(HeavyConfig::resolve(root, lookup(&env)).slots, 6);
        assert_eq!(script_slots(root, &env), 6);
        assert_eq!(crate::orch::STATE_DIR, ".ai-dev-team");
    }

    #[test]
    fn the_thread_fallback_matches_the_scripts_nproc() {
        // F6: nproc honours OMP_NUM_THREADS; available_parallelism does not.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lock = root.join("l.lock");
        for omp in ["16", "24", "1"] {
            let env = [
                ("AI_DEV_TEAM_LOCK", lock.to_str().unwrap()),
                ("OMP_NUM_THREADS", omp),
            ];
            let want = (omp.parse::<usize>().unwrap() / 8).max(1);
            assert_eq!(
                HeavyConfig::resolve(root, lookup(&env)).slots,
                want,
                "{omp}"
            );
            assert_eq!(script_slots(root, &env), want, "script {omp}");
        }
    }

    #[test]
    fn the_tail_is_at_most_16_kib_even_for_invalid_utf8() {
        // F7: each invalid byte became a 3-byte U+FFFD after the byte cut.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = heavy(root, cfg(root, 1));
        let id = h
            .run(
                cmd(root, &["head", "-c", "40000", "/dev/zero"]),
                WallLimit::Unlimited,
            )
            .unwrap();
        let r = done(&h, id);
        assert_eq!(
            r.tail.len(),
            TAIL_BYTES,
            "NUL is valid UTF-8: a plain byte cut"
        );
        // 0xFF bytes, each invalid.
        let script = "i=0; while [ $i -lt 20000 ]; do printf '\\377'; i=$((i+1)); done";
        let id = h
            .run(cmd(root, &["sh", "-c", script]), WallLimit::Unlimited)
            .unwrap();
        let r = done(&h, id);
        assert!(r.tail.len() <= TAIL_BYTES, "{}", r.tail.len());
        assert!(r.tail.len() > TAIL_BYTES - 3);
        assert!(r.tail.chars().all(|c| c == '\u{FFFD}'));
    }

    #[test]
    fn low_disk_space_refuses_before_taking_a_slot() {
        // USER-8: below AI_DEV_TEAM_DISK_MIN_GB free, exit 75 with one line and no slot taken.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lock = root.join("l.lock");
        let lock_s = lock.to_str().unwrap();
        let env = [
            ("AI_DEV_TEAM_LOCK", lock_s),
            ("AI_DEV_TEAM_SLOTS", "1"),
            ("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST", "3"),
        ];
        let c = HeavyConfig::resolve(root, lookup(&env));
        assert_eq!(c.disk_min_gb, 5);
        assert_eq!(c.disk_free_gb_for_test.as_deref(), Some("3"));
        let h = heavy(root, c.clone());
        let id = h
            .run(cmd(root, &["echo", "never"]), WallLimit::Unlimited)
            .unwrap();
        let r = done(&h, id);
        assert_eq!(r.exit, EXIT_NO_SLOT);
        assert_eq!(r.tail.lines().count(), 1, "{}", r.tail);
        assert!(!c.owner_path(1).exists(), "no slot was taken");
        assert!(!lock.exists(), "the lock was never opened");
        // The script refuses the same way with the same line (it prints it on stderr).
        let out = script_cmd(root, &env)
            .args(["echo", "never"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(EXIT_NO_SLOT));
        assert!(out.stdout.is_empty());
        assert_eq!(String::from_utf8_lossy(&out.stderr), r.tail);
        assert!(!lock.exists(), "the script took no slot either");
        // Same verdict as the script on the edges of the env values.
        let cases: [(&[(&str, &str)], bool); 6] = [
            (&[("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST", "5")], false),
            (&[("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST", "4")], true),
            (
                &[
                    ("AI_DEV_TEAM_DISK_MIN_GB", "2"),
                    ("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST", "1"),
                ],
                true,
            ),
            (
                &[
                    ("AI_DEV_TEAM_DISK_MIN_GB", "0"),
                    ("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST", "0"),
                ],
                false,
            ),
            // Not digits: the floor is 5.
            (
                &[
                    ("AI_DEV_TEAM_DISK_MIN_GB", "x"),
                    ("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST", "4"),
                ],
                true,
            ),
            // A free value that is not a number skips the check.
            (&[("AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST", "lots")], false),
        ];
        for (extra, refused) in cases {
            let mut env = vec![("AI_DEV_TEAM_LOCK", lock_s), ("AI_DEV_TEAM_SLOTS", "1")];
            env.extend_from_slice(extra);
            let ours = HeavyConfig::resolve(root, lookup(&env)).disk_refusal(root);
            assert_eq!(ours.is_some(), refused, "{extra:?}");
            let out = script_cmd(root, &env).arg("true").output().unwrap();
            let theirs = String::from_utf8_lossy(&out.stderr).into_owned();
            assert_eq!(
                out.status.code() == Some(EXIT_NO_SLOT),
                refused,
                "script {extra:?}"
            );
            if let Some(line) = ours {
                assert_eq!(line, theirs, "{extra:?}");
            }
        }
        // Without the override the real filesystem decides (a floor nobody reaches refuses).
        let mut real = cfg(root, 1);
        real.disk_free_gb_for_test = None;
        real.disk_min_gb = u64::MAX;
        assert!(real.disk_refusal(root).is_some());
        real.disk_min_gb = 0;
        assert_eq!(real.disk_refusal(root), None);
    }
}
