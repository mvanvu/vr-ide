//! Headless workers (Step B, AC-O6): the argv, settings and supervision of one `claude -p` worker
//! for one task (SEC-O8, SEC-O9, SEC-O5).
//!
//! A worker is `claude -p` in stream-json mode, started in its task worktree and nowhere else:
//!
//! ```text
//! claude -p --verbose --input-format stream-json --output-format stream-json
//!        (--session-id <uuid> | --resume <uuid>) --plugin-dir <run's pinned snapshot>
//!        --agent ai-dev-team:<role> --mcp-config <worker cfg> --strict-mcp-config
//!        --settings <worker json> --setting-sources= --permission-prompts none
//!        --permission-mode acceptEdits --model <row model>
//! ```
//!
//! - Everything in it comes from code: the settings json allows exactly the worker's MCP tools
//!   ([`WORKER_TOOLS`]) and a fixed list of light Bash commands ([`settings_json`]); nothing is
//!   read from the user's settings. `--setting-sources=` (empty) loads no user, project or local
//!   settings file, so no user hook, plugin, skill or allow rule reaches the worker; only
//!   `--settings` (flag settings) and managed policy apply (spike, see the P2-12a notes).
//! - Never `--bare` (it drops OAuth) and never `--no-session-persistence` (it breaks resume by id).
//!   `--verbose` is required by claude for `-p --output-format stream-json`.
//! - The MCP config names one stdio server `vr-ide-team`: vr-ide's own `mcp-bridge` with the
//!   worker's token in the server entry's env, never in argv or in claude's own environment.
//! - The process runs below the supervision shim (`vr-ide orch-shim`, P2-0): the shim leads the
//!   process group, carries the wall limit and kills the whole group when vr-ide dies. vr-ide
//!   tracks the group in the [`Watchdog`] (stall detection by output, group kill).
//! - The worker's token is bound to the spawned pid right after the spawn returns, before the
//!   first message is written (mcp.rs `bind_root` contract); a refused binding kills the group.
//! - Resume after a stop or a limit uses `--resume <id>` and sends [`RESUME_PROMPT`], never the
//!   brief again (SEC-T11).
//! - The monitor (P3, [`Worker::spawn_monitor`], SEC-M1) is one more run of this kind, without
//!   the plugin: vr-ide's own prompt ([`MONITOR_PROMPT`]) as `--system-prompt` instead of
//!   `--plugin-dir`/`--agent` (spike P4-S1 (c)), `--permission-mode default`,
//!   `--tools Read,Grep,Glob` and `--add-dir <the run's pinned snapshot>`, cwd = its digest
//!   folder (no task, no worktree), settings that allow only reads of those two folders and
//!   `report_findings`; 10 min stall, 20 min wall, one token per stage.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};
use std::process::{ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, Mode, OFlags};
use serde_json::{Value, json};

use super::board::valid_id;
use super::lifecycle::{self, Started};
use super::mcp::{self, McpServer, Role, Token};
use super::mon_model::Stage;
use super::tools::{monitor_key, worker_key};
use super::watchdog::{Shimmed, SpawnOpts, Tracker, Watchdog};
use crate::ai::spawn;

/// The MCP server name of the team channel; its tools are `mcp__vr-ide-team__<tool>` to claude.
pub const SERVER: &str = "vr-ide-team";

/// The tools a worker may call (plan "Control channel": the worker set).
pub const WORKER_TOOLS: [&str; 4] = ["report_done", "run_heavy", "heavy_status", "ask_leader"];

/// The one MCP tool the monitor may call (SEC-M3); the server refuses every other.
pub const MONITOR_TOOLS: [&str; 1] = ["report_findings"];

/// The monitor's built-in tools (`--tools`): reads only (SEC-M1).
pub const MONITOR_BUILTINS: &str = "Read,Grep,Glob";

/// Denied to the monitor by bare name, which removes the tool from its context.
pub const MONITOR_DENY: [&str; 8] = [
    "Bash",
    "Edit",
    "Write",
    "NotebookEdit",
    "WebFetch",
    "WebSearch",
    "Agent",
    "Skill",
];

/// The monitor's [`WORKER_ENV`] value.
pub const MONITOR_ROLE: &str = "monitor";

/// The monitor's system prompt: vr-ide's own text, never the plugin's (D118-2).
pub const MONITOR_PROMPT: &str = include_str!("../../../../assets/monitor/monitor.md");

/// A monitor silent this long counts as stalled and its group is stopped (SEC-M11).
pub const MONITOR_STALL: Duration = Duration::from_secs(10 * 60);
/// The shim's wall limit for one monitor stage (SEC-M11).
pub const MONITOR_WALL: Duration = Duration::from_secs(20 * 60);

/// The longest scan id (`[A-Za-z0-9][A-Za-z0-9-]*`).
pub const MAX_SCAN_ID: usize = 32;

/// The first message of a resumed worker: the brief is already in its conversation.
pub const RESUME_PROMPT: &str = "Continue your task from where it stopped. Do not start it over; \
     the brief and your earlier work are already in this conversation.";

/// A worker silent this long counts as stalled and its group is stopped.
pub const DEFAULT_STALL: Duration = Duration::from_secs(15 * 60);
/// The shim's wall limit for one worker run.
pub const DEFAULT_WALL: Duration = Duration::from_secs(4 * 3600);
/// SIGTERM → SIGKILL for a worker group.
pub const DEFAULT_GRACE: Duration = Duration::from_secs(20);
/// The per-call limit claude keeps for the team server (ms); vr-ide answers within 50 s.
pub const MCP_TIMEOUT_MS: u64 = 120_000;

/// The largest brief or message written to a worker's stdin.
pub const MAX_MESSAGE: usize = 256 * 1024;
/// The largest stream-json line read from a worker; a longer line is dropped.
pub const MAX_LINE: usize = 1024 * 1024;
/// The stderr tail kept for the exit report.
pub const STDERR_TAIL: usize = 16 * 1024;

// ---------------------------------------------------------------- typed inputs

pub use super::mcp::Agent;

impl Agent {
    /// The `--agent` value: claude names a plugin agent `<plugin>:<name>` and matches it exactly
    /// first (a bare name would also match any other plugin's `*:<name>`). A task worker runs
    /// on its run's ai-dev-team snapshot (D124); the monitor has no agent (its prompt is
    /// [`MONITOR_PROMPT`]).
    pub fn agent_id(self) -> String {
        format!("{}:{}", crate::ai::spawn::PLUGIN_NAME, self.name())
    }
}

/// A conversation id: a canonical lowercase UUID.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionId(String);

