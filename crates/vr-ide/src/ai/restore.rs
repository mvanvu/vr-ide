//! What a `--session` window keeps of the AI panel (D1, D7) and how it comes back: the
//! session file's `[ai]` section ([`AiSection`], T1) holds only tool names, folders,
//! labels and the layout — never a command line (SEC-8).
//!
//! [`from_session`] runs once at start, after the session's workspace roots and tabs are back;
//! from then on [`report`] hands the panel's state to the session store before each save.

use std::path::{Path, PathBuf};

use super::spawn;
use crate::app::App;
use crate::session::{self, AiSection, AiSession};

/// The panel as the session file keeps it.
pub fn capture(app: &App) -> AiSection {
    let p = &app.ai;
    let sessions: Vec<AiSession> = p
        .sessions
        .iter()
        // An SSH workspace's session runs on the server: its server folder is never kept in the
        // local session file (SEC-R9), as for remote terminals.
        .filter(|s| !s.tab.is_remote())
        .map(|s| AiSession {
            tool: s.tool.clone(),
            folder: s.root.clone(),
            label: s.name.clone().unwrap_or_default(),
        })
        .collect();
    AiSection {
        shown: p.visible,
        width: (p.width_percent != app.settings.ai_width_percent).then_some(p.width_percent),
        sessions,
    }
}

/// Reopens the AI section the session file was read with (once), then keeps the file in step
/// with the panel. A window without `--session` has no section and reports nothing.
pub fn from_session(app: &mut App) {
    if app.session.is_none() {
        return;
    }
    if let Some(state) = session::take_restored_ai(app) {
        restore(app, &state);
    }
    // What could not be reopened is not written back.
    let now = capture(app);
    session::set_ai(app, now.clone());
    app.ai.reported = Some(now);
}

/// Hands the panel's state to the session store when it changed since the last call (the
/// store's save checks and the quit save call this first). Nothing before [`from_session`].
pub fn report(app: &mut App) {
    let Some(last) = &app.ai.reported else {
        return;
    };
    let now = capture(app);
    if *last != now {
        session::set_ai(app, now.clone());
        app.ai.reported = Some(now);
    }
}

/// Reopens the saved sessions with their tool's continue arguments (D7), without sending it any
/// input. A session whose tool is no longer in `ai_tools` (by name) or not on `PATH`, or whose
/// folder is not an existing workspace folder, is not reopened (SEC-8) and gets one error
/// notice. The keys stay where they are.
pub fn restore(app: &mut App, state: &AiSection) {
    if let Some(w) = state.width {
        app.ai.width_percent = w.clamp(super::WIDTH_MIN, super::WIDTH_MAX);
        app.ai.width_cols = None;
    }
    // Only a session to reopen waits for the login shell's PATH (A5).
    let path = std::cell::OnceCell::new();
    for s in state.sessions.iter().take(session::MAX_AI_SESSIONS) {
        let found = path.get_or_init(|| super::agent_path(app));
        match check(app, s, found.as_deref()) {
            Err(why) => app.error(format!("Not reopened: {why}")),
            Ok(root) => {
                reopen(app, s, root);
            }
        }
    }
    let p = &mut app.ai;
    p.picker = None;
    p.active = 0;
    p.visible = state.shown && !p.sessions.is_empty();
    app.dirty = true;
}

/// Starts the saved session `s` (checked: tool, folder) as its tool starts again. True when it
/// started (it is then the last tab).
fn reopen(app: &mut App, s: &AiSession, root: PathBuf) -> bool {
    let Some(tool) = app
        .settings
        .ai_tools
        .iter()
        .find(|t| t.name == s.tool)
        .cloned()
    else {
        app.error(format!(
            "Not reopened: {}, not in ai_tools",
            crate::ui::safe_text::sanitize(&s.tool)
        ));
        return false;
    };
    let name = Some(s.label.as_str())
        .filter(|l| !l.is_empty())
        .and_then(|n| super::clean_name(n).ok());
    let mode = spawn::restart_mode(&tool);
    let unknown = spawn::restarts_new(&tool);
    match super::spawn_start(app, &tool, mode, &root, name) {
        Err(e) => {
            app.error(format!("Not reopened: {} ({e})", s.tool));
            false
        }
        Ok(()) => {
            if unknown {
                app.info(format!(
                    "{}: conversation id not known; started a new conversation",
                    tool.name
                ));
            }
            true
        }
    }
}

/// The folder a saved session may reopen on, or why it may not (the notice's text).
fn check(app: &App, s: &AiSession, path: Option<&std::ffi::OsStr>) -> Result<PathBuf, String> {
    let shown = crate::git::home_relative(&s.folder);
    let tool_name = if vr_config::valid_tool_name(&s.tool) {
        s.tool.clone()
    } else {
        crate::ui::safe_text::sanitize(&s.tool)
    };
    let Some(tool) = app.settings.ai_tools.iter().find(|t| t.name == s.tool) else {
        return Err(format!(
            "{tool_name} in {shown}, {tool_name} is not in ai_tools"
        ));
    };
    if spawn::resolve(&tool.command, path).is_none() {
        return Err(format!("{tool_name} in {shown}, {tool_name} not on PATH"));
    }
    workspace_root(app, &s.folder).ok_or_else(|| format!("{tool_name} in {shown} (folder missing)"))
}

/// `root` when it is one of the workspace's folders and exists, canonical.
fn workspace_root(app: &App, root: &Path) -> Option<PathBuf> {
    // place: guarded (start-up restore, local window)
    let canonical = root.canonicalize().ok().filter(|p| p.is_dir())?;
    app.workspace
        .roots()
        .iter()
        .filter_map(|r| r.local_path())
        // place: guarded (start-up restore, local window)
        .any(|r| r == root || r.canonicalize().is_ok_and(|p| p == canonical))
        .then_some(canonical)
}
