//! Orchestrator runtime of one vr-ide process (plan "App wiring", "Process supervision",
//! AC-O11, AC-O12, SEC-O8, SEC-O13).
//!
//! The app holds a [`Runtime`] and the event loop calls [`tick`] once per background pass. When
//! the window's first root is a local folder with a team state folder (`.vr-team/`), the runtime
//! takes that repo's orchestrator lock:
//! - lock taken: it reconciles every board once (rows left running by a crash → paused), starts
//!   the team MCP server, owns the heavy slots and the watchdog, drains the server's events on
//!   the UI thread and ticks the watchdog and the boards;
//! - lock held by another vr-ide: viewer, no server and no children (AC-O12);
//! - a remote window never starts it, and a window that becomes remote stops it (SEC-O13,
//!   `// place: local-only`).
//!
//! Dropping the runtime (the app ends, the root changes) stops the server first, then every
//! child this process started (SIGTERM, SIGKILL after [`EXIT_GRACE`]), then releases the lock.
//! A SIGKILLed vr-ide is covered by the supervision shim instead ([`super::shim`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use super::heavy::{Heavy, HeavyConfig};
use super::mcp::{self, McpServer, Registry, ServerConfig, ServerEvent};
use super::store::{self, Access, BoardStore, OrchestratorLock};
use super::watchdog::Watchdog;

/// SIGTERM → SIGKILL for children still running when the runtime stops; short, because the
/// app waits for it on exit.
pub const EXIT_GRACE: Duration = Duration::from_secs(2);
/// How often a window without a running orchestrator looks for `.vr-team/` again.
pub const PROBE_EVERY: Duration = Duration::from_secs(5);
/// How often the boards are re-read and new boards opened (and reconciled).
pub const BOARDS_EVERY: Duration = Duration::from_secs(2);
/// Heavy run logs kept in the log directory.
pub const KEEP_LOGS: usize = 50;

/// Where the runtime keeps its sockets and logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// The MCP run directory ([`mcp::run_dir`]).
    pub run_dir: PathBuf,
    /// Heavy run logs.
    pub log_dir: PathBuf,
}

impl Paths {
    /// The paths of this vr-ide: `$XDG_RUNTIME_DIR/vr-ide` (else `<state>/team/run`) and
    /// `<state>/team/logs`.
    pub fn for_state(state: &Path) -> Paths {
        Paths {
            run_dir: mcp::run_dir(std::env::var_os("XDG_RUNTIME_DIR").as_deref(), state),
            log_dir: state.join("team").join("logs"),
        }
    }
}

/// The tools the server offers (filled by P2-7 onwards).
fn registry() -> Registry {
    Registry::default()
}

/// How this process takes part in the repo's team.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// This process holds the orchestrator lock.
    Orchestrator,
    /// Another vr-ide holds it: read-only boards, no server, prose path (AC-O12).
    Viewer,
}

/// The started runtime for one repo.
pub struct Orchestrator {
    repo: PathBuf,
    /// Dropped last (field order): the lock outlives the server and the children.
    server: Option<McpServer>,
    events: Option<Receiver<ServerEvent>>,
    heavy: Option<Heavy>,
    dog: Arc<Watchdog>,
    boards: Vec<BoardStore>,
    notices: Vec<String>,
    stalled: Vec<u32>,
    connections: usize,
    boards_at: Instant,
    lock: Option<Arc<OrchestratorLock>>,
}

impl std::fmt::Debug for Orchestrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Orchestrator")
            .field("repo", &self.repo)
            .field("role", &self.role())
            .field("server", &self.server.as_ref().map(McpServer::socket_path))
            .field("boards", &self.boards.len())
            .finish_non_exhaustive()
    }
}

