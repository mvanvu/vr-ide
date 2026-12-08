//! Orchestrator runtime of one vr-ide process (plan "App wiring", "Process supervision",
//! AC-O11, AC-O12, SEC-O8, SEC-O13).
//!
//! The app holds a [`Runtime`] and the event loop calls [`tick`] once per background pass. When
//! the window's first root is a local folder with a team state folder (`.ai-dev-team/`), the runtime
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::accounts::{self, Outcome, TeamAccounts};
use super::heavy::{Heavy, HeavyConfig};
use super::mcp::{self, McpServer, Registry, ServerConfig, ServerEvent};
use super::store::{self, Access, BoardStore, OrchestratorLock};
use super::tools::{self, AgentEvent, AgentEventKind, AskEvent, AskTarget, ToolConfig, ToolEnv};
use super::watchdog::Watchdog;
use super::worker::{self, Sessions, WorkerEnv};

/// SIGTERM → SIGKILL for children still running when the runtime stops; short, because the
/// app waits for it on exit.
pub const EXIT_GRACE: Duration = Duration::from_secs(2);
/// How often a window without a running orchestrator looks for `.ai-dev-team/` again.
pub const PROBE_EVERY: Duration = Duration::from_secs(5);
/// How often the boards are re-read and new boards opened (and reconciled).
pub const BOARDS_EVERY: Duration = Duration::from_secs(2);
/// Heavy run logs kept in the log directory.
pub const KEEP_LOGS: usize = 50;
/// How often the account switch looks whether a wait for a reset has ended.
pub const ACCOUNTS_TICK: Duration = Duration::from_millis(500);
/// How often the heavy logs are pruned to [`KEEP_LOGS`] while the runtime runs (also at start).
pub const PRUNE_EVERY: Duration = Duration::from_secs(300);
/// Worker run files (`worker-<session>.*.json`) older than this are leftovers of a crashed or
/// killed vr-ide: no worker outlives its wall limit ([`worker::DEFAULT_WALL`]).
pub const STALE_RUN_FILE: Duration = Duration::from_secs(worker::DEFAULT_WALL.as_secs() + 3600);
/// How long the runtime's drop waits for the worker supervisors to remove their run files
/// after the children were stopped.
const REAP_WAIT: Duration = Duration::from_secs(1);

mod monitor;
#[cfg(test)]
mod monitor_tests;
pub use monitor::{MON_TICK, MonitorSetup, mon6_identifiers};

/// Where the runtime keeps its sockets, logs and the workers' plugin copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// The MCP run directory ([`mcp::run_dir`]).
    pub run_dir: PathBuf,
    /// Heavy run logs.
    pub log_dir: PathBuf,
    /// vr-ide's state folder ([`WorkerEnv::state_dir`]); the ai-dev-team snapshots live
    /// under it (`ai::plugin_src`).
    pub state_dir: PathBuf,
}

impl Paths {
    /// The paths of this vr-ide: `$XDG_RUNTIME_DIR/vr-ide` (else `<state>/team/run`),
    /// `<state>/team/logs` and `<state>`.
    pub fn for_state(state: &Path) -> Paths {
        Paths {
            run_dir: mcp::run_dir(std::env::var_os("XDG_RUNTIME_DIR").as_deref(), state),
            log_dir: state.join("team").join("logs"),
            state_dir: state.to_path_buf(),
        }
    }
}

/// The tools the server offers: every leader and worker tool of `orch/tools.rs` (board,
/// scheduler, heavy runs, questions, lifecycle, verdicts and merge, agents, report_done), all
/// on one [`ToolEnv`]. Which session sees which is the tools' own role check (SEC-O5).
fn registry(env: &Arc<ToolEnv>) -> Result<Registry, String> {
    let mut reg = Registry::default();
    tools::register(&mut reg, env)?;
    Ok(reg)
}

/// The workers' side of the server, held weakly: the server owns the tools, the tools own the
/// worker environment, so a strong reference here would keep the server alive after the
/// runtime let it go. Once it is gone, no token is issued and a revoke has nothing to do.
struct ServerSessions {
    socket: PathBuf,
    server: Weak<McpServer>,
}

impl Sessions for ServerSessions {
    fn socket_path(&self) -> PathBuf {
        self.socket.clone()
    }
    fn issue(&self, role: mcp::Role) -> io::Result<mcp::Token> {
        match self.server.upgrade() {
            Some(s) => Sessions::issue(&*s, role),
            None => Err(io::Error::other("the team server stopped")),
        }
    }
    fn bind_root(&self, token: &mcp::Token, pid: u32) -> bool {
        self.server
            .upgrade()
            .is_some_and(|s| Sessions::bind_root(&*s, token, pid))
    }
    fn revoke(&self, token: &mcp::Token) {
        if let Some(s) = self.server.upgrade() {
            Sessions::revoke(&*s, token);
        }
    }
}

/// How this orchestrator spawns workers; None (with the reason) when claude or vr-ide's own
/// executable cannot be found, and spawn_agent then refuses.
fn worker_env(
    repo: &Path,
    paths: &Paths,
    server: &Arc<McpServer>,
    dog: &Arc<Watchdog>,
) -> Result<WorkerEnv, String> {
    let claude = worker::resolve_claude(std::env::var_os("PATH").as_deref())
        .ok_or("claude was not found on PATH")?;
    let vr_ide = std::env::current_exe().map_err(|e| format!("vr-ide's executable: {e}"))?;
    Ok(WorkerEnv {
        repo: fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf()),
        claude,
        vr_ide,
        state_dir: paths.state_dir.clone(),
        run: Default::default(),
        run_dir: paths.run_dir.clone(),
        // Filtered by `worker::child_env` at every spawn; an inherited account variable never
        // reaches a worker started without that account (SEC-38, as ai/mod.rs does for
        // sessions; `accounts::worker_env_on` checks again).
        base_env: {
            let stray = crate::ai::history::stray_vars(&paths.state_dir, std::env::vars_os());
            std::env::vars_os()
                .filter(|(k, _)| !stray.contains(k))
                .collect()
        },
        sessions: Arc::new(ServerSessions {
            socket: server.socket_path().to_path_buf(),
            server: Arc::downgrade(server),
        }),
        dog: Arc::clone(dog),
        limits: worker::Limits::default(),
        live: Arc::default(),
    })
}

/// An open `ask_user` question as the UI shows it: its id, who asks (`leader` for every leader
/// run, [`tools::asker_label`]; the answer still goes only to the run that asked) and the
/// question (plain text from the tools, cut there; filtered by `ui::safe_text` when drawn).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAsk {
    pub id: String,
    pub from: String,
    pub question: String,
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
    /// Unique per started runtime: [`tick`] tells a stopped or replaced runtime by it (M3).
    serial: u64,
    /// When the heavy logs were last pruned.
    pruned_at: Instant,
    /// Dropped last (field order): the lock outlives the server and the children.
    server: Option<Arc<McpServer>>,
    events: Option<Receiver<ServerEvent>>,
    /// The state every tool of the server shares (None for a viewer).
    tools: Option<Arc<ToolEnv>>,
    /// The account switch (P2-14b): its own thread consumes the worker events.
    accounts: Option<AccountsLoop>,
    /// The questions the sessions ask (`ask_user` / `ask_leader`), drained on the UI tick.
    ask_events: Option<Receiver<AskEvent>>,
    /// The oldest open `ask_user` question, as the UI shows it (AC-O8, SEC-O12).
    ask: Option<PendingAsk>,
    /// Watchdog passes that marked a child stalled (a stall changes an Agent view).
    stalls: u64,
    /// What the last Agent views were built from ([`Orchestrator::agent_views_changed`]).
    views_stamp: Option<(tools::AgentStamp, u64)>,
    heavy: Option<Heavy>,
    dog: Arc<Watchdog>,
    boards: Vec<BoardStore>,
    notices: Vec<String>,
    stalled: Vec<u32>,
    connections: usize,
    boards_at: Instant,
    /// Board file stamps at the last reload, by feature.
    seen: std::collections::HashMap<String, (FileStamp, FileStamp)>,
    /// Markdown boards with no JSON the last automatic import left alone, by their stamp then.
    md_tried: std::collections::HashMap<String, FileStamp>,
    /// Boards whose automatic import refusal was already told.
    md_told: std::collections::HashSet<String>,
    /// Test hook: runs right after a successful reload, before the stamp is recorded.
    #[cfg(test)]
    after_reload: Option<Box<dyn FnMut()>>,
    lock: Option<Arc<OrchestratorLock>>,
    /// The monitor thread (P3 M6b); only an orchestrator with tools has one.
    monitor: Option<monitor::MonitorLoop>,
    /// The worker environment the tools got, for the monitor's stages.
    workers: Option<WorkerEnv>,
}

impl std::fmt::Debug for Orchestrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Orchestrator")
            .field("repo", &self.repo)
            .field("role", &self.role())
            .field(
                "server",
                &self.server.as_deref().map(McpServer::socket_path),
            )
            .field("boards", &self.boards.len())
            .finish_non_exhaustive()
    }
}