impl SessionId {
    /// A new random (version 4) id.
    pub fn generate() -> io::Result<SessionId> {
        let mut b = [0u8; 16];
        let mut filled = 0;
        while filled < b.len() {
            match rustix::rand::getrandom(&mut b[filled..], rustix::rand::GetRandomFlags::empty()) {
                Ok(n) => filled += n,
                Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
        Ok(SessionId(format!(
            "{}-{}-{}-{}-{}",
            &h[0..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..32]
        )))
    }

    /// A stored id (board runtime field); only the canonical form.
    pub fn parse(s: &str) -> Option<SessionId> {
        crate::ai::usage::valid_session_id(s).then(|| SessionId(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A model name from the board row (`opus`, `sonnet`, `claude-opus-5-5`, `opus[1m]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model(String);

impl Model {
    pub fn parse(s: &str) -> Option<Model> {
        let ok = (1..=64).contains(&s.len())
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-[]".contains(&b));
        ok.then(|| Model(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A cargo package the worker may check and format (its row's crate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateName(String);

impl CrateName {
    pub fn parse(s: &str) -> Option<CrateName> {
        let ok = (1..=64).contains(&s.len())
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        ok.then(|| CrateName(s.to_owned()))
    }

    /// The crates a row's files live in: `crates/<name>/...` → `<name>` (the folder is the
    /// package name in this layout), each once, in order.
    pub fn of_files<S: AsRef<str>>(files: &[S]) -> Vec<CrateName> {
        let mut out: Vec<CrateName> = Vec::new();
        for f in files {
            let mut parts = f.as_ref().split('/');
            if parts.next() != Some("crates") {
                continue;
            }
            let (Some(name), Some(_)) = (parts.next(), parts.next()) else {
                continue;
            };
            if let Some(c) = CrateName::parse(name)
                && !out.contains(&c)
            {
                out.push(c);
            }
        }
        out
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How a worker run begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// A new conversation: `--session-id`, the brief as the first message.
    New { brief: String },
    /// The stored conversation after a stop or a limit: `--resume`, [`RESUME_PROMPT`] only.
    Resume,
}

/// One worker of one task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerSpec {
    pub task_id: String,
    pub agent: Agent,
    /// `<repo>/.claude/worktrees/<task_id>` (the worker's cwd, the only place it edits).
    pub worktree: PathBuf,
    /// The crates its light Bash commands may name (at least one).
    pub crates: Vec<CrateName>,
    pub model: Model,
    pub session: SessionId,
}

impl WorkerSpec {
    /// The worker of a task `start_task` has just started (its worktree from the board).
    pub fn for_started(
        started: &Started,
        agent: Agent,
        crates: Vec<CrateName>,
        model: Model,
        session: SessionId,
    ) -> WorkerSpec {
        WorkerSpec {
            task_id: started.id.clone(),
            agent,
            worktree: started.worktree.clone(),
            crates,
            model,
            session,
        }
    }

    /// The MCP role the worker's token is issued for: [`Started::worker_role`] of its task with
    /// its agent (also for a resume, which has no `Started`, only the stored row).
    pub fn role(&self) -> Role {
        Role::Worker {
            task_id: self.task_id.clone(),
            worktree: self.worktree.clone(),
            agent: self.agent,
        }
    }

    /// The key of its ask and heavy budgets (`worker:<task>:<agent>`), the same the tools use.
    pub fn session_key(&self) -> String {
        worker_key(&self.task_id, self.agent)
    }
}

/// Whether `s` can be a scan id: 1..=[`MAX_SCAN_ID`] of `A-Z a-z 0-9 -`, not starting with `-`.
pub fn valid_scan_id(s: &str) -> bool {
    (1..=MAX_SCAN_ID).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// One stage of one scan of the monitor worker (P3 M5a, AC-M5): no task and no worktree; its
/// cwd is the stage's private digest folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorSpec {
    pub scan_id: String,
    pub stage: Stage,
    /// `<run>/monitor/<scan id>-<stage>`: absolute, a real 0700 folder of this user.
    pub digest: PathBuf,
    pub session: SessionId,
}

impl MonitorSpec {
    /// Chosen by code from the stage (USER-13): the scan judges leads (sonnet), the draft writes
    /// rule text (opus).
    pub fn model(&self) -> Model {
        Model(
            match self.stage {
                Stage::Scan => "sonnet",
                Stage::Draft => "opus",
            }
            .to_owned(),
        )
    }

    /// The MCP role of this stage's token.
    pub fn role(&self) -> Role {
        Role::Monitor {
            scan_id: self.scan_id.clone(),
            stage: self.stage,
        }
    }

    /// `monitor:<scan id>:<stage>`, the key the tools use.
    pub fn session_key(&self) -> String {
        monitor_key(&self.scan_id, self.stage)
    }
}

// ---------------------------------------------------------------- argv and files

/// The light Bash commands a worker may run (exact rules; heavy work only through run_heavy).
pub fn bash_rules(crates: &[CrateName]) -> Vec<String> {
    let mut v = Vec::new();
    for c in crates {
        let c = c.as_str();
        v.push(format!("Bash(cargo check -p {c})"));
        v.push(format!("Bash(cargo check -p {c} --all-targets)"));
        v.push(format!("Bash(cargo fmt -p {c})"));
        v.push(format!("Bash(cargo fmt -p {c} -- --check)"));
    }
    // `git diff <a> <b>` with a path outside the worktree turns into `--no-index` on its own and
    // reads any file, even `git diff HEAD ../x` once the worktree holds a file named HEAD
    // (review_P2-12a F2, R1-1): diff takes paths only after an explicit `--`, where every
    // argument is a pathspec and git refuses paths outside the repository.
    for r in [
        "git status",
        "git status *",
        "git diff",
        "git diff --stat",
        "git diff --cached",
        "git diff --cached -- *",
        "git diff HEAD",
        "git diff HEAD -- *",
        "git log",
        "git log *",
    ] {
        v.push(format!("Bash({r})"));
    }
    v
}

/// Bash forms denied even when an allow rule matches: `--output` writes a file anywhere,
/// `--no-index` reads one.
pub const DENY: [&str; 2] = ["Bash(git *--output*)", "Bash(git *--no-index*)"];

/// Set (to the worker's role: `developer`, `reviewer` or `qc`) in a worker session's settings
/// `env` only, so the team guard tells a worker
/// from the leader (P2-10b); every other spawn of vr-ide removes an inherited one
/// (`ai::spawn::internal_vars`).
pub const WORKER_ENV: &str = "AI_DEV_TEAM_WORKER";

/// The worker's `--settings` json, from code only (SEC-O9): `permissions.allow` = its MCP tools
/// and [`bash_rules`]; [`DENY`] denied; bypass mode disabled; `env` marks the session (and its
/// hook processes) as a worker of `agent`'s role ([`WORKER_ENV`]).
pub fn settings_json(crates: &[CrateName], agent: Agent) -> Value {
    let mut allow: Vec<String> = WORKER_TOOLS
        .iter()
        .map(|t| format!("mcp__{SERVER}__{t}"))
        .collect();
    allow.extend(bash_rules(crates));
    json!({
        "permissions": {
            "allow": allow,
            "deny": DENY,
            "disableBypassPermissionsMode": "disable",
        },
        "env": { WORKER_ENV: agent.name() },
    })
}

/// `Read(//<dir>/**)`: the absolute-path form of a Read rule (`/<path>` alone would be relative
/// to the settings source); Read rules also scope Grep and Glob. Refused for a path that is not
/// absolute and plain, not UTF-8, or holds a character a rule would read as a pattern.
fn read_rule(dir: &Path) -> Result<String, WorkerError> {
    let bad = || WorkerError::Invalid(format!("{} cannot be named in a read rule", dir.display()));
    let s = dir.to_str().ok_or_else(bad)?;
    let plain = dir.is_absolute()
        && dir
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    let special = s
        .chars()
        .any(|c| c.is_control() || "*?[]{}()\\!".contains(c));
    if !plain || special || s.ends_with('/') {
        return Err(bad());
    }
    Ok(format!("Read(/{s}/**)"))
}

/// The monitor's `--settings` json, from code only (SEC-M1): reads of its digest folder and
/// of the run's pinned snapshot, `report_findings`; every write, shell, web and agent tool
/// denied by name; bypass mode disabled; `env` marks the session as the monitor.
pub fn monitor_settings_json(digest: &Path, snapshot: &Path) -> Result<Value, WorkerError> {
    let mut allow = vec![read_rule(digest)?, read_rule(snapshot)?];
    allow.extend(MONITOR_TOOLS.iter().map(|t| format!("mcp__{SERVER}__{t}")));
    Ok(json!({
        "permissions": {
            "allow": allow,
            "deny": MONITOR_DENY,
            "disableBypassPermissionsMode": "disable",
        },
        "env": { WORKER_ENV: MONITOR_ROLE },
    }))
}

/// The worker's `--mcp-config`: one stdio server, vr-ide's bridge, the token in its env.
pub fn mcp_config_json(vr_ide: &Path, socket: &Path, token: &Token) -> Result<Value, WorkerError> {
    let utf8 = |p: &Path| {
        p.to_str()
            .map(str::to_owned)
            .ok_or_else(|| WorkerError::Invalid(format!("{} is not UTF-8", p.display())))
    };
    Ok(json!({
        "mcpServers": {
            SERVER: {
                "type": "stdio",
                "command": utf8(vr_ide)?,
                "args": [crate::cli::MCP_BRIDGE_CMD, crate::cli::MCP_SOCKET_FLAG, utf8(socket)?],
                "env": {mcp::TOKEN_ENV: token.hex()},
                "timeout": MCP_TIMEOUT_MS,
            }
        }
    }))
}

/// The paths one run passes to claude.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFiles {
    /// The run's pinned ai-dev-team snapshot: a task worker's `--plugin-dir`, the monitor's
    /// read-only `--add-dir`.
    pub plugin_dir: PathBuf,
    pub mcp_config: PathBuf,
    pub settings: PathBuf,
}

/// claude's arguments (after the program) for one run.
pub fn claude_args(spec: &WorkerSpec, start: &Start, files: &RunFiles) -> Vec<OsString> {
    let mut v: Vec<OsString> = Vec::new();
    let mut push = |s: &OsStr| v.push(s.to_owned());
    for a in [
        "-p",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
    ] {
        push(OsStr::new(a));
    }
    push(OsStr::new(match start {
        Start::New { .. } => "--session-id",
        Start::Resume => "--resume",
    }));
    push(OsStr::new(spec.session.as_str()));
    push(OsStr::new("--plugin-dir"));
    push(files.plugin_dir.as_os_str());
    push(OsStr::new("--agent"));
    push(OsStr::new(&spec.agent.agent_id()));
    push(OsStr::new("--mcp-config"));
    push(files.mcp_config.as_os_str());
    push(OsStr::new("--strict-mcp-config"));
    push(OsStr::new("--settings"));
    push(files.settings.as_os_str());
    for a in [
        "--setting-sources=",
        "--permission-prompts",
        "none",
        "--permission-mode",
        "acceptEdits",
        "--model",
    ] {
        push(OsStr::new(a));
    }
    push(OsStr::new(spec.model.as_str()));
    v
}

/// The monitor's claude arguments: the worker's shape (always a new conversation: one token
/// and one run per stage) without the plugin: [`MONITOR_PROMPT`] as the system prompt instead
/// of `--plugin-dir`/`--agent`, `--permission-mode default`, the read-only built-ins and the
/// run's pinned snapshot (`files.plugin_dir`) as the one extra working directory.
pub fn monitor_claude_args(spec: &MonitorSpec, files: &RunFiles) -> Vec<OsString> {
    let mut v: Vec<OsString> = Vec::new();
    let mut push = |s: &OsStr| v.push(s.to_owned());
    for a in [
        "-p",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--session-id",
    ] {
        push(OsStr::new(a));
    }
    push(OsStr::new(spec.session.as_str()));
    push(OsStr::new("--system-prompt"));
    push(OsStr::new(MONITOR_PROMPT));
    push(OsStr::new("--mcp-config"));
    push(files.mcp_config.as_os_str());
    push(OsStr::new("--strict-mcp-config"));
    push(OsStr::new("--settings"));
    push(files.settings.as_os_str());
    for a in [
        "--setting-sources=",
        "--permission-prompts",
        "none",
        "--permission-mode",
        "default",
        "--tools",
        MONITOR_BUILTINS,
        // Variadic in claude: the next argument is a flag, so it takes exactly the snapshot.
        "--add-dir",
    ] {
        push(OsStr::new(a));
    }
    push(files.plugin_dir.as_os_str());
    push(OsStr::new("--model"));
    push(OsStr::new(spec.model().as_str()));
    v
}

/// claude with `args` below the supervision shim ([`Watchdog::command`], P2-0: the shim
/// watches this process, keeps the wall limit and takes the group down with it), in `cwd`,
/// with [`child_env`] only (no inherited variable survives), all three stdio piped. Start it
/// with [`Watchdog::spawn_shimmed`].
fn shimmed(env: &WorkerEnv, args: Vec<OsString>, cwd: &Path, wall: Duration) -> Shimmed {
    let mut argv: Vec<OsString> = vec![env.claude.clone().into_os_string()];
    argv.extend(args);
    let mut cmd = Watchdog::command(&argv, Some(wall), env.limits.grace);
    // Not env_clear: that would also drop what the shim command itself carries.
    for (k, _) in std::env::vars_os() {
        cmd.env_remove(k);
    }
    cmd.envs(child_env(&env.base_env))
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// The worker's command: [`claude_args`] in the task worktree with the env's wall limit.
pub fn worker_command(
    env: &WorkerEnv,
    spec: &WorkerSpec,
    start: &Start,
    files: &RunFiles,
) -> Shimmed {
    shimmed(
        env,
        claude_args(spec, start, files),
        &spec.worktree,
        env.limits.wall,
    )
}

/// The monitor's command: [`monitor_claude_args`] in its digest folder with [`MONITOR_WALL`].
pub fn monitor_command(env: &WorkerEnv, spec: &MonitorSpec, files: &RunFiles) -> Shimmed {
    shimmed(
        env,
        monitor_claude_args(spec, files),
        &spec.digest,
        MONITOR_WALL,
    )
}

/// Whether an agent file's frontmatter (between the first two `---` lines) says `name: <name>`.
pub fn declares_agent(text: &str, name: &str) -> bool {
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return false;
    }
    lines
        .take_while(|l| l.trim_end() != "---")
        .filter_map(|l| l.split_once(':'))
        .any(|(k, v)| k.trim() == "name" && v.trim().trim_matches(['"', '\'']) == name)
}

/// One stream-json user message line (no trailing newline).
pub fn user_message(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
}

/// The child's environment: `base` without vr-ide's own variables (the team token included),
/// `PATH` without relative entries (SEC-8).
pub fn child_env(base: &[(OsString, OsString)]) -> Vec<(OsString, OsString)> {
    let internal = spawn::internal_vars(base.iter().cloned());
    base.iter()
        .filter(|(k, _)| !internal.contains(k))
        .map(|(k, v)| {
            if k == "PATH" {
                (k.clone(), spawn::absolute_path(v))
            } else {
                (k.clone(), v.clone())
            }
        })
        .collect()
}

// ---------------------------------------------------------------- environment

/// The MCP side of a worker: issue, bind and revoke its session token. [`McpServer`] in vr-ide.
pub trait Sessions: Send + Sync {
    fn socket_path(&self) -> PathBuf;
    fn issue(&self, role: Role) -> io::Result<Token>;
    /// Binds the token to the spawned pid (mcp.rs contract: right after the spawn returns).
    fn bind_root(&self, token: &Token, pid: u32) -> bool;
    fn revoke(&self, token: &Token);
}

impl Sessions for McpServer {
    fn socket_path(&self) -> PathBuf {
        McpServer::socket_path(self).to_path_buf()
    }
    fn issue(&self, role: Role) -> io::Result<Token> {
        McpServer::issue(self, role)
    }
    fn bind_root(&self, token: &Token, pid: u32) -> bool {
        lifecycle::bind_worker(self, token, pid).is_ok()
    }
    fn revoke(&self, token: &Token) {
        McpServer::revoke(self, token)
    }
}

/// Stall, wall and grace of worker runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub stall: Duration,
    pub wall: Duration,
    pub grace: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            stall: DEFAULT_STALL,
            wall: DEFAULT_WALL,
            grace: DEFAULT_GRACE,
        }
    }
}

/// What every worker of one orchestrator shares.
#[derive(Clone)]
pub struct WorkerEnv {
    /// The main worktree (canonical); task worktrees are `<repo>/.claude/worktrees/<id>`.
    pub repo: PathBuf,
    /// claude, an absolute path ([`resolve_claude`]).
    pub claude: PathBuf,
    /// vr-ide's executable for the bridge entry (`current_exe`; claude runs it, so not
    /// `/proc/self/exe`).
    pub vr_ide: PathBuf,
    /// vr-ide's state dir.
    pub state_dir: PathBuf,
    /// The team run this worker belongs to (P4-2a, spec Track T item 5): a task worker and a
    /// monitor stage get that run's pinned ai-dev-team snapshot ([`PinnedRun`]); none set,
    /// they do not start.
    /// spawn_agent sets the calling leader's run per spawn and a resume the run of the first
    /// start, so two leaders' workers never share one.
    pub run: Arc<Mutex<Option<PinnedRun>>>,
    /// The MCP run dir (0700, owner-checked); the run files live here.
    pub run_dir: PathBuf,
    /// The environment the child starts from (vr-ide's own, filtered by [`child_env`]).
    pub base_env: Vec<(OsString, OsString)>,
    pub sessions: Arc<dyn Sessions>,
    pub dog: Arc<Watchdog>,
    pub limits: Limits,
    /// The sessions with a run alive: a second run of one session (a resume while the old run
    /// still goes) is refused, it would share its conversation and its run files (F6).
    pub live: Arc<Mutex<HashSet<SessionId>>>,
}

/// The ai-dev-team commit a team run pinned and the source that exports its snapshot. Set when
/// the run's native leader is bound ([`crate::orch::runtime::Orchestrator::pin_run`]).
#[derive(Clone)]
pub struct PinnedRun {
    pub source: crate::ai::plugin_src::PluginSource,
    pub commit: vr_git_write::Oid,
}

impl fmt::Debug for PinnedRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinnedRun")
            .field("commit", &self.commit)
            .finish_non_exhaustive()
    }
}

/// The run's pinned snapshot, verified now (re-exported when missing) with its spawn lock: the
/// commit the run pinned or nothing, never another commit (AC-T2). Blocking (local git, file
/// hashes): workers start on the server's threads, never on the UI thread.
fn run_snapshot(env: &WorkerEnv) -> Result<crate::ai::plugin_src::Snapshot, WorkerError> {
    let Some(run) = lock(&env.run).clone() else {
        return Err(WorkerError::Plugin(
            "no team run has pinned an ai-dev-team snapshot here; start the team again".into(),
        ));
    };
    let commit = run.commit.as_str();
    run.source.snapshot_for(&run.commit).map_err(|e| {
        WorkerError::Plugin(format!(
            "the run's ai-dev-team snapshot {} cannot be used ({e}); the worker does not start \
             on another commit",
            &commit[..commit.len().min(12)]
        ))
    })
}

/// claude on `path` (absolute entries only, SEC-8).
pub fn resolve_claude(path: Option<&OsStr>) -> Option<PathBuf> {
    spawn::resolve(spawn::TEAM_TOOL, path)
}

/// Why a worker did not start.
#[derive(Debug)]
pub enum WorkerError {
    Invalid(String),
    /// The run's pinned ai-dev-team snapshot cannot be used (P4-2a).
    Plugin(String),
    Io(String),
    /// The MCP server did not accept the pid for the token; the process was killed.
    Bind(u32),
}

impl fmt::Display for WorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkerError::Invalid(m) => write!(f, "worker refused: {m}"),
            WorkerError::Plugin(m) => write!(f, "worker refused: {m}"),
            WorkerError::Io(m) => write!(f, "worker could not start: {m}"),
            WorkerError::Bind(pid) => write!(
                f,
                "worker process {pid} could not be bound to its session; it was stopped"
            ),
        }
    }
}