impl Orchestrator {
    /// Starts the runtime for `repo` (a local folder holding `.vr-team/`). Fails only when the
    /// lock cannot be tried at all; a server that cannot start leaves an orchestrator without
    /// tools (one notice), whose leaders then run the prose path.
    pub fn start(
        repo: &Path,
        paths: &Paths,
        now: Instant,
    ) -> Result<Orchestrator, store::StoreError> {
        let lock = OrchestratorLock::try_acquire(repo)?.map(Arc::new);
        let dog = Watchdog::new();
        let mut o = Orchestrator {
            repo: repo.to_path_buf(),
            server: None,
            events: None,
            heavy: None,
            dog: Arc::clone(&dog),
            boards: Vec::new(),
            notices: Vec::new(),
            stalled: Vec::new(),
            connections: 0,
            boards_at: now,
            lock,
        };
        if o.lock.is_none() {
            o.open_boards();
            return Ok(o);
        }
        // Reconcile before anything can start a new run (AC-O12).
        o.open_boards();
        let heavy = Heavy::new(HeavyConfig::from_env(repo), paths.log_dir.clone(), dog);
        heavy.prune_logs(KEEP_LOGS);
        o.heavy = Some(heavy);
        let (tx, rx) = mpsc::channel();
        let mut cfg = ServerConfig::new(paths.run_dir.clone(), registry());
        cfg.events = Some(tx);
        match McpServer::start(cfg) {
            Ok(s) => {
                o.server = Some(s);
                o.events = Some(rx);
            }
            Err(e) => o.notices.push(format!(
                "team tools are off: the control socket did not start ({e})"
            )),
        }
        Ok(o)
    }

    pub fn repo(&self) -> &Path {
        &self.repo
    }

    pub fn role(&self) -> Role {
        if self.lock.is_some() {
            Role::Orchestrator
        } else {
            Role::Viewer
        }
    }

    /// The orchestrator lock, for owner stores (`Access::Owner`); None for a viewer.
    pub fn lock(&self) -> Option<&Arc<OrchestratorLock>> {
        self.lock.as_ref()
    }

    /// The team MCP server; None for a viewer or when it did not start.
    pub fn server(&self) -> Option<&McpServer> {
        self.server.as_ref()
    }

    /// The heavy slots; None for a viewer.
    pub fn heavy(&self) -> Option<&Heavy> {
        self.heavy.as_ref()
    }

    /// The watchdog of every child this process starts.
    pub fn watchdog(&self) -> &Arc<Watchdog> {
        &self.dog
    }

    /// The open boards (owner stores for the orchestrator, read-only views for a viewer).
    pub fn boards(&self) -> &[BoardStore] {
        &self.boards
    }

    /// Bridges connected now.
    pub fn connections(&self) -> usize {
        self.connections
    }

    /// Messages for the user since the last call (reconciled rows, store notices, server).
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Pids the watchdog marked stalled since the last call (their groups were stopped).
    pub fn take_stalled(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.stalled)
    }

    /// Opens boards not open yet; as orchestrator, reconciles each one once (rows left running
    /// with no live agent → paused).
    fn open_boards(&mut self) {
        let ws = self.repo.join(store::TEAM_DIR).join(store::WORKSPACE_DIR);
        let Ok(dir) = fs::read_dir(&ws) else {
            return;
        };
        let mut features: Vec<String> = dir
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().into_string().ok()?;
                Some(n.strip_prefix("board-")?.strip_suffix(".json")?.to_owned())
            })
            .filter(|f| store::board_names(f).is_ok())
            .filter(|f| !self.boards.iter().any(|b| b.feature() == f))
            .collect();
        features.sort();
        for feature in features {
            let access = match &self.lock {
                Some(l) => Access::Owner(Arc::clone(l)),
                None => Access::ReadOnly,
            };
            let mut board = match BoardStore::open(&self.repo, &feature, access) {
                Ok(b) => b,
                Err(e) => {
                    self.notices.push(format!("board {feature}: {e}"));
                    continue;
                }
            };
            if self.lock.is_some() {
                match board.reconcile() {
                    Ok(paused) if !paused.is_empty() => self.notices.push(format!(
                        "board {feature}: paused after a restart: {}",
                        paused.join(", ")
                    )),
                    Ok(_) => {}
                    Err(e) => self.notices.push(format!("board {feature}: {e}")),
                }
            }
            self.notices.extend(board.take_notices());
            self.boards.push(board);
        }
    }

    /// One pass on the UI thread: server events, watchdog, and every [`BOARDS_EVERY`] the
    /// boards. True when something the UI shows changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.events {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    ServerEvent::Connected { .. } => self.connections += 1,
                    ServerEvent::Closed { .. } => {
                        self.connections = self.connections.saturating_sub(1)
                    }
                    ServerEvent::Refused { pid, reason } => {
                        tracing::warn!(pid, %reason, "team tools: connection refused");
                    }
                }
                changed = true;
            }
        }
        let stalled = self.dog.tick(now);
        changed |= !stalled.is_empty();
        self.stalled.extend(stalled);
        if now.saturating_duration_since(self.boards_at) >= BOARDS_EVERY {
            self.boards_at = now;
            let before = self.notices.len();
            self.open_boards();
            for b in &mut self.boards {
                let rev = b.revision();
                if let Err(e) = b.reload() {
                    self.notices.push(format!("board {}: {e}", b.feature()));
                }
                changed |= b.revision() != rev;
                self.notices.extend(b.take_notices());
            }
            changed |= self.notices.len() != before;
        }
        changed
    }
}

