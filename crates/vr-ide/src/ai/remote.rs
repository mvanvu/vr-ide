//! AI sessions of an SSH workspace (R25: AC-R10, AC-R15, SEC-R8, SEC-R18, SEC-R19; D36 Q4).
//!
//! The agent runs on the server: only `claude` or `codex` (the helper's fixed allow-list),
//! found by the helper on the absolute entries of the server's `PATH`, started as argv in a
//! server PTY ([`crate::commands::terminal::remote::start`]) in a server folder. It signs in with
//! the server's own login: no account, account folder, usage report, history link or change
//! capture of this machine is read, written or sent, and of the environment only vr-remote's
//! locale and colour allow-list crosses ([`wire_env`]).
//!
//! Which tools the server has is asked off the UI thread ([`ask`]); the picker shows the last
//! answer and is read again when a new one arrives ([`poll`], run by the picker's sync on every
//! loop pass). `/ai <tool>` starts at once on a tool the server is known to have, else waits for
//! a fresh answer.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use vr_config::AiTool;
use vr_remote::pty::{AgentTool, Program};
use vr_term::{SpawnExtras, Terminal};

use super::spawn::{self, StartMode};
use crate::app::App;
use crate::commands::terminal::{self as term, TermTab};

/// The tools the helper may run (SEC-R18), in the order they are asked for.
const AGENTS: [&str; 2] = ["claude", "codex"];

/// The agent the server runs for `tool`: `ai_tools` entries named `claude` or `codex`. Their
/// local `command` and its path mean nothing on the server.
pub(crate) fn agent_of(tool: &AiTool) -> Option<AgentTool> {
    match tool.name.as_str() {
        "claude" => Some(AgentTool::Claude),
        "codex" => Some(AgentTool::Codex),
        _ => None,
    }
}

/// What the server is asked to run for `tool` in `mode`: the agent with the tool's own words
/// from settings (`args`, then the continue words); `None` for a tool the server cannot run.
pub(crate) fn program(tool: &AiTool, mode: StartMode) -> Option<Program> {
    let agent = agent_of(tool)?;
    let args = spawn::args(tool, mode)
        .into_iter()
        .map(String::into_bytes)
        .collect();
    Some(Program::Agent { tool: agent, args })
}

/// The variables of `vars` that may cross the wire (SEC-R19): vr-remote's allow-list of plain
/// locale and colour values; never an account folder, key, token or path.
pub(crate) fn wire_env(
    vars: impl Iterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    vr_remote::pty::filter_env(vars)
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from_vec(v)))
        .collect()
}

/// The server's answer: whether it has claude and codex; `Err`: why the call failed.
type Answer = Result<[bool; 2], String>;

/// The server's tools as last asked (one per window).
#[derive(Default)]
pub(crate) struct Lookup {
    answer: Option<Answer>,
    /// The call under way; its thread fills the slot.
    asking: Option<Arc<Mutex<Option<Answer>>>>,
    /// `/ai <tool>` waiting for the answer: the tool's name.
    then: Option<String>,
    /// Tools already said missing in this window (one notice each).
    noticed: BTreeSet<String>,
    /// Tests: the answer is given and the server is never asked.
    fixed: bool,
}

/// What the server can do with an `ai_tools` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Yes,
    /// The server has no such program.
    No,
    /// Not `claude` or `codex`: the helper runs nothing else.
    NotAgent,
    /// Not asked yet, or asked and not answered.
    Unknown,
    /// The call failed (link down, refused).
    Failed(String),
}

impl Lookup {
    /// A lookup that already answered (tests; the server is never asked).
    #[cfg(test)]
    pub(crate) fn fixed(claude: bool, codex: bool) -> Lookup {
        Lookup {
            answer: Some(Ok([claude, codex])),
            fixed: true,
            ..Lookup::default()
        }
    }

    /// A lookup that never answers (tests).
    #[cfg(test)]
    pub(crate) fn fixed_pending() -> Lookup {
        Lookup {
            fixed: true,
            ..Lookup::default()
        }
    }

    /// A lookup whose call failed with `why` (tests).
    #[cfg(test)]
    pub(crate) fn fixed_failed(why: &str) -> Lookup {
        Lookup {
            answer: Some(Err(why.to_string())),
            fixed: true,
            ..Lookup::default()
        }
    }

    /// No answer yet, or a newer one is on its way.
    pub(crate) fn pending(&self) -> bool {
        self.answer.is_none() || self.asking.is_some()
    }

    /// Why the last call failed.
    pub(crate) fn failure(&self) -> Option<&str> {
        match &self.answer {
            Some(Err(why)) => Some(why),
            _ => None,
        }
    }

