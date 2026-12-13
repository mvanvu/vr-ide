//! `tab.*` commands.

use super::registry::{CmdArgs, CmdResult, CommandSpec};
use super::terminal;
use crate::app::App;

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "tab.next",
        title: "Next Tab",
        run: next,
    },
    CommandSpec {
        name: "tab.prev",
        title: "Previous Tab",
        run: prev,
    },
];

fn next(app: &mut App, _: CmdArgs) -> CmdResult {
    step(app, 1);
    Ok(())
}

fn prev(app: &mut App, _: CmdArgs) -> CmdResult {
    step(app, -1);
    Ok(())
}

/// Moves to the neighbouring strip entry, wrapping around at both ends: the documents, then
/// the editor-strip terminals (D1). Landing on a terminal shows it with the keys.
fn step(app: &mut App, delta: isize) {
    let n = app.docs.len() + app.terminal.editor.len();
    let to = match terminal::strip_current(app) {
        Some(cur) if n > 1 => (cur as isize + delta).rem_euclid(n as isize) as usize,
        Some(_) => return,
        // Nothing shown (no document): the first entry forward, the last backward.
        None if n > 0 && delta > 0 => 0,
        None if n > 0 => n - 1,
        None => return,
    };
    match terminal::strip_terminal(app, to) {
        Some(k) => terminal::show_editor_tab(app, k),
        None => app.set_active(to),
    }
}
