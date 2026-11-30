//! MCP server core for the team tools (plan "Control channel", SEC-O4, SEC-O5, SEC-O13) and the
//! stdio bridge claude runs as its `vr-ide-team` server.
//!
//! - Endpoint: one Unix socket `<run>/<pid>.sock`, `<run>` = `$XDG_RUNTIME_DIR/vr-ide` or
//!   `<state>/team/run`, a 0700 directory owned by the effective uid, checked before bind.
//! - Authentication: on accept the peer is pinned (SO_PEERCRED pid + its start time) and its
//!   process tree decides which session it may have ([`super::peer::classify`]) before anything
//!   is read; a peer in no session's tree is refused at once. Then the first line,
//!   `{"vr_ide_auth":"<64 hex>"}`, must carry that session's token, all within one 5 s
//!   deadline. A token is 256 random bits issued per session ([`McpServer::issue`]) and bound
//!   to the process vr-ide spawned for it ([`McpServer::bind_root`]). Then plain MCP
//!   ([`super::mcp_proto`]) runs on the connection. Connections are capped per process tree.
//! - Calls: every tool call runs on its own thread and its result comes back over an mpsc
//!   channel within [`CALL_LIMIT`]; a call that would take longer must return a handle at once
//!   ([`ToolResult::handle`]) and be polled by a status tool. Tools register in `orch/tools.rs`.
//! - Local only: the server, its directory and the bridge exist only on this machine; a remote
//!   window never starts them (P2-0 refuses there).

use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// place: local-state (local-only, SEC-O13): the socket directory is vr-ide's own runtime state.
use rustix::event::{EventfdFlags, PollFd, PollFlags};
use rustix::fs::{AtFlags, CWD, FileType, Mode, chmodat, mkdirat, statat, unlinkat}; // place: local-state
use serde_json::{Value, json};
use std::os::fd::OwnedFd;

use super::mcp_proto::{self, FrameError, Handler, RpcError, ToolSpec};
use super::mon_model::Stage;
use super::peer::{self, Bound, Kind, LiveProcs, Peer, ProcTable, Refusal, Root, Tree};
use std::collections::HashMap;

pub use super::mcp_proto::ToolResult;

/// How long one tool call may take before the caller gets a time-out result (plan: 50 s; the
/// claude CLI waits far longer, see the P2-6 notes).
pub const CALL_LIMIT: Duration = Duration::from_secs(50);

/// `sun_path` holds 108 bytes including the terminating NUL.
pub const SOCKET_PATH_MAX: usize = 107;

/// The bridge reads its token from this variable (set by the `env` of the `--mcp-config`
/// server entry), never from argv.
pub const TOKEN_ENV: &str = "VR_IDE_TEAM_TOKEN";

/// The key of the first line of a connection.
pub const AUTH_KEY: &str = "vr_ide_auth";

/// Total time from accept to a complete auth line, including the wait for a session to be
/// bound after spawn (the bridge can connect before [`McpServer::bind_root`] ran).
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);

/// The longest auth line; a real one is about 90 bytes.
const AUTH_MAX: usize = 4096;

/// Open connections at once; one leader and a handful of workers need far fewer.
const MAX_CONNECTIONS: usize = 32;

/// Connections per process tree (the leader's, or one worker's), authenticating or not, so
/// one tree cannot hold the slots of another.
const MAX_PER_TREE: usize = 4;

/// Connections from no known tree waiting for a session to be bound.
const MAX_WAITING: usize = 4;

/// Call threads still running after their call timed out: per session and tool, and for all
/// sessions together. Calls within their time limit are never counted or refused.
const MAX_OVERDUE_PER_TOOL: usize = 2;
const MAX_OVERDUE: usize = 16;

/// Refusal reasons of the endpoint itself (the process-tree ones are [`Refusal`]).
const LIMIT: &str = "connection limit";
const AUTH_LATE: &str = "auth timeout";
const AUTH_LONG: &str = "auth line too long";
const AUTH_BAD: &str = "malformed or missing token";

/// Errors of the socket directory and endpoint.
#[derive(Debug)]
pub enum McpError {
    NotADir(PathBuf),
    ForeignOwner(PathBuf),
    WrongMode(PathBuf, u32),
    PathTooLong(PathBuf),
    /// Another live server answers on this socket.
    Live(PathBuf),
    /// Something other than a socket is in the way; it is never removed.
    NotASocket(PathBuf),
    Io(PathBuf, io::Error),
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            McpError::NotADir(p) => write!(f, "{} is not a directory", p.display()),
            McpError::ForeignOwner(p) => write!(f, "{} is owned by another user", p.display()),
            McpError::WrongMode(p, m) => write!(f, "{} has mode {m:o}, expected 700", p.display()),
            McpError::PathTooLong(p) => write!(f, "socket path too long: {}", p.display()),
            McpError::Live(p) => write!(f, "a server already listens on {}", p.display()),
            McpError::NotASocket(p) => write!(f, "{} exists and is not a socket", p.display()),
            McpError::Io(p, e) => write!(f, "{}: {e}", p.display()),
        }
    }
}

impl std::error::Error for McpError {}

/// `$XDG_RUNTIME_DIR/vr-ide` when the variable holds an absolute path, else `<state>/team/run`.
pub fn run_dir(xdg_runtime: Option<&OsStr>, state: &Path) -> PathBuf {
    match xdg_runtime.map(Path::new) {
        Some(x) if x.is_absolute() => x.join("vr-ide"),
        _ => state.join("team").join("run"),
    }
}

/// Creates `dir` (and missing parents) 0700 and checks it with [`check_run_dir`]. An existing
/// directory is never re-moded: a wrong mode or owner is refused, not repaired.
pub fn prepare_run_dir(dir: &Path) -> Result<(), McpError> {
    let mut missing = Vec::new();
    let mut at = dir;
    loop {
        match statat(CWD, at, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => break,
            Err(rustix::io::Errno::NOENT) => missing.push(at),
            Err(e) => return Err(McpError::Io(at.to_path_buf(), e.into())),
        }
        match at.parent() {
            Some(p) if !p.as_os_str().is_empty() => at = p,
            _ => break,
        }
    }
    for p in missing.into_iter().rev() {
        match mkdirat(CWD, p, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(McpError::Io(p.to_path_buf(), e.into())),
        }
    }
    check_run_dir(dir)
}

/// `dir` itself (not a link to one) is a directory owned by the effective uid with mode 0700.
pub fn check_run_dir(dir: &Path) -> Result<(), McpError> {
    let st = statat(CWD, dir, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| McpError::Io(dir.to_path_buf(), e.into()))?;
    if FileType::from_raw_mode(st.st_mode) != FileType::Directory {
        return Err(McpError::NotADir(dir.to_path_buf()));
    }
    if st.st_uid != peer::euid() {
        return Err(McpError::ForeignOwner(dir.to_path_buf()));
    }
    let mode = st.st_mode & 0o7777;
    if mode != 0o700 {
        return Err(McpError::WrongMode(dir.to_path_buf(), mode));
    }
    Ok(())
}

/// `<dir>/<pid>.sock`, refused when it would not fit `sun_path`.
pub fn socket_path(dir: &Path, pid: u32) -> Result<PathBuf, McpError> {
    let p = dir.join(format!("{pid}.sock"));
    if p.as_os_str().len() > SOCKET_PATH_MAX {
        return Err(McpError::PathTooLong(p));
    }
    Ok(p)
}

/// Removes a socket left by a dead server; a socket that still answers, or anything that is
/// not a socket, is left alone and refused.
pub fn clear_stale(path: &Path) -> Result<(), McpError> {
    let st = match statat(CWD, path, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(McpError::Io(path.to_path_buf(), e.into())),
    };
    if FileType::from_raw_mode(st.st_mode) != FileType::Socket {
        return Err(McpError::NotASocket(path.to_path_buf()));
    }
    match UnixStream::connect(path) {
        Ok(_) => Err(McpError::Live(path.to_path_buf())),
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            unlinkat(CWD, path, AtFlags::empty())
                .map_err(|e| McpError::Io(path.to_path_buf(), e.into()))
        }
        Err(e) => Err(McpError::Io(path.to_path_buf(), e)),
    }
}

/// A 256-bit session token.
#[derive(Clone, PartialEq, Eq)]
pub struct Token([u8; 32]);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

impl Token {
    /// 32 bytes from the kernel's random source.
    pub fn generate() -> io::Result<Token> {
        let mut b = [0u8; 32];
        let mut filled = 0;
        while filled < b.len() {
            match rustix::rand::getrandom(&mut b[filled..], rustix::rand::GetRandomFlags::empty()) {
                Ok(n) => filled += n,
                Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(Token(b))
    }

    /// 64 lowercase hex characters.
    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Exactly 64 hex characters, else `None`.
    pub fn from_hex(s: &str) -> Option<Token> {
        let s = s.as_bytes();
        if s.len() != 64 {
            return None;
        }
        let nib = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        let mut b = [0u8; 32];
        for (i, out) in b.iter_mut().enumerate() {
            *out = nib(s[2 * i])? << 4 | nib(s[2 * i + 1])?;
        }
        Some(Token(b))
    }

    /// Comparison that does not stop at the first differing byte.
    fn same(&self, other: &Token) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
    }
}

/// The plugin agent a worker runs as: a fixed set, never text from a board row, so the budget
/// key `worker:<task>:<agent>` cannot be confused (review_P2-12a F5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Agent {
    Developer,
    Reviewer,
    Qc,
}