impl Orchestrator {
    /// Starts the runtime for `repo` (a local folder holding `.ai-dev-team/`). Fails only when the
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
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let dog = Watchdog::new();
        let mut o = Orchestrator {
            repo: repo.to_path_buf(),
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            pruned_at: now,
            server: None,
            events: None,
            tools: None,
            accounts: None,
            ask_events: None,
            ask: None,
            stalls: 0,
            views_stamp: None,
            heavy: None,
            dog: Arc::clone(&dog),
            boards: Vec::new(),
            notices: Vec::new(),
            stalled: Vec::new(),
            connections: 0,
            boards_at: now,
            seen: Default::default(),
            md_tried: Default::default(),
            md_told: Default::default(),
            #[cfg(test)]
            after_reload: None,
            lock,
            monitor: None,
            workers: None,
        };
        if o.lock.is_none() {
            o.open_boards();
            return o;
        }
        // Reconcile before anything can start a new run (AC-O12).
        o.open_boards();
        let heavy = Heavy::new(
            HeavyConfig::from_env(repo),
            paths.log_dir.clone(),
            Arc::clone(&dog),
        );
        heavy.prune_logs(KEEP_LOGS);
        o.heavy = Some(heavy.clone());
        let Some(lock) = o.lock.clone() else {
            return o;
        };
        let env = ToolEnv::new(
            ToolConfig::new(repo, store::MAIN_FEATURE),
            Access::Owner(lock),
            heavy,
        );
        let reg = match registry(&env) {
            Ok(r) => r,
            Err(e) => {
                o.notices.push(format!(
                    "team tools are off: the tools did not register ({e})"
                ));
                return o;
            }
        };
        let (tx, rx) = mpsc::channel();
        let mut cfg = ServerConfig::new(paths.run_dir.clone(), reg);
        cfg.events = Some(tx);
        // A leader run that ends takes its open question with it (SEC-O12, review_P2-final M1).
        let weak = Arc::downgrade(&env);
        cfg.on_end = Some(Arc::new(move |key: &str| {
            if let Some(env) = weak.upgrade() {
                env.asks().drop_session(key);
                env.drop_pin(key);
            }
        }));
        let server = match McpServer::start(cfg) {
            Ok(s) => Arc::new(s),
            Err(e) => {
                o.notices.push(format!(
                    "team tools are off: the control socket did not start ({e})"
                ));
                return o;
            }
        };
        // Leftovers of earlier runs that crashed or were killed (review_P2-final L2).
        sweep_run_dir(
            &paths.run_dir,
            std::process::id(),
            std::time::SystemTime::now(),
        );
        let (atx, arx) = mpsc::channel();
        env.set_agent_events(atx);
        // ask_user reaches the Board tab's ask notice through the UI tick (AC-O8).
        let (qtx, qrx) = mpsc::channel();
        env.asks().set_events(qtx);
        o.ask_events = Some(qrx);
        match worker_env(repo, paths, &server, &dog) {
            Ok(w) => {
                o.workers = Some(w.clone());
                env.set_workers(w);
            }
            // spawn_agent refuses; every other tool works.
            Err(why) => tracing::warn!(%why, "team workers are off"),
        }
        // The team starts on claude's own config; a limit moves it to the named accounts.
        let cfg = accounts::Config {
            state: paths.state_dir.clone(),
            shared_history: shared_history(&paths.state_dir),
        };
        match TeamAccounts::new(cfg, None) {
            Ok(a) => o.accounts = Some(AccountsLoop::start(&env, arx, a)),
            Err(e) => o
                .notices
                .push(format!("AI team: no account switch for workers ({e})")),
        }
        o.server = Some(server);
        o.events = Some(rx);
        o.tools = Some(env);
        o
    }

    /// The native leader of `token` was bound (P4-2a): the workers it starts use `run`'s
    /// pinned snapshot; another leader's workers keep their own run. False when the token is
    /// unknown (revoked) or the tools are off.
    pub fn pin_run(&self, token: &super::mcp::Token, run: worker::PinnedRun) -> bool {
        self.pin_run_with_overrides(token, run, None)
    }

    /// [`Orchestrator::pin_run`] with the (number, proposal hash) of the overrides in the
    /// leader's system prompt ([`super::mon_override::ForLeader::kept`]), its monitor_status
    /// baseline.
    pub fn pin_run_with_overrides(
        &self,
        token: &super::mcp::Token,
        run: worker::PinnedRun,
        prompt_overrides: Option<super::tools::OverrideKeys>,
    ) -> bool {
        let (Some(t), Some(s)) = (&self.tools, &self.server) else {
            return false;
        };
        let Some(key) = s.key_of(token) else {
            return false;
        };
        t.pin_run_with_overrides(key, run, prompt_overrides);
        true
    }

    /// The monitor view of the leader of `token` starts without a pinned run, `prompt_overrides`
    /// being its baseline ([`Orchestrator::pin_run_with_overrides`]). False when the token is
    /// unknown (revoked) or the tools are off.
    pub fn start_leader_view(
        &self,
        token: &super::mcp::Token,
        prompt_overrides: Option<super::tools::OverrideKeys>,
    ) -> bool {
        let (Some(t), Some(s)) = (&self.tools, &self.server) else {
            return false;
        };
        let Some(key) = s.key_of(token) else {
            return false;
        };
        t.start_leader_view(key, prompt_overrides);
        true
    }

    /// The override baseline of the monitor view of the leader of `token` (tests only).
    #[cfg(test)]
    pub(crate) fn override_baseline(
        &self,
        token: &super::mcp::Token,
    ) -> Option<super::tools::OverrideKeys> {
        let key = self.server.as_ref()?.key_of(token)?;
        self.tools.as_ref()?.override_baseline(key)
    }

    /// The pinned run of the leader of `token`, while its session lasts.
    pub fn pinned_run(&self, token: &super::mcp::Token) -> Option<worker::PinnedRun> {
        let key = self.server.as_ref()?.key_of(token)?;
        self.tools.as_ref()?.pinned_run(key)
    }

    /// Puts the team on `cfg` and `current` (tests only: a state dir of their own, a named
    /// account; replacing the accounts drops their holds while runs may still be live).
    #[cfg(test)]
    pub fn set_team_accounts(
        &mut self,
        cfg: accounts::Config,
        current: Option<String>,
    ) -> Result<(), String> {
        let (Some(env), Some(l)) = (&self.tools, &self.accounts) else {
            return Err("no team tools".into());
        };
        let mut a = TeamAccounts::new(cfg, current)?;
        a.share_pause_flag(Arc::clone(&l.flag));
        *accounts_lock(&l.accounts) = a;
        env.set_accounts(Arc::clone(&l.accounts));
        Ok(())
    }

    /// The team's accounts (P2-14b); None for a viewer or when the server did not start.
    pub fn team_accounts(&self) -> Option<&Arc<Mutex<TeamAccounts>>> {
        self.accounts.as_ref().map(|l| &l.accounts)
    }

    pub fn repo(&self) -> &Path {
        &self.repo
    }

    /// Unique per started runtime (see [`tick`]).
    pub fn serial(&self) -> u64 {
        self.serial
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
        self.server.as_deref()
    }

    /// The tools' shared state (agents, questions, notices); None for a viewer or when the
    /// server did not start.
    pub fn tools(&self) -> Option<&Arc<ToolEnv>> {
        self.tools.as_ref()
    }

    /// The Agent views (P2-13) when they may have changed since the last call, or `always`;
    /// None when nothing changed or there are no tools. Rebuilding clones every agent's feed,
    /// so the event loop asks only on a change (P2-0b).
    pub fn agent_views_changed(&mut self, always: bool) -> Option<Vec<tools::AgentView>> {
        let env = self.tools.as_ref()?;
        let stamp = (env.agent_stamp(), self.stalls);
        if !always && self.views_stamp.as_ref() == Some(&stamp) {
            return None;
        }
        let views = env.agent_views();
        self.views_stamp = Some(stamp);
        Some(views)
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

    /// The oldest open `ask_user` question (None for a viewer, or when none is open).
    pub fn pending_ask(&self) -> Option<&PendingAsk> {
        self.ask.as_ref()
    }

    /// Answers the user's question `id` (SEC-O12): the text is stored for the session that
    /// asked it and only that session's `ask_user` call collects it; it never becomes a tool
    /// call. False when the question is no longer open (answered, its session ended, viewer).
    pub fn answer_ask(&mut self, id: &str, text: &str) -> bool {
        let Some(env) = &self.tools else {
            return false;
        };
        let sent = env.asks().answer(id, AskTarget::User, text);
        self.refresh_ask();
        sent
    }

    /// Takes the open `ask_user` question from the tools' book: the oldest one, so one notice
    /// at a time. Also clears a question whose session ended (no event for that). True when it
    /// changed.
    fn refresh_ask(&mut self) -> bool {
        let next =
            self.tools.as_ref().and_then(|env| {
                env.asks().open_for(AskTarget::User).into_iter().next().map(
                    |(id, from, question)| PendingAsk {
                        id,
                        from: tools::asker_label(&from).to_owned(),
                        question,
                    },
                )
            });
        if next == self.ask {
            return false;
        }
        self.ask = next;
        true
    }

    /// "Team: Import Board" (AC-O1): imports every markdown board of `.ai-dev-team/workspace/`,
    /// rows in progress or not. A board already open is re-imported in place (its runtime
    /// fields kept by row ID, new revision); a new one is opened, kept open and reconciled
    /// (rows running with no live pid become paused). `None` for a viewer: only the lock
    /// holder writes boards (AC-O12). Each entry: (feature, revision or why not).
    ///
    /// Runs on the UI thread and takes the workspace flock blocking (unlike the periodic
    /// `try_reload`): the command is user-initiated and rare, and every holder of that flock
    /// keeps it for one board commit only (read, write and rename of files capped at the
    /// store's MAX_FILE), never across git, a heavy command or an agent wait, so the wait is
    /// short; the same trade-off `open_boards` makes for a new board.
    pub fn import_boards(&mut self) -> Option<Vec<(String, Result<u64, store::StoreError>)>> {
        // place: local-only (SEC-O13): the runtime never runs for a remote window.
        let lock = self.lock.clone()?;
        let ws = self.repo.join(store::TEAM_DIR).join(store::WORKSPACE_DIR);
        let features = markdown_features(&ws);
        let mut out = Vec::new();
        for feature in features {
            let r = match self.boards.iter_mut().find(|b| b.feature() == feature) {
                Some(b) => {
                    let r = b.import_markdown();
                    self.notices.extend(b.take_notices());
                    r
                }
                None => {
                    match BoardStore::open(&self.repo, &feature, Access::Owner(Arc::clone(&lock))) {
                        Ok(mut b) => {
                            // The open's own refusal ("rows in progress; run Team: Import Board")
                            // is what this command answers; its other notices (a JSON set aside)
                            // still reach the user.
                            let refusal = store::StoreError::ImportRefused {
                                in_progress: Vec::new(),
                            }
                            .to_string();
                            let hint = refusal.rsplit("; ").next().unwrap_or(&refusal).to_owned();
                            self.notices.extend(
                                b.take_notices().into_iter().filter(|n| !n.ends_with(&hint)),
                            );
                            let r = b.import_markdown();
                            self.notices.extend(b.take_notices());
                            match r {
                                Ok(rev) => {
                                    // Like `open_boards`: once per lock, rows left `running`
                                    // with no live agent are paused (AC-O12); `in progress`
                                    // rows stay.
                                    match b.reconcile() {
                                        Ok(paused) if !paused.is_empty() => {
                                            self.notices.push(format!(
                                                "board {feature}: paused after a restart: {}",
                                                paused.join(", ")
                                            ))
                                        }
                                        Ok(_) => {}
                                        Err(e) => {
                                            self.notices.push(format!("board {feature}: {e}"))
                                        }
                                    }
                                    self.notices.extend(b.take_notices());
                                    let rev = b.revision().unwrap_or(rev);
                                    self.boards.push(b);
                                    Ok(rev)
                                }
                                Err(e) => Err(e),
                            }
                        }
                        Err(e) => Err(e),
                    }
                }
            };
            out.push((feature, r));
        }
        Some(out)
    }

    /// Messages for the user since the last call (reconciled rows, store notices, server).
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Pids the watchdog marked stalled since the last call (their groups were stopped).
    pub fn take_stalled(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.stalled)
    }

    /// Starts the monitor of this repo (P3 M6b) with the user's team settings: the work clone
    /// the start reconcile settles is theirs (`team.plugin_work`, never a project file). Only an
    /// orchestrator with tools and workers starts one (a viewer never: AC-O12, AC-M9); false
    /// otherwise or when one runs.
    pub fn start_monitor(
        &mut self,
        team: &vr_config::TeamSettings,
        lang: crate::i18n::Lang,
    ) -> bool {
        let Some(workers) = self.workers.clone() else {
            return false;
        };
        let state = workers.state_dir.clone();
        let work = super::mon_apply::WorkConfig::new(&state, team);
        self.start_monitor_with(MonitorSetup {
            workers,
            pr: Some(super::mon_pr::PrConfig::new(work.clone())),
            work: Some(work),
            state,
            lang,
            tick: MON_TICK,
            clock: Box::new(super::mon_run::SystemClock),
        })
    }

    /// [`Orchestrator::start_monitor`] with every input given (tests: a fake claude, a fake
    /// clock, a local work clone).
    pub(crate) fn start_monitor_with(&mut self, setup: MonitorSetup) -> bool {
        // place: local-only (SEC-O13, AC-M14): the runtime never runs for a remote window.
        let (Some(lock), Some(env)) = (&self.lock, &self.tools) else {
            return false;
        };
        if self.monitor.is_some() {
            return false;
        }
        match monitor::MonitorLoop::start(&self.repo, lock, env, setup) {
            Ok(m) => {
                self.monitor = Some(m);
                true
            }
            Err(e) => {
                self.notices.push(e);
                false
            }
        }
    }

    /// The runtime's one Owner monitor store handle (P3 M6b), once the start reconcile settled
    /// interrupted landings: the approve path takes it from here, so nothing approves before.
    /// None for a viewer, without a monitor, and during the reconcile.
    pub fn monitor_store(&self) -> Option<Arc<Mutex<super::mon_store::MonitorStore>>> {
        self.monitor.as_ref()?.store()
    }

    /// MON-6 identifiers of this repo's run as the monitor's scan uses them (the repo folder
    /// name and the Files paths of the leader view's board), so the approve-time check of the
    /// Monitor view judges a proposal against the same set the scan did.
    pub fn monitor_identifiers(&self) -> Vec<String> {
        match &self.monitor {
            Some(m) => m.identifiers(&self.repo),
            None => mon6_identifiers(&self.repo, None),
        }
    }

    /// The team run the monitor commits proposals for now (the PR lane's key, D-WS2-8): the
    /// watched leader's session, else the monitor's start. None without a monitor.
    pub fn monitor_run_key(&self) -> Option<String> {
        self.monitor.as_ref().map(monitor::MonitorLoop::run_key)
    }

    /// A monitor stage runs now.
    pub fn monitor_running(&self) -> bool {
        self.monitor
            .as_ref()
            .is_some_and(monitor::MonitorLoop::running)
    }

    /// This repo's team leader tab: its claude session id (the transcript the monitor reads)
    /// and its team run id (the run the monitor's pull request belongs to).
    pub fn set_monitor_leader(&self, session: Option<String>, run: Option<String>) {
        if let Some(m) = &self.monitor {
            m.set_leader(session, run);
        }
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
        if self.lock.is_some() {
            self.import_new_markdown(&ws);
        }
    }

    /// AC-O1 (QC D1): a markdown board with no JSON yet is imported by the orchestrator when no
    /// row is in progress (the store's own rule), so the Board tab and the tools see it without
    /// a command. With a row in progress it is left to `Team: Import Board`, said once per
    /// board; it is tried again only when its markdown changes (a prose leader may edit it often).
    fn import_new_markdown(&mut self, ws: &Path) {
        let Some(lock) = self.lock.clone() else {
            return;
        };
        for feature in markdown_features(ws) {
            if self.boards.iter().any(|b| b.feature() == feature) {
                continue;
            }
            let Ok((json, md)) = store::board_names(&feature) else {
                continue;
            };
            if ws.join(&json).exists() {
                continue;
            }
            let stamp = file_stamp(&ws.join(&md));
            if self.md_tried.get(&feature) == Some(&stamp) {
                continue;
            }
            self.md_tried.insert(feature.clone(), stamp);
            let mut board =
                match BoardStore::open(&self.repo, &feature, Access::Owner(Arc::clone(&lock))) {
                    Ok(b) => b,
                    Err(e) => {
                        self.notices.push(format!("board {feature}: {e}"));
                        continue;
                    }
                };
            let notes = board.take_notices();
            if board.board().is_none() {
                // Not imported (rows in progress, or unparseable): one notice per board.
                if self.md_told.insert(feature.clone()) {
                    self.notices.extend(notes);
                }
                continue;
            }
            self.notices.extend(notes);
            self.notices
                .push(format!("board {feature}: imported from {md}"));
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
        if let Some(t) = &self.tools {
            let n = t.take_notices();
            changed |= !n.is_empty();
            self.notices.extend(n);
        }
        // Questions: the events say one was asked; the book says which are still open (a
        // question also goes when its session ends, with no event).
        if let Some(rx) = &self.ask_events {
            while let Ok(ev) = rx.try_recv() {
                // The monitor counts questions (AC-M2): one outcome event each.
                if let Some(m) = &self.monitor {
                    m.asked(&ev);
                }
                changed = true;
            }
        }
        changed |= self.refresh_ask();
        if let Some(m) = &self.monitor {
            let n = m.take_notices();
            changed |= !n.is_empty();
            self.notices.extend(n);
        }
        let stalled = self.dog.tick(now);
        changed |= !stalled.is_empty();
        self.stalls += u64::from(!stalled.is_empty());
        self.stalled.extend(stalled);
        if now.saturating_duration_since(self.pruned_at) >= PRUNE_EVERY {
            self.pruned_at = now;
            if let Some(h) = &self.heavy {
                h.prune_logs(KEEP_LOGS);
            }
        }
        if now.saturating_duration_since(self.boards_at) >= BOARDS_EVERY {
            self.boards_at = now;
            // A leader whose process is gone (crash, exit with its tab still open) ends with
            // its question (review_P2-final M1); the book changes with no event.
            if let Some(s) = &self.server
                && s.reap_dead_leaders() > 0
            {
                changed |= self.refresh_ask();
            }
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
            if let Some(m) = &self.monitor {
                // The run's board: the main one, else the first open.
                let b = self
                    .boards
                    .iter()
                    .find(|b| b.feature() == store::MAIN_FEATURE)
                    .or_else(|| self.boards.first());
                m.set_board(b.and_then(BoardStore::board), b.map(BoardStore::feature));
            }
        }
        changed
    }
}

