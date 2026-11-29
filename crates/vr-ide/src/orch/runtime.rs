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
use std::path::{Component, Path, PathBuf};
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
    /// Board file stamps at the last reload, by feature.
    seen: std::collections::HashMap<String, (FileStamp, FileStamp)>,
    /// Test hook: runs right after a successful reload, before the stamp is recorded.
    #[cfg(test)]
    after_reload: Option<Box<dyn FnMut()>>,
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
        Ok(Orchestrator::start_with(repo, paths, now, lock))
    }

    /// `start` with the lock already tried (None: viewer).
    fn start_with(
        repo: &Path,
        paths: &Paths,
        now: Instant,
        lock: Option<Arc<OrchestratorLock>>,
    ) -> Orchestrator {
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
            seen: Default::default(),
            #[cfg(test)]
            after_reload: None,
            lock,
        };
        if o.lock.is_none() {
            o.open_boards();
            return o;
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
        o
    }

    pub fn repo(&self) -> &Path {
        &self.repo
    }

    /// `root` (canonical) is this runtime's repo (P2-9: a leader there may get the tools).
    pub fn serves(&self, root: &Path) -> bool {
        self.repo == root || fs::canonicalize(&self.repo).is_ok_and(|r| r == root)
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
    /// with no live agent → paused). Opening waits for the workspace lock: accepted once per
    /// board (at start, or when a new board appears), unlike the periodic reload.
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
                // Only boards whose files changed, and never waiting for a writer's lock: the
                // UI thread must not stall behind a long tool write (skipped, tried next pass).
                let stamp = board_stamp(&self.repo, b);
                if self.seen.get(b.feature()) == Some(&stamp) {
                    continue;
                }
                let rev = b.revision();
                match b.try_reload() {
                    Ok(true) => {
                        #[cfg(test)]
                        if let Some(hook) = &mut self.after_reload {
                            hook();
                        }
                        // The stamp from before the reload: a write after the lock was let go
                        // still differs on the next pass (a markdown this reload rendered only
                        // costs one more reload that finds nothing new).
                        self.seen.insert(b.feature().to_owned(), stamp);
                    }
                    Ok(false) => {}
                    Err(e) => self.notices.push(format!("board {}: {e}", b.feature())),
                }
                changed |= b.revision() != rev;
                self.notices.extend(b.take_notices());
            }
            changed |= self.notices.len() != before;
        }
        changed
    }
}

/// (modified time, size) of a file, None when missing.
type FileStamp = Option<(std::time::SystemTime, u64)>;