impl Agent {
    /// The agent's name in the plugin (`agents/<name>.md`, frontmatter `name`).
    pub fn name(self) -> &'static str {
        match self {
            Agent::Developer => "developer",
            Agent::Reviewer => "reviewer",
            Agent::Qc => "qc",
        }
    }

    pub fn parse(s: &str) -> Option<Agent> {
        [Agent::Developer, Agent::Reviewer, Agent::Qc]
            .into_iter()
            .find(|a| a.name() == s)
    }
}

/// What a session may do (SEC-O5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    Leader,
    /// A worker, bound to one task and its worktree. `agent` names the plugin agent the worker
    /// runs as (`developer`, `reviewer`, `qc`): a developer and a verifier on one task are two
    /// sessions with budgets of their own (review_P2-7 F4).
    Worker {
        task_id: String,
        worktree: PathBuf,
        agent: Agent,
    },
    /// The monitor worker of one stage of one scan (P3 M5a, SEC-M1, SEC-M3): bound to its spawned
    /// process tree like a worker, one token per stage, and allowed only `report_findings`.
    Monitor {
        scan_id: String,
        stage: Stage,
    },
}

/// What a tool handler knows about its caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallCtx {
    pub role: Role,
    pub peer_pid: u32,
    /// The grant (session) the connection authenticated as: every leader run has its own, so
    /// two leaders, or a leader and the run that replaced it, never share a key (SEC-O12).
    pub session: usize,
}

/// The ask and heavy budget key of the leader session `grant`: `leader:<grant>`. The server
/// hands it to [`ServerConfig::on_end`] when that session ends.
pub fn leader_key(grant: usize) -> String {
    format!("leader:{grant}")
}

/// One team tool. `orch/tools.rs` implements and registers them.
pub trait Tool: Send + Sync + 'static {
    fn spec(&self) -> ToolSpec;
    /// Whether `role` may see and call it.
    fn allowed(&self, role: &Role) -> bool;
    /// The argument check before [`Tool::call`]; by default the schema of [`Tool::spec`].
    fn validate(&self, args: &Value) -> Result<(), String> {
        mcp_proto::validate(&self.spec().input_schema, args)
    }
    /// Runs the call. It must return within [`CALL_LIMIT`]: long work returns
    /// [`ToolResult::handle`] and goes on elsewhere. A tool that needs the app thread sends its
    /// request there over its own channel and waits on the reply within the same limit.
    fn call(&self, ctx: &CallCtx, args: Value) -> ToolResult;
}

impl ToolResult {
    /// The answer of a call whose work goes on: the handle a status tool polls.
    pub fn handle(handle: &str, text: impl Into<String>) -> ToolResult {
        ToolResult {
            text: text.into(),
            is_error: false,
            structured: Some(json!({"handle": handle, "state": "running"})),
        }
    }
}

/// The tools of one server, by unique name.
#[derive(Default, Clone)]
pub struct Registry {
    tools: Vec<Arc<dyn Tool>>,
}

impl Registry {
    pub fn register(&mut self, tool: impl Tool) -> Result<(), String> {
        let name = tool.spec().name;
        if self.tools.iter().any(|t| t.spec().name == name) {
            return Err(format!("tool {name} registered twice"));
        }
        self.tools.push(Arc::new(tool));
        Ok(())
    }

    fn find(&self, name: &str, role: &Role) -> Option<Arc<dyn Tool>> {
        self.tools
            .iter()
            .find(|t| t.allowed(role) && t.spec().name == name)
            .cloned()
    }
}

/// What the server tells the app (drained by `orch/runtime.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    Connected { pid: u32, role: Role },
    Refused { pid: u32, reason: String },
    Closed { pid: u32 },
}

pub struct ServerConfig {
    /// The run directory ([`run_dir`]); created and checked by [`McpServer::start`].
    pub dir: PathBuf,
    pub registry: Registry,
    pub call_limit: Duration,
    /// Total time from accept to a complete auth line, the wait for a binding included.
    pub auth_timeout: Duration,
    pub events: Option<Sender<ServerEvent>>,
    pub procs: Arc<dyn ProcTable>,
    /// Called with [`leader_key`] of a leader session that ended (its token revoked, or its
    /// process found dead by [`McpServer::reap_dead_leaders`]), so its open question and
    /// budgets go with it (SEC-O12). Called with no lock of the server held.
    pub on_end: Option<SessionEnd>,
}

/// See [`ServerConfig::on_end`].
pub type SessionEnd = Arc<dyn Fn(&str) + Send + Sync>;

impl ServerConfig {
    pub fn new(dir: PathBuf, registry: Registry) -> ServerConfig {
        ServerConfig {
            dir,
            registry,
            call_limit: CALL_LIMIT,
            auth_timeout: AUTH_TIMEOUT,
            events: None,
            procs: Arc::new(LiveProcs),
            on_end: None,
        }
    }
}

struct Grant {
    /// Stable handle of the session (process-tree decisions name sessions by it).
    key: usize,
    token: Token,
    role: Role,
    root: Option<Root>,
}

/// One open connection: its stream (shut down on revoke and on drop), the process tree it was
/// counted against and, once authenticated, its session.
struct Live {
    id: u64,
    stream: UnixStream,
    tree: Option<usize>,
    grant: Option<usize>,
}

/// The slot of a process tree in [`Live::tree`]: a worker tree counts against its session
/// key, a leader tree against its leader session's key (grant keys are unique across roles),
/// so every leader has a budget of its own (review_P2-final L3). Leader roots are siblings
/// (each the PTY child of its tab); in the nested case the oldest grant is counted.
fn tree_slot(tree: &Tree) -> usize {
    match tree {
        Tree::Worker(k) => *k,
        Tree::Leader(keys) => keys.iter().copied().min().unwrap_or(usize::MAX),
    }
}

struct Shared {
    grants: Mutex<Vec<Grant>>,
    bound: Condvar,
    next_key: AtomicUsize,
    registry: Registry,
    procs: Arc<dyn ProcTable>,
    euid: u32,
    call_limit: Duration,
    auth_timeout: Duration,
    events: Mutex<Option<Sender<ServerEvent>>>,
    stopping: AtomicBool,
    open: AtomicUsize,
    waiting: AtomicUsize,
    next_conn: AtomicU64,
    live: Mutex<Vec<Live>>,
    overdue: Overdue,
    on_end: Option<SessionEnd>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn emit(&self, ev: ServerEvent) {
        if let Some(tx) = lock(&self.events).as_ref() {
            let _ = tx.send(ev);
        }
    }

    /// The sessions the peer's process tree allows (SEC-O5), decided before its token is read.
    /// A peer in no tree waits for a binding while an unbound session exists, until
    /// `deadline`, in at most [`MAX_WAITING`] connections at once.
    fn classify(&self, p: &Peer, deadline: Instant) -> Result<Tree, String> {
        let mut grants = lock(&self.grants);
        let mut counted = false;
        let result = loop {
            let bound: Vec<Bound> = grants
                .iter()
                .filter_map(|g| {
                    let kind = match g.role {
                        Role::Leader => Kind::Leader,
                        // The monitor's tree is a spawned child like a worker's (SEC-O5).
                        Role::Worker { .. } | Role::Monitor { .. } => Kind::Worker,
                    };
                    g.root.map(|root| Bound {
                        key: g.key,
                        kind,
                        root,
                    })
                })
                .collect();
            match peer::classify(p, self.euid, &bound, self.procs.as_ref()) {
                Ok(tree) => break Ok(tree),
                Err(Refusal::ForeignTree) if grants.iter().any(|g| g.root.is_none()) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break Err(Refusal::ForeignTree.to_string());
                    }
                    if !counted {
                        counted = true;
                        if self.waiting.fetch_add(1, Ordering::SeqCst) >= MAX_WAITING {
                            break Err(LIMIT.to_string());
                        }
                    }
                    grants = self
                        .bound
                        .wait_timeout(grants, left)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                Err(r) => break Err(r.to_string()),
            }
        };
        if counted {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
        }
        result
    }

    /// The session of `token` when the peer's tree allows it and the peer is still the
    /// process that connected.
    fn grant_for(&self, p: &Peer, tree: &Tree, token: &Token) -> Result<(usize, Role), String> {
        let grants = lock(&self.grants);
        let g = grants
            .iter()
            .find(|g| g.root.is_some() && g.token.same(token) && tree.allows(g.key))
            .ok_or_else(|| Refusal::WrongToken.to_string())?;
        if !p.same_process(self.procs.as_ref()) {
            return Err(Refusal::Reused.to_string());
        }
        Ok((g.key, g.role.clone()))
    }

    fn session_live(&self, key: usize) -> bool {
        lock(&self.grants).iter().any(|g| g.key == key)
    }

    /// Counts the connection against its tree; false when the tree already has
    /// [`MAX_PER_TREE`] connections.
    fn take_tree_slot(&self, id: u64, tree: usize) -> bool {
        let mut live = lock(&self.live);
        if live.iter().filter(|l| l.tree == Some(tree)).count() >= MAX_PER_TREE {
            return false;
        }
        if let Some(l) = live.iter_mut().find(|l| l.id == id) {
            l.tree = Some(tree);
        }
        true
    }

    fn set_grant(&self, id: u64, key: usize) {
        if let Some(l) = lock(&self.live).iter_mut().find(|l| l.id == id) {
            l.grant = Some(key);
        }
    }

    fn forget(&self, id: u64) {
        lock(&self.live).retain(|l| l.id != id);
    }
}