/// The features of the markdown boards in `ws` (`02_tasks.md` → `main`, `02_tasks-<f>.md` →
/// `<f>`), sorted.
fn markdown_features(ws: &Path) -> Vec<String> {
    let mut features: Vec<String> = fs::read_dir(ws)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let feature = if name == "02_tasks.md" {
                store::MAIN_FEATURE.to_owned()
            } else {
                name.strip_prefix("02_tasks-")?
                    .strip_suffix(".md")?
                    .to_owned()
            };
            store::board_names(&feature)
                .is_ok_and(|(_, md)| md == name)
                .then_some(feature)
        })
        .collect();
    features.sort();
    features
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
        // The monitor first (shutdown, re-exec): its thread kills a running stage's group and
        // removes its folder; its stored state resumes on the next start.
        self.monitor = None;
        // No new tool call may start a child once the children are being stopped. The server
        // is ours alone (the workers hold it weakly), so this stops it now.
        self.server = None;
        self.events = None;
        // A call thread still running (an ask_user wait, a merge job) holds the lock through
        // the tools: let the flock go now, so a runtime started right after is the
        // orchestrator, and that thread's later board writes are refused (review_P2-final L1).
        // Before the children stop: a merge gate failing because nothing new may start then
        // cannot put its row in `fix` for a reason that is not the task's.
        if let Some(l) = &self.lock {
            l.release();
        }
        self.dog.shutdown(EXIT_GRACE);
        // The supervisors remove each worker's run files right after its reap (L2).
        if let Some(t) = &self.tools {
            t.wait_workers_ended(REAP_WAIT);
        }
        // Its thread ends within a tick (a pause in progress ends with the children).
        self.accounts = None;
    }
}

