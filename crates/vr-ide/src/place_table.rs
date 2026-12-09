//! The command guard table (SEC-R8, AC-R17): where each named command and slash command may
//! run. `App::run_command` and the slash runner are the only dispatchers and both ask this
//! table first, so no command file carries its own place check.
//!
//! A test fails when a registered command or slash command has no row, or a row names nothing
//! registered: a new command cannot reach a remote window without someone deciding here.

/// Where a command may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Where {
    /// Touches no workspace path (editing the buffer, panels, the theme).
    Any,
    /// Acts on a place's workspace: the place of the object it acts on (a document, a result,
    /// an explorer row) or else the active place (`App::active_place`), through that place's
    /// own file system and terminals. Runs on every place.
    Placed,
    /// Works only on the local disk; refused with "<feature> is not available in an SSH
    /// workspace yet" while an SSH place is active (SEC-S3; until S10a: in the old remote
    /// window, `App::place_allows`).
    LocalOnly(&'static str),
}

use Where::{Any, LocalOnly, Placed};

pub const REPLACE_FILES: Where = LocalOnly("Replace in files");
const AI_CHANGES: Where = LocalOnly("AI change review");
const WORKSPACE_FILE: Where = LocalOnly("Saving a workspace file");
pub const RECENT_WORKSPACES: Where = LocalOnly("Opening a recent workspace");
/// SEC-R8: the folder picker lists the local disk, so a remote window never opens it.
pub const LOCAL_FOLDER: Where = LocalOnly("Opening a local folder");
/// A plain `ssh` tab runs `ssh` on this machine and its folder is LOCAL (`commands::ssh`
/// `active_base`), whatever place is active: with the old remote window gone (AC-R19 was
/// about that window) it runs from every place.
const PLAIN_SSH: Where = Any;
/// T4a: the team copy and its `--plugin-dir` path are on the local disk; a server claude
/// could not load them.
const AI_TEAM: Where = LocalOnly("The AI team");
/// P2-11: the board is read through the local orchestrator store (SEC-O13).
const TEAM_BOARD: Where = LocalOnly("The team board");
const TEAM_AGENT: Where = LocalOnly("The team agent view");
/// M8 (AC-M14, SEC-M10): the monitor store is in the local state folder and its switch belongs
/// to the local orchestrator.
const TEAM_MONITOR: Where = LocalOnly("The team monitor");
/// HU-0: the hand-off files are on the local disk; a server session is never typed into.
const AI_CLEAR: Where = LocalOnly("Clearing an AI session's context");
/// DC6 (02_plan-cleanup.md §3): the Disk Cleanup view scans and cleans this machine only (its
/// docker, tool caches and LOCAL's build output); never while an SSH place is active.
pub const DISK_CLEANUP: Where = LocalOnly("Disk Cleanup");

/// Every registered command id.
pub const COMMANDS: &[(&str, Where)] = &[
    ("app.quit", Any),
    ("app.palette", Any),
    // D116: restarts the local vr-ide; a remote window comes back as its session restore does
    // (the workspace first in the recent remote list, reconnected from there).
    ("ide.reload", Any),
    ("file.save", Placed),
    ("file.save_as", Placed),
    ("file.save_overwrite", Placed),
    ("file.close", Placed),
    ("file.open", Placed),
    ("file.reload", Placed),
    ("file.goto", Placed),
    ("edit.undo", Any),
    ("edit.redo", Any),
    ("edit.copy", Any),
    ("edit.cut", Any),
    ("edit.paste", Any),
    ("edit.select_all", Any),
    ("edit.delete_line", Any),
    ("edit.duplicate_line", Any),
    ("edit.move_line_up", Any),
    ("edit.move_line_down", Any),
    ("edit.indent", Any),
    ("edit.outdent", Any),
    ("edit.toggle_comment", Any),
    ("editor.edit_mode", Any),
    ("editor.read_mode", Any),
    ("editor.toggle_blame", Placed),
    ("tab.next", Any),
    ("tab.prev", Any),
    ("nav.goto_line", Any),
    ("focus.cycle", Any),
    ("focus.editor", Any),
    ("explorer.toggle", Placed),
    ("explorer.focus", Placed),
    ("explorer.toggle_focus", Placed),
    ("explorer.reveal", Placed),
    ("explorer.new", Placed),
    ("explorer.new_file", Placed),
    ("explorer.new_folder", Placed),
    ("explorer.rename", Placed),
    ("explorer.copy", Placed),
    ("explorer.cut", Placed),
    ("explorer.paste", Placed),
    ("explorer.move", Placed),
    ("explorer.delete", Placed),
    ("explorer.toggle_hidden", Placed),
    ("explorer.toggle_ignored", Placed),
    ("explorer.search_folder", Placed),
    ("explorer.goto_file", Placed),
    ("explorer.replace_folder", LocalOnly("Replace in folder")),
    ("find.open", Any),
    ("find.next", Any),
    ("find.prev", Any),
    ("find.replace_open", Any),
    ("find.replace_one", Any),
    ("find.replace_all", Any),
    ("search.project", Placed),
    ("search.workspace_folder", Placed),
    ("search.next_result", Placed),
    ("search.prev_result", Placed),
    ("search.replace_project", REPLACE_FILES),
    ("search.replace_workspace_folder", REPLACE_FILES),
    ("terminal.new", Placed),
    ("terminal.toggle", Placed),
    ("terminal.close", Any),
    ("terminal.hide", Any),
    ("terminal.next", Any),
    ("terminal.prev", Any),
    ("terminal.grow", Any),
    ("terminal.shrink", Any),
    ("terminal.toggle_position", Any),
    ("terminal.full_screen", Any),
    ("workspace.add_workspace", LOCAL_FOLDER),
    ("workspace.add_folder", Placed),
    ("workspace.remove_folder", Placed),
    ("workspace.open", Placed),
    ("workspace.save_as", WORKSPACE_FILE),
    ("workspace.open_recent", RECENT_WORKSPACES),
    ("ssh.connect", PLAIN_SSH),
    // Refused by the command itself in a remote window ("already connected"), with the target.
    ("remote.connect", Any),
    // Act on the window's own link; a local window gets "not connected".
    ("remote.disconnect", Any),
    ("remote.retry", Any),
    // S15: acts on the command's SSH place (the active one, else the window's only one) and
    // vr-ide's own records of its target; no workspace path of any place is touched.
    ("remote.forget", Any),
    ("ai.toggle", Placed),
    ("ai.new", Placed),
    ("ai.next", Any),
    ("ai.prev", Any),
    ("ai.grow", Any),
    ("ai.shrink", Any),
    ("ai.rename", Any),
    ("ai.close", Any),
    ("ai.start_team", AI_TEAM),
    // AW-4: downloads into the local state folder's plugin clone and snapshots.
    ("ai.team_update", AI_TEAM),
    ("ai.clear_context", AI_CLEAR),
    // AW-5: types the plugin's command into the active claude tab of this machine only.
    ("ai.team_hangs_up", AI_TEAM),
    ("ai.team_iam_back", AI_TEAM),
    ("ai.changes", AI_CHANGES),
    ("ai.keep", AI_CHANGES),
    ("ai.revert", AI_CHANGES),
    ("team.board", TEAM_BOARD),
    ("team.agent", TEAM_AGENT),
    // P2-17: the import writes the local board store; the questions live in the local
    // orchestrator. Both are the team board's (`// place: local-only`, SEC-O13).
    ("team.import_board", TEAM_BOARD),
    ("team.answer", TEAM_BOARD),
    // R1: the report is built from the local board and vr-ide's own run log.
    ("team.report", TEAM_BOARD),
    // M8: the Monitor view reads the local monitor store; the switch writes it.
    ("team.monitor", TEAM_MONITOR),
    ("team.monitor_destination", TEAM_MONITOR),
    ("team.monitor_toggle", TEAM_MONITOR),
    ("cleanup.open", DISK_CLEANUP),
    // D-WS2-24: the welcome calendar card's view, held in memory; no workspace path.
    ("calendar.prev_month", Any),
    ("calendar.next_month", Any),
    ("calendar.choose_month", Any),
    ("calendar.today", Any),
];