/// The team MCP server of this process. Dropping it stops accepting, closes every connection
/// and removes the socket.
pub struct McpServer {
    path: PathBuf,
    shared: Arc<Shared>,
    /// Written once on drop; the accept loop polls it beside the listener, so stopping never
    /// depends on the socket file still being there.
    wake: Arc<OwnedFd>,
    accept: Option<JoinHandle<()>>,
}

impl McpServer {
    pub fn start(cfg: ServerConfig) -> Result<McpServer, McpError> {
        prepare_run_dir(&cfg.dir)?;
        let path = socket_path(&cfg.dir, std::process::id())?;
        clear_stale(&path)?;
        let listener = UnixListener::bind(&path).map_err(|e| McpError::Io(path.clone(), e))?;
        chmodat(CWD, &path, Mode::from_raw_mode(0o600), AtFlags::empty())
            .map_err(|e| McpError::Io(path.clone(), e.into()))?;
        let shared = Arc::new(Shared {
            grants: Mutex::new(Vec::new()),
            bound: Condvar::new(),
            next_key: AtomicUsize::new(0),
            registry: cfg.registry,
            procs: cfg.procs,
            euid: peer::euid(),
            call_limit: cfg.call_limit,
            auth_timeout: cfg.auth_timeout,
            events: Mutex::new(cfg.events),
            stopping: AtomicBool::new(false),
            open: AtomicUsize::new(0),
            waiting: AtomicUsize::new(0),
            next_conn: AtomicU64::new(0),
            live: Mutex::new(Vec::new()),
            overdue: Arc::new(Mutex::new(HashMap::new())),
            on_end: cfg.on_end,
        });
        let io_err = |e: io::Error| McpError::Io(path.clone(), e);
        listener.set_nonblocking(true).map_err(io_err)?;
        let wake = Arc::new(
            rustix::event::eventfd(0, EventfdFlags::CLOEXEC).map_err(|e| io_err(e.into()))?,
        );
        let (s, w) = (shared.clone(), wake.clone());
        let accept = thread::Builder::new()
            .name("vr-mcp-accept".into())
            .spawn(move || accept_loop(listener, &w, s))
            .map_err(io_err)?;
        Ok(McpServer {
            path,
            shared,
            wake,
            accept: Some(accept),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.path
    }

    /// A new session token for `role`; it works once [`McpServer::bind_root`] names its process.
    pub fn issue(&self, role: Role) -> io::Result<Token> {
        let token = Token::generate()?;
        let key = self.shared.next_key.fetch_add(1, Ordering::SeqCst);
        lock(&self.shared.grants).push(Grant {
            key,
            token: token.clone(),
            role,
            root: None,
        });
        Ok(token)
    }

    /// Binds `token` to the live process `pid` vr-ide spawned for it (the leader's PTY child,
    /// a worker); false when the token or the process is unknown.
    ///
    /// Contract for the spawner (P2-8 / P2-12a): call this right after the spawn returns,
    /// before doing anything else for that process. Until it is bound, a connection from no
    /// known tree may wait for it (≤ 4 such connections, within the 5 s auth deadline), and a
    /// child of the new process is not yet counted against that session's tree. Prompt
    /// binding keeps both windows to the time between `spawn` and this call.
    pub fn bind_root(&self, token: &Token, pid: u32) -> bool {
        let Some(root) = Root::of(pid, self.shared.procs.as_ref()) else {
            return false;
        };
        let mut grants = lock(&self.shared.grants);
        let Some(g) = grants.iter_mut().find(|g| g.token.same(token)) else {
            return false;
        };
        g.root = Some(root);
        self.shared.bound.notify_all();
        true
    }

    /// The session key of `token` (what [`CallCtx::session`] carries for its connections);
    /// None once it was revoked or never issued.
    pub fn key_of(&self, token: &Token) -> Option<usize> {
        lock(&self.shared.grants)
            .iter()
            .find(|g| g.token.same(token))
            .map(|g| g.key)
    }

    /// Ends the session: new connections with `token` are refused and its open connections are
    /// closed now.
    pub fn revoke(&self, token: &Token) {
        self.end_where(|g| g.token.same(token));
    }

    /// Ends every bound leader session whose root process is gone (crashed, killed, or exited
    /// while its tab stays open), as [`McpServer::revoke`] would: its open question must not
    /// outlive it (review_P2-final M1). Returns how many ended.
    pub fn reap_dead_leaders(&self) -> usize {
        let procs = self.shared.procs.as_ref();
        self.end_where(|g| {
            g.role == Role::Leader
                && g.root
                    .is_some_and(|r| procs.stat(r.pid).is_none_or(|s| s.start != r.start))
        })
    }

    /// Removes the grants `which` selects, closes their connections and reports the leader
    /// sessions among them to [`ServerConfig::on_end`].
    fn end_where(&self, which: impl Fn(&Grant) -> bool) -> usize {
        // One test per grant: a leader whose process dies between two tests could otherwise be
        // removed without being reported (review_P2-final re-check N1).
        let mut grants = lock(&self.shared.grants);
        let (gone, kept): (Vec<Grant>, Vec<Grant>) = std::mem::take(&mut *grants)
            .into_iter()
            .partition(|g| which(g));
        *grants = kept;
        drop(grants);
        let ended: Vec<(usize, bool)> = gone
            .iter()
            .map(|g| (g.key, g.role == Role::Leader))
            .collect();
        self.shared.bound.notify_all();
        for l in lock(&self.shared.live).iter() {
            if l.grant.is_some_and(|k| ended.iter().any(|(e, _)| *e == k)) {
                let _ = l.stream.shutdown(std::net::Shutdown::Both);
            }
        }
        if let Some(f) = &self.shared.on_end {
            for (k, _) in ended.iter().filter(|(_, leader)| *leader) {
                f(&leader_key(*k));
            }
        }
        ended.len()
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        let _ = rustix::io::write(self.wake.as_ref(), &1u64.to_ne_bytes());
        if let Some(h) = self.accept.take() {
            let _ = h.join();
        }
        // Every connection, the ones still authenticating included; the session-bind wait
        // wakes too.
        for l in lock(&self.shared.live).drain(..) {
            let _ = l.stream.shutdown(std::net::Shutdown::Both);
        }
        self.shared.bound.notify_all();
        let _ = unlinkat(CWD, &self.path, AtFlags::empty());
    }
}

fn accept_loop(listener: UnixListener, wake: &OwnedFd, shared: Arc<Shared>) {
    loop {
        let mut fds = [
            PollFd::new(&listener, PollFlags::IN),
            PollFd::new(wake, PollFlags::IN),
        ];
        match rustix::event::poll(&mut fds, None) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => break,
        }
        if shared.stopping.load(Ordering::SeqCst) || !fds[1].revents().is_empty() {
            break;
        }
        let mut stream = match listener.accept() {
            Ok((s, _)) if s.set_nonblocking(false).is_ok() => s,
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(_) => {
                // EMFILE and friends: back off instead of spinning on the same error.
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        if shared.open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            shared.open.fetch_sub(1, Ordering::SeqCst);
            let pid = peer::peer_cred(&stream).map_or(0, |c| c.pid);
            let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
            let _ = mcp_proto::write_frame(&mut stream, &auth_reply(false));
            shared.emit(ServerEvent::Refused {
                pid,
                reason: LIMIT.into(),
            });
            continue;
        }
        let s = shared.clone();
        let spawned = thread::Builder::new()
            .name("vr-mcp-conn".into())
            .spawn(move || {
                serve(&s, stream);
                s.open.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            shared.open.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

fn auth_reply(ok: bool) -> Value {
    json!({ AUTH_KEY: if ok { "ok" } else { "refused" } })
}

/// The auth line, read against an absolute `deadline` (a byte at a time does not extend it)
/// and capped at [`AUTH_MAX`] bytes.
fn read_auth_line(r: &mut BufReader<UnixStream>, deadline: Instant) -> Result<Vec<u8>, String> {
    let mut line = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || r.get_ref().set_read_timeout(Some(left)).is_err() {
            return Err(AUTH_LATE.into());
        }
        let chunk = match r.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(AUTH_LATE.into());
            }
            Err(_) => return Err(AUTH_BAD.into()),
        };
        if chunk.is_empty() {
            return Err(AUTH_BAD.into());
        }
        let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
            Some(at) => (at, true),
            None => (chunk.len(), false),
        };
        if line.len() + take > AUTH_MAX {
            return Err(AUTH_LONG.into());
        }
        line.extend_from_slice(&chunk[..take]);
        r.consume(if done { take + 1 } else { take });
        if done {
            return Ok(line);
        }
    }
}

fn parse_auth(line: &[u8]) -> Option<Token> {
    let v: Value = serde_json::from_slice(line).ok()?;
    Token::from_hex(v.get(AUTH_KEY)?.as_str()?)
}

/// Authenticates one connection: peer pinned at accept, process tree decided before the token
/// is read, token matched against that tree, all within one deadline. The session it grants.
fn admit(
    shared: &Shared,
    id: u64,
    p: &Peer,
    reader: &mut BufReader<UnixStream>,
) -> Result<(usize, Role), String> {
    let deadline = Instant::now() + shared.auth_timeout;
    let tree = shared.classify(p, deadline)?;
    if !shared.take_tree_slot(id, tree_slot(&tree)) {
        return Err(LIMIT.into());
    }
    let line = read_auth_line(reader, deadline)?;
    let token = parse_auth(&line).ok_or_else(|| AUTH_BAD.to_string())?;
    shared.grant_for(p, &tree, &token)
}

fn serve(shared: &Shared, stream: UnixStream) {
    let Ok(cred) = peer::peer_cred(&stream) else {
        return;
    };
    let (Ok(read_half), Ok(tracked)) = (stream.try_clone(), stream.try_clone()) else {
        return;
    };
    let mut writer = stream;
    let mut reader = BufReader::new(read_half);
    let id = shared.next_conn.fetch_add(1, Ordering::SeqCst);
    lock(&shared.live).push(Live {
        id,
        stream: tracked,
        tree: None,
        grant: None,
    });
    let admitted = match Peer::pin(cred, shared.procs.as_ref()) {
        Some(p) => admit(shared, id, &p, &mut reader),
        None => Err(Refusal::Reused.to_string()),
    };
    let (key, role) = match admitted {
        Ok(a) => a,
        Err(reason) => {
            let _ = writer.set_write_timeout(Some(Duration::from_millis(100)));
            let _ = mcp_proto::write_frame(&mut writer, &auth_reply(false));
            let _ = writer.shutdown(std::net::Shutdown::Both);
            shared.forget(id);
            shared.emit(ServerEvent::Refused {
                pid: cred.pid,
                reason,
            });
            return;
        }
    };
    shared.set_grant(id, key);
    if mcp_proto::write_frame(&mut writer, &auth_reply(true)).is_ok()
        && writer.set_read_timeout(None).is_ok()
    {
        shared.emit(ServerEvent::Connected {
            pid: cred.pid,
            role: role.clone(),
        });
        session_loop(shared, key, role, cred.pid, &mut reader, &mut writer);
    }
    let _ = writer.shutdown(std::net::Shutdown::Both);
    shared.forget(id);
    shared.emit(ServerEvent::Closed { pid: cred.pid });
}

fn session_loop(
    shared: &Shared,
    key: usize,
    role: Role,
    pid: u32,
    reader: &mut BufReader<UnixStream>,
    writer: &mut UnixStream,
) {
    let handler = ConnHandler {
        shared,
        key,
        ctx: CallCtx {
            role,
            peer_pid: pid,
            session: key,
        },
    };
    let mut session = mcp_proto::Session::default();
    loop {
        let frame = match mcp_proto::read_frame(reader) {
            Ok(Some(f)) => f,
            Ok(None) | Err(FrameError::Io(_)) => return,
            Err(FrameError::TooLarge) => {
                let e = mcp_proto::error(
                    Value::Null,
                    mcp_proto::INVALID_REQUEST,
                    "frame exceeds 1 MiB",
                );
                let _ = mcp_proto::write_frame(writer, &e);
                return;
            }
        };
        if !shared.session_live(key) {
            return;
        }
        let reply = match mcp_proto::parse(&frame) {
            Ok(msg) => session.handle(msg, &handler),
            Err(e) => Some(e),
        };
        if let Some(r) = reply
            && mcp_proto::write_frame(writer, &r).is_err()
        {
            return;
        }
    }
}

struct ConnHandler<'a> {
    shared: &'a Shared,
    /// The session (grant key) the connection authenticated as.
    key: usize,
    ctx: CallCtx,
}

impl Handler for ConnHandler<'_> {
    fn tools(&self) -> Vec<ToolSpec> {
        self.shared
            .registry
            .tools
            .iter()
            .filter(|t| t.allowed(&self.ctx.role))
            .map(|t| t.spec())
            .collect()
    }

