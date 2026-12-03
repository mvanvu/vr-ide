//! What a `--session` window keeps of the AI panel (D1, D7) and how it comes back: the
//! session file's `[ai]` section ([`AiSection`], T1) holds only tool names, account names,
//! folders, labels and the layout — never a command line (SEC-8, SEC-18).
//!
//! [`from_session`] runs once at start, after the session's workspace roots and tabs are back;
//! from then on [`report`] hands the panel's state to the session store before each save.

use std::path::{Path, PathBuf};

use super::{accounts, spawn, team_start};
use crate::app::App;
use crate::session::{self, AiSection, AiSession};

/// The panel as the session file keeps it.
pub fn capture(app: &App) -> AiSection {
    let p = &app.ai;
    let mut sessions: Vec<AiSession> = p
        .sessions
        .iter()
        // An SSH workspace's session runs on the server: its server folder is never kept in the
        // local session file (SEC-R9), as for remote terminals.
        .filter(|s| !s.tab.is_remote())
        .map(|s| {
            // A promoted tab whose team prompt is still owed (D-WS2-6, AC-T2) is kept as the
            // ordinary session it was, same conversation and account: reopened as a team tab,
            // nothing would type the prompt and its leader would never start.
            let owed = s.switch.owes_prompt();
            let team = s.team && !owed;
            AiSession {
                tool: s.tool.clone(),
                account: s.account.clone().unwrap_or_default(),
                folder: s.root.clone(),
                // The team tab's name the promote gave goes with the team flag; a name the user
                // gave stays.
                label: s
                    .name
                    .clone()
                    .filter(|n| !(owed && s.switch.named && n == app.t("team.tab_name")))
                    .unwrap_or_default(),
                // A refused id is kept: reopened, it is refused again and Enter then starts a new
                // conversation (D88), where an empty id would reopen claude with `--continue`,
                // which may be another tab's conversation (D89). codex with no id already starts
                // new (D79), so its refused id is dropped.
                session_id: s
                    .session_id()
                    .filter(|_| !(s.tool == "codex" && s.id_refused()))
                    .unwrap_or_default()
                    .to_string(),
                // SEC-T9: the kind only; the copy is checked again on reopen.
                kind: if team {
                    session::AI_KIND_TEAM.to_string()
                } else {
                    String::new()
                },
                // P4-2a: the run id only; its record names the pinned commit.
                run: s
                    .run
                    .as_ref()
                    .filter(|_| team)
                    .map(|r| r.as_str().to_string())
                    .unwrap_or_default(),
            }
        })
        .collect();
    // A saved team tab still waiting for its copy check, or kept after a busy one, keeps its
    // place in the file: before the first tab saved after it (tabs opened since come last).
    let mut keys: Vec<usize> = p
        .sessions
        .iter()
        .map(|s| s.restore_pos.unwrap_or(usize::MAX))
        .collect();
    let waiting = p.team_start.iter().filter_map(|w| match &w.then {
        team_start::Then::Restore(job) => Some(job.as_ref()),
        _ => None,
    });
    for job in waiting.chain(p.restore_kept.iter()) {
        let at = keys.iter().position(|&k| k > job.pos).unwrap_or(keys.len());
        keys.insert(at, job.pos);
        sessions.insert(at, job.saved.clone());
    }
    AiSection {
        shown: p.visible,
        width: (p.width_percent != app.settings.ai_width_percent).then_some(p.width_percent),
        sessions,
    }
}

/// The saved team view held while saved team tabs wait for their copy check (QC D3), with the
/// panel and focus as they were when it was held (or after the last reopened tab).
pub(crate) struct HeldView {
    view: session::TeamView,
    mark: Mark,
}

/// What the user changes when they open or close a view, pick a tab or move the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    focus: crate::app::Focus,
    visible: bool,
    active: usize,
    tabs: usize,
    board: bool,
    monitor: bool,
}

impl Mark {
    fn of(app: &App) -> Mark {
        Mark {
            focus: app.focus,
            visible: app.ai.visible,
            active: app.ai.active,
            tabs: app.ai.tab_count(),
            board: app.ai.board.is_some(),
            monitor: app.ai.monitor.is_some(),
        }
    }
}

/// The held view while the user has not moved on from the panel it was held over.
fn held(app: &App) -> Option<&session::TeamView> {
    app.ai
        .restore_view
        .as_ref()
        .filter(|h| h.mark == Mark::of(app))
        .map(|h| &h.view)
}