fn file_stamp(p: &Path) -> FileStamp {
    let m = fs::symlink_metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The JSON and markdown stamps of a board (both in the folder of its markdown, which
/// `markdown_path` names relative to the repo).
fn board_stamp(repo: &Path, b: &BoardStore) -> (FileStamp, FileStamp) {
    let md = repo.join(b.markdown_path());
    let json = md.with_file_name(format!("board-{}.json", b.feature()));
    (file_stamp(&json), file_stamp(&md))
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
        // A viewer takes over once the other instance let the lock go (it exited).
        if self.orch.as_ref().is_some_and(|o| o.role() == Role::Viewer)
            && self
                .probed
                .as_ref()
                .is_none_or(|(_, at)| now.saturating_duration_since(*at) >= PROBE_EVERY)
        {
            self.probed = Some((root.to_path_buf(), now));
            if let Ok(Some(lock)) = OrchestratorLock::try_acquire(root) {
                let paths = self
                    .paths
                    .clone()
                    .unwrap_or_else(|| Paths::for_state(&vr_config::state_dir()));
                // The viewer goes first: its read-only stores hold nothing the new one needs.
                self.orch = None;
                let mut o = Orchestrator::start_with(root, &paths, now, Some(Arc::new(lock)));
                o.notices.push(
                    "the other vr-ide on this repo closed: this window now runs the team".into(),
                );
                tracing::info!(repo = %root.display(), "team runtime took over the lock");
                self.orch = Some(o);
                return true;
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

// ---------------------------------------------------------------- native leader config (P2-9)

/// The `timeout` (ms) of the team server entry: above the server's own call bound
/// ([`mcp::CALL_LIMIT`]), so claude never cuts a call the server still answers.
const TOOL_TIMEOUT_MS: u64 = 120_000;

/// The `--mcp-config` body: one stdio server [`crate::ai::spawn::TEAM_SERVER`] running
/// `<exe> mcp-bridge --socket <socket>`, the token only in its `env` (never argv).
pub fn leader_config_body(exe: &Path, socket: &Path, token: &crate::orch::mcp::Token) -> String {
    let body = serde_json::json!({
        "mcpServers": {
            (crate::ai::spawn::TEAM_SERVER): {
                "type": "stdio",
                "command": exe.to_string_lossy(),
                "args": [
                    crate::cli::MCP_BRIDGE_CMD,
                    crate::cli::MCP_SOCKET_FLAG,
                    socket.to_string_lossy(),
                ],
                "env": { (crate::orch::mcp::TOKEN_ENV): token.hex() },
                "timeout": TOOL_TIMEOUT_MS,
            }
        }
    });
    body.to_string()
}

/// Writes a new leader `--mcp-config` file next to the socket (the run folder, checked 0700 and ours): created
/// exclusive, 0600, never through a link; a leftover of the same name is unlinked first.
pub fn write_leader_config(
    socket: &Path,
    exe: &Path,
    token: &crate::orch::mcp::Token,
) -> Result<PathBuf, String> {
    use rustix::fs::{Mode, OFlags};
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let (Some(dir), true) = (socket.parent(), exe.is_absolute()) else {
        return Err("the control socket path is unusable".into());
    };
    if exe.to_str().is_none() || socket.to_str().is_none() {
        return Err("a path is not UTF-8".into());
    }
    crate::orch::mcp::check_run_dir(dir).map_err(|e| e.to_string())?;
    let name = format!(
        "{}.leader-{}.json",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    );
    let dirfd = rustix::fs::open(
        dir,
        OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY,
        Mode::empty(),
    )
    .map_err(|e| format!("{}: {e}", dir.display()))?;
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mode = Mode::RUSR | Mode::WUSR;
    let fd = match rustix::fs::openat(&dirfd, name.as_str(), flags, mode) {
        Err(rustix::io::Errno::EXIST) => {
            let _ = rustix::fs::unlinkat(&dirfd, name.as_str(), rustix::fs::AtFlags::empty());
            rustix::fs::openat(&dirfd, name.as_str(), flags, mode)
        }
        r => r,
    }
    .map_err(|e| format!("{name}: {e}"))?;
    let path = dir.join(&name);
    let written = rustix::fs::fchmod(&fd, mode)
        .map_err(std::io::Error::from)
        .and_then(|()| {
            std::fs::File::from(fd).write_all(leader_config_body(exe, socket, token).as_bytes())
        });
    if let Err(e) = written {
        let _ = rustix::fs::unlinkat(&dirfd, name.as_str(), rustix::fs::AtFlags::empty());
        return Err(format!("{name}: {e}"));
    }
    Ok(path)
}

/// Removes a leader config file (the run ended or was replaced); unlink never follows a link.
pub fn remove_leader_config(path: &Path) {
    let _ = fs::remove_file(path);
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
/// linked worktree of `repo` (the main worktree, a submodule, a plain folder, a symlink, a path
/// with `.` or `..`) or is the integration worktree is refused.
pub fn cleanup_worktree(repo: &Path, path: &Path) -> Result<Cleanup, CleanupError> {
    let io_err = |p: &Path| {
        let p = p.to_path_buf();
        move |e| CleanupError::Io(p, e)
    };
    let not_wt = || CleanupError::NotAWorktree(path.to_path_buf());
    // Only plain absolute paths: `..` would hide the real last component from the checks below.
    if !path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, Component::RootDir | Component::Normal(_)))
    {
        return Err(not_wt());
    }
    let meta = fs::symlink_metadata(path).map_err(io_err(path))?;
    if !meta.is_dir() {
        return Err(not_wt());
    }
    let path = &fs::canonicalize(path).map_err(io_err(path))?;
    if path.file_name().is_some_and(|n| n == INTEGRATION_WORKTREE) {
        return Err(CleanupError::Integration(path.to_path_buf()));
    }
    // A linked worktree (or a submodule) has a `.git` file; the main worktree a directory.
    if !fs::symlink_metadata(path.join(".git")).is_ok_and(|m| m.is_file()) {
        return Err(not_wt());
    }
    if !is_linked_worktree_of(repo, path) {
        return Err(not_wt());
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

/// git run in `dir`: nothing config-driven runs (no fsmonitor, no hooks), and outer `GIT_*`
/// variables cannot point it at another repository.
fn git_in(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    cmd.arg("-C")
        .arg(dir)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .stdin(Stdio::null());
    cmd
}

/// git itself confirms that `wt` (canonical) is the top of a linked worktree of `repo`: its git
/// dir is `<common>/worktrees/<name>` and the common dir is `repo`'s own (a submodule's git dir
/// lies under `modules/` and fails).
fn is_linked_worktree_of(repo: &Path, wt: &Path) -> bool {
    let Ok(out) = git_in(wt)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = text.lines().collect();
    let [git_dir, common, top] = lines[..] else {
        return false;
    };
    let canon = |p: &str| fs::canonicalize(p).ok();
    let (Some(git_dir), Some(common), Some(top)) = (canon(git_dir), canon(common), canon(top))
    else {
        return false;
    };
    let main = repo.join(".git");
    top == wt
        && fs::canonicalize(&main).is_ok_and(|m| m == common)
        && git_dir.parent() == Some(common.join("worktrees").as_path())
}

/// The `names` (top-level entries of `worktree`) that git ignores there; a tracked folder is
/// not ignored. Nothing config-driven runs (no fsmonitor, no hooks), outer `GIT_*` variables
/// cannot point git at another repository.
fn git_ignored(worktree: &Path, names: &[String]) -> io::Result<Vec<String>> {
    let mut cmd = git_in(worktree);
    cmd.args(["check-ignore", "--"])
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

    /// The orchestrator lock of `repo`, retried: a child that another test thread forked holds
    /// a copy of a lock fd until its exec closes it, so a lock dropped just before can still
    /// look taken for a moment.
    fn acquired(repo: &Path) -> Arc<OrchestratorLock> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(l) = OrchestratorLock::try_acquire(repo).unwrap() {
                return Arc::new(l);
            }
            assert!(Instant::now() < deadline, "the lock was never free");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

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

    /// An orchestrating start. Retried: a child forked by another test thread holds a copy of a
    /// lock fd dropped just before until its exec closes it.
    fn owner(e: &Env, now: Instant) -> Orchestrator {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let o = Orchestrator::start(&e.repo, &e.paths, now).unwrap();
            if o.role() == Role::Orchestrator {
                return o;
            }
            assert!(Instant::now() < deadline, "the lock was never free");
            drop(o);
            std::thread::sleep(Duration::from_millis(20));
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
        let a = owner(&e, now);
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
            let lock = acquired(&e.repo);
            let mut s = BoardStore::open(&e.repo, "main", Access::Owner(lock)).unwrap();
            s.update(|b| b.rows[0].status = "running".into()).unwrap();
        }
        let mut o = owner(&e, Instant::now());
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
        let lock = acquired(&e.repo);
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
        let o = owner(&e, Instant::now());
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
            let mut sup = dog.spawn_shimmed(&mut cmd, SpawnOpts::default()).unwrap();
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
        let mut o = owner(&e, Instant::now());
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
    fn a_viewer_takes_over_once_the_orchestrator_exits() {
        let e = env();
        let t0 = Instant::now();
        let mut a = Runtime::for_test(e.paths.clone());
        let mut b = Runtime::for_test(e.paths.clone());
        assert!(a.step(false, Some(&e.repo), t0));
        assert!(b.step(false, Some(&e.repo), t0));
        assert_eq!(b.get().unwrap().role(), Role::Viewer);
        // Still held: the viewer stays a viewer.
        b.step(false, Some(&e.repo), t0 + PROBE_EVERY);
        assert_eq!(b.get().unwrap().role(), Role::Viewer);
        a.stop();
        // (Retried: a child forked by another test thread may hold the fd until its exec.)
        let mut t = t0 + PROBE_EVERY;
        for _ in 0..250 {
            t += PROBE_EVERY;
            b.step(false, Some(&e.repo), t);
            if b.orchestrates(&e.repo) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(b.orchestrates(&e.repo));
        let o = b.get_mut().unwrap();
        assert!(o.server().is_some());
        assert!(
            o.take_notices()
                .iter()
                .any(|n| n.contains("now runs the team"))
        );
    }

    #[test]
    fn the_periodic_reload_never_waits_for_a_writer() {
        let e = env();
        fs::write(e.repo.join(".vr-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
        {
            let lock = acquired(&e.repo);
            BoardStore::open(&e.repo, "main", Access::Owner(lock)).unwrap();
        }
        let t0 = Instant::now();
        let mut o = owner(&e, t0);
        o.take_notices();
        // A writer holds the workspace lock (as a long tool write would).
        let ws = fs::File::open(e.repo.join(".vr-team/workspace")).unwrap();
        rustix::fs::flock(&ws, rustix::fs::FlockOperation::LockExclusive).unwrap();
        fs::write(
            e.repo.join(".vr-team/workspace/02_tasks.md"),
            BOARD_MD.replace("| T2 | two", "| T2 | two!"),
        )
        .unwrap();
        let begun = Instant::now();
        o.tick(t0 + BOARDS_EVERY);
        assert!(begun.elapsed() < Duration::from_secs(1), "the tick waited");
        let rev = o.boards()[0].revision();
        drop(ws);
        // The next pass picks it up. (Passes repeated: a child that another test thread forked
        // holds a copy of the `ws` fd, and so the lock, until its exec closes it.)
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut pass = 2;
        loop {
            o.tick(t0 + BOARDS_EVERY * pass);
            if o.boards()[0].revision() != rev {
                break;
            }
            assert!(Instant::now() < deadline, "picked up on the next pass");
            pass += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        // Unchanged files: no reload at all.
        let rev = o.boards()[0].revision();
        o.tick(t0 + BOARDS_EVERY * (pass + 1));
        assert_eq!(o.boards()[0].revision(), rev);
    }

    #[test]
    fn a_write_right_after_a_reload_is_seen_on_the_next_pass() {
        // Review P2-0 R1-1: the stamp used to be read after the reload let the lock go.
        let e = env();
        let md = e.repo.join(".vr-team/workspace/02_tasks.md");
        fs::write(&md, BOARD_MD).unwrap();
        {
            let lock = acquired(&e.repo);
            BoardStore::open(&e.repo, "main", Access::Owner(lock)).unwrap();
        }
        let t0 = Instant::now();
        let mut o = owner(&e, t0);
        // First pass: a reload, and in the gap after it a prose edit lands.
        let edited = BOARD_MD.replace("| T2 | two", "| T2 | two (edited)");
        let target = md.clone();
        let fired = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = fired.clone();
        o.after_reload = Some(Box::new(move || {
            fs::write(&target, &edited).unwrap();
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }));
        // Passes repeated until the reload happened: a child that another test thread forked
        // can hold a copy of a lock fd (and so the workspace lock) until its exec, which skips
        // a pass.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut pass = 1;
        while !fired.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the first reload never happened");
            o.tick(t0 + BOARDS_EVERY * pass);
            pass += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        o.after_reload = None;
        let rev = o.boards()[0].revision();
        // The next pass that can take the lock sees the edit.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            o.tick(t0 + BOARDS_EVERY * pass);
            pass += 1;
            if o.boards()[0].revision() != rev {
                break;
            }
            assert!(Instant::now() < deadline, "the edit was picked up");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            o.boards()[0].board().unwrap().rows[1]
                .task
                .contains("(edited)")
        );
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
        let (tmp, main_repo, wt) = repo_with_worktree("p2-x");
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
        let r = cleanup_worktree(&main_repo, &wt).unwrap();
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
            cleanup_worktree(&main_repo, &wt).unwrap().removed,
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn cleanup_refuses_the_main_worktree_the_integration_worktree_and_plain_folders() {
        let (tmp, main, _wt) = repo_with_worktree("p2-y");
        fs::create_dir_all(main.join("target")).unwrap();
        assert!(matches!(
            cleanup_worktree(&main, &main),
            Err(CleanupError::NotAWorktree(_))
        ));
        assert!(main.join("target").exists());
        let (_t2, _m2, integ) = repo_with_worktree(INTEGRATION_WORKTREE);
        fs::create_dir_all(integ.join("target")).unwrap();
        assert!(matches!(
            cleanup_worktree(&_m2, &integ),
            Err(CleanupError::Integration(_))
        ));
        assert!(integ.join("target").exists());
        let plain = tmp.path().join("plain");
        fs::create_dir_all(plain.join("target")).unwrap();
        assert!(matches!(
            cleanup_worktree(&main, &plain),
            Err(CleanupError::NotAWorktree(_))
        ));
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&_wt, &link).unwrap();
        assert!(matches!(
            cleanup_worktree(&main, &link),
            Err(CleanupError::NotAWorktree(_))
        ));
        assert!(cleanup_worktree(&main, &tmp.path().join("missing")).is_err());
    }

    #[test]
    fn cleanup_refuses_dot_dot_paths_submodules_and_worktrees_of_another_repo() {
        // `..` hid `_integration` from a file-name check.
        let (_t, main, integ) = repo_with_worktree(INTEGRATION_WORKTREE);
        fs::create_dir_all(integ.join("target")).unwrap();
        fs::create_dir_all(integ.join("src")).unwrap();
        let sneaky = integ.join("src").join("..");
        assert!(matches!(
            cleanup_worktree(&main, &sneaky),
            Err(CleanupError::NotAWorktree(_))
        ));
        assert!(integ.join("target").exists());
        // A submodule checkout also has a `.git` file.
        let (_t2, other, other_wt) = repo_with_worktree("p2-other");
        git(
            &main,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                other.to_str().unwrap(),
                "sub",
            ],
        );
        let sub = main.join("sub");
        assert!(sub.join(".git").is_file());
        fs::create_dir_all(sub.join("target")).unwrap();
        assert!(matches!(
            cleanup_worktree(&main, &sub),
            Err(CleanupError::NotAWorktree(_))
        ));
        assert!(sub.join("target").exists());
        // A linked worktree, but of another repository.
        fs::create_dir_all(other_wt.join("target")).unwrap();
        assert!(matches!(
            cleanup_worktree(&main, &other_wt),
            Err(CleanupError::NotAWorktree(_))
        ));
        assert!(other_wt.join("target").exists());
        assert!(
            cleanup_worktree(&other, &other_wt).is_ok(),
            "its own repo accepts it"
        );
        assert!(!other_wt.join("target").exists());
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
