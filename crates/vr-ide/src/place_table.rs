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
    /// Acts on the workspace through the window's place (`App::fs()`, server terminals).
    RemoteOk,
    /// Works only on the local disk; a remote window refuses it with
    /// "<feature> is not available in an SSH workspace yet".
    LocalOnly(&'static str),
}

use Where::{Any, LocalOnly, RemoteOk};

pub const REPLACE_FILES: Where = LocalOnly("Replace in files");
const AI_CHANGES: Where = LocalOnly("AI change review");
const WORKSPACE_FILE: Where = LocalOnly("Saving a workspace file");
pub const RECENT_WORKSPACES: Where = LocalOnly("Opening a recent workspace");
/// SEC-R8: the folder picker lists the local disk, so a remote window never opens it.
pub const LOCAL_FOLDER: Where = LocalOnly("Opening a local folder");
/// AC-R19: a remote window opens no plain `ssh` tab.
const PLAIN_SSH: Where = LocalOnly("A plain SSH tab");
/// T4a: the team copy and its `--plugin-dir` path are on the local disk; a server claude
/// could not load them.
const AI_TEAM: Where = LocalOnly("The AI team");
/// P2-11: the board is read through the local orchestrator store (SEC-O13).
const TEAM_BOARD: Where = LocalOnly("The team board");
const TEAM_AGENT: Where = LocalOnly("The team agent view");
/// HU-0: the hand-off files are on the local disk; a server session is never typed into.
const AI_CLEAR: Where = LocalOnly("Clearing an AI session's context");

/// Every registered command id.
pub const COMMANDS: &[(&str, Where)] = &[
    ("app.quit", Any),
    ("app.palette", Any),
    // D116: restarts the local vr-ide; a remote window comes back as its session restore does
    // (the workspace first in the recent remote list, reconnected from there).
    ("ide.reload", Any),
    ("file.save", RemoteOk),
    ("file.save_as", RemoteOk),
    ("file.save_overwrite", RemoteOk),
    ("file.close", RemoteOk),
    ("file.open", RemoteOk),
    ("file.reload", RemoteOk),
    ("file.goto", RemoteOk),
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
    ("editor.toggle_blame", RemoteOk),
    ("tab.next", Any),
    ("tab.prev", Any),
    ("nav.goto_line", Any),
    ("focus.cycle", Any),
    ("focus.editor", Any),
    ("explorer.toggle", RemoteOk),
    ("explorer.focus", RemoteOk),
    ("explorer.toggle_focus", RemoteOk),
    ("explorer.reveal", RemoteOk),
    ("explorer.new", RemoteOk),
    ("explorer.new_file", RemoteOk),
    ("explorer.new_folder", RemoteOk),
    ("explorer.rename", RemoteOk),
    ("explorer.copy", RemoteOk),
    ("explorer.cut", RemoteOk),
    ("explorer.paste", RemoteOk),
    ("explorer.move", RemoteOk),
    ("explorer.delete", RemoteOk),
    ("explorer.toggle_hidden", RemoteOk),
    ("explorer.toggle_ignored", RemoteOk),
    ("explorer.search_folder", RemoteOk),
    ("explorer.replace_folder", LocalOnly("Replace in folder")),
    ("find.open", Any),
    ("find.next", Any),
    ("find.prev", Any),
    ("find.replace_open", Any),
    ("find.replace_one", Any),
    ("find.replace_all", Any),
    ("search.project", RemoteOk),
    ("search.workspace_folder", RemoteOk),
    ("search.next_result", RemoteOk),
    ("search.prev_result", RemoteOk),
    ("search.replace_project", REPLACE_FILES),
    ("search.replace_workspace_folder", REPLACE_FILES),
    ("terminal.new", RemoteOk),
    ("terminal.toggle", RemoteOk),
    ("terminal.close", Any),
    ("terminal.hide", Any),
    ("terminal.next", Any),
    ("terminal.prev", Any),
    ("terminal.grow", Any),
    ("terminal.shrink", Any),
    ("terminal.toggle_position", Any),
    ("terminal.full_screen", Any),
    ("workspace.add_workspace", LOCAL_FOLDER),
    ("workspace.add_folder", RemoteOk),
    ("workspace.remove_folder", RemoteOk),
    ("workspace.open", RemoteOk),
    ("workspace.save_as", WORKSPACE_FILE),
    ("workspace.open_recent", RECENT_WORKSPACES),
    ("ssh.connect", PLAIN_SSH),
    // Refused by the command itself in a remote window ("already connected"), with the target.
    ("remote.connect", Any),
    // Act on the window's own link; a local window gets "not connected".
    ("remote.disconnect", Any),
    ("remote.retry", Any),
    ("ai.toggle", RemoteOk),
    ("ai.new", RemoteOk),
    ("ai.next", Any),
    ("ai.prev", Any),
    ("ai.grow", Any),
    ("ai.shrink", Any),
    ("ai.rename", Any),
    ("ai.close", Any),
    ("ai.start_team", AI_TEAM),
    ("ai.clear_context", AI_CLEAR),
    // AW-1: a state flag of this vr-ide; a remote window's sessions get the screen fallback.
    ("ai.away", Any),
    ("ai.changes", AI_CHANGES),
    ("ai.keep", AI_CHANGES),
    ("ai.revert", AI_CHANGES),
    ("team.board", TEAM_BOARD),
    ("team.agent", TEAM_AGENT),
    // P2-17: the import writes the local board store; the questions live in the local
    // orchestrator. Both are the team board's (`// place: local-only`, SEC-O13).
    ("team.import_board", TEAM_BOARD),
    ("team.answer", TEAM_BOARD),
];

/// Every slash command name (without the slash).
pub const SLASH: &[(&str, Where)] = &[
    ("save-as", RemoteOk),
    ("reload-file", RemoteOk),
    ("rename", RemoteOk),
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
    ("run", RemoteOk),
    ("ai", RemoteOk),
    ("team", AI_TEAM),
    ("ssh", PLAIN_SSH),
    ("remote", Any),
    ("ws add", RemoteOk),
    ("ws remove", RemoteOk),
    ("ws save", WORKSPACE_FILE),
    ("ws open", RemoteOk),
    ("ws recent", RECENT_WORKSPACES),
    ("theme", Any),
    ("hidden", RemoteOk),
    ("ignored", RemoteOk),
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