    pub(crate) fn found(&self, tool: &AiTool) -> Found {
        let Some(i) = AGENTS.iter().position(|a| *a == tool.name) else {
            return Found::NotAgent;
        };
        match &self.answer {
            None => Found::Unknown,
            Some(Err(why)) => Found::Failed(why.clone()),
            Some(Ok(has)) if has[i] => Found::Yes,
            Some(Ok(_)) => Found::No,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The server as notices name it: the validated ssh target, else the host the server reported
/// (sanitized: never raw server text, SEC-R10/SEC-R21).
pub(crate) fn host(app: &App) -> String {
    match (app.remote_target(), app.remote()) {
        (Some(t), _) => t.to_string(),
        (None, Some(r)) => crate::ui::safe_text::sanitize(&r.info().host),
        (None, None) => "?".to_string(),
    }
}

/// Asks the server which of claude and codex it has, off the UI thread; a call already under
/// way is not asked again. The loop's wake flag is set when the answer is in.
pub(crate) fn ask(app: &mut App) {
    let l = &app.ai.remote_tools;
    if l.fixed || l.asking.is_some() {
        return;
    }
    let Some(remote) = app.remote().cloned() else {
        return;
    };
    let slot = Arc::new(Mutex::new(None));
    let filled = slot.clone();
    let wake = app.terminal.wake_handle();
    let spawned = std::thread::Builder::new()
        .name("vr-ide-ai-which".into())
        .spawn(move || {
            let answer = match remote.try_which(&AGENTS) {
                Ok(found) => Ok([0, 1].map(|i| found.get(i).is_some_and(Option::is_some))),
                Err(e) => Err(crate::ui::safe_text::sanitize(&e.to_string())),
            };
            *lock(&filled) = Some(answer);
            wake.store(true, Ordering::Release);
        });
    match spawned {
        Ok(_) => app.ai.remote_tools.asking = Some(slot),
        Err(e) => app.ai.remote_tools.answer = Some(Err(e.to_string())),
    }
}

/// Takes in an answer that arrived (run on every loop pass): a waiting `/ai <tool>` starts or
/// says why not, and an open picker names the tools the server lacks. True when it did.
pub(crate) fn poll(app: &mut App) -> bool {
    let l = &mut app.ai.remote_tools;
    let Some(slot) = &l.asking else {
        return false;
    };
    let Some(answer) = lock(slot).take() else {
        return false;
    };
    l.asking = None;
    l.answer = Some(answer);
    if let Some(name) = l.then.take()
        && let Err(e) = act(app, &name)
    {
        app.warn(e);
    }
    if app.ai.picker.is_some() {
        notice_missing(app);
    }
    true
}

/// One notice per tool and window for each `ai_tools` entry the server cannot run: a tool it
/// lacks names the host (AC-R10), any other tool says only claude and codex run there.
pub(crate) fn notice_missing(app: &mut App) {
    if app.ai.remote_tools.answer.is_none() {
        return;
    }
    let tools = app.settings.ai_tools.clone();
    for tool in &tools {
        let text = match app.ai.remote_tools.found(tool) {
            Found::No => not_installed(app, &tool.name),
            Found::NotAgent => not_agent(app, &tool.name),
            Found::Yes | Found::Unknown | Found::Failed(_) => continue,
        };
        if app.ai.remote_tools.noticed.insert(tool.name.clone()) {
            app.warn(text);
        }
    }
}

fn not_installed(app: &App, tool: &str) -> String {
    let host = host(app);
    app.tf(
        "remote_ai.not_installed",
        &[("tool", &tool), ("host", &host)],
    )
}

fn not_agent(app: &App, tool: &str) -> String {
    let tool = crate::ui::safe_text::sanitize(tool);
    app.tf("remote_ai.not_agent", &[("tool", &tool)])
}

/// `/ai <tool>` in a remote window: never an account (the server's own login, D36 Q4). Starts
/// at once on a tool the server is known to have; otherwise asks the server again and acts on
/// the answer ([`poll`]).
pub(crate) fn open_tool(app: &mut App, name: &str) -> Result<(), String> {
    let tool = super::find_tool(app, name)?;
    match app.ai.remote_tools.found(&tool) {
        Found::NotAgent => return Err(not_agent(app, &tool.name)),
        Found::Yes => return act(app, &tool.name),
        _ if app.ai.remote_tools.fixed => return act(app, &tool.name),
        _ => {}
    }
    app.ai.remote_tools.then = Some(tool.name.clone());
    ask(app);
    Ok(())
}

/// Starts `name` as a New session after the server's answer, or says why not.
fn act(app: &mut App, name: &str) -> Result<(), String> {
    let tool = super::find_tool(app, name)?;
    match app.ai.remote_tools.found(&tool) {
        Found::Yes => {}
        Found::No => {
            app.ai.remote_tools.noticed.insert(tool.name.clone());
            return Err(not_installed(app, &tool.name));
        }
        Found::NotAgent => return Err(not_agent(app, &tool.name)),
        Found::Failed(why) => {
            let host = host(app);
            return Err(app.tf(
                "remote_ai.lookup_failed",
                &[("host", &host), ("reason", &why)],
            ));
        }
        Found::Unknown => {
            let host = host(app);
            return Err(app.tf("remote_ai.looking", &[("host", &host)]));
        }
    }
    let folder = super::start_folder(app);
    // Two or more workspace folders, or none: the picker asks for the folder (AC-5).
    if super::picker::asks_folder(app) {
        super::open_picker(app);
        let mut step = super::picker::FolderStep::build(app, &tool.name, None, &folder);
        step.new_only = true;
        if let Some(p) = &mut app.ai.picker {
            p.folders = Some(step);
        }
        return Ok(());
    }
    super::spawn_session(app, &tool, None, StartMode::New, &folder, None)?;
    app.ai.picker = None;
    app.ai.active = app.ai.sessions.len() - 1;
    super::reveal(app);
    Ok(())
}

/// The modes a server start runs in: a start by id becomes the continue words (no id is ever
/// known in a remote window: the usage report is local), and "Choose earlier" is not offered.
fn server_mode(start: spawn::Start<'_>) -> StartMode {
    match start.mode() {
        StartMode::New => StartMode::New,
        StartMode::Continue | StartMode::Resume => StartMode::Continue,
    }
}

/// Starts `tool` on the server in server folder `root`; returns at once with the tab's
/// terminal, its title program and output flag (the server is asked off the UI thread).
fn start(
    app: &App,
    tool: &AiTool,
    mode: StartMode,
    root: &Path,
) -> Result<(Terminal, PathBuf, Arc<AtomicBool>), String> {
    let program = program(tool, mode).ok_or_else(|| not_agent(app, &tool.name))?;
    let host = host(app);
    let not_connected = || app.tf("remote_ai.not_connected", &[("host", &host)]);
    let Some(r) = app.remote() else {
        return Err(not_connected());
    };
    let output = Arc::new(AtomicBool::new(false));
    let (cols, rows) = super::grid_size(app);
    let s = term::remote::Start {
        program,
        dir: Some(root.to_path_buf()),
        env: wire_env(std::env::vars_os()),
        cols,
        rows,
        scrollback: app.terminal.scrollback,
        extras: SpawnExtras {
            attention: true,
            ..SpawnExtras::default()
        },
        notify: term::notify_for(app, &output),
        lang: app.lang(),
        agent: true,
    };
    match term::remote::start(r, s) {
        // The tab names the tool, never a local program path.
        Ok(t) => Ok((t, PathBuf::from(&tool.name), output)),
        Err(term::remote::StartError::NotConnected) => Err(not_connected()),
        Err(term::remote::StartError::Term(e)) => Err(e.to_string()),
    }
}

/// A new session of `tool` on the server in `root` (the remote half of
/// [`super::spawn_kind`]): no account, no team copy, no change tracker, no usage files, no
/// account switch.
pub(crate) fn spawn(
    app: &mut App,
    tool: &AiTool,
    account: Option<&str>,
    start_as: spawn::Start<'_>,
    root: &Path,
    name: Option<String>,
    team: bool,
) -> Result<(), String> {
    if account.is_some() {
        return Err(crate::place::not_available(
            app.lang(),
            "AI accounts, usage and switching",
        ));
    }
    if team {
        return Err(crate::place::not_available(app.lang(), "The AI team"));
    }
    let mode = server_mode(start_as);
    let (t, program, output) = start(app, tool, mode, root)?;
    let mut tab = TermTab::new(t, program, output);
    tab.set_remote();
    tab.cwd = Some(root.to_path_buf());
    let mut session = super::AiSession::new(tab, &tool.name, None, root.to_path_buf(), mode);
    session.name = name;
    session.auto_switch = false;
    session.started(spawn::Start::Mode(mode));
    app.ai.sessions.push(session);
    app.dirty = true;
    Ok(())
}

/// Enter on session `i` that ended or lost its link (AC-R15): its tool again on the server in
/// its folder, with the continue words when the tool has them; while the link is down one
/// notice says so and nothing starts.
pub(crate) fn restart(app: &mut App, i: usize) {
    let Some(s) = app.ai.sessions.get(i) else {
        return;
    };
    let (name, root) = (s.tool.clone(), s.root.clone());
    let result = super::find_tool(app, &name).and_then(|tool| {
        let mode = spawn::again_mode(&tool);
        start(app, &tool, mode, &root).map(|r| (r, mode))
    });
    match result {
        Ok(((t, program, output), mode)) => {
            if let Some(s) = app.ai.sessions.get_mut(i) {
                s.tab.replace(t, program, output);
                s.tab.set_remote();
                s.mode = mode;
                s.limit_seen = false;
                s.started(spawn::Start::Mode(mode));
            }
            app.dirty = true;
        }
        Err(e) => app.warn(e),
    }
}
