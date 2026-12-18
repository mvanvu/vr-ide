//! `changes.*` commands: the changed-file list, its diff tab, Keep and Revert.
//! The view, its threads and the revert safety checks live in `crate::changes`.

use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::App;

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "changes.review",
        title: "Changes: Review",
        run: review,
    },
    CommandSpec {
        name: "changes.open",
        title: "Changes: Open Diff",
        run: open,
    },
    CommandSpec {
        name: "changes.keep",
        title: "Changes: Keep",
        run: keep,
    },
    CommandSpec {
        name: "changes.revert",
        title: "Changes: Revert",
        run: revert,
    },
];

fn review(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::changes::review(app);
    Ok(())
}

fn open(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::changes::open(app);
    Ok(())
}

fn keep(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::changes::keep(app);
    Ok(())
}

fn revert(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::changes::revert(app);
    Ok(())
}