impl std::error::Error for WorkerError {}

fn io_err(what: &str) -> impl Fn(io::Error) -> WorkerError + '_ {
    move |e| WorkerError::Io(format!("{what}: {e}"))
}

/// Checks a spec against the environment before anything is written or started.
pub fn validate(env: &WorkerEnv, spec: &WorkerSpec, start: &Start) -> Result<(), WorkerError> {
    let bad = |m: String| Err(WorkerError::Invalid(m));
    if !valid_id(&spec.task_id) {
        return bad(format!("task id {:?}", spec.task_id));
    }
    if spec.crates.is_empty() {
        return bad("no crate for its light commands".into());
    }
    if let Start::New { brief } = start
        && (brief.trim().is_empty() || brief.len() > MAX_MESSAGE)
    {
        return bad(format!(
            "the brief must hold 1..={MAX_MESSAGE} bytes of text"
        ));
    }
    if !env.claude.is_absolute() || !env.vr_ide.is_absolute() || !env.repo.is_absolute() {
        return bad("claude, vr-ide and the repo must be absolute paths".into());
    }
    // cwd is always the task worktree: exactly <repo>/.claude/worktrees/<id>, a real folder
    // reached through no symbolic link.
    let want = env
        .repo
        .join(".claude")
        .join("worktrees")
        .join(&spec.task_id);
    let plain = spec
        .worktree
        .components()
        .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    if !plain || spec.worktree != want {
        return bad(format!(
            "{} is not the worktree of task {}",
            spec.worktree.display(),
            spec.task_id
        ));
    }
    let real = std::fs::canonicalize(&spec.worktree).ok();
    let is_dir = std::fs::symlink_metadata(&spec.worktree).is_ok_and(|m| m.is_dir());
    if !is_dir || real.as_deref() != Some(want.as_path()) {
        return bad(format!(
            "{} is not a real folder (missing or reached through a link)",
            spec.worktree.display()
        ));
    }
    mcp::check_run_dir(&env.run_dir).map_err(|e| WorkerError::Invalid(format!("{e}")))?;
    Ok(())
}

/// Checks a monitor stage against the environment before anything is written or started.
pub fn validate_monitor(
    env: &WorkerEnv,
    spec: &MonitorSpec,
    brief: &str,
) -> Result<(), WorkerError> {
    let bad = |m: String| Err(WorkerError::Invalid(m));
    if !valid_scan_id(&spec.scan_id) {
        return bad(format!("scan id {:?}", spec.scan_id));
    }
    if brief.trim().is_empty() || brief.len() > MAX_MESSAGE {
        return bad(format!(
            "the brief must hold 1..={MAX_MESSAGE} bytes of text"
        ));
    }
    if !env.claude.is_absolute() || !env.vr_ide.is_absolute() {
        return bad("claude and vr-ide must be absolute paths".into());
    }
    // The digest folder is the monitor's cwd and read scope: absolute and plain, a real folder
    // reached through no link, this user's and 0700 (nobody else can put text in it).
    read_rule(&spec.digest)?;
    let real = std::fs::canonicalize(&spec.digest).ok();
    let meta = std::fs::symlink_metadata(&spec.digest).ok();
    let private = meta.as_ref().is_some_and(|m| {
        use std::os::unix::fs::MetadataExt;
        m.is_dir() && m.uid() == super::peer::euid() && m.mode() & 0o777 == 0o700
    });
    if !private || real.as_deref() != Some(spec.digest.as_path()) {
        return bad(format!(
            "{} is not a private real folder (missing, reached through a link, or not 0700)",
            spec.digest.display()
        ));
    }
    mcp::check_run_dir(&env.run_dir).map_err(|e| WorkerError::Invalid(format!("{e}")))?;
    // Only the digest folder mon_digest writes for this stage: `<run>/monitor/<scan id>-<stage>`
    // under this environment's checked run dir, the `monitor` folder a real 0700 folder of this
    // user. No caller can point the monitor's cwd and read scope at another private folder.
    let monitor = std::fs::canonicalize(&env.run_dir)
        .ok()
        .map(|r| r.join(super::mon_digest::MONITOR_DIR));
    let parent = spec.digest.parent();
    let parent_private = parent
        .and_then(|p| std::fs::symlink_metadata(p).ok())
        .is_some_and(|m| {
            use std::os::unix::fs::MetadataExt;
            m.is_dir() && m.uid() == super::peer::euid() && m.mode() & 0o777 == 0o700
        });
    let name = super::mon_digest::folder_name(&spec.scan_id, spec.stage).ok();
    let named = name.as_deref() == spec.digest.file_name().and_then(|n| n.to_str());
    if monitor.as_deref() != parent || !parent_private || !named {
        return bad(format!(
            "{} is not this stage's digest folder <run>/{}/<scan id>-<stage>",
            spec.digest.display(),
            super::mon_digest::MONITOR_DIR
        ));
    }
    Ok(())
}

/// A 0600 file in the checked run dir, created new (a leftover of the same name is unlinked
/// first, never followed).
fn write_run_file(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let d: OwnedFd = rustix::fs::open(
        dir,
        OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = match rustix::fs::openat(&d, name, flags, Mode::from_raw_mode(0o600)) {
        Err(rustix::io::Errno::EXIST) => {
            rustix::fs::unlinkat(&d, name, AtFlags::empty())?;
            rustix::fs::openat(&d, name, flags, Mode::from_raw_mode(0o600))?
        }
        r => r?,
    };
    let mut f = std::fs::File::from(fd);
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(dir.join(name))
}

fn remove_run_file(dir: &Path, name: &str) {
    if let Ok(d) = rustix::fs::open(
        dir,
        OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        let _ = rustix::fs::unlinkat(&d, name, AtFlags::empty());
    }
}

/// `worker-<vr-ide pid>-<session>.{mcp,settings}.json`: the pid lets a later start remove the
/// files of a vr-ide that died before its supervisors could (QC D4, `runtime::sweep_run_dir`).
fn run_file_names(session: &SessionId) -> [String; 2] {
    let pid = std::process::id();
    [
        format!("worker-{pid}-{}.mcp.json", session.as_str()),
        format!("worker-{pid}-{}.settings.json", session.as_str()),
    ]
}

// ---------------------------------------------------------------- the running worker

/// How a worker run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerExit {
    /// Exit code, 128 + signal, 124 when the shim's wall limit fired.
    pub code: i32,
    /// No output for the stall limit: the watchdog stopped its group.
    pub stalled: bool,
    /// vr-ide stopped its group (stall, stop, kill).
    pub killed: bool,
    /// The last [`STDERR_TAIL`] bytes of stderr.
    pub stderr_tail: String,
}

#[derive(Default)]
struct ExitSlot {
    exit: Mutex<Option<WorkerExit>>,
    done: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A started worker. Dropping it before it exited stops its group.
pub struct Worker {
    pid: u32,
    session: SessionId,
    key: String,
    tracker: Tracker,
    input: Input,
    lines: Receiver<String>,
    exit: Arc<ExitSlot>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for Worker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Worker")
            .field("pid", &self.pid)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

/// A worker's stdin, shared apart from the [`Worker`], so a message never waits for whoever
/// holds the worker (a kill, the reader) and the reader never waits for a write (P2-0b).
#[derive(Clone)]
pub struct Input(Arc<Mutex<Option<ChildStdin>>>);

impl Input {
    /// Writes one user message; refused when it is too large or input is closed.
    pub fn send(&self, text: &str) -> Result<(), WorkerError> {
        if text.is_empty() || text.len() > MAX_MESSAGE {
            return Err(WorkerError::Invalid(format!(
                "a message holds 1..={MAX_MESSAGE} bytes"
            )));
        }
        let mut input = lock(&self.0);
        let Some(w) = input.as_mut() else {
            return Err(WorkerError::Invalid("the worker's input is closed".into()));
        };
        let mut line = user_message(text);
        line.push('\n');
        w.write_all(line.as_bytes())
            .and_then(|()| w.flush())
            .map_err(io_err("writing to the worker"))
    }

    /// Closes stdin: claude ends once its current turn is done.
    pub fn close(&self) {
        lock(&self.0).take();
    }
}

struct Spawned {
    pid: u32,
    tracker: Tracker,
    input: ChildStdin,
}

impl Worker {
    /// Starts the worker: issue its token, write its run files, verify the plugin copy, spawn
    /// below the shim in its worktree, bind the token to the pid, then write the first message.
    /// The process is spawned and waited on by one supervisor thread (PDEATHSIG is per thread).
    pub fn spawn(env: &WorkerEnv, spec: &WorkerSpec, start: Start) -> Result<Worker, WorkerError> {
        validate(env, spec, &start)?;
        Worker::spawn_job(
            env,
            Job::Task {
                spec: spec.clone(),
                start,
            },
        )
    }

    /// Starts one monitor stage (P3 M5a, SEC-M1): the same steps as [`Worker::spawn`], read-only
    /// in its digest folder, with `brief` as its first message and the monitor's stall and wall
    /// limits (10 and 20 minutes). A stage never resumes: a retry is a new stage spec.
    pub fn spawn_monitor(
        env: &WorkerEnv,
        spec: &MonitorSpec,
        brief: String,
    ) -> Result<Worker, WorkerError> {
        validate_monitor(env, spec, &brief)?;
        Worker::spawn_job(
            env,
            Job::Monitor {
                spec: spec.clone(),
                brief,
            },
        )
    }

    fn spawn_job(env: &WorkerEnv, job: Job) -> Result<Worker, WorkerError> {
        let live = LiveGuard::take(&env.live, job.session())?;
        let (session, key) = (job.session().clone(), job.session_key());
        let (tx_started, rx_started) = mpsc::sync_channel::<Result<Spawned, WorkerError>>(1);
        let (tx_lines, lines) = mpsc::channel::<String>();
        let exit = Arc::new(ExitSlot::default());
        let thread = {
            let env = env.clone();
            let exit = exit.clone();
            std::thread::Builder::new()
                .name(job.thread_name())
                .spawn(move || supervise(env, job, tx_started, tx_lines, exit, live))
                .map_err(io_err("supervisor thread"))?
        };
        let started = match rx_started.recv() {
            Ok(r) => r,
            Err(_) => Err(WorkerError::Io("the supervisor thread ended early".into())),
        };
        let started = match started {
            Ok(s) => s,
            Err(e) => {
                let _ = thread.join();
                return Err(e);
            }
        };
        Ok(Worker {
            pid: started.pid,
            session,
            key,
            tracker: started.tracker,
            input: Input(Arc::new(Mutex::new(Some(started.input)))),
            lines,
            exit,
            thread: Some(thread),
        })
    }

    /// The supervised pid (the shim, leader of the worker's process group).
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn session(&self) -> &SessionId {
        &self.session
    }

    /// Whether the watchdog marked the child stalled (no output for the stall limit).
    pub fn stalled(&self) -> bool {
        self.tracker.is_stalled()
    }

    /// The key of its ask and heavy budgets (see [`session_key`]).
    pub fn session_key(&self) -> &str {
        &self.key
    }