/// Removes what earlier runs left in the run directory when they were killed or crashed
/// (review_P2-final L2, QC D4): the socket of a server that no longer answers
/// (`<pid>.sock`), and the leader configs (`<pid>.leader-<n>.json`) and worker run files
/// (`worker-<pid>-<session>.{mcp,settings}.json`) of a vr-ide that is no longer alive. A worker
/// file of the older name with no pid goes once it is older than [`STALE_RUN_FILE`] (no worker
/// lives that long). Only entries directly in `dir` that this user owns, regular files or
/// sockets, never through a link; this process's files and a live instance's are kept.
pub(crate) fn sweep_run_dir(dir: &Path, own_pid: u32, now: std::time::SystemTime) -> usize {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let euid = rustix::process::geteuid().as_raw();
    // A pid that is not ours and names no process (EPERM: another user's live process).
    let dead = |pid: &str| {
        pid.parse::<u32>()
            .ok()
            .filter(|p| *p != own_pid)
            .and_then(|p| rustix::process::Pid::from_raw(p as i32))
            .is_some_and(|p| {
                matches!(
                    rustix::process::test_kill_process(p),
                    Err(rustix::io::Errno::SRCH)
                )
            })
    };
    let mut removed = 0;
    for e in entries.flatten() {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let path = e.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.uid() != euid {
            continue;
        }
        let ft = meta.file_type();
        let gone = if let Some(pid) = name.strip_suffix(".sock") {
            // clear_stale unlinks only a socket nobody answers on.
            ft.is_socket()
                && pid.parse::<u32>().is_ok_and(|p| p != own_pid)
                && mcp::clear_stale(&path).is_ok()
                && fs::symlink_metadata(&path).is_err()
        } else if let Some((pid, rest)) = name.split_once(".leader-") {
            // The grant's config and its overrides snapshot (`<pid>.leader-<n>-overrides.md`).
            let ours =
                rest.ends_with(".json") || rest.ends_with(super::mon_override::SNAPSHOT_SUFFIX);
            ft.is_file() && ours && dead(pid) && fs::remove_file(&path).is_ok()
        } else if let Some(rest) = name.strip_prefix("worker-")
            && (rest.ends_with(".mcp.json") || rest.ends_with(".settings.json"))
        {
            // A pid has at most 7 digits (pid_max ≤ 2^22); the older name `worker-<uuid>` starts
            // with 8 hex digits, so it never reads as one.
            let pid = rest
                .split_once('-')
                .map(|(p, _)| p)
                .filter(|p| (1..=7).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
            let owner_dead = pid.is_some_and(dead);
            let old = pid.is_none()
                && meta
                    .modified()
                    .ok()
                    .and_then(|m| now.duration_since(m).ok())
                    .is_some_and(|age| age >= STALE_RUN_FILE);
            ft.is_file() && (owner_dead || old) && fs::remove_file(&path).is_ok()
        } else {
            false
        };
        removed += usize::from(gone);
    }
    removed
}

/// claude's shared history folder from vr-ide's own environment (`ai::history::dirs`).
fn shared_history(state: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    crate::ai::history::dirs(
        state,
        home.as_deref(),
        std::env::var_os("CLAUDE_CONFIG_DIR").as_deref(),
        std::env::var_os("CODEX_HOME").as_deref(),
    )
    .remove(accounts::TOOL)
}

fn accounts_lock(m: &Mutex<TeamAccounts>) -> std::sync::MutexGuard<'_, TeamAccounts> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The account switch's side of the runtime (AC-O7, SEC-O10, USER-7): one thread owns the
/// worker events, calls [`TeamAccounts::handle_limit`] for each limit and
/// [`TeamAccounts::tick`] every [`ACCOUNTS_TICK`]. A switch blocks for the workers' stop grace,
/// so it never runs on the UI thread; its notices reach the UI through the tools' notices, and
/// the rows of workers it leaves paused are put back to `paused`.
struct AccountsLoop {
    accounts: Arc<Mutex<TeamAccounts>>,
    /// The accounts' pause flag, handed on when a test replaces the accounts (the thread sets it
    /// before it takes the lock for a limit, review_P2-14b N3).
    #[cfg(test)]
    flag: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// [`accounts::Team`] over the tools' workers.
struct ToolTeam(Arc<ToolEnv>);

impl accounts::Team for ToolTeam {
    fn live(&self) -> Vec<accounts::Live> {
        self.0.team_live()
    }
    fn pause(&self, handle: &str) -> bool {
        self.0.pause_agent(handle)
    }
    fn resume(
        &self,
        worker: &accounts::Live,
        account_env: &[(std::ffi::OsString, std::ffi::OsString)],
    ) -> Result<String, String> {
        ToolEnv::resume_agent(&self.0, worker, account_env)
    }
}

impl AccountsLoop {
    fn start(env: &Arc<ToolEnv>, events: Receiver<AgentEvent>, a: TeamAccounts) -> AccountsLoop {
        let pause = a.pause_flag();
        let accounts = Arc::new(Mutex::new(a));
        env.set_accounts(Arc::clone(&accounts));
        let stop = Arc::new(AtomicBool::new(false));
        // Weak: the tools hold the events' sender, so a strong ref would keep both alive.
        let (weak, acc, flag, paused) = (
            Arc::downgrade(env),
            Arc::clone(&accounts),
            Arc::clone(&stop),
            Arc::clone(&pause),
        );
        let thread = std::thread::Builder::new()
            .name("team-accounts".into())
            .spawn(move || accounts_loop(&events, &weak, &acc, &paused, &flag))
            .map_err(|e| tracing::warn!(error = %e, "team account switch not started"))
            .ok();
        AccountsLoop {
            accounts,
            #[cfg(test)]
            flag: pause,
            stop,
            thread,
        }
    }
}

impl Drop for AccountsLoop {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn accounts_loop(
    events: &Receiver<AgentEvent>,
    env: &Weak<ToolEnv>,
    accounts: &Mutex<TeamAccounts>,
    paused: &AtomicBool,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::SeqCst) {
        let ev = match events.recv_timeout(ACCOUNTS_TICK) {
            // Only limits matter here; other events never take the lock.
            Ok(ev) if matches!(ev.kind, AgentEventKind::Limit(_)) => Some(ev),
            Ok(_) => continue,
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Some(env) = env.upgrade() else {
            return;
        };
        let team = ToolTeam(Arc::clone(&env));
        let now = crate::ai::usage::now_secs();
        // Scheduling pauses before the lock: a spawn_agent then is refused at once instead of
        // waiting on the lock for the whole switch; handle_limit clears it when none follows.
        if ev.is_some() {
            paused.store(true, Ordering::SeqCst);
        }
        let mut a = accounts_lock(accounts);
        let out = match &ev {
            Some(ev) => Some(a.handle_limit(&team, ev, now)),
            None => a.tick(&team, now),
        };
        let notices = a.take_notices();
        drop(a);
        let kept = match &out {
            Some(
                Outcome::Switched { kept, .. }
                | Outcome::Paused { kept }
                | Outcome::Waiting { kept, .. },
            ) => kept.as_slice(),
            _ => &[],
        };
        for k in kept {
            env.park_row(&k.board, &k.task_id, &k.reason);
        }
        for n in notices {
            env.notice(n);
        }
        if let Some(out) = out {
            tracing::info!(?out, "team account switch");
        }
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
    /// The root of the last look for `.ai-dev-team/` and when it was.
    probed: Option<(PathBuf, Instant)>,
    /// The `ask_user` question last announced in the notice row ([`ask_notice`]).
    ask_seen: Option<String>,
    /// [`Orchestrator::serial`] at the end of the last [`tick`]: a change means the runtime that
    /// issued the leaders' grants is gone ([`orphan_leaders`]).
    serial_seen: Option<u64>,
    /// The user's team settings and language as [`tick`] last saw them: an orchestrator started
    /// here starts its monitor with them (P3 M6b). None: no monitor (unit tests).
    monitor_cfg: Option<(vr_config::TeamSettings, crate::i18n::Lang)>,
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
            ask_seen: None,
            serial_seen: None,
            monitor_cfg: None,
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
            ask_seen: None,
            serial_seen: None,
            monitor_cfg: None,
        }
    }

    /// An orchestrator this runtime starts runs its monitor with these settings (P3 M6b).
    pub fn set_monitor_cfg(&mut self, team: vr_config::TeamSettings, lang: crate::i18n::Lang) {
        self.monitor_cfg = Some((team, lang));
    }

    /// Starts the monitor of a newly started orchestrator (a viewer gets none).
    fn with_monitor(&self, mut o: Orchestrator) -> Orchestrator {
        if let Some((team, lang)) = &self.monitor_cfg {
            o.start_monitor(team, *lang);
        }
        o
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

    /// The next [`Runtime::step`] looks for the state folder at once (it was just made, e.g. by
    /// the state-folder migration) instead of waiting for [`PROBE_EVERY`].
    pub fn reprobe(&mut self) {
        if self.orch.is_none() {
            self.probed = None;
        }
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
                    self.orch = Some(self.with_monitor(o));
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
                self.orch = Some(self.with_monitor(o));
                return true;
            }
        }
        self.orch.as_mut().is_some_and(|o| o.tick(now))
    }
}

/// The event loop's hook: one pass of the app's runtime.
pub fn tick(app: &mut crate::app::App, now: Instant) {
    // The runtime serves the first root of the window's own (LOCAL) workspace: never stopped
    // because an SSH workspace beside it is the active place (S8b: the local team keeps
    // running there).
    let root = app.root().map(Path::to_path_buf);
    let (team, lang) = (app.settings.team.clone(), app.lang());
    app.orch.set_monitor_cfg(team, lang);
    if app.orch.step(false, root.as_deref(), now) {
        app.dirty = true;
    }
    if let Some(o) = app.orch.get() {
        // This repo's team leader tab: the monitor reads its transcript by its claude session id
        // (new after `/clear`, an account switch or a restart) and commits its proposals for its
        // team run id (kept through all of those), both from the same tab.
        let (session, run) = app
            .ai
            .sessions
            .iter()
            .filter(|s| s.team && s.team_grant.is_some() && o.serves(&s.root))
            .map(|s| {
                (
                    s.usage.as_ref().and_then(|u| u.session_id.clone()),
                    s.run.as_ref().map(|r| r.as_str().to_owned()),
                )
            })
            .find(|(session, run)| session.is_some() || run.is_some())
            .unwrap_or_default();
        o.set_monitor_leader(session, run);
    }
    let serial = app.orch.get().map(Orchestrator::serial);
    if app.orch.serial_seen.is_some() && serial != app.orch.serial_seen {
        orphan_leaders(app);
    }
    app.orch.serial_seen = serial;
    ask_notice(app);
    orch_notices(app);
    // The Agent pane (P2-13) shows this orchestrator's workers: bounded, display-safe copies,
    // made only while the Board view is open. No orchestrator (viewer, remote, stopped): none.
    // Rebuilt only when an agent changed, or while the view shows none (it was just opened).
    if let Some(tab) = &app.ai.board {
        let always = tab.agents.is_empty();
        let views = match app.orch.get_mut() {
            Some(o) if o.tools().is_some() => o.agent_views_changed(always),
            _ => Some(Vec::new()),
        };
        if let Some(views) = views {
            crate::ai::agent_tab::set_views(app, views);
        }
    }
}

/// The runtime that issued the native leaders' grants stopped or was replaced (the first root
/// changed, the window turned remote, the repo went away): their tokens died with its server
/// and their bridges are closed (review_P2-final M3). The bridge does not reconnect and claude
/// does not restart a stdio server that exited, so a token cannot be re-bound in place: each
/// such grant is retired (its config file goes; the token is unknown to any server now) and
/// the user gets one notice to restart the team tab, whose restart issues a fresh grant from
/// the runtime now running. The leader itself, on a dead tool list, follows the skill: it
/// stops and asks for that restart; its board edits stay denied under the native env, so it
/// never writes a board the new runtime already owns.
fn orphan_leaders(app: &mut crate::app::App) {
    let mut grants = Vec::new();
    for s in &mut app.ai.sessions {
        if let Some(g) = s.team_grant.take() {
            grants.push(g);
        }
    }
    if grants.is_empty() {
        return;
    }
    for g in grants {
        crate::ai::team_start::retire(app, Some(g));
    }
    app.info(
        "AI team: the team tools restarted and the running team leader lost them; end that \
         leader, then press Enter on its tab to start it again with the tools"
            .to_string(),
    );
    app.dirty = true;
}

/// The runtime's messages for the user (P2-17 rider): store notices (re-imported, refused,
/// "rows in progress; run Team: Import Board", corrupt files set aside), reconciled rows, server
/// start failures and the account switch's notices (which reach it through the tools), one info
/// notice each, filtered by `ui::safe_text`; and workers the watchdog stopped as stalled.
fn orch_notices(app: &mut crate::app::App) {
    let Some(o) = app.orch.get_mut() else {
        return;
    };
    let notes = o.take_notices();
    let stalled = o.take_stalled();
    for n in notes {
        app.info(crate::ui::safe_text::sanitize(&n));
    }
    for pid in stalled {
        let note = app.tf("team.stalled", &[("pid", &pid)]);
        app.info(note);
    }
}

/// The `ask_user` notice (AC-O8): a newly open question is announced once in the notice row
/// (who asks and how to answer; the question itself only in the Board tab), and the Board tab's
/// ask line follows the open question. No orchestrator (viewer, remote, stopped): none.
pub(crate) fn ask_notice(app: &mut crate::app::App) {
    let ask = app.orch.get().and_then(|o| o.pending_ask().cloned());
    let id = ask.as_ref().map(|a| a.id.clone());
    if id != app.orch.ask_seen {
        if let Some(a) = &ask {
            let from = crate::ui::safe_text::sanitize(&a.from);
            let note = app.tf("orch_board.asked", &[("from", &from)]);
            app.info(note);
        }
        app.orch.ask_seen = id;
        app.dirty = true;
    }
    let text = ask.map(|a| format!("{}: {}", a.from, a.question));
    if app.ai.board.as_ref().is_some_and(|t| t.ask != text) {
        crate::ai::board_tab::set_ask(app, text.as_deref());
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
pub(super) fn git_in(dir: &Path) -> Command {
    git_in_env(dir, std::env::vars_os())
}

/// [`git_in`] with `vars` as the outer environment whose `GIT_*` variables are removed.
fn git_in_env(
    dir: &Path,
    vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Command {
    let mut cmd = Command::new("git");
    for (k, _) in vars {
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

    /// A repo with `.ai-dev-team/workspace/` and run/log dirs, all in one temp dir (short enough
    /// for a socket path).
    fn env() -> Env {
        let tmp = tempfile::Builder::new()
            .prefix("p20")
            .tempdir_in("/tmp")
            .unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir_all(repo.join(".ai-dev-team/workspace")).unwrap();
        let paths = Paths {
            run_dir: tmp.path().join("run"),
            log_dir: tmp.path().join("logs"),
            state_dir: tmp.path().join("state"),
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

    /// A fake MCP client of the team server through the real bridge ([`mcp::bridge`]) and
    /// socket, the way claude runs `vr-ide mcp-bridge`: frames in, frames out.
    struct Client {
        w: std::os::unix::net::UnixStream,
        r: io::BufReader<std::os::unix::net::UnixStream>,
        bridge: std::thread::JoinHandle<Result<(), mcp::BridgeError>>,
        id: i64,
    }

    impl Client {
        fn connect(socket: &Path, token: &mcp::Token) -> Client {
            use std::os::unix::net::UnixStream;
            let (w, bridge_in) = UnixStream::pair().unwrap();
            let (bridge_out, r) = UnixStream::pair().unwrap();
            r.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let (socket, token) = (socket.to_path_buf(), token.clone());
            let bridge =
                std::thread::spawn(move || mcp::bridge(&socket, &token, bridge_in, bridge_out));
            let mut c = Client {
                w,
                r: io::BufReader::new(r),
                bridge,
                id: 0,
            };
            let v = c.rpc(
                "initialize",
                serde_json::json!({"protocolVersion": "2025-06-18"}),
            );
            assert!(v.get("result").is_some(), "{v}");
            c
        }

        fn rpc(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
            self.id += 1;
            let msg = serde_json::json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params});
            crate::orch::mcp_proto::write_frame(&mut self.w, &msg).unwrap();
            let f = crate::orch::mcp_proto::read_frame(&mut self.r)
                .unwrap()
                .expect("a reply frame");
            serde_json::from_slice(&f).unwrap()
        }

        fn tools(&mut self) -> Vec<String> {
            let v = self.rpc("tools/list", serde_json::json!({}));
            let mut names: Vec<String> = v["result"]["tools"]
                .as_array()
                .unwrap_or_else(|| panic!("{v}"))
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_owned())
                .collect();
            names.sort();
            names
        }

        /// (is_error, text) of one tools/call.
        fn call(&mut self, name: &str, args: serde_json::Value) -> (bool, String) {
            let v = self.rpc(
                "tools/call",
                serde_json::json!({"name": name, "arguments": args}),
            );
            let r = &v["result"];
            (
                r["isError"].as_bool().unwrap_or_else(|| panic!("{v}")),
                r["content"][0]["text"].as_str().unwrap().to_owned(),
            )
        }

        /// Ends the input: the bridge half-closes, the server closes, the bridge returns.
        fn close(self) {
            drop(self.w);
            self.bridge.join().unwrap().unwrap();
        }
    }

    #[test]
    fn the_runtime_serves_the_leader_and_worker_tools_over_the_real_bridge() {
        // P2-0b (SEC-O5, SEC-O13): the runtime registers the tools at server start, the leader
        // config of P2-9 carries a token that reaches them, and a worker sees only its own.
        let e = env();
        fs::write(e.repo.join(".ai-dev-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
        let now = Instant::now();
        let mut o = owner(&e, now);
        let env = o.tools().expect("the tools are built").clone();
        assert!(o.team_accounts().is_some());
        let claude_found = worker::resolve_claude(std::env::var_os("PATH").as_deref()).is_some();
        assert_eq!(env.has_workers(), claude_found);
        // A strong handle for the test only; dropped before the runtime below.
        let server = o.server.clone().expect("server started");
        let socket = server.socket_path().to_path_buf();

        // The leader: token issued and bound as P2-9 does, read back from its --mcp-config.
        let token = server.issue(mcp::Role::Leader).unwrap();
        assert!(server.bind_root(&token, std::process::id()));
        let exe = std::env::current_exe().unwrap();
        let cfg = write_leader_config(&socket, &exe, &token).unwrap();
        let body: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        let entry = &body["mcpServers"][crate::ai::spawn::TEAM_SERVER];
        let from_cfg = mcp::Token::from_hex(entry["env"][mcp::TOKEN_ENV].as_str().unwrap())
            .expect("the token in the config");
        let cfg_socket = PathBuf::from(entry["args"][2].as_str().unwrap());
        assert_eq!(cfg_socket, socket);
        let mut c = Client::connect(&cfg_socket, &from_cfg);
        let end = Instant::now() + Duration::from_secs(10);
        while o.connections() == 0 {
            assert!(Instant::now() < end, "the runtime never saw the connection");
            o.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            c.tools(),
            [
                "agent_send",
                "agent_status",
                "ask_user",
                "board_add_task",
                "board_list",
                "board_set_status",
                "board_update_task",
                "commit_task",
                "heavy_status",
                "merge_task",
                "monitor_ack",
                "monitor_status",
                "next_ready",
                "report_verdict",
                "run_heavy",
                "spawn_agent",
                "start_task",
                "wait_agents"
            ]
        );
        let (err, text) = c.call("board_list", serde_json::json!({}));
        assert!(!err, "{text}");
        let list: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(list["board"], "main");
        let ids: Vec<&str> = list["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["T1", "T2"]);
        // A board write through the wire lands in the runtime's own view of the board.
        let (err, text) = c.call(
            "board_set_status",
            serde_json::json!({"id": "T2", "status": "blocked"}),
        );
        assert!(!err, "{text}");
        // The worker environment is wired: spawn_agent goes past "no runtime" to the row check
        // (T1 names no crates/<name>/ file, so nothing is ever spawned here).
        let (err, text) = c.call(
            "spawn_agent",
            serde_json::json!({"id": "T1", "role": "developer", "brief": "go"}),
        );
        assert!(err);
        if claude_found {
            assert!(text.contains("names no crates/"), "{text}");
        } else {
            assert!(text.contains("cannot be started"), "{text}");
        }
        c.close();
        remove_leader_config(&cfg);
        server.revoke(&token);

        // A worker session (one tree per test process, so after the leader's is gone).
        let wt = mcp::Role::Worker {
            task_id: "T1".into(),
            worktree: e.repo.join(".claude/worktrees/T1"),
            agent: mcp::Agent::Developer,
        };
        let token = server.issue(wt).unwrap();
        assert!(server.bind_root(&token, std::process::id()));
        let mut c = Client::connect(&socket, &token);
        assert_eq!(
            c.tools(),
            ["ask_leader", "heavy_status", "report_done", "run_heavy"]
        );
        for name in ["board_list", "spawn_agent", "merge_task", "start_task"] {
            let v = c.rpc(
                "tools/call",
                serde_json::json!({"name": name, "arguments": {}}),
            );
            let refused = v.get("error").is_some() || v["result"]["isError"] == true;
            assert!(refused, "{name}: {v}");
        }
        c.close();
        server.revoke(&token);

        let end = Instant::now() + Duration::from_secs(10);
        loop {
            o.tick(Instant::now() + BOARDS_EVERY * 2);
            let row = o.boards()[0]
                .board()
                .and_then(|b| b.row("T2").map(|r| r.status.clone()));
            if row.as_deref() == Some("blocked") {
                break;
            }
            assert!(
                Instant::now() < end,
                "the runtime never saw the write: {row:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        drop((env, server));
        drop(o);
        assert!(!socket.exists(), "the socket goes with the runtime");
    }

    /// A fake claude worker: the recorded init line of `normal.jsonl` (it lists every team
    /// agent), then it waits on its input until vr-ide closes it or stops it.
    const FAKE_WORKER: &str = "#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\ncat \"$FAKE_INIT\"\nwhile IFS= read -r l; do :; done\n";

    #[test]
    fn a_worker_spawned_through_the_runtime_shows_in_the_agent_pane() {
        // P2-0b + P2-13: the event loop's tick feeds the Board view's Agent pane from the
        // runtime's tools. The leader spawns a reviewer over the real bridge; the worker is a
        // fake claude (never a real one).
        let (d, mut app) = crate::ai_tests::ai_app();
        let root = crate::ai_tests::canonical(&d);
        let ws = root.join(".ai-dev-team/workspace");
        fs::create_dir_all(&ws).unwrap();
        fs::write(
            ws.join("02_tasks.md"),
            "# Tasks\n\n\
| ID | Task | Owner | Depends on | Tags | Rules | Files | Verify | Size | Model | Status | Rounds |\n\
|---|---|---|---|---|---|---|---|---|---|---|---|\n\
| T3 | check it | be | — | — | BASE | `crates/demo/src/x.rs` | `cargo test` | S | opus | queued | 0 |\n",
        )
        .unwrap();
        // The reviewer's worktree: a plain folder where the worker checks run (no git here).
        let wt = root.join(".claude/worktrees/T3");
        fs::create_dir_all(&wt).unwrap();
        {
            let lock = Arc::new(OrchestratorLock::try_acquire(&root).unwrap().unwrap());
            let mut s = BoardStore::open(&root, "main", Access::Owner(lock)).unwrap();
            s.update(|b| b.rows[0].runtime.worktree = Some(wt.to_string_lossy().into_owned()))
                .unwrap();
        }
        let base = root.join("t");
        let run = base.join("run");
        fs::create_dir_all(base.join("home")).unwrap();
        let init =
            fs::read_to_string(crate::orch::stream::tests::fixture_dir().join("normal.jsonl"))
                .unwrap();
        fs::write(
            base.join("init.jsonl"),
            format!("{}\n", init.lines().next().unwrap()),
        )
        .unwrap();
        let claude = crate::ai_tests::script(&base, "claude", FAKE_WORKER);
        app.orch = Runtime::for_test(Paths {
            run_dir: run.clone(),
            log_dir: base.join("logs"),
            state_dir: base.join("state"),
        });
        // The lock fd of the store above may live on in a child another test thread forks.
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            tick(&mut app, Instant::now());
            if app
                .orch
                .get()
                .is_some_and(|o| o.role() == Role::Orchestrator)
            {
                break;
            }
            assert!(Instant::now() < end, "the runtime never took the lock");
            std::thread::sleep(Duration::from_millis(50));
        }
        let o = app.orch.get().unwrap();
        let env = o.tools().unwrap().clone();
        let server = o.server.clone().unwrap();
        env.set_workers(WorkerEnv {
            repo: root.clone(),
            claude,
            vr_ide: std::env::current_exe().unwrap(),
            state_dir: base.join("state"),
            run: Default::default(),
            run_dir: run.clone(),
            base_env: [
                ("PATH", "/usr/bin:/bin".to_owned()),
                ("HOME", base.join("home").to_string_lossy().into_owned()),
                (
                    "FAKE_INIT",
                    base.join("init.jsonl").to_string_lossy().into_owned(),
                ),
                ("LANG", "C".to_owned()),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
            sessions: Arc::new(ServerSessions {
                socket: server.socket_path().to_path_buf(),
                server: Arc::downgrade(&server),
            }),
            dog: Arc::clone(o.watchdog()),
            limits: worker::Limits::default(),
            live: Arc::default(),
        });
        crate::ai::board_tab::show(&mut app);
        tick(&mut app, Instant::now());
        assert!(app.ai.board.as_ref().unwrap().agents.is_empty());

        let token = server.issue(mcp::Role::Leader).unwrap();
        assert!(server.bind_root(&token, std::process::id()));
        // P4-2a: this leader's team run is pinned (as start_run does once it is bound).
        env.pin_run(
            server.key_of(&token).unwrap(),
            crate::ai::plugin_fixture::pinned(&base.join("state")),
        );
        let mut c = Client::connect(server.socket_path(), &token);
        let (err, text) = c.call(
            "spawn_agent",
            serde_json::json!({"id": "T3", "role": "reviewer", "brief": "check T3"}),
        );
        assert!(!err, "{text}");
        let handle = serde_json::from_str::<serde_json::Value>(&text).unwrap()["handle"]
            .as_str()
            .unwrap()
            .to_owned();
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            tick(&mut app, Instant::now());
            let agents = &app.ai.board.as_ref().unwrap().agents;
            if let Some(v) = agents.iter().find(|v| v.handle == handle)
                && !v.model.is_empty()
            {
                assert_eq!((v.task_id.as_str(), v.role), ("T3", "reviewer"));
                assert_eq!(v.state, tools::AgentState::Running);
                break;
            }
            assert!(Instant::now() < end, "the worker never showed: {agents:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
        // Once settled (the reader bumps the generation just after it folded the init line,
        // so one more rebuild may come), nothing changes: the views are not rebuilt.
        let o = app.orch.get_mut().unwrap();
        let _ = o.agent_views_changed(false);
        assert!(o.agent_views_changed(false).is_none());
        // `Team: Show Agent` opens the pane on it (the first running agent).
        crate::ai::agent_tab::show(&mut app);
        let tab = app.ai.board.as_ref().unwrap();
        assert_eq!(
            crate::ai::agent_tab::current(tab).map(|v| v.handle.as_str()),
            Some(handle.as_str())
        );
        c.close();
        server.revoke(&token);
        drop((env, server));
        // Stopping the runtime stops the worker; the pane then shows no agent.
        app.orch.stop();
        tick(&mut app, Instant::now());
        assert!(app.ai.board.as_ref().unwrap().agents.is_empty());
    }

    /// Replays a recorded stream: on account `a` the usage limit (and then ignores SIGTERM, so
    /// the switch is under way for the stop grace), elsewhere the normal run; logs its account,
    /// argv and first input line per process. Its endless loop ends with the test process
    /// (`tie_to_test`).
    const FAKE_LIMITED_WORKER: &str = r#"#!/bin/sh
[ "$1" = --probe ] && exit 0
d="$FAKE_DIR"
acct=$(basename "${CLAUDE_CONFIG_DIR:-default}")
{ echo "ACCT $acct"; for a in "$@"; do echo "ARG $a"; done; } > "$d/run.$$.tmp"
IFS= read -r line
printf 'STDIN %s\n' "$line" >> "$d/run.$$.tmp"
mv "$d/run.$$.tmp" "$d/run.$$"
if [ "$acct" = a ]; then
  trap '' TERM
  cat "$FAKE_STREAMS/usage_limit.jsonl"
  while @TEST_ALIVE@; do sleep 0.1; done
fi
cat "$FAKE_STREAMS/normal.jsonl"
while IFS= read -r l; do :; done
"#;

    fn run_logs(dir: &Path) -> Vec<Vec<String>> {
        let mut v: Vec<Vec<String>> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("run.") && !n.ends_with(".tmp")
            })
            .map(|e| {
                fs::read_to_string(e.path())
                    .unwrap()
                    .lines()
                    .map(str::to_owned)
                    .collect()
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_usage_limit_of_a_worker_moves_it_to_the_next_account_through_the_runtime() {
        // P2-14b (AC-O7, SEC-O10, USER-7): the leader spawns a developer over the real bridge
        // on account a; the fake claude replays the recorded usage-limit stream. The runtime's
        // account thread pauses scheduling (spawn_agent refused), ends the run and resumes it by
        // its session id on b; each account is held once; the leader's session and its own
        // hold on a are untouched. Never a real claude.
        use crate::ai::accounts as acc;
        use crate::ai::limits;
        use std::os::unix::fs::PermissionsExt;
        let e = env();
        let root = fs::canonicalize(e.repo.parent().unwrap()).unwrap();
        let repo = fs::canonicalize(&e.repo).unwrap();
        fs::write(
            repo.join(".ai-dev-team/workspace/02_tasks.md"),
            "# Tasks\n\n\
| ID | Task | Owner | Depends on | Tags | Rules | Files | Verify | Size | Model | Status | Rounds |\n\
|---|---|---|---|---|---|---|---|---|---|---|---|\n\
| T1 | do it | be | — | — | BASE | `crates/demo/src/x.rs` | `cargo test` | S | opus | queued | 0 |\n\
| T2 | next | be | — | — | BASE | `crates/demo/src/y.rs` | `cargo test` | S | opus | queued | 0 |\n",
        )
        .unwrap();
        let wt = repo.join(".claude/worktrees/T1");
        fs::create_dir_all(&wt).unwrap();
        let wt2 = repo.join(".claude/worktrees/T2");
        fs::create_dir_all(&wt2).unwrap();
        {
            let lock = acquired(&repo);
            let mut s = BoardStore::open(&repo, "main", Access::Owner(lock)).unwrap();
            s.update(|b| {
                b.rows[0].runtime.worktree = Some(wt.to_string_lossy().into_owned());
                b.rows[0].status = "in progress".into();
                b.rows[1].runtime.worktree = Some(wt2.to_string_lossy().into_owned());
            })
            .unwrap();
        }
        // vr-ide's state with claude accounts a and b (known to work), and the shared history.
        let private = |p: &Path| {
            fs::create_dir_all(p).unwrap();
            fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
        };
        let state = e.paths.state_dir.clone();
        private(&state);
        let home = root.join("home");
        private(&home);
        private(&home.join(".claude"));
        let shared = home.join(".claude/projects");
        private(&shared);
        for n in ["a", "b"] {
            acc::create(&state, accounts::TOOL, n).unwrap();
        }
        limits::update_state(&state, |m| {
            for n in ["a", "b"] {
                m.entry(format!("claude/{n}")).or_default().works = true;
            }
        })
        .unwrap();
        // The leader runs on a too: its own hold stays whatever the workers do.
        let leader_hold = acc::hold(&state, "a").unwrap();

        let mut o = owner(&e, Instant::now());
        o.set_team_accounts(
            accounts::Config {
                state: state.clone(),
                shared_history: Some(shared.clone()),
            },
            Some("a".into()),
        )
        .unwrap();
        let flag = accounts_lock(o.team_accounts().unwrap()).pause_flag();
        let env = o.tools().unwrap().clone();
        let server = o.server.clone().unwrap();
        let fake = root.join("fake");
        fs::create_dir_all(&fake).unwrap();
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let fake_worker = vr_core::testutil::tie_to_test(FAKE_LIMITED_WORKER);
        let claude = crate::ai_tests::script(&bin, "claude", &fake_worker);
        let streams = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/orch/testdata/streams");
        env.set_workers(WorkerEnv {
            repo: repo.clone(),
            claude,
            vr_ide: std::env::current_exe().unwrap(),
            state_dir: state.clone(),
            run: Default::default(),
            run_dir: e.paths.run_dir.clone(),
            base_env: [
                ("PATH", "/usr/bin:/bin".to_owned()),
                ("HOME", home.to_string_lossy().into_owned()),
                ("FAKE_DIR", fake.to_string_lossy().into_owned()),
                ("FAKE_STREAMS", streams.to_string_lossy().into_owned()),
                ("LANG", "C".to_owned()),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
            sessions: Arc::new(ServerSessions {
                socket: server.socket_path().to_path_buf(),
                server: Arc::downgrade(&server),
            }),
            dog: Arc::clone(o.watchdog()),
            limits: worker::Limits {
                stall: Duration::from_secs(60),
                wall: Duration::from_secs(600),
                grace: Duration::from_secs(2),
            },
            live: Arc::default(),
        });

        let token = server.issue(mcp::Role::Leader).unwrap();
        assert!(server.bind_root(&token, std::process::id()));
        // P4-2a: this leader's team run is pinned (as start_run does once it is bound).
        env.pin_run(
            server.key_of(&token).unwrap(),
            crate::ai::plugin_fixture::pinned(&state),
        );
        let mut c = Client::connect(server.socket_path(), &token);
        let (err, text) = c.call(
            "spawn_agent",
            serde_json::json!({"id": "T1", "role": "developer", "brief": "Task T1: SECRET-BRIEF-TEXT"}),
        );
        assert!(!err, "{text}");
        let spawned: serde_json::Value = serde_json::from_str(&text).unwrap();
        let session = spawned["session_id"].as_str().unwrap().to_owned();

        // The limit pauses scheduling while the run on a is being ended: no worker starts.
        let end = Instant::now() + Duration::from_secs(20);
        while !flag.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < end,
                "scheduling never paused: {:?}",
                run_logs(&fake)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // Refused at once, never after waiting for the switch (review_P2-14b N3: the run on a
        // ignores SIGTERM, so the switch lasts at least the 2 s grace).
        let asked = Instant::now();
        let (err, text) = c.call(
            "spawn_agent",
            serde_json::json!({"id": "T2", "role": "developer", "brief": "Task T2"}),
        );
        assert!(err && text.contains("paused"), "{text}");
        assert!(
            asked.elapsed() < Duration::from_millis(1500),
            "spawn_agent waited for the switch: {:?}",
            asked.elapsed()
        );

        // The run goes on on b, resumed by its stored id with the resume prompt only.
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let on_b = run_logs(&fake)
                .into_iter()
                .filter(|l| l[0] == "ACCT b")
                .count();
            if on_b == 1 && !flag.load(Ordering::SeqCst) {
                break;
            }
            assert!(
                Instant::now() < end,
                "never resumed on b: {:?} {:?}",
                run_logs(&fake),
                env.take_notices()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let logs = run_logs(&fake);
        assert_eq!(logs.len(), 2, "{logs:?}");
        let arg_after = |l: &[String], flag: &str| {
            l.iter()
                .position(|x| *x == format!("ARG {flag}"))
                .map(|i| l[i + 1].trim_start_matches("ARG ").to_owned())
        };
        let a_run = logs.iter().find(|l| l[0] == "ACCT a").expect("a run on a");
        assert_eq!(arg_after(a_run, "--session-id").as_deref(), Some(&*session));
        assert!(a_run.last().unwrap().contains("SECRET-BRIEF-TEXT"));
        let b_run = logs.iter().find(|l| l[0] == "ACCT b").unwrap();
        assert_eq!(arg_after(b_run, "--resume").as_deref(), Some(&*session));
        assert_eq!(arg_after(b_run, "--session-id"), None);
        assert_eq!(
            b_run.last().unwrap(),
            &format!("STDIN {}", worker::user_message(worker::RESUME_PROMPT))
        );
        assert!(!b_run.iter().any(|l| l.contains("SECRET-BRIEF-TEXT")));

        // One hold per account in use: b now; a only by the leader's own hold.
        {
            let a = accounts_lock(o.team_accounts().unwrap());
            assert_eq!(a.current(), Some("b"));
            assert_eq!(a.held(), ["b"]);
        }
        assert!(acc::hold_exclusive(&state, "b").is_err(), "b is held");
        assert!(
            acc::hold_exclusive(&state, "a").is_err(),
            "the leader's hold on a is untouched"
        );
        drop(leader_hold);
        // Retried: a child another test thread forks keeps a copy of a dropped hold's fd
        // until its exec.
        let end = Instant::now() + Duration::from_secs(10);
        while acc::hold_exclusive(&state, "a").is_err() {
            assert!(Instant::now() < end, "a worker still holds a");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            limits::load_state(&state)["claude/a"]
                .limited_until
                .is_some_and(|t| t > crate::ai::usage::now_secs())
        );
        // The row keeps its session and status; the tools' notices say what happened.
        let (err, text) = c.call("board_list", serde_json::json!({}));
        assert!(!err, "the leader's session still answers: {text}");
        let list: serde_json::Value = serde_json::from_str(&text).unwrap();
        let t1 = list["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "T1")
            .unwrap()
            .clone();
        assert_eq!(t1["status"], "in progress", "{t1}");
        let notes = env.take_notices();
        assert!(
            notes
                .iter()
                .any(|n| n.contains("1 worker(s) resumed on claude@b (claude@a was limited)")),
            "{notes:?}"
        );
        // Scheduling goes on: a new worker starts on b.
        let (err, text) = c.call(
            "spawn_agent",
            serde_json::json!({"id": "T2", "role": "developer", "brief": "Task T2"}),
        );
        assert!(!err, "{text}");
        let end = Instant::now() + Duration::from_secs(20);
        while run_logs(&fake).len() < 3 {
            assert!(Instant::now() < end, "T2 never started");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            run_logs(&fake).iter().filter(|l| l[0] == "ACCT b").count(),
            2
        );
        c.close();
        server.revoke(&token);
        drop((env, server));
        drop(o);
    }

    #[test]
    fn rows_left_running_by_a_crash_are_paused_once_on_lock() {
        let e = env();
        fs::write(e.repo.join(".ai-dev-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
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
        fs::write(e.repo.join(".ai-dev-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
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
        // The sleeper ignores SIGTERM; it ends with this test process if the test fails first.
        let script =
            vr_core::testutil::tie_to_test("trap '' TERM; @TEST_WAIT_MAX@ & echo $!; wait");
        let argv: Vec<OsString> = ["sh", "-c", script.as_str()]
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
    fn ask_user_events_are_drained_on_tick_into_one_pending_ask() {
        // P2-17 (AC-O8, SEC-O12): the runtime receives the questions on the UI tick; only the
        // user's show; an answer goes to the asking session's question and closes the notice.
        let e = env();
        let t0 = Instant::now();
        let mut o = owner(&e, t0);
        let env = o.tools().expect("tools").clone();
        assert!(o.pending_ask().is_none());
        let worker = "worker:T1:developer";
        let to_leader = env
            .asks()
            .ask(worker, AskTarget::Leader, "which crate?")
            .unwrap();
        o.tick(t0);
        assert!(
            o.pending_ask().is_none(),
            "a question for the leader is not the user's"
        );
        let n = env
            .asks()
            .ask("leader", AskTarget::User, "ship it?")
            .unwrap();
        assert!(o.tick(t0), "the event redraws");
        let ask = o.pending_ask().cloned().expect("the user's question");
        assert_eq!(
            (ask.id.as_str(), ask.from.as_str(), ask.question.as_str()),
            (format!("ask-{n}").as_str(), "leader", "ship it?")
        );
        // The leader's own question to the leader-side tools cannot be answered from the UI.
        assert!(!o.answer_ask(&format!("ask-{to_leader}"), "no"));
        assert!(o.answer_ask(&ask.id, "yes"));
        assert!(o.pending_ask().is_none());
        assert!(!o.answer_ask(&ask.id, "twice"));
        assert_eq!(
            env.asks().collect("leader", n, Duration::ZERO).unwrap(),
            Some("yes".into())
        );
        assert_eq!(
            env.asks()
                .collect(worker, to_leader, Duration::ZERO)
                .unwrap(),
            None
        );
        // A question whose session ended goes without an event.
        env.asks().ask("leader", AskTarget::User, "again?").unwrap();
        o.tick(t0);
        assert!(o.pending_ask().is_some());
        env.asks().drop_session("leader");
        assert!(o.tick(t0));
        assert!(o.pending_ask().is_none());
        // A viewer has no questions and answers none.
        let v = Orchestrator::start(&e.repo, &e.paths, t0).unwrap();
        assert_eq!(v.role(), Role::Viewer);
        assert!(v.pending_ask().is_none());
    }

    #[test]
    fn import_boards_takes_rows_in_progress_and_needs_the_lock() {
        // P2-17 (AC-O1): Team: Import Board imports each markdown board the open refused. A new
        // board gets the once-per-lock reconcile: `running` with no agent → paused, `in
        // progress` stays (AC-O12, review M1). The open's other notices reach the user, its
        // refusal does not (L1). A viewer imports nothing.
        let e = env();
        let ws = e.repo.join(".ai-dev-team/workspace");
        let busy = BOARD_MD.replacen("| queued |", "| in progress |", 1);
        fs::write(ws.join("02_tasks.md"), &busy).unwrap();
        let running = BOARD_MD.replacen("| queued |", "| running |", 1);
        fs::write(ws.join("02_tasks-p2.md"), &running).unwrap();
        // Not a board name: `main` is 02_tasks.md.
        fs::write(ws.join("02_tasks-main.md"), BOARD_MD).unwrap();
        let t0 = Instant::now();
        let viewer_lock_free = {
            let mut o = owner(&e, t0);
            assert!(!ws.join("board-main.json").exists());
            // A corrupt JSON written after the start pass: the import is its first opener.
            fs::write(ws.join("02_tasks-p3.md"), &busy).unwrap();
            fs::write(ws.join("board-p3.json"), "junk").unwrap();
            o.take_notices();
            let done = o.import_boards().expect("the orchestrator imports");
            let names: Vec<(&str, bool)> =
                done.iter().map(|(f, r)| (f.as_str(), r.is_ok())).collect();
            assert_eq!(
                names,
                [("main", true), ("p2", true), ("p3", true)],
                "{done:?}"
            );
            assert!(ws.join("board-main.json").exists());
            let notes = o.take_notices();
            assert!(
                notes
                    .iter()
                    .any(|n| n.starts_with("board-p3.json: not JSON")),
                "{notes:?}"
            );
            assert!(
                !notes.iter().any(|n| n.contains("run Team: Import Board")),
                "{notes:?}"
            );
            assert!(
                notes
                    .iter()
                    .any(|n| n == "board p2: paused after a restart: T1"),
                "{notes:?}"
            );
            let p2 = o.boards().iter().find(|b| b.feature() == "p2").unwrap();
            assert_eq!(p2.board().unwrap().row("T1").unwrap().status, "paused");
            assert!(matches!(done[1], (_, Ok(2))), "{done:?}");
            // A later pass neither reopens nor reconciles it: T1 stays in progress.
            o.tick(t0 + BOARDS_EVERY * 2);
            let main = o.boards().iter().find(|b| b.feature() == "main").unwrap();
            assert_eq!(
                main.board().unwrap().row("T1").unwrap().status,
                "in progress"
            );
            // Importing again is a no-op at the same revision.
            let again = o.import_boards().unwrap();
            assert!(matches!(again[0], (_, Ok(1))), "{again:?}");
            // A second instance is a viewer and refuses.
            let mut v = Orchestrator::start(&e.repo, &e.paths, t0).unwrap();
            assert_eq!(v.role(), Role::Viewer);
            v.import_boards().is_none()
        };
        assert!(viewer_lock_free);
    }

    #[test]
    fn stalled_workers_reach_the_notice_row() {
        // P2-17 review L4: the watchdog's stalled pids are drained on the UI tick into one
        // notice each.
        let e = env();
        let (mut app, _) = crate::app_tests::test_app(&e.repo);
        app.orch = Runtime::for_test(e.paths.clone());
        let end = Instant::now() + Duration::from_secs(20);
        while !app
            .orch
            .get()
            .is_some_and(|o| o.role() == Role::Orchestrator)
        {
            assert!(Instant::now() < end, "never orchestrated");
            tick(&mut app, Instant::now());
            std::thread::sleep(Duration::from_millis(20));
        }
        app.orch.get_mut().unwrap().stalled.push(424242);
        tick(&mut app, Instant::now());
        let n = crate::slash_tests::notices(&app);
        assert_eq!(n.matches("stopped (pid 424242)").count(), 1, "{n}");
        tick(&mut app, Instant::now());
        let n = crate::slash_tests::notices(&app);
        assert_eq!(n.matches("pid 424242").count(), 1, "drained once: {n}");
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
        fs::write(e.repo.join(".ai-dev-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
        {
            let lock = acquired(&e.repo);
            BoardStore::open(&e.repo, "main", Access::Owner(lock)).unwrap();
        }
        let t0 = Instant::now();
        let mut o = owner(&e, t0);
        o.take_notices();
        // A writer holds the workspace lock (as a long tool write would).
        let ws = fs::File::open(e.repo.join(".ai-dev-team/workspace")).unwrap();
        rustix::fs::flock(&ws, rustix::fs::FlockOperation::LockExclusive).unwrap();
        fs::write(
            e.repo.join(".ai-dev-team/workspace/02_tasks.md"),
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
        let md = e.repo.join(".ai-dev-team/workspace/02_tasks.md");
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
        fs::create_dir_all(plain.join(".ai-dev-team")).unwrap();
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

    #[test]
    fn a_leader_question_goes_when_its_grant_is_revoked_or_its_process_dies() {
        // review_P2-final M1 through the runtime: the server's end of a leader session drops
        // its question from the book the Board tab shows.
        let e = env();
        let t0 = Instant::now();
        let mut o = owner(&e, t0);
        let env = o.tools().unwrap().clone();
        let a = o.server().unwrap().issue(mcp::Role::Leader).unwrap();
        let b = o.server().unwrap().issue(mcp::Role::Leader).unwrap();
        // Two leader runs, grants 0 and 1, each with a question.
        env.asks()
            .ask(&mcp::leader_key(0), AskTarget::User, "from A?")
            .unwrap();
        env.asks()
            .ask(&mcp::leader_key(1), AskTarget::User, "from B?")
            .unwrap();
        o.tick(t0);
        assert_eq!(o.pending_ask().unwrap().from, "leader");
        assert_eq!(o.pending_ask().unwrap().question, "from A?");
        // A's tab closes (retire revokes its token): its question goes, B's shows.
        o.server().unwrap().revoke(&a);
        assert!(o.tick(t0));
        assert_eq!(o.pending_ask().unwrap().question, "from B?");
        // B's leader process dies with its tab still open: reaped on the next board pass.
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        assert!(o.server().unwrap().bind_root(&b, child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
        o.tick(t0 + BOARDS_EVERY);
        assert!(o.pending_ask().is_none());
        assert!(env.asks().open_for(AskTarget::User).is_empty());
    }

    #[test]
    fn a_stopped_runtime_lets_the_lock_go_while_a_call_thread_still_holds_it() {
        // review_P2-final L1: a call in flight keeps the tools (and the lock) alive.
        let e = env();
        fs::write(e.repo.join(".ai-dev-team/workspace/02_tasks.md"), BOARD_MD).unwrap();
        let o = owner(&e, Instant::now());
        let held = Arc::clone(o.lock().unwrap());
        let mut store =
            BoardStore::open(&e.repo, "main", Access::Owner(Arc::clone(&held))).unwrap();
        drop(o);
        assert!(!held.held());
        // The next runtime orchestrates at once (no PROBE_EVERY wait as a viewer)...
        let next = owner(&e, Instant::now());
        assert_eq!(next.role(), Role::Orchestrator);
        // ...and the old call's writes are refused.
        let err = store
            .update(|b| b.rows[0].status = "done".into())
            .unwrap_err();
        assert!(matches!(err, store::StoreError::Released), "{err}");
        let main = next
            .boards()
            .iter()
            .find(|b| b.feature() == "main")
            .unwrap();
        assert_eq!(main.board().unwrap().row("T1").unwrap().status, "queued");
    }

    #[test]
    fn the_run_dir_sweep_removes_only_dead_owners_files() {
        // review_P2-final L2, QC D4.
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let me = std::process::id();
        let mut live = Command::new("sleep").arg("30").spawn().unwrap();
        let dead: u32 = 7_999_999; // above pid_max (at most 2^22): never a live process
        let names = [
            format!("{dead}.leader-1.json"),
            format!("{me}.leader-2.json"),
            format!("{}.leader-3.json", live.id()),
            format!("worker-{dead}-5b0c2f3e-8d41-4c7a-9e2b-1f6a7c3d9e10.mcp.json"),
            format!("worker-{dead}-5b0c2f3e-8d41-4c7a-9e2b-1f6a7c3d9e10.settings.json"),
            format!("worker-{me}-6b0c2f3e-8d41-4c7a-9e2b-1f6a7c3d9e10.mcp.json"),
            format!(
                "worker-{}-7b0c2f3e-8d41-4c7a-9e2b-1f6a7c3d9e10.mcp.json",
                live.id()
            ),
            // The older name: kept while young.
            "worker-12345678-8d41-4c7a-9e2b-1f6a7c3d9e10.mcp.json".to_owned(),
            "notes.txt".to_owned(),
        ];
        for n in &names {
            fs::write(dir.join(n), "{}").unwrap();
        }
        // A link with a dead owner's name is never followed or removed.
        let target = d.path().join("target.json");
        fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, dir.join(format!("{dead}.leader-9.json"))).unwrap();
        // A socket nobody listens on, and one that answers.
        let stale = dir.join(format!("{dead}.sock"));
        drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
        let alive = dir.join(format!("{}.sock", live.id()));
        let _listener = std::os::unix::net::UnixListener::bind(&alive).unwrap();
        // A grant's overrides snapshot: a dead owner's goes, a live or own one stays, and a
        // dead owner's name on a link to a file outside the run dir is left, link and target.
        let snap = |pid: u32, n: u32| format!("{pid}.leader-{n}-overrides.md");
        for (pid, n) in [(dead, 4), (me, 5), (live.id(), 6)] {
            fs::write(dir.join(snap(pid, n)), "# overrides").unwrap();
        }
        let outside = tempfile::tempdir().unwrap();
        let foreign = outside.path().join("rules.md");
        fs::write(&foreign, "keep").unwrap();
        std::os::unix::fs::symlink(&foreign, dir.join(snap(dead, 7))).unwrap();
        let now = std::time::SystemTime::now();
        assert_eq!(sweep_run_dir(dir, me, now), 5);
        assert!(!dir.join(snap(dead, 4)).exists());
        assert!(dir.join(snap(me, 5)).exists() && dir.join(snap(live.id(), 6)).exists());
        assert!(fs::symlink_metadata(dir.join(snap(dead, 7))).is_ok());
        assert_eq!(fs::read_to_string(&foreign).unwrap(), "keep");
        let left = |n: &str| dir.join(n).exists();
        assert!(!left(&names[0]) && !left(&names[3]) && !left(&names[4]));
        assert!(!stale.exists());
        for n in &names[5..] {
            assert!(left(n), "{n}");
        }
        assert!(left(&names[1]) && left(&names[2]) && alive.exists());
        assert!(fs::symlink_metadata(dir.join(format!("{dead}.leader-9.json"))).is_ok());
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        // An old-format file past the wall limit goes.
        let later = now + STALE_RUN_FILE + Duration::from_secs(1);
        assert_eq!(sweep_run_dir(dir, me, later), 1);
        assert!(!left(&names[7]));
        live.kill().unwrap();
        live.wait().unwrap();
    }

    #[test]
    fn a_markdown_board_with_no_json_and_no_row_in_progress_is_imported_by_the_runtime() {
        // QC D1 (AC-O1): no command needed; a busy one is told once and left to the command.
        let e = env();
        let ws = e.repo.join(".ai-dev-team/workspace");
        fs::write(ws.join("02_tasks-x.md"), BOARD_MD).unwrap();
        let busy = BOARD_MD.replacen("| queued |", "| in progress |", 1);
        fs::write(ws.join("02_tasks-y.md"), &busy).unwrap();
        let t0 = Instant::now();
        let mut o = owner(&e, t0);
        assert!(ws.join("board-x.json").exists());
        assert!(!ws.join("board-y.json").exists());
        assert!(o.boards().iter().any(|b| b.feature() == "x"));
        let notes = o.take_notices();
        assert!(
            notes
                .iter()
                .any(|n| n == "board x: imported from 02_tasks-x.md"),
            "{notes:?}"
        );
        assert_eq!(
            notes
                .iter()
                .filter(|n| n.contains("run Team: Import Board"))
                .count(),
            1,
            "{notes:?}"
        );
        // The busy board edited again: tried again, not told again.
        fs::write(ws.join("02_tasks-y.md"), format!("{busy}\n")).unwrap();
        o.tick(t0 + BOARDS_EVERY);
        assert!(!o.take_notices().iter().any(|n| n.contains("Import Board")));
        // Its rows done: imported on the next change.
        fs::write(ws.join("02_tasks-y.md"), BOARD_MD).unwrap();
        o.tick(t0 + BOARDS_EVERY * 2);
        assert!(ws.join("board-y.json").exists());
        // A viewer imports nothing.
        fs::write(ws.join("02_tasks-z.md"), BOARD_MD).unwrap();
        let mut v = Orchestrator::start(&e.repo, &e.paths, t0).unwrap();
        assert_eq!(v.role(), Role::Viewer);
        v.tick(t0 + BOARDS_EVERY);
        assert!(!ws.join("board-z.json").exists());
    }

    #[test]
    fn git_in_drops_every_outer_git_variable() {
        // review_P2-final L5: heavy's local.md lookup runs git through this.
        let vars = [
            ("GIT_DIR".into(), "/elsewhere/.git".into()),
            ("GIT_WORK_TREE".into(), "/elsewhere".into()),
            ("HOME".into(), "/home/u".into()),
        ];
        let cmd = git_in_env(Path::new("/repo"), vars);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&(std::ffi::OsStr::new("GIT_DIR"), None)));
        assert!(envs.contains(&(std::ffi::OsStr::new("GIT_WORK_TREE"), None)));
        assert!(!envs.iter().any(|(k, _)| *k == "HOME"));
        let args: Vec<_> = cmd.get_args().collect();
        assert!(args.contains(&std::ffi::OsStr::new("core.fsmonitor=false")));
    }
}