impl Drop for Orchestrator {
    fn drop(&mut self) {
        // No new tool call may start a child once the children are being stopped.
        self.server = None;
        self.events = None;
        self.dog.shutdown(EXIT_GRACE);
    }
}

/// The app's orchestrator slot. Inert until [`tick`] finds a local repo with a team folder.
#[derive(Debug)]
pub struct Runtime {
    /// Unit tests build apps by the hundred: their runtime never starts unless a test asks.
    enabled: bool,
    /// None: the paths of vr-ide's state folder.
    paths: Option<Paths>,
    orch: Option<Orchestrator>,
    /// The root of the last look for `.vr-team/` and when it was.
    probed: Option<(PathBuf, Instant)>,
}

// Derivable only in test builds, where `enabled` is false.
#[allow(clippy::derivable_impls)]
impl Default for Runtime {
    fn default() -> Self {
        Runtime {
            enabled: cfg!(not(test)),
            paths: None,
            orch: None,
            probed: None,
        }
    }
}

impl Runtime {
    /// A runtime that starts in tests too, with its sockets and logs under `paths`.
    #[cfg(test)]
    pub(crate) fn for_test(paths: Paths) -> Runtime {
        Runtime {
            enabled: true,
            paths: Some(paths),
            orch: None,
            probed: None,
        }
    }

    /// The started runtime, if any.
    pub fn get(&self) -> Option<&Orchestrator> {
        self.orch.as_ref()
    }

    pub fn get_mut(&mut self) -> Option<&mut Orchestrator> {
        self.orch.as_mut()
    }

    /// Whether this process orchestrates `repo` (native team tools may be offered, P2-9).
    pub fn orchestrates(&self, repo: &Path) -> bool {
        self.orch
            .as_ref()
            .is_some_and(|o| o.role() == Role::Orchestrator && o.repo == repo)
    }

    /// Stops the runtime: server, children, lock.
    pub fn stop(&mut self) {
        self.orch = None;
        self.probed = None;
    }

    /// The decision of one pass: `remote` is the window's place, `root` its first root.
    pub fn step(&mut self, remote: bool, root: Option<&Path>, now: Instant) -> bool {
        // place: local-only (SEC-O13): nothing runs on this machine for a server's paths.
        if remote || !self.enabled {
            let had = self.orch.is_some();
            self.stop();
            return had;
        }
        let Some(root) = root else {
            let had = self.orch.is_some();
            self.stop();
            return had;
        };
        if self.orch.as_ref().is_some_and(|o| o.repo != root) {
            self.stop();
        }
        if self.orch.is_none() {
            let due = self.probed.as_ref().is_none_or(|(r, at)| {
                r != root || now.saturating_duration_since(*at) >= PROBE_EVERY
            });
            if !due {
                return false;
            }
            self.probed = Some((root.to_path_buf(), now));
            // place: local-only — `root` is a local folder here (checked above).
            let team = fs::symlink_metadata(root.join(store::TEAM_DIR));
            if !team.is_ok_and(|m| m.is_dir()) {
                return false;
            }
            let paths = self
                .paths
                .clone()
                .unwrap_or_else(|| Paths::for_state(&vr_config::state_dir()));
            match Orchestrator::start(root, &paths, now) {
                Ok(o) => {
                    tracing::info!(repo = %root.display(), role = ?o.role(), "team runtime started");
                    self.orch = Some(o);
                    return true;
                }
                Err(e) => {
                    tracing::warn!(repo = %root.display(), error = %e, "team runtime not started");
                    return false;
                }
            }
        }
        self.orch.as_mut().is_some_and(|o| o.tick(now))
    }
}