    /// The worker's stream-json stdout, one line per item.
    pub fn lines(&self) -> &Receiver<String> {
        &self.lines
    }

    /// Takes the stream out, for a reader that must not hold the worker while it waits for a
    /// line (P2-0b): a later [`Worker::lines`] sees an ended stream.
    pub fn take_lines(&mut self) -> Receiver<String> {
        std::mem::replace(&mut self.lines, mpsc::channel().1)
    }

    /// The worker's stdin, usable apart from the worker (see [`Input`]).
    pub fn input(&self) -> Input {
        self.input.clone()
    }

    /// The watchdog handle of the supervised pid (its stall flag, P2-0b).
    pub fn tracker(&self) -> Tracker {
        self.tracker.clone()
    }

    /// Writes one user message (agent_send); refused when it is too large or input is closed.
    pub fn send(&self, text: &str) -> Result<(), WorkerError> {
        self.input.send(text)
    }

    /// Closes stdin: claude ends once its current turn is done.
    pub fn close_input(&self) {
        self.input.close();
    }

    /// SIGTERM to its group, SIGKILL after the grace (watchdog tick).
    pub fn stop(&self) -> bool {
        self.tracker.terminate()
    }

    /// SIGKILL to its group now.
    pub fn kill(&self) -> bool {
        self.tracker.kill()
    }

    /// The exit, once the run ended and was reaped.
    pub fn exit(&self) -> Option<WorkerExit> {
        lock(&self.exit.exit).clone()
    }

    /// Waits up to `max` for the exit.
    pub fn wait(&self, max: Duration) -> Option<WorkerExit> {
        let deadline = Instant::now() + max;
        let mut g = lock(&self.exit.exit);
        loop {
            if let Some(e) = g.as_ref() {
                return Some(e.clone());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            g = self
                .exit
                .done
                .wait_timeout(g, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.input.close();
        if self.exit().is_none() {
            self.tracker.kill();
        }
        // The supervisor thread reaps and cleans up on its own; joining could take the grace.
        drop(self.thread.take());
    }
}

/// Undoes what a failed start already did.
struct Cleanup<'a> {
    env: &'a WorkerEnv,
    token: Option<Token>,
    names: [String; 2],
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        if let Some(t) = self.token.take() {
            self.env.sessions.revoke(&t);
        }
        for n in &self.names {
            remove_run_file(&self.env.run_dir, n);
        }
    }
}

/// What one supervised run is: a task worker or a monitor stage.
enum Job {
    Task { spec: WorkerSpec, start: Start },
    Monitor { spec: MonitorSpec, brief: String },
}

impl Job {
    fn session(&self) -> &SessionId {
        match self {
            Job::Task { spec, .. } => &spec.session,
            Job::Monitor { spec, .. } => &spec.session,
        }
    }

    fn session_key(&self) -> String {
        match self {
            Job::Task { spec, .. } => spec.session_key(),
            Job::Monitor { spec, .. } => spec.session_key(),
        }
    }

    fn role(&self) -> Role {
        match self {
            Job::Task { spec, .. } => spec.role(),
            Job::Monitor { spec, .. } => spec.role(),
        }
    }

    fn thread_name(&self) -> String {
        match self {
            Job::Task { spec, .. } => format!("worker-{}", spec.task_id),
            Job::Monitor { spec, .. } => format!("monitor-{}", spec.scan_id),
        }
    }

    /// The task worker's role (developer, reviewer or qc), which its snapshot must declare;
    /// the monitor has none (its prompt is vr-ide's own).
    fn agent(&self) -> Option<Agent> {
        match self {
            Job::Task { spec, .. } => Some(spec.agent),
            Job::Monitor { .. } => None,
        }
    }

    fn stall(&self, env: &WorkerEnv) -> Duration {
        match self {
            Job::Task { .. } => env.limits.stall,
            Job::Monitor { .. } => MONITOR_STALL,
        }
    }

    /// The settings json; the monitor's names the run's snapshot `snapshot`.
    fn settings(&self, snapshot: &Path) -> Result<Value, WorkerError> {
        match self {
            Job::Task { spec, .. } => Ok(settings_json(&spec.crates, spec.agent)),
            Job::Monitor { spec, .. } => monitor_settings_json(&spec.digest, snapshot),
        }
    }

    fn command(&self, env: &WorkerEnv, files: &RunFiles) -> Shimmed {
        match self {
            Job::Task { spec, start } => worker_command(env, spec, start, files),
            Job::Monitor { spec, .. } => monitor_command(env, spec, files),
        }
    }

    /// The first stdin message. A monitor stage's brief gets one more sentence naming the run's
    /// pinned snapshot `snapshot` (its `--add-dir`), so the model reads the rule files there and
    /// nowhere else (P3 M5b).
    fn first_message(&self, snapshot: &Path) -> String {
        match self {
            Job::Task {
                start: Start::New { brief },
                ..
            } => brief.clone(),
            Job::Task {
                start: Start::Resume,
                ..
            } => RESUME_PROMPT.to_owned(),
            Job::Monitor { brief, .. } => monitor_brief(brief, snapshot),
        }
    }
}

/// `brief` plus the sentence that names the read-only snapshot folder of the rule files.
pub fn monitor_brief(brief: &str, snapshot: &Path) -> String {
    format!(
        "{brief}\n\nThe ai-dev-team rule files are in the read-only snapshot folder {}; read rule \
         files only there.",
        snapshot.display()
    )
}

fn supervise(
    env: WorkerEnv,
    job: Job,
    tx_started: mpsc::SyncSender<Result<Spawned, WorkerError>>,
    tx_lines: Sender<String>,
    exit: Arc<ExitSlot>,
    live: LiveGuard,
) {
    let mut cleanup = Cleanup {
        env: &env,
        token: None,
        names: run_file_names(job.session()),
    };
    let r = launch(&env, &job, &mut cleanup);
    let (mut child, first) = match r {
        Ok(v) => v,
        Err(e) => {
            let _ = tx_started.send(Err(e));
            return;
        }
    };
    let tracker = child.tracker();
    let pid = child.pid();
    let stdout = child.child_mut().stdout.take();
    let stderr = child.child_mut().stderr.take();
    let mut stdin = child.child_mut().stdin.take();
    let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let readers = [
        stdout.map(|o| {
            let t = tracker.clone();
            std::thread::spawn(move || read_lines(o, &t, &tx_lines))
        }),
        stderr.map(|e| {
            let t = tracker.clone();
            let tail = tail.clone();
            std::thread::spawn(move || read_tail(e, &t, &tail))
        }),
    ];
    let mut line = user_message(&first);
    line.push('\n');
    let written = stdin
        .as_mut()
        .map(|w| w.write_all(line.as_bytes()).and_then(|()| w.flush()));
    match (stdin, written) {
        (Some(input), Some(Ok(()))) => {
            let _ = tx_started.send(Ok(Spawned {
                pid,
                tracker: tracker.clone(),
                input,
            }));
        }
        (_, w) => {
            tracker.kill();
            let msg = match w {
                Some(Err(e)) => format!("writing the first message: {e}"),
                _ => "no stdin".into(),
            };
            let _ = tx_started.send(Err(WorkerError::Io(msg)));
        }
    }
    let status = child.wait();
    for r in readers.into_iter().flatten() {
        let _ = r.join();
    }
    // The token and the files (the token is in the MCP config) go before anyone learns of the
    // exit, so a resume never meets them.
    drop(cleanup);
    let tail = String::from_utf8_lossy(&lock(&tail)).into_owned();
    let done = match status {
        Ok(e) => WorkerExit {
            code: e.code(),
            stalled: e.stalled,
            killed: e.killed,
            stderr_tail: tail,
        },
        Err(e) => WorkerExit {
            code: 1,
            stalled: false,
            killed: false,
            stderr_tail: format!("{tail}\nwait failed: {e}"),
        },
    };
    // The session is free again before anyone learns of the exit, so a resume right after works.
    drop(live);
    *lock(&exit.exit) = Some(done);
    exit.done.notify_all();
}

/// A session marked alive in [`WorkerEnv::live`] until dropped.
struct LiveGuard {
    set: Arc<Mutex<HashSet<SessionId>>>,
    id: SessionId,
}

impl LiveGuard {
    fn take(
        set: &Arc<Mutex<HashSet<SessionId>>>,
        id: &SessionId,
    ) -> Result<LiveGuard, WorkerError> {
        if !lock(set).insert(id.clone()) {
            return Err(WorkerError::Invalid(format!(
                "session {} is still running; stop it before resuming",
                id.as_str()
            )));
        }
        Ok(LiveGuard {
            set: set.clone(),
            id: id.clone(),
        })
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        lock(&self.set).remove(&self.id);
    }
}

/// Token, run files, the run's snapshot, spawn, bind. Returns the child and its first message.
fn launch(
    env: &WorkerEnv,
    job: &Job,
    cleanup: &mut Cleanup<'_>,
) -> Result<(super::watchdog::Supervised, String), WorkerError> {
    let token = env
        .sessions
        .issue(job.role())
        .map_err(io_err("issuing the session token"))?;
    cleanup.token = Some(token.clone());
    let cfg = mcp_config_json(&env.vr_ide, &env.sessions.socket_path(), &token)?;
    let [mcp_name, settings_name] = run_file_names(job.session());
    let mcp_config = write_run_file(&env.run_dir, &mcp_name, cfg.to_string().as_bytes())
        .map_err(io_err("writing the MCP config"))?;
    // The run's pinned ai-dev-team snapshot is verified now and its spawn lock held until
    // claude has been spawned (SEC-T8): a task worker's `--plugin-dir`, the monitor's read-only
    // `--add-dir` (its prompt is vr-ide's own). The monitor's settings name it, so they are
    // written after it.
    let snap = run_snapshot(env)?;
    let (plugin_dir, team_lock) = (snap.path, snap.lock);
    let settings = serde_json::to_vec_pretty(&job.settings(&plugin_dir)?)
        .map_err(|e| WorkerError::Io(e.to_string()))?;
    let settings = write_run_file(&env.run_dir, &settings_name, &settings)
        .map_err(io_err("writing the settings"))?;
    // claude falls back to its default agent, silently in stream-json mode, when `--agent`
    // names no agent: the snapshot must declare the task worker's role (review_P2-12a F1a).
    if let Some(agent) = job.agent() {
        let name = agent.name();
        let declared =
            std::fs::read_to_string(plugin_dir.join("agents").join(format!("{name}.md")))
                .is_ok_and(|text| declares_agent(&text, name));
        if !declared {
            return Err(WorkerError::Invalid(format!(
                "the ai-dev-team snapshot declares no agent {}",
                agent.agent_id()
            )));
        }
    }
    let files = RunFiles {
        plugin_dir,
        mcp_config,
        settings,
    };
    let mut cmd = job.command(env, &files);
    let opts = SpawnOpts {
        stall_after: Some(job.stall(env)),
        grace: env.limits.grace,
    };
    let child = env
        .dog
        .spawn_shimmed(&mut cmd, opts)
        .map_err(io_err("spawning claude"))?;
    // Contract of bind_root (lifecycle::bind_worker): right after the spawn returns.
    let bound = env.sessions.bind_root(&token, child.pid());
    drop(team_lock);
    if !bound {
        let pid = child.pid();
        drop(child); // kills the group and reaps it
        return Err(WorkerError::Bind(pid));
    }
    Ok((child, job.first_message(&files.plugin_dir)))
}

/// Forwards stream-json lines; any output restarts the stall clock. A line longer than
/// [`MAX_LINE`] is dropped whole.
fn read_lines(out: impl Read, tracker: &Tracker, tx: &Sender<String>) {
    let mut r = BufReader::new(out);
    let mut buf: Vec<u8> = Vec::new();
    let mut overlong = false;
    loop {
        let chunk = match r.fill_buf() {
            Ok([]) => break,
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        tracker.touch();
        let (take, end) = match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (chunk.len(), false),
        };
        if !overlong {
            buf.extend_from_slice(&chunk[..take]);
            if buf.len() > MAX_LINE + 1 {
                overlong = true;
                buf.clear();
            }
        }
        r.consume(take);
        if end {
            if !overlong {
                let text = String::from_utf8_lossy(&buf);
                let text = text.trim_end_matches(['\n', '\r']);
                if !text.is_empty() {
                    let _ = tx.send(text.to_owned());
                }
            }
            buf.clear();
            overlong = false;
        }
    }
}

fn read_tail(mut err: impl Read, tracker: &Tracker, tail: &Mutex<Vec<u8>>) {
    let mut b = [0u8; 4096];
    loop {
        match err.read(&mut b) {
            Ok(0) => break,
            Ok(n) => {
                tracker.touch();
                let mut t = lock(tail);
                t.extend_from_slice(&b[..n]);
                if t.len() > STDERR_TAIL {
                    let cut = t.len() - STDERR_TAIL;
                    t.drain(..cut);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    use vr_core::testutil::tie_to_test;

    const FAKE_CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --probe ] && exit 0
d="$FAKE_DIR"
n=$(( $(cat "$d/count" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$d/count"
printf '%s\n' "$@" > "$d/argv.$n"
printf '%s\0' "$@" > "$d/argv0.$n"
env > "$d/env.$n"
pwd -P > "$d/cwd.$n"
echo "$$" > "$d/pid.$n"
echo "$PPID" > "$d/ppid.$n"
envf=/proc/$PPID/environ
cnt=$(tr '\0' '\n' < "$envf" | sed -n 's/^VR_IDE_ORCH_SHIM_TEST_ARGV=//p')
: > "$d/shimargs.$n"
i=0
while [ "$i" -lt "${cnt:-0}" ]; do
  tr '\0' '\n' < "$envf" | sed -n "s/^VR_IDE_ORCH_SHIM_TEST_ARGV_$i=//p" >> "$d/shimargs.$n"
  i=$((i + 1))
done
prev=
for a in "$@"; do
  case "$prev" in
    --settings) cat "$a" > "$d/settings.$n"; stat -c %a "$a" > "$d/settings_mode.$n" ;;
    --mcp-config) cat "$a" > "$d/mcp.$n"; stat -c %a "$a" > "$d/mcp_mode.$n" ;;
  esac
  prev=$a
done
IFS= read -r line
printf '%s\n' "$line" > "$d/stdin.tmp.$n"
mv "$d/stdin.tmp.$n" "$d/stdin.$n"
echo '{"type":"system","subtype":"init"}'
case "$FAKE_MODE" in
  hang)
    @TEST_WAIT_MAX@ &
    echo $! > "$d/sleeper.$n"
    trap '' TERM
    while @TEST_ALIVE@; do sleep 1; done ;;
  echo)
    while IFS= read -r l; do echo "$l"; done
    exit 0 ;;
  *) echo 'oops' >&2; exit 3 ;;
esac
"#;

    /// Records what the worker asked of the MCP side.
    struct Rec {
        sock: PathBuf,
        fake: PathBuf,
        refuse: bool,
        log: Mutex<Vec<String>>,
        issued: Mutex<Vec<String>>,
    }

    impl Sessions for Rec {
        fn socket_path(&self) -> PathBuf {
            self.sock.clone()
        }
        fn issue(&self, role: Role) -> io::Result<Token> {
            let t = Token::generate()?;
            lock(&self.log).push(format!("issue {role:?}"));
            lock(&self.issued).push(t.hex());
            Ok(t)
        }
        fn bind_root(&self, token: &Token, pid: u32) -> bool {
            let alive = Path::new(&format!("/proc/{pid}")).exists();
            let fed = fs::read_dir(&self.fake).unwrap().any(|e| {
                e.unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("stdin.")
            });
            let last = lock(&self.issued).last() == Some(&token.hex());
            lock(&self.log).push(format!("bind {pid} alive={alive} fed={fed} token={last}"));
            !self.refuse
        }
        fn revoke(&self, token: &Token) {
            let last = lock(&self.issued).last() == Some(&token.hex());
            lock(&self.log).push(format!("revoke token={last}"));
        }
    }

    struct Fx {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        fake: PathBuf,
        env: WorkerEnv,
        spec: WorkerSpec,
        rec: Arc<Rec>,
    }

    fn script(path: &Path, body: &str) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        // A child forked by another test thread may hold a copy of the write fd until its exec:
        // run the script once until that is over, so the real exec never meets ETXTBSY.
        for _ in 0..200 {
            match Command::new(path).arg("--probe").status() {
                Ok(_) => return,
                Err(e) if e.raw_os_error() == Some(rustix::io::Errno::TXTBSY.raw_os_error()) => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("{e}"),
            }
        }
        panic!("{} stays busy", path.display());
    }

    fn fixture_with(mode: &str, refuse: bool) -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let fake = root.join("fake");
        let repo = root.join("repo");
        let wt = repo.join(".claude/worktrees/T1");
        let run = root.join("run");
        let bin = root.join("bin");
        let home = root.join("home");
        for d in [&fake, &wt, &run, &bin, &home.join(".claude")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        // The user's own settings would allow everything: none of it may reach the worker.
        fs::write(
            home.join(".claude/settings.json"),
            r#"{"permissions":{"allow":["Bash(*)","mcp__*"]},"hooks":{"PreToolUse":[]}}"#,
        )
        .unwrap();
        // `hang` ignores SIGTERM: its waits end with this test process (`tie_to_test`).
        script(&bin.join("claude"), &tie_to_test(FAKE_CLAUDE));
        let rec = Arc::new(Rec {
            sock: run.join("1.sock"),
            fake: fake.clone(),
            refuse,
            log: Mutex::new(Vec::new()),
            issued: Mutex::new(Vec::new()),
        });
        let base_env: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin:/bin:relative/bin:"),
            ("HOME", home.to_str().unwrap()),
            ("FAKE_DIR", fake.to_str().unwrap()),
            ("FAKE_MODE", mode),
            ("VR_IDE_TEAM_TOKEN", "leaked-leader-token"),
            ("VR_IDE_SOMETHING", "1"),
            // A stale marker inherited by vr-ide: the worker's comes from its settings only.
            ("AI_DEV_TEAM_WORKER", "stale"),
            ("LANG", "C"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let env = WorkerEnv {
            repo: repo.clone(),
            claude: bin.join("claude"),
            vr_ide: PathBuf::from("/opt/vr-ide/bin/vr-ide"),
            state_dir: root.join("state"),
            // P4-2a: the run's pinned ai-dev-team snapshot, from a local fixture origin.
            run: crate::ai::plugin_fixture::pinned_run(&root.join("state")),
            run_dir: run,
            base_env,
            sessions: rec.clone(),
            dog: Watchdog::new(),
            limits: Limits {
                stall: Duration::from_secs(60),
                wall: Duration::from_secs(3600),
                grace: Duration::from_millis(300),
            },
            live: Arc::default(),
        };
        let spec = WorkerSpec {
            task_id: "T1".into(),
            agent: Agent::Developer,
            worktree: wt,
            crates: vec![CrateName::parse("vr-ide").unwrap()],
            model: Model::parse("opus").unwrap(),
            session: SessionId::generate().unwrap(),
        };
        Fx {
            _tmp: tmp,
            root,
            fake,
            env,
            spec,
            rec,
        }
    }

    fn fixture(mode: &str) -> Fx {
        fixture_with(mode, false)
    }

    fn read(fx: &Fx, name: &str) -> String {
        fs::read_to_string(fx.fake.join(name)).unwrap_or_default()
    }

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_owned).collect()
    }

