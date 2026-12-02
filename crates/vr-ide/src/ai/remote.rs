//! AI sessions of an SSH workspace (R25: AC-R10, AC-R15, SEC-R8, SEC-R18, SEC-R19; D36 Q4).
//!
//! The agent runs on the server: only `claude` or `codex` (the helper's fixed allow-list),
//! found by the helper on the absolute entries of the server's `PATH`, started as argv in a
//! server PTY ([`crate::commands::terminal::remote::start`]) in a server folder. It signs in with
//! the server's own login: no account, account folder, usage report, history link or change
//! capture of this machine is read, written or sent, and of the environment only vr-remote's
//! locale and colour allow-list crosses ([`wire_env`]).
//!
//! Which tools the server has is asked off the UI thread ([`ask`]), once per SSH place (each
//! place is its own server, S8a); the picker shows the last answer of its place and is read
//! again when a new one arrives ([`poll`], run by the picker's sync on every loop pass).
//! `/ai <tool>` starts at once on a tool the server is known to have, else waits for a fresh
//! answer. Every function names the place it acts on: the connection, the shown name and the
//! session's tab are that place's, never another's (SEC-S1, SEC-S8).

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
use crate::places::PlaceId;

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

/// A server's tools as last asked (one per SSH place: [`super::AiPanel::remote_tools`]).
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

/// The last answer of `place`'s server (an empty lookup when it was never asked).
pub(crate) fn lookup(app: &App, place: PlaceId) -> &Lookup {
    static NONE: std::sync::LazyLock<Lookup> = std::sync::LazyLock::new(Lookup::default);
    app.ai.remote_tools.get(&place).unwrap_or(&NONE)
}

/// The connection of SSH place `place`, while it has one.
fn remote_of(app: &App, place: PlaceId) -> Option<&vr_remote::remote::Remote> {
    app.places.ssh(place)?.live().map(|l| &l.remote)
}

/// The server of `place` as notices name it: its validated ssh target, else the host the
/// server reported (sanitized: never raw server text, SEC-R10/SEC-R21/SEC-S8).
pub(crate) fn host(app: &App, place: PlaceId) -> String {
    let target = app
        .places
        .ssh(place)
        .map(|s| s.target.as_str())
        .filter(|t| *t != crate::places::NO_TARGET);
    match (target, remote_of(app, place)) {
        (Some(t), _) => crate::ui::safe_text::sanitize(t),
        (None, Some(r)) => crate::ui::safe_text::sanitize(&r.info().host),
        (None, None) => "?".to_string(),
    }
}