/// The team view the panel shows, as the session keeps it: kind and task ID only (P2-15).
pub fn capture_view(app: &App) -> Option<session::TeamView> {
    // Still waiting for the saved team tabs: kept as it was read (AC-O9).
    if let Some(view) = held(app) {
        return Some(view.clone());
    }
    if super::monitor_tab::shown(app) {
        return Some(session::TeamView {
            kind: session::VIEW_MONITOR.into(),
            task: String::new(),
        });
    }
    if !super::board_tab::shown(app) {
        return None;
    }
    let tab = app.ai.board.as_ref()?;
    let Some(pane) = &tab.agent else {
        return Some(session::TeamView {
            kind: session::VIEW_BOARD.into(),
            task: String::new(),
        });
    };
    let task = super::agent_tab::current(tab)
        .map(|v| v.task_id.clone())
        .unwrap_or_else(|| pane.task.clone());
    Some(session::TeamView {
        kind: session::VIEW_AGENT.into(),
        task,
    })
}

/// Reopens the saved team view in this local window: the Board, and the Agent pane when its
/// task is on the board; a board or task that is gone gives the Board and one notice.
pub fn restore_view(app: &mut App, view: &session::TeamView) {
    // The Monitor view keeps nothing of its data: it reads the monitor store again when shown.
    if view.kind == session::VIEW_MONITOR {
        super::monitor_tab::show(app);
        return;
    }
    super::board_tab::show(app);
    let has_board = app.ai.board.as_ref().is_some_and(|t| t.board.is_some());
    let agent = view.kind == session::VIEW_AGENT;
    let found = app.ai.board.as_ref().is_some_and(|t| {
        t.board
            .as_ref()
            .is_some_and(|b| !agent || b.rows.iter().any(|r| r.id == view.task))
    });
    if found
        && agent
        && let Some(tab) = &mut app.ai.board
    {
        tab.agent = Some(super::agent_tab::AgentPane {
            task: view.task.clone(),
            ..Default::default()
        });
    }
    if !has_board || !found {
        app.warn(app.t("session.view_missing"));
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
    if let Some(view) = session::take_restored_view(app) {
        // A saved team tab reopens later, after its copy check; the tab it then adds would move
        // the panel off a view opened now, which would be dropped (QC D3). The view waits.
        if waiting(app) > 0 {
            let mark = Mark::of(app);
            app.ai.restore_view = Some(HeldView { view, mark });
        } else {
            restore_view(app, &view);
        }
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

/// Reopens the saved sessions, each on its own conversation when its id was kept (SEC-31), else
/// with its tool's continue arguments (D7), and without sending
/// it any input. A session whose tool is no longer in `ai_tools` (by name) or not on `PATH`,
/// whose folder is not an existing workspace folder, or whose account cannot be used now is not
/// reopened — never on another account (SEC-8, SEC-18) — and gets one error notice. Once a tool
/// has named accounts, its tabs saved on the tool's own config are not reopened either; one
/// warning names them and the accounts to pick from (D71). The keys stay where they are.
pub fn restore(app: &mut App, state: &AiSection) {
    if let Some(w) = state.width {
        app.ai.width_percent = w.clamp(super::WIDTH_MIN, super::WIDTH_MAX);
        app.ai.width_cols = None;
    }
    // Only a session to reopen waits for the login shell's PATH (A5).
    let path = std::cell::OnceCell::new();
    // D71: tabs saved on a tool's own config while that tool now has accounts; one notice.
    let mut own_config: Vec<(String, Vec<String>)> = Vec::new();
    for (pos, s) in state
        .sessions
        .iter()
        .take(session::MAX_AI_SESSIONS)
        .enumerate()
    {
        if s.account.is_empty() && vr_config::valid_tool_name(&s.tool) {
            let named = super::named_accounts(app, &s.tool);
            if !named.is_empty() {
                let shown = crate::git::home_relative(&s.folder);
                match own_config.iter_mut().find(|(t, _)| *t == s.tool) {
                    Some((_, folders)) => folders.push(shown),
                    None => own_config.push((s.tool.clone(), vec![shown])),
                }
                continue;
            }
        }
        let found = path.get_or_init(|| super::agent_path(app));
        match check(app, s, found.as_deref()) {
            Err(why) => app.error(format!("Not reopened: {why}")),
            // AC-T3: a team tab reopens as one once its run's pinned snapshot is checked, off
            // the UI thread; its path is never read from the file (SEC-T8, SEC-T9). Only claude
            // runs as the team (SEC-T12): another tool's "team" tab reopens as an ordinary one.
            // An ordinary local claude tab waits the same way for the current snapshot (P4-2a).
            Ok((root, account)) if super::team_start::needs_check(app, &s.tool, is_team(s)) => {
                let job = team_start::Reopen {
                    saved: s.clone(),
                    pos,
                    root,
                    account,
                    tries: 0,
                };
                if let Err(e) = team_start::check(app, team_start::Then::Restore(Box::new(job))) {
                    app.error(format!("Not reopened: {} ({e})", s.tool));
                }
            }
            Ok((root, account)) => {
                if reopen(app, s, root, account, spawn::Kind::Ordinary)
                    && let Some(last) = app.ai.sessions.last_mut()
                {
                    last.restore_pos = Some(pos);
                }
            }
        }
    }
    if !own_config.is_empty() {
        let parts: Vec<String> = own_config
            .iter()
            .map(|(tool, folders)| {
                let pick: Vec<String> = super::named_accounts(app, tool)
                    .iter()
                    .map(|n| format!("@{n}"))
                    .collect();
                format!(
                    "{tool} in {} ran on {tool}'s own config; pick an account: {}",
                    folders.join(", "),
                    pick.join(", ")
                )
            })
            .collect();
        app.warn(format!("Not reopened: {}", parts.join("; ")));
    }
    let waits = waiting(app) > 0;
    let p = &mut app.ai;
    p.picker = None;
    p.active = 0;
    p.visible = state.shown && (!p.sessions.is_empty() || waits);
    app.dirty = true;
}

/// The saved tab reopens as a team tab: kind "team" on claude (SEC-T12).
pub(crate) fn is_team(s: &AiSession) -> bool {
    s.kind == session::AI_KIND_TEAM && s.tool == spawn::TEAM_TOOL
}

/// Saved tabs waiting for their snapshot check.
fn waiting(app: &App) -> usize {
    app.ai
        .team_start
        .iter()
        .filter(|w| matches!(w.then, team_start::Then::Restore(_)))
        .count()
}

/// Starts the saved session `s` (checked: tool, account, folder) as `kind`: on its own
/// conversation when its id was kept, else as its tool starts again. True when it started (it
/// is then the last tab).
fn reopen(
    app: &mut App,
    s: &AiSession,
    root: PathBuf,
    account: Option<String>,
    kind: spawn::Kind<'_>,
) -> bool {
    let Some(tool) = app
        .settings
        .ai_tools
        .iter()
        .find(|t| t.name == s.tool)
        .cloned()
    else {
        // Only after a wait for the team's copy: the settings changed meanwhile.
        app.error(format!(
            "Not reopened: {}, not in ai_tools",
            crate::ui::safe_text::sanitize(&s.tool)
        ));
        return false;
    };
    let name = Some(s.label.as_str())
        .filter(|l| !l.is_empty())
        .and_then(|n| super::clean_name(n).ok());
    // SEC-31: the tab's own conversation when its id was kept (checked again where the
    // arguments are built), else the continue arguments as before. A team tab with no usable
    // id starts a new conversation with the first prompt (SEC-T11).
    let id = Some(s.session_id.as_str()).filter(|id| !id.is_empty());
    let with_accounts = !super::named_accounts(app, &tool.name).is_empty();
    let start = spawn::again(&tool, id, with_accounts);
    let who = super::usage::account_name(&tool.name, account.as_deref());
    let unknown = start == spawn::Start::Mode(spawn::StartMode::New)
        && spawn::new_without_id(&tool, with_accounts);
    match super::spawn_kind(app, &tool, account, start, &root, name, kind) {
        Err(e) => {
            app.error(format!("Not reopened: {} ({e})", s.tool));
            false
        }
        Ok(()) => {
            if unknown {
                app.info(format!(
                    "{who}: conversation id not known; started a new conversation"
                ));
            }
            true
        }
    }
}

/// Busy answers a saved team tab's check gets before it is kept for the next start instead.
pub(crate) const BUSY_TRIES: u8 = 2;

/// The copy check of a saved team tab answered: the tab reopens as a team tab at its saved
/// place (answers come in any order), or one notice says why not (it is then not written back).
/// A busy answer is passing (another vr-ide's cleanup, or this one's at start, holds the lock):
/// the check runs once more, then the tab stays in the session file for the next start.
pub(crate) fn reopened(
    app: &mut App,
    job: team_start::Reopen,
    ready: Result<team_start::Ready<'_>, String>,
    busy: bool,
) {
    // The user opened or closed a view, picked a tab or moved the focus during the wait: their
    // pick stands, the held view is dropped.
    if held(app).is_none() {
        app.ai.restore_view = None;
    }
    reopen_saved(app, job, ready, busy);
    let mark = Mark::of(app);
    if let Some(h) = &mut app.ai.restore_view {
        h.mark = mark;
    }
    view_after_wait(app);
}

/// The saved team view, once no saved team tab waits for its check any more (each one reopened,
/// was refused or was kept for the next start): it opens over the panel as it is now.
fn view_after_wait(app: &mut App) {
    if waiting(app) > 0 {
        return;
    }
    if let Some(h) = app.ai.restore_view.take() {
        restore_view(app, &h.view);
    }
}

/// [`reopened`] for the tab itself.
fn reopen_saved(
    app: &mut App,
    mut job: team_start::Reopen,
    ready: Result<team_start::Ready<'_>, String>,
    busy: bool,
) {
    let ready = match ready {
        Ok(ready) => ready,
        Err(_) if busy && job.tries + 1 < BUSY_TRIES => {
            job.tries += 1;
            let tool = job.saved.tool.clone();
            if let Err(e) = team_start::check(app, team_start::Then::Restore(Box::new(job))) {
                app.error(format!("Not reopened: {tool} ({e})"));
            }
            return;
        }
        Err(_) if busy => {
            let who = super::usage::account_name(
                &job.saved.tool,
                Some(job.saved.account.as_str()).filter(|a| !a.is_empty()),
            );
            // At a `--session` start this window's own cleanup is the usual holder.
            app.warn(app.tf("team.restore_kept", &[("who", &who)]));
            app.ai.restore_kept.push(job);
            return;
        }
        Err(e) => {
            app.error(format!("Not reopened: {} ({e})", job.saved.tool));
            return;
        }
    };
    let before = app.ai.sessions.len();
    let team = is_team(&job.saved);
    if !reopen(app, &job.saved, job.root, job.account, ready.kind(team)) {
        // A run made for this reopen is forgotten by the check (team_start::finish).
        return;
    }
    // Pushed last: moved before the first tab saved after it (tabs opened since come last).
    let p = &mut app.ai;
    let mut s = p.sessions.pop().expect("just started");
    s.restore_pos = Some(job.pos);
    if s.team {
        s.run = ready.run.cloned();
    }
    let at = p
        .sessions
        .iter()
        .position(|t| t.restore_pos.is_none_or(|q| q > job.pos))
        .unwrap_or(before);
    p.sessions.insert(at, s);
    // The active tab after it, or the picker (which sits after the last tab), moves along.
    if p.active >= at && (p.active < before || p.picker.is_some()) {
        p.active += 1;
    }
    if let Some(b) = p.picker.as_mut().and_then(|k| k.back.as_mut())
        && *b >= at
    {
        *b += 1;
    }
    app.dirty = true;
}

/// The folder and account a saved session may reopen on, or why it may not (the notice's text).
/// The account must pass SEC-15 and its folder SEC-16 now; there is no fallback to `default` or
/// another account (SEC-18).
fn check(
    app: &App,
    s: &AiSession,
    path: Option<&std::ffi::OsStr>,
) -> Result<(PathBuf, Option<String>), String> {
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
    // An empty name is the tool's own config; any other must be usable now.
    let account = match s.account.as_str() {
        "" => None,
        a => {
            let shown = crate::ui::safe_text::sanitize(a);
            accounts::ready(app.ai.state_dir.as_deref(), &tool.name, a)
                .map_err(|why| format!("{tool_name}@{shown}, {why} (no fallback)"))?;
            Some(a.to_string())
        }
    };
    if spawn::resolve(&tool.command, path).is_none() {
        return Err(format!("{tool_name} in {shown}, {tool_name} not on PATH"));
    }
    let root = workspace_root(app, &s.folder)
        .ok_or_else(|| format!("{tool_name} in {shown} (folder missing)"))?;
    Ok((root, account))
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