    /// The argv the fake claude recorded NUL-separated (`argv0.<n>`): exact even for an
    /// argument that spans lines, such as the monitor's system prompt.
    fn args0(s: &str) -> Vec<String> {
        let mut v: Vec<String> = s.split('\0').map(str::to_owned).collect();
        assert_eq!(v.pop().as_deref(), Some(""), "NUL-terminated");
        v
    }

    fn wait_for(path: &Path) {
        let end = Instant::now() + Duration::from_secs(10);
        while !path.exists() {
            assert!(Instant::now() < end, "{} never appeared", path.display());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn gone(pid: u32) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            // Absent, or a zombie waiting for init.
            let state = fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|s| s.rsplit(')').next().map(|r| r.trim().to_owned()));
            match state {
                None => return true,
                Some(s) if s.starts_with('Z') => return true,
                _ if Instant::now() > end => return false,
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    fn run_files_left(fx: &Fx) -> Vec<String> {
        fs::read_dir(&fx.env.run_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("worker-"))
            .collect()
    }

    fn brief() -> Start {
        Start::New {
            brief: "Task T1: do the thing. SECRET-BRIEF-TEXT".into(),
        }
    }

    fn expected_claude_args(fx: &Fx, id_flag: &str, plugin_dir: &str) -> Vec<String> {
        let id = fx.spec.session.as_str();
        let run = fx.env.run_dir.display();
        [
            "-p",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            id_flag,
            id,
            "--plugin-dir",
            plugin_dir,
            "--agent",
            "ai-dev-team:developer",
            "--mcp-config",
            &format!("{run}/worker-{}-{id}.mcp.json", std::process::id()),
            "--strict-mcp-config",
            "--settings",
            &format!("{run}/worker-{}-{id}.settings.json", std::process::id()),
            "--setting-sources=",
            "--permission-prompts",
            "none",
            "--permission-mode",
            "acceptEdits",
            "--model",
            "opus",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    fn expected_settings() -> Value {
        json!({
            "permissions": {
                "allow": [
                    "mcp__vr-ide-team__report_done",
                    "mcp__vr-ide-team__run_heavy",
                    "mcp__vr-ide-team__heavy_status",
                    "mcp__vr-ide-team__ask_leader",
                    "Bash(cargo check -p vr-ide)",
                    "Bash(cargo check -p vr-ide --all-targets)",
                    "Bash(cargo fmt -p vr-ide)",
                    "Bash(cargo fmt -p vr-ide -- --check)",
                    "Bash(git status)",
                    "Bash(git status *)",
                    "Bash(git diff)",
                    "Bash(git diff --stat)",
                    "Bash(git diff --cached)",
                    "Bash(git diff --cached -- *)",
                    "Bash(git diff HEAD)",
                    "Bash(git diff HEAD -- *)",
                    "Bash(git log)",
                    "Bash(git log *)",
                ],
                "deny": ["Bash(git *--output*)", "Bash(git *--no-index*)"],
                "disableBypassPermissionsMode": "disable",
            },
            "env": {"AI_DEV_TEAM_WORKER": "developer"},
        })
    }

    #[test]
    fn a_new_worker_gets_the_exact_argv_settings_env_and_cwd_below_the_shim() {
        let fx = fixture("exit");
        let w = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap();
        let exit = w.wait(Duration::from_secs(20)).expect("worker exits");
        assert_eq!((exit.code, exit.stalled, exit.killed), (3, false, false));
        assert!(exit.stderr_tail.contains("oops"));
        assert_eq!(
            w.lines().recv().unwrap(),
            r#"{"type":"system","subtype":"init"}"#
        );
        assert_eq!(read(&fx, "count").trim(), "1");

        let plugin_dir = crate::ai::plugin_fixture::snap_dir(&fx.env.state_dir);
        let plugin = plugin_dir.to_str().unwrap();
        let claude_args = expected_claude_args(&fx, "--session-id", plugin);
        // Below P2-0's shim: claude's parent is the supervised pid (the group leader), which runs
        // `orch-shim --parent <this process> --wall-ms --grace-ms -- <claude> <args>` (test builds
        // pass the shim arguments in the re-exec's environment).
        assert_eq!(read(&fx, "ppid.1").trim(), w.pid().to_string());
        assert_ne!(read(&fx, "pid.1").trim(), w.pid().to_string());
        let mut shim = vec![
            "--parent".to_owned(),
            std::process::id().to_string(),
            "--wall-ms".into(),
            "3600000".into(),
            "--grace-ms".into(),
            "300".into(),
            "--".into(),
            fx.env.claude.to_str().unwrap().to_owned(),
        ];
        shim.extend(claude_args.iter().cloned());
        let got = lines(&read(&fx, "shimargs.1"));
        assert_eq!(got, shim);
        assert_eq!(lines(&read(&fx, "argv.1")), claude_args);
        for never in [
            "--bare",
            "--no-session-persistence",
            "--dangerously-skip-permissions",
            "--allowedTools",
            "--allowed-tools",
            "--resume",
        ] {
            assert!(!claude_args.iter().any(|a| a == never), "{never}");
        }

        // Settings: exactly the fixed allowlist, 0600; nothing of the user's Bash(*) or hooks.
        let settings: Value = serde_json::from_str(&read(&fx, "settings.1")).unwrap();
        assert_eq!(settings, expected_settings());
        assert_eq!(read(&fx, "settings_mode.1").trim(), "600");
        assert!(!read(&fx, "settings.1").contains("Bash(*)"));

        // MCP config: the bridge with the issued token in its env only, 0600.
        let mcp: Value = serde_json::from_str(&read(&fx, "mcp.1")).unwrap();
        let token = lock(&fx.rec.issued)[0].clone();
        assert_eq!(
            mcp,
            json!({"mcpServers": {"vr-ide-team": {
                "type": "stdio",
                "command": "/opt/vr-ide/bin/vr-ide",
                "args": ["mcp-bridge", "--socket", fx.rec.sock.to_str().unwrap()],
                "env": {"VR_IDE_TEAM_TOKEN": token},
                "timeout": 120000,
            }}})
        );
        assert_eq!(read(&fx, "mcp_mode.1").trim(), "600");

        // cwd = the task worktree; no vr-ide variable (no token) and no relative PATH entry.
        assert_eq!(
            read(&fx, "cwd.1").trim(),
            fx.spec.worktree.to_str().unwrap()
        );
        let env: BTreeMap<String, String> = read(&fx, "env.1")
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        assert!(!env.keys().any(|k| k.starts_with("VR_IDE_")), "{env:?}");
        assert!(!read(&fx, "env.1").contains(&token));
        assert!(!read(&fx, "env.1").contains("leaked-leader-token"));
        assert_eq!(env["PATH"], "/usr/bin:/bin");
        assert_eq!(env["LANG"], "C");

        // The brief came as the first stream-json message on stdin.
        let first: Value = serde_json::from_str(&read(&fx, "stdin.1")).unwrap();
        assert_eq!(
            first,
            json!({"type": "user", "message": {"role": "user",
                "content": "Task T1: do the thing. SECRET-BRIEF-TEXT"}})
        );

        // Token issued for the worker role, bound to the live pid before the brief, then revoked;
        // the run files (the token is in one) are gone.
        let pid = w.pid();
        assert_eq!(
            *lock(&fx.rec.log),
            [
                format!(
                    "issue {:?}",
                    Role::Worker {
                        task_id: "T1".into(),
                        worktree: fx.spec.worktree.clone(),
                        agent: Agent::Developer,
                    }
                ),
                format!("bind {pid} alive=true fed=false token=true"),
                "revoke token=true".to_owned(),
            ]
        );
        assert!(run_files_left(&fx).is_empty());
        assert_eq!(w.session_key(), "worker:T1:developer");
        assert!(fx.env.dog.tracked().is_empty());
        // The command is vr-ide itself (the shim) in the worktree; no inherited variable is kept.
        let files = RunFiles {
            plugin_dir: plugin_dir.clone(),
            mcp_config: fx.env.run_dir.join("m.json"),
            settings: fx.env.run_dir.join("s.json"),
        };
        let cmd = worker_command(&fx.env, &fx.spec, &brief(), &files);
        assert_eq!(cmd.get_program(), "/proc/self/exe");
        assert_eq!(cmd.get_current_dir(), Some(fx.spec.worktree.as_path()));
        for (k, _) in std::env::vars_os() {
            let set = cmd.get_envs().find(|(n, _)| *n == k).map(|(_, v)| v);
            let ours = child_env(&fx.env.base_env).into_iter().any(|(n, _)| n == k);
            assert!(ours || set == Some(None), "{k:?} is inherited");
        }
        // The worker marker reaches claude through its settings, never the inherited value.
        assert!(
            !cmd.get_envs().any(|(n, v)| n == WORKER_ENV && v.is_some()),
            "an inherited worker marker is passed on"
        );
        assert!(
            !child_env(&fx.env.base_env)
                .iter()
                .any(|(n, _)| n == WORKER_ENV)
        );
    }

    #[test]
    fn resume_uses_the_stored_id_and_never_resends_the_brief() {
        let fx = fixture("exit");
        let w = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap();
        w.wait(Duration::from_secs(20)).expect("first run exits");
        let stored = SessionId::parse(fx.spec.session.as_str()).unwrap();
        let spec = WorkerSpec {
            session: stored,
            ..fx.spec.clone()
        };
        let w = Worker::spawn(&fx.env, &spec, Start::Resume).unwrap();
        w.wait(Duration::from_secs(20)).expect("resumed run exits");
        assert_eq!(read(&fx, "count").trim(), "2");
        let plugin_dir = crate::ai::plugin_fixture::snap_dir(&fx.env.state_dir);
        let plugin = plugin_dir.to_str().unwrap();
        let argv = lines(&read(&fx, "argv.2"));
        assert_eq!(argv, expected_claude_args(&fx, "--resume", plugin));
        assert!(!argv.iter().any(|a| a == "--session-id"));
        let first: Value = serde_json::from_str(&read(&fx, "stdin.2")).unwrap();
        assert_eq!(first["message"]["content"], RESUME_PROMPT);
        for f in ["argv.2", "stdin.2", "shimargs.2", "settings.2", "mcp.2"] {
            assert!(!read(&fx, f).contains("SECRET-BRIEF-TEXT"), "{f}");
        }
        // A fresh token per run; the settings stay the same fixed list.
        let issued = lock(&fx.rec.issued).clone();
        assert_eq!(issued.len(), 2);
        assert_ne!(issued[0], issued[1]);
        assert!(read(&fx, "mcp.2").contains(&issued[1]));
        assert_eq!(read(&fx, "settings.1"), read(&fx, "settings.2"));
        assert!(run_files_left(&fx).is_empty());
    }

    #[test]
    fn a_silent_worker_is_stopped_by_group_on_stall() {
        let fx = fixture("hang");
        let w = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap();
        wait_for(&fx.fake.join("sleeper.1"));
        let sleeper: u32 = read(&fx, "sleeper.1").trim().parse().unwrap();
        assert!(
            Path::new(&format!("/proc/{sleeper}")).exists(),
            "sleeper runs"
        );
        assert!(w.exit().is_none());
        // Output keeps it alive: a tick inside the stall limit does nothing.
        assert!(fx.env.dog.tick(Instant::now()).is_empty());
        let later = Instant::now() + fx.env.limits.stall + Duration::from_secs(1);
        assert_eq!(fx.env.dog.tick(later), vec![w.pid()]);
        // It ignores SIGTERM; the next pass after the grace sends SIGKILL to the group.
        let exit = loop {
            fx.env.dog.tick(Instant::now() + fx.env.limits.stall * 2);
            if let Some(e) = w.wait(Duration::from_millis(100)) {
                break e;
            }
        };
        assert!(exit.stalled && exit.killed, "{exit:?}");
        assert_eq!(exit.code, 128 + 9);
        assert!(gone(sleeper), "the forked sleeper died with the group");
        assert!(run_files_left(&fx).is_empty());
        assert_eq!(lock(&fx.rec.log).last().unwrap(), "revoke token=true");
    }

    #[test]
    fn a_running_session_is_never_resumed_twice() {
        let fx = fixture("hang");
        let w = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap();
        wait_for(&fx.fake.join("sleeper.1"));
        let err = Worker::spawn(&fx.env, &fx.spec, Start::Resume).unwrap_err();
        assert!(
            matches!(&err, WorkerError::Invalid(m) if m.contains("still running")),
            "{err:?}"
        );
        // Nothing of the running worker was touched: its files are still there.
        assert_eq!(run_files_left(&fx).len(), 2);
        assert_eq!(read(&fx, "count").trim(), "1");
        w.kill();
        w.wait(Duration::from_secs(20)).expect("killed");
        // Once it ended, the resume goes ahead.
        let again = Worker::spawn(&fx.env, &fx.spec, Start::Resume).unwrap();
        wait_for(&fx.fake.join("stdin.2"));
        again.kill();
        again.wait(Duration::from_secs(20)).expect("killed");
        assert!(run_files_left(&fx).is_empty());
    }

    /// AC-T2 (P4-2a): a task worker starts on its run's pinned snapshot, even after a newer
    /// commit reached the clone; with no pinned run, or a pinned commit the source cannot give,
    /// it does not start (never on another commit) and says why once.
    #[test]
    fn a_task_worker_uses_only_its_runs_pinned_snapshot() {
        let fx = fixture("exit");
        let state = fx.env.state_dir.clone();
        let c1 = crate::ai::plugin_fixture::head(&state);
        let src = lock(&fx.env.run).clone().unwrap().source;
        let c2 = crate::ai::plugin_fixture::commit(
            &state,
            "agents/developer.md",
            "---\nname: developer\n---\ntwo\n",
        );
        let fresh = crate::ai::plugin_fixture::source(&state);
        assert!(fresh.prefetch());
        fresh.wait_idle();
        assert_eq!(
            fresh
                .wait_first(Duration::from_secs(20))
                .snapshot
                .unwrap()
                .commit,
            c2,
            "the clone moved on"
        );
        let w = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap();
        w.wait(Duration::from_secs(20)).expect("worker exits");
        let argv = lines(&read(&fx, "argv.1"));
        let at = argv.iter().position(|a| a == "--plugin-dir").unwrap();
        assert_eq!(
            Path::new(&argv[at + 1]),
            crate::ai::plugin_fixture::snap_of(&state, &c1),
            "the pinned commit, not the newer one"
        );

        // A pinned commit the source cannot give: refused, nothing spawned.
        let gone = vr_git_write::Oid::new("3333333333333333333333333333333333333333").unwrap();
        *lock(&fx.env.run) = Some(PinnedRun {
            source: src,
            commit: gone,
        });
        let err = Worker::spawn(&fx.env, &fx.spec, Start::Resume).unwrap_err();
        let text = err.to_string();
        assert!(
            matches!(err, WorkerError::Plugin(_))
                && text.contains("333333333333")
                && text.contains("does not start on another commit"),
            "{text}"
        );
        // No pinned run at all.
        *lock(&fx.env.run) = None;
        let err = Worker::spawn(&fx.env, &fx.spec, Start::Resume).unwrap_err();
        assert!(matches!(err, WorkerError::Plugin(_)), "{err:?}");
        assert_eq!(read(&fx, "count").trim(), "1", "nothing else ran");
        assert!(run_files_left(&fx).is_empty());
    }

    /// P4-2b: a task worker's role must be declared by `agents/<role>.md` of its run's snapshot
    /// (claude would silently run its default agent otherwise); the snapshot is never asked for
    /// a monitor agent.
    #[test]
    fn a_task_worker_whose_snapshot_does_not_declare_its_role_is_refused() {
        let fx = fixture("exit");
        let state = fx.env.state_dir.clone();
        let c2 = crate::ai::plugin_fixture::commit(
            &state,
            "agents/developer.md",
            "---\nname: someone-else\n---\nnot the developer\n",
        );
        let fresh = crate::ai::plugin_fixture::source(&state);
        assert!(fresh.prefetch());
        fresh.wait_idle();
        *lock(&fx.env.run) = Some(PinnedRun {
            source: fresh,
            commit: c2.clone(),
        });
        let err = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap_err();
        assert!(
            matches!(&err, WorkerError::Invalid(m) if m.contains("declares no agent ai-dev-team:developer")),
            "{err:?}"
        );
        assert_eq!(read(&fx, "count").trim(), "", "nothing ran");
        assert!(run_files_left(&fx).is_empty());
        // The monitor runs on the same snapshot: it needs no agent file there.
        let spec = monitor_spec(&fx, Stage::Scan);
        let w = Worker::spawn_monitor(&fx.env, &spec, MONITOR_BRIEF.into()).unwrap();
        w.wait(Duration::from_secs(20)).expect("monitor exits");
        let argv = args0(&read(&fx, "argv0.1"));
        let at = argv.iter().position(|a| a == "--add-dir").unwrap();
        assert_eq!(
            Path::new(&argv[at + 1]),
            crate::ai::plugin_fixture::snap_of(&state, &c2)
        );
    }

    #[test]
    fn every_task_agent_is_declared_by_the_snapshot_and_others_are_refused() {
        let fx = fixture("exit");
        let snap = crate::ai::plugin_fixture::snap_dir(&fx.env.state_dir);
        for a in [Agent::Developer, Agent::Reviewer, Agent::Qc] {
            let path = snap.join("agents").join(format!("{}.md", a.name()));
            let text = fs::read_to_string(&path).unwrap();
            assert!(declares_agent(&text, a.name()), "{}", path.display());
        }
        assert!(declares_agent("---\nname: qc\nmodel: x\n---\nbody", "qc"));
        assert!(!declares_agent("---\nname: reviewer\n---\n", "qc"));
        assert!(!declares_agent("name: qc\n", "qc"), "no frontmatter");
        assert!(
            !declares_agent("---\nmodel: x\n---\nname: qc\n", "qc"),
            "outside it"
        );
    }

    /// F2: no allowed git form reads a file outside the worktree (real git: two paths after a
    /// bare `git diff` imply `--no-index`).
    #[test]
    fn no_allowed_git_form_reads_a_file_outside_the_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let secret = tmp.path().join("secret.txt");
        fs::create_dir_all(&repo).unwrap();
        fs::write(&secret, "TOP-SECRET-MARKER\n").unwrap();
        fs::write(repo.join("a.txt"), "a\n").unwrap();
        // A worker can create these with its edit tools (R1-1): a file named HEAD makes
        // `git diff HEAD ../x` a no-index diff; a folder named --cached for symmetry.
        fs::write(repo.join("HEAD"), "x\n").unwrap();
        fs::create_dir_all(repo.join("--cached")).unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgSign=false",
                ])
                .args(args)
                .current_dir(&repo)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .output()
                .unwrap()
        };
        git(&["init", "-q"]);
        git(&["add", "a.txt"]);
        git(&["commit", "-qm", "a"]);
        let s = secret.to_str().unwrap();
        // The attack works on a bare `git diff`, which is why only fixed forms are allowed.
        let leak = git(&["diff", "--stat", s, "/dev/null"]);
        assert!(String::from_utf8_lossy(&leak.stdout).contains("secret.txt"));
        // The reviewer's payloads against the form allowed before: they leak.
        for p in ["../secret.txt", s] {
            let leak = git(&["diff", "HEAD", p]);
            assert!(String::from_utf8_lossy(&leak.stdout).contains("TOP-SECRET-MARKER"));
        }
        for r in bash_rules(&[CrateName::parse("x").unwrap()]) {
            let Some(form) = r
                .strip_prefix("Bash(git ")
                .and_then(|f| f.strip_suffix(" *)"))
            else {
                continue;
            };
            for tail in [
                vec![s],
                vec!["../secret.txt"],
                vec![s, "/dev/null"],
                vec!["../secret.txt", "/dev/null"],
                vec!["--", s, "/dev/null"],
                vec!["-p", "--", s],
            ] {
                let mut args: Vec<&str> = form.split(' ').collect();
                args.extend(tail.iter().copied());
                let out = git(&args);
                let all = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                assert!(
                    !all.contains("TOP-SECRET-MARKER"),
                    "git {args:?} leaks: {all}"
                );
                assert!(!all.contains("secret.txt =>"), "git {args:?} leaks: {all}");
            }
        }
        let settings = settings_json(&[CrateName::parse("x").unwrap()], Agent::Developer);
        for (agent, role) in [
            (Agent::Developer, "developer"),
            (Agent::Reviewer, "reviewer"),
            (Agent::Qc, "qc"),
        ] {
            let s = settings_json(&[CrateName::parse("x").unwrap()], agent);
            assert_eq!(s["env"], json!({"AI_DEV_TEAM_WORKER": role}));
        }
        assert_eq!(
            settings["permissions"]["deny"],
            json!(["Bash(git *--output*)", "Bash(git *--no-index*)"])
        );
        let allow = settings["permissions"]["allow"].as_array().unwrap();
        // Every diff rule that takes arguments takes them after `--` only.
        for r in allow.iter().map(|r| r.as_str().unwrap()) {
            if r.starts_with("Bash(git diff") && r.ends_with(" *)") {
                assert!(r.ends_with(" -- *)"), "{r}");
            }
        }
    }