    fn call(&self, name: &str, args: Value) -> Result<ToolResult, RpcError> {
        let tool = self
            .shared
            .registry
            .find(name, &self.ctx.role)
            .ok_or_else(|| {
                RpcError::invalid_params(format!(
                    "tool {} is not available to this session",
                    mcp_proto::clip(name)
                ))
            })?;
        tool.validate(&args).map_err(RpcError::invalid_params)?;
        Ok(run_bounded(
            tool,
            self.ctx.clone(),
            args,
            self.shared.call_limit,
            self.key,
            &self.shared.overdue,
        ))
    }
}

/// Call threads still running after their call timed out, per (session key, tool).
type Overdue = Arc<Mutex<HashMap<(usize, String), usize>>>;

/// Whether `session` may start another call of `name`: refused only while that session already
/// has [`MAX_OVERDUE_PER_TOOL`] timed-out threads of the tool, or all sessions together
/// [`MAX_OVERDUE`]. In-flight calls that have not timed out never count.
fn overdue_allows(overdue: &Overdue, session: usize, name: &str) -> bool {
    let o = lock(overdue);
    let total: usize = o.values().sum();
    let mine = o.get(&(session, name.to_string())).copied().unwrap_or(0);
    mine < MAX_OVERDUE_PER_TOOL && total < MAX_OVERDUE
}

/// One call's handover between the caller and its thread: whoever comes second settles the
/// overdue count (the caller marks a time-out only while the thread still runs; the thread
/// unmarks it when it ends).
#[derive(Default)]
struct CallState {
    done: bool,
    overdue: bool,
}

/// Runs one call on its own thread; the result comes back over a channel, or a time-out result
/// after `limit`. A timed-out thread counts against its session and tool until it ends, so a
/// tool that hangs gets no new threads from that session past [`MAX_OVERDUE_PER_TOOL`].
fn run_bounded(
    tool: Arc<dyn Tool>,
    ctx: CallCtx,
    args: Value,
    limit: Duration,
    session: usize,
    overdue: &Overdue,
) -> ToolResult {
    let name = tool.spec().name;
    if !overdue_allows(overdue, session, &name) {
        return ToolResult::err(format!(
            "{name}: earlier calls are still running after their time limit; try again later"
        ));
    }
    let state = Arc::new(Mutex::new(CallState::default()));
    let (tx, rx) = mpsc::channel();
    let (st, od, key) = (state.clone(), overdue.clone(), (session, name.clone()));
    let spawned = thread::Builder::new()
        .name("vr-mcp-call".into())
        .spawn(move || {
            let _ = tx.send(tool.call(&ctx, args));
            let mut s = lock(&st);
            s.done = true;
            if s.overdue
                && let Some(n) = lock(&od).get_mut(&key)
            {
                *n = n.saturating_sub(1);
            }
        });
    if spawned.is_err() {
        return ToolResult::err(format!("{name}: cannot start the call"));
    }
    match rx.recv_timeout(limit) {
        Ok(r) => r,
        Err(RecvTimeoutError::Timeout) => {
            let mut s = lock(&state);
            if !s.done {
                s.overdue = true;
                *lock(overdue).entry((session, name.clone())).or_default() += 1;
            }
            ToolResult::err(format!(
                "{name} did not finish within {} ms; long work must return a handle",
                limit.as_millis()
            ))
        }
        Err(RecvTimeoutError::Disconnected) => ToolResult::err(format!("{name} failed")),
    }
}

// ---- the stdio bridge ---------------------------------------------------------------------

#[derive(Debug)]
pub enum BridgeError {
    NoToken,
    Refused,
    Io(io::Error),
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BridgeError::NoToken => write!(f, "{TOKEN_ENV} is not set to a valid token"),
            BridgeError::Refused => write!(f, "the vr-ide team server refused this session"),
            BridgeError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<io::Error> for BridgeError {
    fn from(e: io::Error) -> BridgeError {
        BridgeError::Io(e)
    }
}

/// Relays `input` → socket and socket → `output` after authenticating with `token`. Returns
/// when the server closes; the end of `input` half-closes the socket, so the server closes
/// next. The input thread is left blocked on its read when the server goes first (the process
/// exits right after).
pub fn bridge(
    socket: &Path,
    token: &Token,
    input: impl Read + Send + 'static,
    mut output: impl Write,
) -> Result<(), BridgeError> {
    let stream = UnixStream::connect(socket)?;
    let mut write_half = stream.try_clone()?;
    stream.set_read_timeout(Some(AUTH_TIMEOUT + Duration::from_secs(1)))?;
    let mut reader = BufReader::new(stream);
    // The server refuses a peer outside every session's tree before reading its line and
    // closes at once, so this write can fail with EPIPE while the refusal already waits in
    // the socket: read the answer before reporting a failed write.
    let sent = mcp_proto::write_frame(&mut write_half, &json!({ AUTH_KEY: token.hex() }));
    let reply = match mcp_proto::read_frame(&mut reader) {
        Ok(frame) => frame.and_then(|f| serde_json::from_slice::<Value>(&f).ok()),
        Err(e) => {
            sent?;
            return Err(BridgeError::Io(io::Error::other(e.to_string())));
        }
    };
    let answer = reply
        .as_ref()
        .and_then(|v| v.get(AUTH_KEY))
        .and_then(Value::as_str);
    match answer {
        Some("ok") => sent?,
        Some(_) => return Err(BridgeError::Refused),
        // Closed without an answer: a failed write is the better report.
        None => {
            sent?;
            return Err(BridgeError::Refused);
        }
    }
    reader.get_ref().set_read_timeout(None)?;
    thread::Builder::new()
        .name("vr-mcp-bridge-in".into())
        .spawn(move || {
            let mut input = input;
            let _ = io::copy(&mut input, &mut write_half);
            let _ = write_half.shutdown(std::net::Shutdown::Write);
        })?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        output.write_all(&buf[..n])?;
        output.flush()?;
    }
}

