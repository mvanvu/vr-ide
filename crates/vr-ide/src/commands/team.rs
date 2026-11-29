//! Team orchestration commands (P2-11). Every command added here needs a row in
//! [`crate::place_table`].

use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::App;

pub const COMMANDS: &[CommandSpec] = &[CommandSpec {
    name: "team.board",
    title: "Team: Show Board",
    run: board,
}];

/// `Team: Show Board`: the read-only task board in the AI panel. Local-only: the place table
/// (`team.board`) refuses it in a remote window with the one "not available in an SSH
/// workspace" notice before this runs.
fn board(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::ai::board_tab::show(app);
    Ok(())
}