    #[test]
    fn dropping_a_worker_kills_its_group() {
        let fx = fixture("hang");
        let w = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap();
        wait_for(&fx.fake.join("sleeper.1"));
        let sleeper: u32 = read(&fx, "sleeper.1").trim().parse().unwrap();
        let pid = w.pid();
        drop(w);
        assert!(gone(pid) && gone(sleeper));
    }

    #[test]
    fn a_refused_binding_kills_the_process_and_revokes_the_token() {
        let fx = fixture_with("hang", true);
        let err = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap_err();
        let WorkerError::Bind(pid) = err else {
            panic!("{err:?}");
        };
        assert!(gone(pid));
        let log = lock(&fx.rec.log).clone();
        assert_eq!(log.len(), 3, "{log:?}");
        assert!(log[1].starts_with(&format!("bind {pid} alive=true fed=false")));
        assert_eq!(log[2], "revoke token=true");
        // The brief never reached the process.
        assert!(!fx.fake.join("stdin.1").exists());
        assert!(run_files_left(&fx).is_empty());
        assert!(fx.env.dog.tracked().is_empty());
    }

    #[test]
    fn specs_are_validated_before_anything_is_written_or_started() {
        let fx = fixture("exit");
        let refused = |env: &WorkerEnv, spec: &WorkerSpec, start: Start| match Worker::spawn(
            env, spec, start,
        ) {
            Err(WorkerError::Invalid(m)) => m,
            other => panic!("{other:?}"),
        };
        let other_wt = fx.env.repo.join(".claude/worktrees/T2");
        fs::create_dir_all(&other_wt).unwrap();
        let cases: Vec<WorkerSpec> = vec![
            WorkerSpec {
                task_id: "T 1".into(),
                ..fx.spec.clone()
            },
            WorkerSpec {
                worktree: other_wt.clone(),
                ..fx.spec.clone()
            },
            WorkerSpec {
                worktree: fx.spec.worktree.join("../T1"),
                ..fx.spec.clone()
            },
            WorkerSpec {
                worktree: fx.env.repo.clone(),
                ..fx.spec.clone()
            },
            WorkerSpec {
                crates: vec![],
                ..fx.spec.clone()
            },
        ];
        for spec in &cases {
            refused(&fx.env, spec, brief());
        }
        refused(
            &fx.env,
            &fx.spec,
            Start::New {
                brief: "x".repeat(MAX_MESSAGE + 1),
            },
        );
        refused(
            &fx.env,
            &fx.spec,
            Start::New {
                brief: " \n".into(),
            },
        );
        let rel = WorkerEnv {
            claude: PathBuf::from("bin/claude"),
            ..fx.env.clone()
        };
        refused(&rel, &fx.spec, brief());
        // A worktree that is a link to another folder.
        let link_spec = WorkerSpec {
            task_id: "T3".into(),
            worktree: fx.env.repo.join(".claude/worktrees/T3"),
            ..fx.spec.clone()
        };
        std::os::unix::fs::symlink(&other_wt, &link_spec.worktree).unwrap();
        assert!(refused(&fx.env, &link_spec, brief()).contains("link"));
        // A run dir that is not 0700.
        fs::set_permissions(&fx.env.run_dir, fs::Permissions::from_mode(0o755)).unwrap();
        refused(&fx.env, &fx.spec, brief());
        fs::set_permissions(&fx.env.run_dir, fs::Permissions::from_mode(0o700)).unwrap();

        assert!(lock(&fx.rec.log).is_empty());
        assert!(!fx.fake.join("count").exists());
        assert!(run_files_left(&fx).is_empty());
        let _ = &fx.root;
    }