/// The event loop's hook: one pass of the app's runtime.
pub fn tick(app: &mut crate::app::App, now: Instant) {
    let remote = app.is_remote();
    let root = app.root().map(Path::to_path_buf);
    if app.orch.step(remote, root.as_deref(), now) {
        app.dirty = true;
    }
}

// ---------------------------------------------------------------- worktree build output

/// Top-level build folders [`cleanup_worktree`] may delete: `target`, `target-*`, `dist`, `build`.
fn is_build_dir_name(name: &str) -> bool {
    matches!(name, "target" | "dist" | "build")
        || name
            .strip_prefix("target-")
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
}

/// The integration worktree keeps its `target/` between merges (plan "Git writes").
pub const INTEGRATION_WORKTREE: &str = "_integration";

#[derive(Debug)]
pub enum CleanupError {
    /// Not a linked git worktree (the main worktree, a plain folder, a symlink).
    NotAWorktree(PathBuf),
    /// The integration worktree reuses its build output.
    Integration(PathBuf),
    Io(PathBuf, io::Error),
}

impl std::fmt::Display for CleanupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CleanupError::NotAWorktree(p) => {
                write!(f, "{} is not a linked git worktree", p.display())
            }
            CleanupError::Integration(p) => {
                write!(
                    f,
                    "{} is the integration worktree; its build output stays",
                    p.display()
                )
            }
            CleanupError::Io(p, e) => write!(f, "{}: {e}", p.display()),
        }
    }
}

impl std::error::Error for CleanupError {}

/// What [`cleanup_worktree`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleanup {
    pub removed: Vec<PathBuf>,
    /// Build-named folders left alone because git does not ignore them (tracked or unlisted).
    pub kept: Vec<PathBuf>,
}

/// USER-8: after the orchestrator merged a task, deletes the task worktree's build output — only
/// top-level `target`, `target-*`, `dist` and `build` folders that are real directories (never a
/// symlink) and that git ignores there. Anything else is left alone, and a path that is not a
/// linked worktree (the main worktree included) or is the integration worktree is refused.
pub fn cleanup_worktree(path: &Path) -> Result<Cleanup, CleanupError> {
    let io_err = |p: &Path| {
        let p = p.to_path_buf();
        move |e| CleanupError::Io(p, e)
    };
    let meta = fs::symlink_metadata(path).map_err(io_err(path))?;
    let dot_git = fs::symlink_metadata(path.join(".git"));
    // A linked worktree has a `.git` file; the main worktree has a `.git` directory.
    if !meta.is_dir() || !dot_git.is_ok_and(|m| m.is_file()) {
        return Err(CleanupError::NotAWorktree(path.to_path_buf()));
    }
    if path.file_name().is_some_and(|n| n == INTEGRATION_WORKTREE) {
        return Err(CleanupError::Integration(path.to_path_buf()));
    }
    let mut names: Vec<String> = fs::read_dir(path)
        .map_err(io_err(path))?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_build_dir_name(n))
        .filter(|n| fs::symlink_metadata(path.join(n)).is_ok_and(|m| m.is_dir()))
        .collect();
    names.sort();
    let mut out = Cleanup::default();
    if names.is_empty() {
        return Ok(out);
    }
    let ignored = git_ignored(path, &names).map_err(io_err(path))?;
    for n in names {
        let p = path.join(&n);
        if !ignored.contains(&n) {
            out.kept.push(p);
            continue;
        }
        // Checked again right before the delete: still a real directory, not a symlink.
        if fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
            // remove_dir_all never follows symlinks inside the tree.
            fs::remove_dir_all(&p).map_err(io_err(&p))?;
            out.removed.push(p);
        }
    }
    Ok(out)
}