/// Asks the server of `place` which of claude and codex it has, off the UI thread; a call
/// already under way is not asked again. The loop's wake flag is set when the answer is in.
pub(crate) fn ask(app: &mut App, place: PlaceId) {
    let l = lookup(app, place);
    if l.fixed || l.asking.is_some() {
        return;
    }
    let Some(remote) = remote_of(app, place).cloned() else {
        // A place without a connection: its picker says so instead of looking up forever.
        app.ai.remote_tools.entry(place).or_default().answer = Some(Err("not connected".into()));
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
    let l = app.ai.remote_tools.entry(place).or_default();
    match spawned {
        Ok(_) => l.asking = Some(slot),
        Err(e) => l.answer = Some(Err(e.to_string())),
    }
}

/// Takes in every answer that arrived (run on every loop pass): a waiting `/ai <tool>` starts
/// on its place or says why not, and an open picker of that place names the tools its server
/// lacks. True when one did.
pub(crate) fn poll(app: &mut App) -> bool {
    let mut arrived = Vec::new();
    for (place, l) in app.ai.remote_tools.iter_mut() {
        let Some(slot) = &l.asking else {
            continue;
        };
        let Some(answer) = lock(slot).take() else {
            continue;
        };
        l.asking = None;
        l.answer = Some(answer);
        arrived.push((*place, l.then.take()));
    }
    for (place, then) in &arrived {
        if let Some(name) = then
            && let Err(e) = act(app, *place, name)
        {
            app.warn(e);
        }
        if app.ai.picker.as_ref().is_some_and(|p| p.place == *place) {
            notice_missing(app, *place);
        }
    }
    !arrived.is_empty()
}

/// One notice per tool and place for each `ai_tools` entry the server of `place` cannot run: a
/// tool it lacks names the host (AC-R10), any other tool says only claude and codex run there.
pub(crate) fn notice_missing(app: &mut App, place: PlaceId) {
    if lookup(app, place).answer.is_none() {
        return;
    }
    let tools = app.settings.ai_tools.clone();
    for tool in &tools {
        let text = match lookup(app, place).found(tool) {
            Found::No => not_installed(app, place, &tool.name),
            Found::NotAgent => not_agent(app, &tool.name),
            Found::Yes | Found::Unknown | Found::Failed(_) => continue,
        };
        let l = app.ai.remote_tools.entry(place).or_default();
        if l.noticed.insert(tool.name.clone()) {
            app.warn(text);
        }
    }
}

fn not_installed(app: &App, place: PlaceId, tool: &str) -> String {
    let host = host(app, place);
    app.tf(
        "remote_ai.not_installed",
        &[("tool", &tool), ("host", &host)],
    )
}

fn not_agent(app: &App, tool: &str) -> String {
    let tool = crate::ui::safe_text::sanitize(tool);
    app.tf("remote_ai.not_agent", &[("tool", &tool)])
}

/// `/ai <tool>` on SSH place `place`: never an account (the server's own login, D36 Q4).
/// Starts at once on a tool the server is known to have; otherwise asks the server again and
/// acts on the answer ([`poll`]).
pub(crate) fn open_tool(app: &mut App, place: PlaceId, name: &str) -> Result<(), String> {
    let tool = super::find_tool(app, name)?;
    let (found, fixed) = {
        let l = lookup(app, place);
        (l.found(&tool), l.fixed)
    };
    match found {
        Found::NotAgent => return Err(not_agent(app, &tool.name)),
        Found::Yes => return act(app, place, &tool.name),
        _ if fixed => return act(app, place, &tool.name),
        _ => {}
    }
    if remote_of(app, place).is_none() {
        // Nobody can answer a place without a connection: no start is left waiting (a later
        // answer after a reconnect must not start what was asked now), and it says so at once.
        app.ai.remote_tools.entry(place).or_default().then = None;
        let host = host(app, place);
        return Err(app.tf("remote_ai.not_connected", &[("host", &host)]));
    }
    app.ai.remote_tools.entry(place).or_default().then = Some(tool.name.clone());
    ask(app, place);
    Ok(())
}

/// Starts `name` as a New session on `place` after its server's answer, or says why not.
fn act(app: &mut App, place: PlaceId, name: &str) -> Result<(), String> {
    let tool = super::find_tool(app, name)?;
    match lookup(app, place).found(&tool) {
        Found::Yes => {}
        Found::No => {
            let l = app.ai.remote_tools.entry(place).or_default();
            l.noticed.insert(tool.name.clone());
            return Err(not_installed(app, place, &tool.name));
        }
        Found::NotAgent => return Err(not_agent(app, &tool.name)),
        Found::Failed(why) => {
            let host = host(app, place);
            return Err(app.tf(
                "remote_ai.lookup_failed",
                &[("host", &host), ("reason", &why)],
            ));
        }
        Found::Unknown => {
            let host = host(app, place);
            return Err(app.tf("remote_ai.looking", &[("host", &host)]));
        }
    }
    let folder = super::start_at(app, place);
    // Two or more folders of the place, or none: the picker asks for the folder (AC-5).
    if super::picker::asks_folder_in(app, place) {
        super::open_picker_in(app, place);
        let mut step = super::picker::FolderStep::build_in(app, place, &tool.name, None, &folder);
        step.new_only = true;
        if let Some(p) = &mut app.ai.picker {
            p.folders = Some(step);
        }
        return Ok(());
    }
    let start = spawn::Start::Mode(StartMode::New);
    spawn(app, place, &tool, None, start, &folder, None, false)?;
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

/// Starts `tool` on the server of SSH place `place` in its server folder `root`; returns at
/// once with the tab's terminal, its title program and output flag (the server is asked off
/// the UI thread). Only that place's connection is used (SEC-S1).
fn start(
    app: &App,
    place: PlaceId,
    tool: &AiTool,
    mode: StartMode,
    root: &Path,
) -> Result<(Terminal, PathBuf, Arc<AtomicBool>), String> {
    let program = program(tool, mode).ok_or_else(|| not_agent(app, &tool.name))?;
    let host = host(app, place);
    let not_connected = || app.tf("remote_ai.not_connected", &[("host", &host)]);
    let Some(r) = remote_of(app, place) else {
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

/// A new session of `tool` on the server of SSH place `place` in its folder `root` (the
/// remote half of [`super::spawn_kind_in`]): no account, no team copy, no plugin snapshot, no
/// workspace grant, no change tracker, no usage files, no account switch. Its tab is that
/// place's from the start.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn(
    app: &mut App,
    place: PlaceId,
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
    let (t, program, output) = start(app, place, tool, mode, root)?;
    let mut tab = TermTab::new(t, program, output);
    tab.set_place(place);
    tab.cwd = Some(root.to_path_buf());
    let mut session = super::AiSession::new(tab, &tool.name, None, root.to_path_buf(), mode);
    session.name = name;
    session.auto_switch = false;
    session.started(spawn::Start::Mode(mode));
    app.ai.sessions.push(session);
    app.dirty = true;
    Ok(())
}

/// Enter on session `i` that ended or lost its link (AC-R15): its tool again on its own place's
/// server in its folder, with the continue words when the tool has them; while the link is
/// down one notice says so and nothing starts.
pub(crate) fn restart(app: &mut App, i: usize) {
    let Some(s) = app.ai.sessions.get(i) else {
        return;
    };
    let place = super::session_place(app, s);
    let (name, root) = (s.tool.clone(), s.root.clone());
    let result = super::find_tool(app, &name).and_then(|tool| {
        let mode = spawn::again_mode(&tool);
        start(app, place, &tool, mode, &root).map(|r| (r, mode))
    });
    match result {
        Ok(((t, program, output), mode)) => {
            if let Some(s) = app.ai.sessions.get_mut(i) {
                s.tab.replace(t, program, output);
                s.tab.set_place(place);
                s.mode = mode;
                s.limit_seen = false;
                s.started(spawn::Start::Mode(mode));
            }
            app.dirty = true;
        }
        Err(e) => app.warn(e),
    }
}