/// `vr-ide mcp-bridge --socket <path>`: the token from [`TOKEN_ENV`], stdio relayed. Returns
/// the exit code; errors go to stderr, which claude logs.
pub fn bridge_main(socket: &Path) -> i32 {
    let Some(token) = std::env::var(TOKEN_ENV)
        .ok()
        .and_then(|t| Token::from_hex(t.trim()))
    else {
        eprintln!("vr-ide mcp-bridge: {}", BridgeError::NoToken);
        return 2;
    };
    match bridge(socket, &token, io::stdin(), io::stdout()) {
        Ok(()) => 0,
        Err(e @ BridgeError::Refused) => {
            eprintln!("vr-ide mcp-bridge: {e}");
            3
        }
        Err(e) => {
            eprintln!("vr-ide mcp-bridge: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Child, Command, Stdio};

    /// Set in the re-executed test binary that plays the bridge.
    const CHILD_ENV: &str = "VR_IDE_TEST_BRIDGE_SOCKET";

    struct Echo;
    impl Tool for Echo {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "echo".into(),
                description: "returns its text".into(),
                input_schema: json!({
                    "type": "object",
                    "required": ["text"],
                    "additionalProperties": false,
                    "properties": {"text": {"type": "string", "maxLength": 64}},
                }),
            }
        }
        fn allowed(&self, _: &Role) -> bool {
            true
        }
        fn call(&self, ctx: &CallCtx, args: Value) -> ToolResult {
            let who = match &ctx.role {
                Role::Leader => "leader".to_string(),
                Role::Worker { task_id, .. } => format!("worker {task_id}"),
                Role::Monitor { scan_id, stage } => format!("monitor {scan_id} {stage:?}"),
            };
            ToolResult::ok(format!("{who}: {}", args["text"].as_str().unwrap_or("")))
        }
    }

    struct LeaderOnly;
    impl Tool for LeaderOnly {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "merge_task".into(),
                description: "leader only".into(),
                input_schema: json!({"type": "object"}),
            }
        }
        fn allowed(&self, role: &Role) -> bool {
            *role == Role::Leader
        }
        fn call(&self, _: &CallCtx, _: Value) -> ToolResult {
            ToolResult::ok("merged")
        }
    }

    /// Works for 50 ms, well inside the 300 ms test call limit.
    struct Hold;
    impl Tool for Hold {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "hold".into(),
                description: "works briefly".into(),
                input_schema: json!({"type": "object"}),
            }
        }
        fn allowed(&self, _: &Role) -> bool {
            true
        }
        fn call(&self, _: &CallCtx, _: Value) -> ToolResult {
            thread::sleep(Duration::from_millis(50));
            ToolResult::ok("held")
        }
    }

    struct Slow;
    impl Tool for Slow {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "slow".into(),
                description: "sleeps".into(),
                input_schema: json!({"type": "object"}),
            }
        }
        fn allowed(&self, _: &Role) -> bool {
            true
        }
        fn call(&self, _: &CallCtx, _: Value) -> ToolResult {
            thread::sleep(Duration::from_secs(2));
            ToolResult::ok("late")
        }
    }

    fn registry() -> Registry {
        let mut r = Registry::default();
        r.register(Echo).unwrap();
        r.register(LeaderOnly).unwrap();
        r.register(Slow).unwrap();
        r.register(Hold).unwrap();
        r
    }

    // Fields drop in order: the server before its directory.
    struct Fixture {
        server: McpServer,
        events: mpsc::Receiver<ServerEvent>,
        _tmp: tempfile::TempDir,
    }

    fn start() -> Fixture {
        start_with(AUTH_TIMEOUT, Arc::new(LiveProcs))
    }

    fn start_with(auth_timeout: Duration, procs: Arc<dyn ProcTable>) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let (tx, events) = mpsc::channel();
        let mut cfg = ServerConfig::new(tmp.path().join("run"), registry());
        cfg.events = Some(tx);
        cfg.call_limit = Duration::from_millis(300);
        cfg.auth_timeout = auth_timeout;
        cfg.procs = procs;
        let server = McpServer::start(cfg).unwrap();
        Fixture {
            _tmp: tmp,
            server,
            events,
        }
    }

    /// An in-process client: (reader, writer, the auth reply).
    fn connect(path: &Path, token: &str) -> (BufReader<UnixStream>, UnixStream, Value) {
        let s = UnixStream::connect(path).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut w = s.try_clone().unwrap();
        let mut r = BufReader::new(s);
        // A refused peer may be closed before its line is read.
        let _ = mcp_proto::write_frame(&mut w, &json!({ AUTH_KEY: token }));
        let reply = next(&mut r).unwrap_or(Value::Null);
        (r, w, reply)
    }

    fn next(r: &mut impl BufRead) -> Option<Value> {
        mcp_proto::read_frame(r)
            .ok()
            .flatten()
            .map(|f| serde_json::from_slice(&f).unwrap())
    }

    fn rpc(
        r: &mut BufReader<UnixStream>,
        w: &mut UnixStream,
        id: i64,
        method: &str,
        params: Value,
    ) -> Value {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        mcp_proto::write_frame(w, &msg).unwrap();
        next(r).expect("reply")
    }

    fn init(r: &mut BufReader<UnixStream>, w: &mut UnixStream) {
        let v = rpc(
            r,
            w,
            0,
            "initialize",
            json!({"protocolVersion": "2025-06-18"}),
        );
        assert_eq!(v["result"]["serverInfo"]["name"], mcp_proto::SERVER_NAME);
    }

    fn refused_reason(events: &mpsc::Receiver<ServerEvent>) -> String {
        loop {
            match events.recv_timeout(Duration::from_secs(10)).expect("event") {
                ServerEvent::Refused { reason, .. } => return reason,
                _ => continue,
            }
        }
    }

    fn me() -> u32 {
        std::process::id()
    }

    #[test]
    fn run_dir_prefers_an_absolute_xdg_runtime_dir() {
        let state = Path::new("/home/u/.local/state/vr-ide");
        assert_eq!(
            run_dir(Some(OsStr::new("/run/user/7")), state),
            Path::new("/run/user/7/vr-ide")
        );
        assert_eq!(
            run_dir(Some(OsStr::new("rel")), state),
            state.join("team/run")
        );
        assert_eq!(run_dir(None, state), state.join("team/run"));
    }

    #[test]
    fn run_dir_is_created_0700_and_wrong_mode_link_or_foreign_dirs_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let run = tmp.path().join("state/team/run");
        prepare_run_dir(&run).unwrap();
        let mode = statat(CWD, &run, AtFlags::empty()).unwrap().st_mode & 0o777;
        assert_eq!(mode, 0o700);
        // Wrong mode is refused, never repaired.
        let open = tmp.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            prepare_run_dir(&open),
            Err(McpError::WrongMode(_, 0o755))
        ));
        assert_eq!(
            std::fs::metadata(&open).unwrap().permissions().mode() & 0o777,
            0o755
        );
        // A link to a good directory is not the directory.
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&run, &link).unwrap();
        assert!(matches!(check_run_dir(&link), Err(McpError::NotADir(_))));
        // Owned by another user: root's / (or, running as root, its mode).
        let foreign = check_run_dir(Path::new("/"));
        if peer::euid() == 0 {
            assert!(matches!(foreign, Err(McpError::WrongMode(..))));
        } else {
            assert!(
                matches!(foreign, Err(McpError::ForeignOwner(_))),
                "{foreign:?}"
            );
        }
        // A server never binds in such a directory.
        let cfg = ServerConfig::new(open.clone(), Registry::default());
        assert!(matches!(
            McpServer::start(cfg),
            Err(McpError::WrongMode(..))
        ));
        assert!(std::fs::read_dir(&open).unwrap().next().is_none());
    }

    #[test]
    fn socket_path_must_fit_sun_path() {
        let long = PathBuf::from(format!("/{}", "d".repeat(100)));
        assert!(matches!(
            socket_path(&long, 1234567),
            Err(McpError::PathTooLong(_))
        ));
        let p = socket_path(Path::new("/run/user/1000/vr-ide"), 42).unwrap();
        assert_eq!(p, Path::new("/run/user/1000/vr-ide/42.sock"));
    }

    #[test]
    fn stale_socket_goes_live_socket_and_other_files_stay() {
        let tmp = tempfile::tempdir().unwrap();
        let dead = tmp.path().join("dead.sock");
        drop(UnixListener::bind(&dead).unwrap());
        clear_stale(&dead).unwrap();
        assert!(statat(CWD, &dead, AtFlags::SYMLINK_NOFOLLOW).is_err());
        let live = tmp.path().join("live.sock");
        let _l = UnixListener::bind(&live).unwrap();
        assert!(matches!(clear_stale(&live), Err(McpError::Live(_))));
        let file = tmp.path().join("file.sock");
        std::fs::write(&file, b"keep").unwrap();
        assert!(matches!(clear_stale(&file), Err(McpError::NotASocket(_))));
        assert_eq!(std::fs::read(&file).unwrap(), b"keep");
        clear_stale(&tmp.path().join("none.sock")).unwrap();
    }

    #[test]
    fn tokens_are_random_hex_and_strictly_parsed() {
        let a = Token::generate().unwrap();
        let b = Token::generate().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.hex().len(), 64);
        assert_eq!(Token::from_hex(&a.hex()), Some(a.clone()));
        assert_eq!(Token::from_hex(&a.hex().to_uppercase()), Some(a.clone()));
        assert!(Token::from_hex(&a.hex()[..63]).is_none());
        assert!(Token::from_hex(&format!("{}g", &a.hex()[..63])).is_none());
        assert_eq!(format!("{a:?}"), "Token(..)");
    }

    #[test]
    fn socket_is_0600_and_removed_on_drop() {
        let f = start();
        let path = f.server.socket_path().to_path_buf();
        assert_eq!(path.file_name().unwrap(), format!("{}.sock", me()).as_str());
        let st = statat(CWD, &path, AtFlags::SYMLINK_NOFOLLOW).unwrap();
        assert_eq!(st.st_mode & 0o777, 0o600);
        drop(f.server);
        assert!(statat(CWD, &path, AtFlags::SYMLINK_NOFOLLOW).is_err());
    }

    #[test]
    fn server_stops_even_when_its_socket_file_is_gone() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, _w, _) = connect(f.server.socket_path(), &token.hex());
        std::fs::remove_dir_all(f._tmp.path()).unwrap();
        let t0 = Instant::now();
        drop(f.server);
        assert!(t0.elapsed() < Duration::from_secs(2));
        // The open connection was closed too.
        assert!(next(&mut r).is_none());
    }

    #[test]
    fn protocol_round_trip_over_the_socket() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w, reply) = connect(f.server.socket_path(), &token.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "ok" }));
        init(&mut r, &mut w);
        mcp_proto::write_frame(
            &mut w,
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        )
        .unwrap();
        let list = rpc(&mut r, &mut w, 1, "tools/list", json!({}));
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["echo", "merge_task", "slow", "hold"]);
        let v = rpc(
            &mut r,
            &mut w,
            2,
            "tools/call",
            json!({"name": "echo", "arguments": {"text": "hi"}}),
        );
        assert_eq!(v["result"]["content"][0]["text"], "leader: hi");
        // Schema hook: an unknown field never reaches the tool.
        let v = rpc(
            &mut r,
            &mut w,
            3,
            "tools/call",
            json!({"name": "echo", "arguments": {"text": "a", "cmd": "x"}}),
        );
        assert_eq!(v["error"]["code"], mcp_proto::INVALID_PARAMS);
        assert!(matches!(
            f.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            ServerEvent::Connected {
                role: Role::Leader,
                ..
            }
        ));
    }

    #[test]
    fn wrong_token_and_malformed_auth_are_refused() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let other = Token::generate().unwrap();
        let (mut r, mut w, reply) = connect(f.server.socket_path(), &other.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }));
        assert_eq!(refused_reason(&f.events), Refusal::WrongToken.to_string());
        // The connection is closed: no MCP after a refusal.
        let _ = mcp_proto::write_frame(
            &mut w,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}),
        );
        assert!(next(&mut r).is_none());
        let (_, _, reply) = connect(f.server.socket_path(), "short");
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }));
        assert_eq!(refused_reason(&f.events), "malformed or missing token");
        // A revoked token stops working.
        f.server.revoke(&token);
        let (_, _, reply) = connect(f.server.socket_path(), &token.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }));
    }

    #[test]
    fn replayed_leader_token_from_a_foreign_process_tree_is_refused() {
        let f = start();
        // The leader tree is a process this test spawned; the test process is not inside it.
        let mut leader = Command::new("sleep").arg("30").spawn().unwrap();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, leader.id()));
        let (_, _, reply) = connect(f.server.socket_path(), &token.hex());
        leader.kill().unwrap();
        leader.wait().unwrap();
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }));
        assert_eq!(refused_reason(&f.events), Refusal::ForeignTree.to_string());
    }

    #[test]
    fn worker_sees_and_calls_only_its_tools() {
        let f = start();
        let role = Role::Worker {
            task_id: "P2-6".into(),
            worktree: PathBuf::from("/repo/.claude/worktrees/P2-6"),
            agent: Agent::Developer,
        };
        let token = f.server.issue(role).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w, reply) = connect(f.server.socket_path(), &token.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "ok" }));
        init(&mut r, &mut w);
        let list = rpc(&mut r, &mut w, 1, "tools/list", json!({}));
        assert!(!list.to_string().contains("merge_task"));
        let v = rpc(
            &mut r,
            &mut w,
            2,
            "tools/call",
            json!({"name": "merge_task", "arguments": {}}),
        );
        assert_eq!(v["error"]["code"], mcp_proto::INVALID_PARAMS);
        let v = rpc(
            &mut r,
            &mut w,
            3,
            "tools/call",
            json!({"name": "echo", "arguments": {"text": "x"}}),
        );
        assert_eq!(v["result"]["content"][0]["text"], "worker P2-6: x");
    }

    #[test]
    fn leader_token_from_inside_a_worker_tree_is_refused() {
        let f = start();
        let leader = f.server.issue(Role::Leader).unwrap();
        let worker = f.server.issue(Role::Worker {
            task_id: "T1".into(),
            worktree: PathBuf::from("/w"),
            agent: Agent::Developer,
        });
        let worker = worker.unwrap();
        // Both trees contain this process; the worker binding wins.
        assert!(f.server.bind_root(&leader, me()));
        assert!(f.server.bind_root(&worker, me()));
        let (_, _, reply) = connect(f.server.socket_path(), &leader.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }));
        assert_eq!(refused_reason(&f.events), Refusal::WrongToken.to_string());
    }

    fn monitor_role() -> Role {
        Role::Monitor {
            scan_id: "S7".into(),
            stage: Stage::Draft,
        }
    }

    /// M5a, SEC-O5: a monitor token works only from the process tree it was bound to, like a
    /// worker's, and the session it opens carries the monitor role.
    #[test]
    fn a_monitor_token_works_only_inside_its_own_process_tree() {
        let f = start();
        let token = f.server.issue(monitor_role()).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w, reply) = connect(f.server.socket_path(), &token.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "ok" }));
        assert!(matches!(
            f.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            ServerEvent::Connected { role, .. } if role == monitor_role()
        ));
        init(&mut r, &mut w);
        let v = rpc(
            &mut r,
            &mut w,
            1,
            "tools/call",
            json!({"name": "echo", "arguments": {"text": "x"}}),
        );
        assert_eq!(v["result"]["content"][0]["text"], "monitor S7 Draft: x");
        // A leader-only tool is neither listed nor callable.
        let list = rpc(&mut r, &mut w, 2, "tools/list", json!({}));
        assert!(!list.to_string().contains("merge_task"));
        drop((r, w, f));

        // Replayed from outside the monitor's tree (its root is a process this test spawned).
        let f = start();
        let mut monitor = Command::new("sleep").arg("30").spawn().unwrap();
        let token = f.server.issue(monitor_role()).unwrap();
        assert!(f.server.bind_root(&token, monitor.id()));
        let (_, _, reply) = connect(f.server.socket_path(), &token.hex());
        monitor.kill().unwrap();
        monitor.wait().unwrap();
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }));
        assert_eq!(refused_reason(&f.events), Refusal::ForeignTree.to_string());
    }

    /// A leader token replayed from inside a monitor's tree is refused: the monitor binding
    /// counts as a worker tree.
    #[test]
    fn leader_token_from_inside_a_monitor_tree_is_refused() {
        let f = start();
        let leader = f.server.issue(Role::Leader).unwrap();
        let monitor = f.server.issue(monitor_role()).unwrap();
        assert!(f.server.bind_root(&leader, me()));
        assert!(f.server.bind_root(&monitor, me()));
        let (_, _, reply) = connect(f.server.socket_path(), &leader.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }));
        assert_eq!(refused_reason(&f.events), Refusal::WrongToken.to_string());
    }

    #[test]
    fn unbound_token_waits_for_its_binding() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        let path = f.server.socket_path().to_path_buf();
        let hex = token.hex();
        let client = thread::spawn(move || connect(&path, &hex).2);
        thread::sleep(Duration::from_millis(100));
        assert!(f.server.bind_root(&token, me()));
        assert_eq!(client.join().unwrap(), json!({ AUTH_KEY: "ok" }));
        assert!(!f.server.bind_root(&Token::generate().unwrap(), me()));
    }

    #[test]
    fn oversize_frame_closes_the_connection() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w, _) = connect(f.server.socket_path(), &token.hex());
        init(&mut r, &mut w);
        let big = vec![b'x'; mcp_proto::MAX_FRAME + 10];
        // The server may close before reading all of it.
        let _ = w.write_all(&big);
        let _ = w.write_all(b"\n");
        let v = next(&mut r).expect("error reply");
        assert_eq!(v["error"]["code"], mcp_proto::INVALID_REQUEST);
        assert!(next(&mut r).is_none());
    }

    #[test]
    fn slow_call_returns_a_time_out_within_the_limit() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w, _) = connect(f.server.socket_path(), &token.hex());
        init(&mut r, &mut w);
        let t0 = Instant::now();
        let v = rpc(&mut r, &mut w, 1, "tools/call", json!({"name": "slow"}));
        assert!(
            t0.elapsed() < Duration::from_millis(1500),
            "{:?}",
            t0.elapsed()
        );
        assert_eq!(v["result"]["isError"], true);
        assert!(
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("handle")
        );
        let h = ToolResult::handle("h-1", "running");
        assert_eq!(h.to_json()["structuredContent"]["handle"], "h-1");
    }

    /// /proc of this machine, except that this process's start time can be changed: what pid
    /// reuse looks like to the server.
    struct Reusable {
        reused: AtomicBool,
        reads_of_me: AtomicUsize,
    }

    impl ProcTable for Reusable {
        fn stat(&self, pid: u32) -> Option<peer::ProcStat> {
            let mut st = LiveProcs.stat(pid)?;
            if pid == me() {
                self.reads_of_me.fetch_add(1, Ordering::SeqCst);
                if self.reused.load(Ordering::SeqCst) {
                    st.start += 1;
                }
            }
            Some(st)
        }
    }

    /// A raw connection that sends nothing yet.
    fn raw(path: &Path) -> (BufReader<UnixStream>, UnixStream) {
        let s = UnixStream::connect(path).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let w = s.try_clone().unwrap();
        (BufReader::new(s), w)
    }

    #[test]
    fn worker_tree_client_replaying_the_leader_token_is_refused() {
        let f = start();
        // The leader tree is a separate process; this test process is the worker's tree.
        let mut leader_root = Command::new("sleep").arg("30").spawn().unwrap();
        let leader = f.server.issue(Role::Leader).unwrap();
        let worker = f
            .server
            .issue(Role::Worker {
                task_id: "P2-6".into(),
                worktree: PathBuf::from("/w"),
                agent: Agent::Developer,
            })
            .unwrap();
        assert!(f.server.bind_root(&leader, leader_root.id()));
        assert!(f.server.bind_root(&worker, me()));
        let (_, _, replayed) = connect(f.server.socket_path(), &leader.hex());
        let reason = refused_reason(&f.events);
        let (_, _, own) = connect(f.server.socket_path(), &worker.hex());
        leader_root.kill().unwrap();
        leader_root.wait().unwrap();
        assert_eq!(replayed, json!({ AUTH_KEY: "refused" }));
        assert_eq!(reason, Refusal::WrongToken.to_string());
        assert_eq!(own, json!({ AUTH_KEY: "ok" }));
    }

    #[test]
    fn pid_reuse_between_connect_and_token_is_refused() {
        let procs = Arc::new(Reusable {
            reused: AtomicBool::new(false),
            reads_of_me: AtomicUsize::new(0),
        });
        let f = start_with(AUTH_TIMEOUT, procs.clone());
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let before = procs.reads_of_me.load(Ordering::SeqCst);
        let (mut r, mut w) = raw(f.server.socket_path());
        // Wait until the server pinned the peer at accept, then "reuse" the pid.
        let t0 = Instant::now();
        while procs.reads_of_me.load(Ordering::SeqCst) == before {
            assert!(t0.elapsed() < Duration::from_secs(5), "never pinned");
            thread::sleep(Duration::from_millis(5));
        }
        procs.reused.store(true, Ordering::SeqCst);
        mcp_proto::write_frame(&mut w, &json!({ AUTH_KEY: token.hex() })).unwrap();
        assert_eq!(next(&mut r), Some(json!({ AUTH_KEY: "refused" })));
        assert_eq!(refused_reason(&f.events), Refusal::Reused.to_string());
    }

    #[test]
    fn auth_has_one_deadline_not_reset_by_each_byte() {
        let f = start_with(Duration::from_millis(500), Arc::new(LiveProcs));
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w) = raw(f.server.socket_path());
        let line = format!("{{\"{AUTH_KEY}\":\"{}\"}}", token.hex());
        let t0 = Instant::now();
        for b in line.bytes() {
            if w.write_all(&[b]).is_err() || t0.elapsed() > Duration::from_secs(3) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(refused_reason(&f.events), AUTH_LATE);
        assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
        assert_eq!(next(&mut r), Some(json!({ AUTH_KEY: "refused" })));
    }

    #[test]
    fn auth_line_is_capped() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w) = raw(f.server.socket_path());
        let _ = w.write_all(&vec![b'a'; AUTH_MAX + 1]);
        assert_eq!(refused_reason(&f.events), AUTH_LONG);
        assert_eq!(next(&mut r), Some(json!({ AUTH_KEY: "refused" })));
    }

    #[test]
    fn one_tree_holds_at_most_its_share_of_connections() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        // Idle connections that never send a token hold this tree's slots...
        let idle: Vec<_> = (0..MAX_PER_TREE)
            .map(|_| raw(f.server.socket_path()))
            .collect();
        let t0 = Instant::now();
        while lock(&f.server.shared.live)
            .iter()
            .filter(|l| l.tree.is_some())
            .count()
            < MAX_PER_TREE
        {
            assert!(t0.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(5));
        }
        // ...so one more from the same tree is refused at once, token or not.
        let (_, _, reply) = connect(f.server.socket_path(), &token.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }));
        assert_eq!(refused_reason(&f.events), LIMIT);
        drop(idle);
    }

    /// The test process as a child of fake root `parent` (FA or FB); everything else live.
    struct Reparent(Mutex<u32>);
    const FA: u32 = 4_194_301;
    const FB: u32 = 4_194_302;

    impl ProcTable for Reparent {
        fn stat(&self, pid: u32) -> Option<peer::ProcStat> {
            match pid {
                FA | FB => Some(peer::ProcStat { ppid: 1, start: 7 }),
                p if p == me() => LiveProcs.stat(p).map(|s| peer::ProcStat {
                    ppid: *self.0.lock().unwrap(),
                    ..s
                }),
                p => LiveProcs.stat(p),
            }
        }
    }

    #[test]
    fn every_leader_has_a_connection_budget_of_its_own() {
        // review_P2-final L3: leader A holding all its slots does not refuse leader B.
        let procs = Arc::new(Reparent(Mutex::new(FA)));
        let f = start_with(AUTH_TIMEOUT, procs.clone());
        let a = f.server.issue(Role::Leader).unwrap();
        let b = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&a, FA));
        assert!(f.server.bind_root(&b, FB));
        let idle: Vec<_> = (0..MAX_PER_TREE)
            .map(|_| raw(f.server.socket_path()))
            .collect();
        let t0 = Instant::now();
        while lock(&f.server.shared.live)
            .iter()
            .filter(|l| l.tree.is_some())
            .count()
            < MAX_PER_TREE
        {
            assert!(t0.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(5));
        }
        let (_, _, reply) = connect(f.server.socket_path(), &a.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "refused" }), "A is full");
        assert_eq!(refused_reason(&f.events), LIMIT);
        // The same process now inside B's tree only: B's budget is untouched.
        *procs.0.lock().unwrap() = FB;
        let (_, _, reply) = connect(f.server.socket_path(), &b.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "ok" }));
        drop(idle);
        assert_eq!(tree_slot(&Tree::Leader(vec![9, 4])), 4);
        assert_eq!(tree_slot(&Tree::Worker(3)), 3);
    }

    #[test]
    fn every_removed_leader_grant_is_reported_once_whatever_the_test_says_later() {
        // Re-check N1: the predicate is asked once per grant. One that answers "no" first and
        // "yes" later (a leader dying in between) neither loses its grant unreported nor is
        // reported without losing it.
        let tmp = tempfile::tempdir().unwrap();
        let ended = Arc::new(Mutex::new(Vec::<String>::new()));
        let mut cfg = ServerConfig::new(tmp.path().join("run"), registry());
        let seen = ended.clone();
        cfg.on_end = Some(Arc::new(move |k: &str| {
            seen.lock().unwrap().push(k.to_owned())
        }));
        let server = McpServer::start(cfg).unwrap();
        let a = server.issue(Role::Leader).unwrap();
        let b = server.issue(Role::Leader).unwrap();
        let asked = AtomicUsize::new(0);
        // First answer per grant flips: no for the first grant asked, yes for the second; any
        // later question about the same grant gets the opposite answer.
        let n = server.end_where(|_| asked.fetch_add(1, Ordering::SeqCst) % 2 == 1);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "one question per grant");
        assert_eq!(n, 1);
        let left = lock(&server.shared.grants).len();
        assert_eq!(left, 1);
        // Grants are keyed 0 (a) and 1 (b) in issue order; the reported one is the removed one.
        let (a_kept, b_kept) = (server.bind_root(&a, me()), server.bind_root(&b, me()));
        assert!(a_kept ^ b_kept);
        let gone = if a_kept { 1 } else { 0 };
        assert_eq!(*ended.lock().unwrap(), [leader_key(gone)]);
    }

    #[test]
    fn an_ended_leader_session_is_reported_on_revoke_and_when_its_process_dies() {
        // review_P2-final M1: the tools drop that leader's question through `on_end`.
        let tmp = tempfile::tempdir().unwrap();
        let ended = Arc::new(Mutex::new(Vec::<String>::new()));
        let mut cfg = ServerConfig::new(tmp.path().join("run"), registry());
        let seen = ended.clone();
        cfg.on_end = Some(Arc::new(move |k: &str| {
            seen.lock().unwrap().push(k.to_owned())
        }));
        let server = McpServer::start(cfg).unwrap();
        let key_of = |t: &Token| {
            lock(&server.shared.grants)
                .iter()
                .find(|g| g.token.same(t))
                .map(|g| g.key)
                .unwrap()
        };
        let live = server.issue(Role::Leader).unwrap();
        assert!(server.bind_root(&live, me()));
        let worker = server
            .issue(Role::Worker {
                task_id: "T1".into(),
                worktree: tmp.path().into(),
                agent: Agent::Developer,
            })
            .unwrap();
        let gone = server.issue(Role::Leader).unwrap();
        let (k_live, k_gone) = (key_of(&live), key_of(&gone));
        server.revoke(&worker);
        assert!(
            ended.lock().unwrap().is_empty(),
            "workers end through their supervisor"
        );
        // An unbound grant and a live leader are not reaped.
        assert_eq!(server.reap_dead_leaders(), 0);
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        assert!(server.bind_root(&gone, child.id()));
        assert_eq!(server.reap_dead_leaders(), 0);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(server.reap_dead_leaders(), 1);
        assert_eq!(*ended.lock().unwrap(), [leader_key(k_gone)]);
        assert!(!server.bind_root(&gone, me()), "its token is gone");
        server.revoke(&live);
        assert_eq!(
            *ended.lock().unwrap(),
            [leader_key(k_gone), leader_key(k_live)]
        );
        assert_ne!(k_gone, k_live);
    }

    #[test]
    fn foreign_connections_are_refused_at_once_without_reading_a_token() {
        let f = start();
        let mut leader_root = Command::new("sleep").arg("30").spawn().unwrap();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, leader_root.id()));
        let t0 = Instant::now();
        for _ in 0..(MAX_CONNECTIONS + 8) {
            let (mut r, _w) = raw(f.server.socket_path());
            assert_eq!(next(&mut r), Some(json!({ AUTH_KEY: "refused" })));
        }
        leader_root.kill().unwrap();
        leader_root.wait().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert_eq!(refused_reason(&f.events), Refusal::ForeignTree.to_string());
    }

    #[test]
    fn revoke_closes_open_connections_now() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w, reply) = connect(f.server.socket_path(), &token.hex());
        assert_eq!(reply, json!({ AUTH_KEY: "ok" }));
        init(&mut r, &mut w);
        let t0 = Instant::now();
        f.server.revoke(&token);
        assert!(next(&mut r).is_none());
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn drop_closes_connections_still_authenticating() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, _w) = raw(f.server.socket_path());
        let t0 = Instant::now();
        while lock(&f.server.shared.live).is_empty() {
            assert!(t0.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(5));
        }
        drop(f.server);
        assert!(next(&mut r).is_none());
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_hanging_tool_gets_no_new_threads_past_its_cap() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&token, me()));
        let (mut r, mut w, _) = connect(f.server.socket_path(), &token.hex());
        init(&mut r, &mut w);
        // Each call times out after 300 ms while its thread sleeps on for 2 s.
        for id in 0..MAX_OVERDUE_PER_TOOL as i64 {
            let v = rpc(&mut r, &mut w, id, "tools/call", json!({"name": "slow"}));
            let text = v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string();
            assert!(text.contains("did not finish"), "{text}");
        }
        let v = rpc(&mut r, &mut w, 9, "tools/call", json!({"name": "slow"}));
        assert_eq!(v["result"]["isError"], true);
        let text = v["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("still running"), "{text}");
        // Other tools are not held back.
        let v = rpc(
            &mut r,
            &mut w,
            10,
            "tools/call",
            json!({"name": "echo", "arguments": {"text": "x"}}),
        );
        assert_eq!(v["result"]["isError"], false);
        // Another session is not held back by this session's timed-out threads.
        let other = f.server.issue(Role::Leader).unwrap();
        assert!(f.server.bind_root(&other, me()));
        let (mut r2, mut w2, _) = connect(f.server.socket_path(), &other.hex());
        init(&mut r2, &mut w2);
        let v = rpc(&mut r2, &mut w2, 1, "tools/call", json!({"name": "slow"}));
        let text = v["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("did not finish"), "{text}");
    }

    #[test]
    fn three_sessions_calling_one_tool_at_once_are_all_served() {
        let f = start();
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let clients: Vec<_> = (0..3)
            .map(|_| {
                let token = f.server.issue(Role::Leader).unwrap();
                assert!(f.server.bind_root(&token, me()));
                let (mut r, mut w, reply) = connect(f.server.socket_path(), &token.hex());
                assert_eq!(reply, json!({ AUTH_KEY: "ok" }));
                init(&mut r, &mut w);
                let b = barrier.clone();
                thread::spawn(move || {
                    b.wait();
                    rpc(&mut r, &mut w, 1, "tools/call", json!({"name": "hold"}))
                })
            })
            .collect();
        for c in clients {
            let v = c.join().unwrap();
            assert_eq!(v["result"]["isError"], false, "{v}");
            assert_eq!(v["result"]["content"][0]["text"], "held");
        }
    }

    #[test]
    fn registry_refuses_duplicate_names() {
        let mut r = Registry::default();
        r.register(Echo).unwrap();
        assert!(r.register(Echo).is_err());
    }

    // ---- bridge relay with a real child process ----------------------------------------------

    /// The child half: the re-executed test binary runs the bridge on its own stdio.
    #[test]
    #[ignore = "child process of the bridge relay tests"]
    fn bridge_child() {
        let Some(sock) = std::env::var_os(CHILD_ENV) else {
            return;
        };
        std::process::exit(bridge_main(Path::new(&sock)));
    }

    /// Kills our own bridge child after 20 s unless `done` was set first, so a relay that stops
    /// answering fails the test instead of hanging it on the child's stdout.
    fn watchdog(child: &Child) -> Arc<AtomicBool> {
        let done = Arc::new(AtomicBool::new(false));
        let (d, pid) = (done.clone(), child.id());
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(20));
            if !d.load(Ordering::SeqCst)
                && let Some(pid) = rustix::process::Pid::from_raw(pid as i32)
            {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        });
        done
    }

    fn spawn_bridge(socket: &Path, token: &str) -> Child {
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "orch::mcp::tests::bridge_child",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD_ENV, socket)
            .env(TOKEN_ENV, token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// The next JSON message of the child's stdout. libtest prints its own text around the
    /// test, and the first message follows `test <name> ... ` on the same line.
    fn json_line(out: &mut impl BufRead) -> Option<Value> {
        let mut line = String::new();
        loop {
            line.clear();
            if out.read_line(&mut line).ok()? == 0 {
                return None;
            }
            if let Some(at) = line.find('{') {
                return serde_json::from_str(&line[at..]).ok();
            }
        }
    }

    /// Waits up to 10 s for the child to exit; kills it (our own pid) otherwise.
    fn exit_code(child: &mut Child) -> Option<i32> {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(10) {
            if let Some(st) = child.try_wait().unwrap() {
                return st.code();
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
        None
    }

    fn send(stdin: &mut impl Write, id: i64, method: &str, params: Value) {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        mcp_proto::write_frame(stdin, &msg).unwrap();
    }

    #[test]
    fn bridge_relays_stdio_both_ways_and_exits_when_stdin_closes() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        let mut child = spawn_bridge(f.server.socket_path(), &token.hex());
        let done = watchdog(&child);
        // The bridge's own process is the leader tree here, bound after spawn as in production.
        assert!(f.server.bind_root(&token, child.id()));
        let mut stdin = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        send(
            &mut stdin,
            1,
            "initialize",
            json!({"protocolVersion": "2025-06-18"}),
        );
        let v = json_line(&mut out).expect("initialize reply");
        assert_eq!(v["result"]["serverInfo"]["name"], mcp_proto::SERVER_NAME);
        send(
            &mut stdin,
            2,
            "tools/call",
            json!({"name": "echo", "arguments": {"text": "relayed"}}),
        );
        let v = json_line(&mut out).expect("call reply");
        assert_eq!(
            (v["id"].clone(), v["result"]["content"][0]["text"].clone()),
            (json!(2), json!("leader: relayed"))
        );
        drop(stdin);
        done.store(true, Ordering::SeqCst);
        assert_eq!(exit_code(&mut child), Some(0));
    }

    #[test]
    fn bridge_exits_when_the_server_closes() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        let mut child = spawn_bridge(f.server.socket_path(), &token.hex());
        let done = watchdog(&child);
        assert!(f.server.bind_root(&token, child.id()));
        let mut stdin = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        send(&mut stdin, 1, "ping", json!({}));
        assert_eq!(json_line(&mut out).expect("pong")["result"], json!({}));
        drop(f.server);
        done.store(true, Ordering::SeqCst);
        assert_eq!(exit_code(&mut child), Some(0));
    }

    #[test]
    fn bridge_with_a_foreign_or_missing_token_exits_refused() {
        let f = start();
        let token = f.server.issue(Role::Leader).unwrap();
        // Bound to a sibling of the bridge: the bridge is outside that tree.
        let mut sibling = Command::new("sleep").arg("30").spawn().unwrap();
        assert!(f.server.bind_root(&token, sibling.id()));
        let mut child = spawn_bridge(f.server.socket_path(), &token.hex());
        let code = exit_code(&mut child);
        sibling.kill().unwrap();
        sibling.wait().unwrap();
        assert_eq!(code, Some(3));
        let mut child = spawn_bridge(f.server.socket_path(), "not-a-token");
        assert_eq!(exit_code(&mut child), Some(2));
    }
}