/// Every slash command name (without the slash).
pub const SLASH: &[(&str, Where)] = &[
    ("save-as", Placed),
    ("reload-file", Placed),
    ("rename", Placed),
    ("copy-path", Any),
    ("copy-relpath", Any),
    ("recent", LocalOnly("Opening a recent file")),
    ("sort", Any),
    ("unique", Any),
    ("upper", Any),
    ("lower", Any),
    ("trim", Any),
    ("indent", Any),
    ("eol", Any),
    ("lang", Any),
    ("term right", Any),
    ("term bottom", Any),
    ("run", Placed),
    ("ai", Placed),
    ("team", AI_TEAM),
    ("ssh", PLAIN_SSH),
    ("remote", Any),
    // FT-FORGET: rewrites only vr-ide's own recent lists in the local state folder (an open
    // place of the target gets the `remote.forget` question); no workspace path is touched.
    ("remote forget", Any),
    ("ws add", Placed),
    ("ws remove", Placed),
    ("ws save", WORKSPACE_FILE),
    ("ws open", Placed),
    ("ws recent", RECENT_WORKSPACES),
    ("theme", Any),
    ("hidden", Placed),
    ("ignored", Placed),
    ("set", Any),
    // D36 Q5: they open local files.
    ("config", LocalOnly("Editing settings.toml")),
    ("keymap", LocalOnly("Editing keymap.toml")),
    ("keys", LocalOnly("The key table")),
    ("help", Any),
    ("reload", Any),
    ("q", Any),
    ("q!", Any),
];

/// `/ai` actions on the local AI accounts (D36 Q4: a remote window uses the server's own login).
const AI_ACCOUNTS: Where = LocalOnly("AI accounts, usage and switching");

/// The rule of command `id`. A command with no row is refused in a remote window (the
/// completeness test keeps that from happening).
pub fn command(id: &str) -> Where {
    lookup(COMMANDS, id).unwrap_or(LocalOnly("This command"))
}

/// The rule of slash command `name` run with `arg`: `/ai usage`, `/ai autoswitch` and an
/// `@account` word act on the local AI accounts.
pub fn slash(name: &str, arg: &str) -> Where {
    if name == "ai" {
        let mut words = arg.split_whitespace();
        match words.next().unwrap_or("") {
            // A session name may start with `@`.
            "rename" => {}
            "usage" | "autoswitch" => return AI_ACCOUNTS,
            tool if tool.starts_with('@') || words.any(|w| w.starts_with('@')) => {
                return AI_ACCOUNTS;
            }
            _ => {}
        }
    }
    lookup(SLASH, name).unwrap_or(LocalOnly("This command"))
}

fn lookup(table: &[(&str, Where)], key: &str) -> Option<Where> {
    table.iter().find(|(k, _)| *k == key).map(|(_, w)| *w)
}