    #[test]
    fn a_real_server_binds_the_worker_and_messages_flow_both_ways() {
        let mut fx = fixture("echo");
        let server = McpServer::start(mcp::ServerConfig::new(
            fx.root.join("srv"),
            mcp::Registry::default(),
        ))
        .unwrap();
        fx.env.run_dir = fx.root.join("srv");
        fx.env.sessions = Arc::new(server);
        let w = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap();
        let rx = w.lines();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10)).unwrap(),
            r#"{"type":"system","subtype":"init"}"#
        );
        w.send("second message").unwrap();
        let echoed: Value =
            serde_json::from_str(&rx.recv_timeout(Duration::from_secs(10)).unwrap()).unwrap();
        assert_eq!(echoed["message"]["content"], "second message");
        assert!(w.send("").is_err());
        w.close_input();
        assert!(w.send("late").is_err());
        let exit = w.wait(Duration::from_secs(20)).unwrap();
        assert_eq!((exit.code, exit.stalled, exit.killed), (0, false, false));
    }

    // ---- the monitor worker (M5a)

    /// A digest folder `<run>/monitor/<name>` (both 0700), the monitor's cwd, as mon_digest
    /// writes it.
    fn digest(fx: &Fx, name: &str) -> PathBuf {
        let mon = fx.env.run_dir.join(crate::orch::mon_digest::MONITOR_DIR);
        let d = mon.join(name);
        fs::create_dir_all(&d).unwrap();
        fs::set_permissions(&mon, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).unwrap();
        d
    }

    fn monitor_spec(fx: &Fx, stage: Stage) -> MonitorSpec {
        let name = crate::orch::mon_digest::folder_name("S1", stage).unwrap();
        MonitorSpec {
            scan_id: "S1".into(),
            stage,
            digest: digest(fx, &name),
            session: SessionId::generate().unwrap(),
        }
    }

    const MONITOR_BRIEF: &str = "Scan the digest in your cwd and call report_findings once.";

    #[test]
    fn a_monitor_gets_the_exact_argv_settings_env_and_cwd_below_the_shim() {
        let fx = fixture("exit");
        let spec = monitor_spec(&fx, Stage::Scan);
        let w = Worker::spawn_monitor(&fx.env, &spec, MONITOR_BRIEF.into()).unwrap();
        let exit = w.wait(Duration::from_secs(20)).expect("monitor exits");
        assert_eq!((exit.code, exit.stalled, exit.killed), (3, false, false));

        // The run's pinned ai-dev-team snapshot, read-only; it has no agents/monitor.md.
        let copy = crate::ai::plugin_fixture::snap_dir(&fx.env.state_dir);
        assert!(!copy.join("agents").join("monitor.md").exists());
        let copy_s = copy.to_str().unwrap();
        let dig = spec.digest.to_str().unwrap();
        let id = spec.session.as_str();
        let run = fx.env.run_dir.display();
        let me = std::process::id();
        let want: Vec<String> = [
            "-p",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--session-id",
            id,
            "--system-prompt",
            MONITOR_PROMPT,
            "--mcp-config",
            &format!("{run}/worker-{me}-{id}.mcp.json"),
            "--strict-mcp-config",
            "--settings",
            &format!("{run}/worker-{me}-{id}.settings.json"),
            "--setting-sources=",
            "--permission-prompts",
            "none",
            "--permission-mode",
            "default",
            "--tools",
            "Read,Grep,Glob",
            "--add-dir",
            copy_s,
            "--model",
            "sonnet",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        // No `--plugin-dir` and no `--agent`: the prompt is vr-ide's own (P4-S1 (c)).
        assert_eq!(args0(&read(&fx, "argv0.1")), want);
        assert!(
            MONITOR_PROMPT.starts_with("# Monitor") && MONITOR_PROMPT.contains("report_findings")
        );
        // Below the shim with the monitor's own wall limit (20 min). The shim's test record
        // keeps one line per argument, so the multi-line prompt shows as its first line there.
        let want: Vec<String> = want
            .into_iter()
            .map(|a| a.lines().next().unwrap_or_default().to_owned())
            .collect();
        let mut shim = vec![
            "--parent".to_owned(),
            me.to_string(),
            "--wall-ms".into(),
            "1200000".into(),
            "--grace-ms".into(),
            "300".into(),
            "--".into(),
            fx.env.claude.to_str().unwrap().to_owned(),
        ];
        shim.extend(want.iter().cloned());
        assert_eq!(lines(&read(&fx, "shimargs.1")), shim);

        // Settings: the two read scopes and report_findings; every write, shell, web and agent
        // tool denied by name; the guard learns the session is the monitor.
        let settings: Value = serde_json::from_str(&read(&fx, "settings.1")).unwrap();
        assert_eq!(
            settings,
            json!({
                "permissions": {
                    "allow": [
                        format!("Read(/{dig}/**)"),
                        format!("Read(/{copy_s}/**)"),
                        "mcp__vr-ide-team__report_findings",
                    ],
                    "deny": ["Bash", "Edit", "Write", "NotebookEdit", "WebFetch", "WebSearch", "Agent", "Skill"],
                    "disableBypassPermissionsMode": "disable",
                },
                "env": {"AI_DEV_TEAM_WORKER": "monitor"},
            })
        );
        assert!(format!("Read(/{dig}/**)").starts_with("Read(//"));
        assert_eq!(read(&fx, "settings_mode.1").trim(), "600");
        let mcp: Value = serde_json::from_str(&read(&fx, "mcp.1")).unwrap();
        let token = lock(&fx.rec.issued)[0].clone();
        assert_eq!(
            mcp["mcpServers"]["vr-ide-team"]["env"],
            json!({"VR_IDE_TEAM_TOKEN": token})
        );

        // cwd = the digest folder; no vr-ide variable, no relative PATH entry.
        assert_eq!(read(&fx, "cwd.1").trim(), dig);
        assert!(!read(&fx, "env.1").contains(&token));
        assert!(!read(&fx, "env.1").contains("VR_IDE_"));
        let first: Value = serde_json::from_str(&read(&fx, "stdin.1")).unwrap();
        // M5b: the brief names the snapshot folder it was given as `--add-dir`.
        assert_eq!(
            first["message"]["content"],
            format!(
                "{MONITOR_BRIEF}\n\nThe ai-dev-team rule files are in the read-only snapshot \
                 folder {copy_s}; read rule files only there."
            )
        );

        // One token for this stage, bound to the live pid before the brief, then revoked.
        let pid = w.pid();
        assert_eq!(
            *lock(&fx.rec.log),
            [
                format!(
                    "issue {:?}",
                    Role::Monitor {
                        scan_id: "S1".into(),
                        stage: Stage::Scan,
                    }
                ),
                format!("bind {pid} alive=true fed=false token=true"),
                "revoke token=true".to_owned(),
            ]
        );
        assert!(run_files_left(&fx).is_empty());
        assert_eq!(w.session_key(), "monitor:S1:scan");
        assert!(fx.env.dog.tracked().is_empty());
    }

    #[test]
    fn the_monitor_model_comes_from_its_stage() {
        let fx = fixture("exit");
        assert_eq!(monitor_spec(&fx, Stage::Scan).model().as_str(), "sonnet");
        assert_eq!(monitor_spec(&fx, Stage::Draft).model().as_str(), "opus");
        let spec = monitor_spec(&fx, Stage::Draft);
        let w = Worker::spawn_monitor(&fx.env, &spec, MONITOR_BRIEF.into()).unwrap();
        w.wait(Duration::from_secs(20)).expect("monitor exits");
        let argv = lines(&read(&fx, "argv.1"));
        assert_eq!(argv[argv.len() - 2..], ["--model", "opus"]);
        assert_eq!(w.session_key(), "monitor:S1:draft");
    }

    #[test]
    fn a_silent_monitor_is_stopped_by_group_after_ten_minutes() {
        let fx = fixture("hang");
        let spec = monitor_spec(&fx, Stage::Scan);
        let w = Worker::spawn_monitor(&fx.env, &spec, MONITOR_BRIEF.into()).unwrap();
        wait_for(&fx.fake.join("sleeper.1"));
        let sleeper: u32 = read(&fx, "sleeper.1").trim().parse().unwrap();
        // The worker env's own stall limit (60 s here) does not apply: the monitor's is 10 min.
        let now = Instant::now();
        assert!(
            fx.env
                .dog
                .tick(now + Duration::from_secs(9 * 60))
                .is_empty()
        );
        assert_eq!(
            fx.env.dog.tick(now + Duration::from_secs(10 * 60 + 1)),
            vec![w.pid()]
        );
        let exit = loop {
            fx.env.dog.tick(now + Duration::from_secs(30 * 60));
            if let Some(e) = w.wait(Duration::from_millis(100)) {
                break e;
            }
        };
        assert!(exit.stalled && exit.killed, "{exit:?}");
        assert!(gone(sleeper), "the forked sleeper died with the group");
        assert!(run_files_left(&fx).is_empty());
    }

    #[test]
    fn monitor_specs_are_validated_before_anything_is_written_or_started() {
        let fx = fixture("exit");
        let refused = |env: &WorkerEnv, spec: &MonitorSpec, brief: &str| match Worker::spawn_monitor(
            env,
            spec,
            brief.into(),
        ) {
            Err(WorkerError::Invalid(m)) => m,
            other => panic!("{other:?}"),
        };
        let good = monitor_spec(&fx, Stage::Scan);
        let open = digest(&fx, "open");
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
        let link = fx.env.run_dir.join("monitor/link");
        std::os::unix::fs::symlink(&good.digest, &link).unwrap();
        let glob = digest(&fx, "a*b");
        let cases = [
            MonitorSpec {
                scan_id: "S 1".into(),
                ..good.clone()
            },
            MonitorSpec {
                scan_id: String::new(),
                ..good.clone()
            },
            MonitorSpec {
                scan_id: "-S1".into(),
                ..good.clone()
            },
            MonitorSpec {
                digest: PathBuf::from("mon/S1-scan"),
                ..good.clone()
            },
            MonitorSpec {
                digest: good.digest.join("../S1-scan"),
                ..good.clone()
            },
            MonitorSpec {
                digest: fx.root.join("mon/missing"),
                ..good.clone()
            },
            MonitorSpec {
                digest: open,
                ..good.clone()
            },
            MonitorSpec {
                digest: link,
                ..good.clone()
            },
            // A glob character would widen the Read rule beyond the folder.
            MonitorSpec {
                digest: glob,
                ..good.clone()
            },
        ];
        for spec in &cases {
            refused(&fx.env, spec, MONITOR_BRIEF);
        }
        refused(&fx.env, &good, " \n");
        refused(&fx.env, &good, &"x".repeat(MAX_MESSAGE + 1));
        let rel = WorkerEnv {
            claude: PathBuf::from("bin/claude"),
            ..fx.env.clone()
        };
        refused(&rel, &good, MONITOR_BRIEF);
        assert!(lock(&fx.rec.log).is_empty());
        assert!(!fx.fake.join("count").exists());
        assert!(run_files_left(&fx).is_empty());
    }

    /// M6b (from the M5a review): the monitor's cwd and read scope is only this stage's digest
    /// folder `<run>/monitor/<scan id>-<stage>`; any other private 0700 folder is refused.
    #[test]
    fn a_monitor_digest_folder_is_pinned_to_this_stages_folder_under_the_run_dir() {
        let fx = fixture("exit");
        let pinned =
            |spec: &MonitorSpec| match Worker::spawn_monitor(&fx.env, spec, MONITOR_BRIEF.into()) {
                Err(WorkerError::Invalid(m)) => {
                    assert!(m.contains("is not this stage's digest folder"), "{m}");
                }
                other => panic!("{other:?}"),
            };
        let good = monitor_spec(&fx, Stage::Scan);
        let private = |p: PathBuf| {
            fs::create_dir_all(&p).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
            p
        };
        // A private folder of the same name outside the run dir, and beside `monitor`.
        pinned(&MonitorSpec {
            digest: private(fx.root.join("mon/S1-scan")),
            ..good.clone()
        });
        pinned(&MonitorSpec {
            digest: private(fx.env.run_dir.join("other/S1-scan")),
            ..good.clone()
        });
        // Another scan's folder, and the draft's folder for the scan stage.
        pinned(&MonitorSpec {
            digest: digest(&fx, "S2-scan"),
            ..good.clone()
        });
        pinned(&MonitorSpec {
            digest: digest(&fx, "S1-draft"),
            ..good.clone()
        });
        // The monitor folder open to others.
        let mon = fx.env.run_dir.join("monitor");
        fs::set_permissions(&mon, fs::Permissions::from_mode(0o755)).unwrap();
        pinned(&good);
        fs::set_permissions(&mon, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(lock(&fx.rec.log).is_empty());
        assert!(!fx.fake.join("count").exists());
        assert!(run_files_left(&fx).is_empty());
    }

    #[test]
    fn typed_inputs_and_fixed_texts() {
        for ok in ["opus", "sonnet", "claude-opus-5-5", "opus[1m]", "haiku-4.5"] {
            assert!(Model::parse(ok).is_some(), "{ok}");
        }
        for bad in ["", "-opus", "opus rm", "opus;x", "o\npus", &"a".repeat(65)] {
            assert!(Model::parse(bad).is_none(), "{bad:?}");
        }
        for bad in ["", "-p", "a b", "a/b", "vr-ide)", "x*"] {
            assert!(CrateName::parse(bad).is_none(), "{bad:?}");
        }
        let crates = CrateName::of_files(&[
            "crates/vr-ide/src/orch/worker.rs",
            "crates/vr-git-write/src/lib.rs",
            "crates/vr-ide/tests/x.rs",
            "assets/team/x.md",
            "crates/bad name/x.rs",
            "crates/onlydir",
        ]);
        assert_eq!(
            crates.iter().map(CrateName::as_str).collect::<Vec<_>>(),
            ["vr-ide", "vr-git-write"]
        );
        assert_eq!(Agent::parse("qc"), Some(Agent::Qc));
        assert_eq!(Agent::parse("monitor"), None);
        assert_eq!(Agent::Reviewer.agent_id(), "ai-dev-team:reviewer");
        let id = SessionId::generate().unwrap();
        assert!(SessionId::parse(id.as_str()).is_some());
        assert_eq!(&id.as_str()[14..15], "4");
        assert!("89ab".contains(&id.as_str()[19..20]));
        assert_ne!(id, SessionId::generate().unwrap());
        assert!(SessionId::parse("not-a-uuid").is_none());
        assert!(SessionId::parse("--resume").is_none());
        // Cargo rules are exact (no wildcard); only the git read forms take arguments.
        for r in bash_rules(&[CrateName::parse("vr-ide").unwrap()]) {
            assert!(!r.contains('*') || r.starts_with("Bash(git "), "{r}");
        }
        let msg: Value = serde_json::from_str(&user_message("a\"b\nc")).unwrap();
        assert_eq!(msg["message"]["content"], "a\"b\nc");
        assert!(!user_message("a\nb").contains('\n'));
        // The role is the lifecycle's worker_role of the started task with the agent.
        let started = Started {
            id: "T9".into(),
            worktree: PathBuf::from("/r/.claude/worktrees/T9"),
            branch: "team/T9".into(),
            base: "0".repeat(40),
            revision: 1,
            adopted: false,
        };
        let spec = WorkerSpec::for_started(
            &started,
            Agent::Qc,
            vec![CrateName::parse("vr-ide").unwrap()],
            Model::parse("sonnet").unwrap(),
            SessionId::generate().unwrap(),
        );
        assert_eq!(spec.role(), started.worker_role(Agent::Qc));
        assert_eq!(spec.session_key(), "worker:T9:qc");
    }

    fn origin_git(state: &Path, args: &[&str]) {
        let base = state.parent().unwrap();
        let out = Command::new("git")
            .current_dir(base.join(crate::ai::plugin_fixture::ORIGIN))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", base.join(".plugin-home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn repin(fx: &Fx) {
        let state = fx.env.state_dir.clone();
        let c = crate::ai::plugin_fixture::head(&state);
        let fresh = crate::ai::plugin_fixture::source(&state);
        assert!(fresh.prefetch());
        fresh.wait_idle();
        *lock(&fx.env.run) = Some(PinnedRun {
            source: fresh,
            commit: c,
        });
    }

    #[test]
    fn each_task_role_starts_with_its_agent_only_when_the_snapshot_has_it() {
        for role in [Agent::Developer, Agent::Reviewer, Agent::Qc] {
            let name = role.name();
            // Present: starts with --agent ai-dev-team:<role>.
            let mut fx = fixture("exit");
            fx.spec.agent = role;
            let w = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap();
            w.wait(Duration::from_secs(20)).expect("exits");
            let argv = lines(&read(&fx, "argv.1"));
            let at = argv.iter().position(|a| a == "--agent").expect("--agent");
            assert_eq!(argv[at + 1], format!("ai-dev-team:{name}"));
            assert!(
                !argv.iter().any(|a| a.contains(concat!("vr", "-team"))),
                "{argv:?}"
            );

            // File deleted in a newer pinned commit: refused, nothing started.
            let state = fx.env.state_dir.clone();
            origin_git(&state, &["rm", "-q", &format!("agents/{name}.md")]);
            origin_git(&state, &["commit", "-q", "-m", "drop"]);
            repin(&fx);
            let err = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap_err();
            assert!(
                matches!(&err, WorkerError::Invalid(m) if m.contains(&format!("declares no agent ai-dev-team:{name}"))),
                "{name}: {err:?}"
            );
            assert_eq!(read(&fx, "count").trim(), "1", "{name}: nothing else ran");
            assert!(run_files_left(&fx).is_empty());

            // Present but declaring another name: refused too.
            crate::ai::plugin_fixture::commit(
                &state,
                &format!("agents/{name}.md"),
                "---\nname: other\n---\nx\n",
            );
            repin(&fx);
            let err = Worker::spawn(&fx.env, &fx.spec, brief()).unwrap_err();
            assert!(matches!(&err, WorkerError::Invalid(_)), "{name}: {err:?}");
            assert_eq!(read(&fx, "count").trim(), "1");
        }
    }

    #[test]
    fn the_monitor_is_refused_without_a_pinned_run_and_nothing_starts() {
        let fx = fixture("exit");
        *lock(&fx.env.run) = None;
        let spec = monitor_spec(&fx, Stage::Scan);
        let err = Worker::spawn_monitor(&fx.env, &spec, MONITOR_BRIEF.into()).unwrap_err();
        assert!(matches!(err, WorkerError::Plugin(_)), "{err:?}");
        assert_eq!(read(&fx, "count").trim(), "", "claude never ran");
        assert!(run_files_left(&fx).is_empty());
    }
}