/// The `names` (top-level entries of `worktree`) that git ignores there; a tracked folder is
/// not ignored. Nothing config-driven runs (no fsmonitor, no hooks), outer `GIT_*` variables
/// cannot point git at another repository.
fn git_ignored(worktree: &Path, names: &[String]) -> io::Result<Vec<String>> {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    cmd.arg("-C")
        .arg(worktree)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(["check-ignore", "--"])
        .args(names)
        .stdin(Stdio::null());
    let out = cmd.output()?;
    // 0: some ignored, 1: none ignored, anything else: git failed.
    match out.status.code() {
        Some(0) | Some(1) => Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim_end_matches('/').to_owned())
            .filter(|l| names.contains(l))
            .collect()),
        _ => Err(io::Error::other(format!(
            "git check-ignore failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orch::watchdog::SpawnOpts;
    use crate::orch::watchdog::tests::{gone_within, proc_stat};
    use std::ffi::OsString;

    struct Env {
        _tmp: tempfile::TempDir,
        repo: PathBuf,
        paths: Paths,
    }

    /// A repo with `.vr-team/workspace/` and run/log dirs, all in one temp dir (short enough
    /// for a socket path).
    fn env() -> Env {
        let tmp = tempfile::Builder::new()
            .prefix("p20")
            .tempdir_in("/tmp")
            .unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir_all(repo.join(".vr-team/workspace")).unwrap();
        let paths = Paths {
            run_dir: tmp.path().join("run"),
            log_dir: tmp.path().join("logs"),
        };
        Env {
            _tmp: tmp,
            repo,
            paths,
        }
    }

    const BOARD_MD: &str = "# Tasks\n\n\
| ID | Task | Owner | Depends on | Tags | Rules | Files | Verify | Size | Model | Status | Rounds |\n\
|---|---|---|---|---|---|---|---|---|---|---|---|\n\
| T1 | one | be | — | — | BASE | `src/a.rs` | `cargo test` | S | sonnet | queued | 0 |\n\
| T2 | two | be | — | — | BASE | `src/b.rs` | `cargo test` | S | sonnet | queued | 0 |\n";

    #[test]
    fn the_lock_holder_runs_the_server_and_a_second_instance_is_a_viewer() {
        let e = env();
        let now = Instant::now();
        let a = Orchestrator::start(&e.repo, &e.paths, now).unwrap();
        assert_eq!(a.role(), Role::Orchestrator);
        let sock = a
            .server()
            .expect("server started")
            .socket_path()
            .to_path_buf();
        assert!(sock.exists());
        assert!(a.heavy().is_some());
        // A second instance in this process stands for another vr-ide: flock is per open file.
        let b = Orchestrator::start(&e.repo, &e.paths, now).unwrap();
        assert_eq!(b.role(), Role::Viewer);
        assert!(b.server().is_none() && b.heavy().is_none() && b.lock().is_none());
        drop(a);
        assert!(!sock.exists(), "the socket goes with the runtime");
        // The lock is free again: the next start orchestrates.
        drop(b);
        // A child forked by another test thread holds a copy of the lock fd until its exec
        // closes it, so the lock may stay taken for a moment.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let c = Orchestrator::start(&e.repo, &e.paths, now).unwrap();
            if c.role() == Role::Orchestrator {
                break;
            }
            assert!(Instant::now() < deadline, "the lock was never released");
            drop(c);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn rows_left_running_by_a_crash_are_paused_once_on_lock() {
        let e = env();
        fs::write(e.repo.join(".vr-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
        {
            let lock = Arc::new(OrchestratorLock::try_acquire(&e.repo).unwrap().unwrap());
            let mut s = BoardStore::open(&e.repo, "main", Access::Owner(lock)).unwrap();
            s.update(|b| b.rows[0].status = "running".into()).unwrap();
        }
        let mut o = Orchestrator::start(&e.repo, &e.paths, Instant::now()).unwrap();
        let notices = o.take_notices();
        assert!(
            notices
                .iter()
                .any(|n| n.contains("paused after a restart: T1")),
            "{notices:?}"
        );
        let board = o.boards()[0].board().unwrap();
        assert_eq!(board.rows[0].status, "paused");
        assert_eq!(board.rows[1].status, "queued");
    }

    #[test]
    fn a_viewer_opens_boards_read_only_and_never_reconciles() {
        let e = env();
        fs::write(e.repo.join(".vr-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
        let lock = Arc::new(OrchestratorLock::try_acquire(&e.repo).unwrap().unwrap());
        let mut s = BoardStore::open(&e.repo, "main", Access::Owner(Arc::clone(&lock))).unwrap();
        s.update(|b| b.rows[0].status = "running".into()).unwrap();
        let v = Orchestrator::start(&e.repo, &e.paths, Instant::now()).unwrap();
        assert_eq!(v.role(), Role::Viewer);
        assert!(!v.boards()[0].is_writable());
        assert_eq!(v.boards()[0].board().unwrap().rows[0].status, "running");
    }

    #[test]
    fn dropping_the_runtime_kills_its_children_and_their_groups() {
        let e = env();
        let o = Orchestrator::start(&e.repo, &e.paths, Instant::now()).unwrap();
        let dog = Arc::clone(o.watchdog());
        let argv: Vec<OsString> = ["sh", "-c", "trap '' TERM; sleep 300 & echo $!; wait"]
            .iter()
            .map(OsString::from)
            .collect();
        let mut cmd = Watchdog::command(&argv, None, Duration::from_millis(200));
        cmd.stdin(Stdio::null()).stdout(Stdio::piped());
        // The waiter thread owns the child like a heavy job does.
        let (tx, rx) = mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let mut sup = dog.spawn(&mut cmd, SpawnOpts::default()).unwrap();
            let mut line = String::new();
            use std::io::BufRead;
            std::io::BufReader::new(sup.child_mut().stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            tx.send((sup.pid(), line.trim().parse::<u32>().unwrap()))
                .unwrap();
            sup.wait().unwrap()
        });
        let (shim, sleeper) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let (_, shim_start) = proc_stat(shim).unwrap();
        let (_, sleeper_start) = proc_stat(sleeper).unwrap();
        let begun = Instant::now();
        drop(o);
        assert!(begun.elapsed() < EXIT_GRACE + Duration::from_secs(2));
        let exit = waiter.join().unwrap();
        assert!(exit.killed);
        assert!(gone_within(sleeper, sleeper_start, Duration::from_secs(5)));
        assert!(gone_within(shim, shim_start, Duration::from_secs(5)));
    }

    #[test]
    fn server_events_are_drained_on_tick() {
        let e = env();
        let mut o = Orchestrator::start(&e.repo, &e.paths, Instant::now()).unwrap();
        let sock = o.server().unwrap().socket_path().to_path_buf();
        // An unbound connection is refused: the event arrives through the channel.
        let mut c = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        use std::io::Write;
        let _ = c.write_all(b"{\"vr_ide_auth\":\"00\"}\n");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !o.tick(Instant::now()) {
            assert!(Instant::now() < deadline, "no server event");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(o.connections(), 0);
    }

    #[test]
    fn a_remote_window_never_starts_the_runtime_and_a_window_turning_remote_stops_it() {
        let e = env();
        let mut rt = Runtime::for_test(e.paths.clone());
        let now = Instant::now();
        assert!(!rt.step(true, Some(&e.repo), now));
        assert!(rt.get().is_none(), "remote: nothing starts");
        assert!(rt.step(false, Some(&e.repo), now));
        assert!(rt.orchestrates(&e.repo));
        let sock = rt
            .get()
            .unwrap()
            .server()
            .unwrap()
            .socket_path()
            .to_path_buf();
        assert!(rt.step(true, Some(&e.repo), now), "turning remote stops it");
        assert!(rt.get().is_none());
        assert!(!sock.exists());
    }

    #[test]
    fn a_folder_without_a_team_folder_is_probed_again_later() {
        let e = env();
        let plain = e.repo.parent().unwrap().join("plain");
        fs::create_dir_all(&plain).unwrap();
        let mut rt = Runtime::for_test(e.paths.clone());
        let t0 = Instant::now();
        assert!(!rt.step(false, Some(&plain), t0));
        assert!(rt.get().is_none());
        fs::create_dir_all(plain.join(".vr-team")).unwrap();
        assert!(
            !rt.step(false, Some(&plain), t0 + Duration::from_secs(1)),
            "not due yet"
        );
        assert!(rt.step(false, Some(&plain), t0 + PROBE_EVERY));
        assert!(rt.orchestrates(&plain));
        // A root change restarts it for the new repo.
        assert!(rt.step(false, Some(&e.repo), t0 + PROBE_EVERY));
        assert!(rt.orchestrates(&e.repo) && !rt.orchestrates(&plain));
        assert!(rt.step(false, None, t0 + PROBE_EVERY));
        assert!(rt.get().is_none());
    }

    #[test]
    fn app_runtime_is_inert_in_unit_tests() {
        let e = env();
        let mut app = crate::app::App::new(
            e.repo.clone(),
            vr_config::Keymap::load(None).0,
            vr_config::Settings::default(),
            Box::new(crate::clipboard::MemoryClipboard::new()),
        );
        tick(&mut app, Instant::now());
        assert!(app.orch.get().is_none());
        app.orch = Runtime::for_test(e.paths.clone());
        tick(&mut app, Instant::now());
        assert!(app.orch.orchestrates(&e.repo));
        drop(app);
        // The app took the lock with it.
        // (Retried: a child forked by another test thread may hold the fd until its exec.)
        let deadline = Instant::now() + Duration::from_secs(5);
        while OrchestratorLock::try_acquire(&e.repo).unwrap().is_none() {
            assert!(Instant::now() < deadline, "the lock was never released");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // ------------------------------------------------------------ cleanup_worktree

    fn git(dir: &Path, args: &[&str]) {
        let mut c = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                c.env_remove(k);
            }
        }
        let out = c
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A main repo with one tracked `build/` folder and a linked worktree at `wt/<name>`.
    fn repo_with_worktree(name: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        fs::create_dir_all(main.join("build")).unwrap();
        fs::write(main.join(".gitignore"), "/target/\n/target-*/\n/dist/\n").unwrap();
        fs::write(main.join("build/keep.txt"), "tracked").unwrap();
        git(&main, &["init", "-q", "-b", "master"]);
        git(&main, &["add", "."]);
        git(&main, &["commit", "-q", "-m", "init"]);
        let wt = tmp.path().join("wt").join(name);
        git(
            &main,
            &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
        );
        (tmp, main, wt)
    }

    #[test]
    fn cleanup_removes_only_ignored_build_folders_of_a_linked_worktree() {
        let (tmp, _main, wt) = repo_with_worktree("p2-x");
        for d in ["target/debug", "target-p20/debug", "dist", "src", "targets"] {
            fs::create_dir_all(wt.join(d)).unwrap();
        }
        fs::write(wt.join("target/debug/a"), "x").unwrap();
        fs::write(wt.join("build/out.o"), "x").unwrap();
        // A symlink named like a build folder is never followed or removed.
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("precious"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, wt.join("target-link")).unwrap();
        let r = cleanup_worktree(&wt).unwrap();
        assert_eq!(
            r.removed,
            vec![wt.join("dist"), wt.join("target"), wt.join("target-p20")]
        );
        assert_eq!(r.kept, vec![wt.join("build")], "tracked, so not ignored");
        assert!(wt.join("build/keep.txt").exists() && wt.join("build/out.o").exists());
        assert!(wt.join("src").exists() && wt.join("targets").exists());
        assert!(outside.join("precious").exists());
        assert!(wt.join("target-link").exists());
        // Nothing left to do the second time.
        assert_eq!(
            cleanup_worktree(&wt).unwrap().removed,
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn cleanup_refuses_the_main_worktree_the_integration_worktree_and_plain_folders() {
        let (tmp, main, _wt) = repo_with_worktree("p2-y");
        fs::create_dir_all(main.join("target")).unwrap();
        assert!(matches!(
            cleanup_worktree(&main),
            Err(CleanupError::NotAWorktree(_))
        ));
        assert!(main.join("target").exists());
        let (_t2, _m2, integ) = repo_with_worktree(INTEGRATION_WORKTREE);
        fs::create_dir_all(integ.join("target")).unwrap();
        assert!(matches!(
            cleanup_worktree(&integ),
            Err(CleanupError::Integration(_))
        ));
        assert!(integ.join("target").exists());
        let plain = tmp.path().join("plain");
        fs::create_dir_all(plain.join("target")).unwrap();
        assert!(matches!(
            cleanup_worktree(&plain),
            Err(CleanupError::NotAWorktree(_))
        ));
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&_wt, &link).unwrap();
        assert!(matches!(
            cleanup_worktree(&link),
            Err(CleanupError::NotAWorktree(_))
        ));
        assert!(cleanup_worktree(&tmp.path().join("missing")).is_err());
    }

    #[test]
    fn build_folder_names() {
        for n in ["target", "target-p20", "dist", "build"] {
            assert!(is_build_dir_name(n), "{n}");
        }
        for n in ["target-", "targets", "src", ".git", "Build", "dist2", ""] {
            assert!(!is_build_dir_name(n), "{n}");
        }
    }
}
