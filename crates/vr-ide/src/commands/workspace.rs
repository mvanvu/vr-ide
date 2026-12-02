//! Workspace commands of the palette (W-2, spec W): each opens the matching `/ws` slash
//! command in the F1 window, which holds the path completion, the root and recent-workspace
//! lists and the checks. Only Add Workspace (the welcome screen's button) has a default key.
//! While an SSH place is active, Add Folder and Open open that place's server folder picker
//! instead (R28e, AC-R5): the folders are the server's, listed and opened by its helper, and
//! go to the place's own section.

use std::path::Path;
use std::sync::Arc;

use vr_core::place::PlaceId;

use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::{App, Focus};
use crate::folder_picker::{FolderPicker, LOAD_WAIT, PickFor, Reader, start_dir};

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "workspace.add_workspace",
        title: "Workspace: Add Workspace…",
        run: add_workspace,
    },
    CommandSpec {
        name: "workspace.add_folder",
        title: "Workspace: Add Folder…",
        run: add_folder,
    },
    CommandSpec {
        name: "workspace.remove_folder",
        title: "Workspace: Remove Folder",
        run: remove_folder,
    },
    CommandSpec {
        name: "workspace.save_as",
        title: "Workspace: Save As…",
        run: save_as,
    },
    CommandSpec {
        name: "workspace.open",
        title: "Workspace: Open…",
        run: open,
    },
    CommandSpec {
        name: "workspace.open_recent",
        title: "Workspace: Open Recent",
        run: open_recent,
    },
];

/// Opens the F1 window with `text` typed (a slash command waiting for its argument).
pub fn open_slash(app: &mut App, text: &str) {
    super::palette::open(app);
    super::slash::set_input(app, text);
}

/// The welcome screen's Add workspace button and its key (AC-2).
fn add_workspace(app: &mut App, _: CmdArgs) -> CmdResult {
    app.add_workspace_action();
    Ok(())
}

fn add_folder(app: &mut App, _: CmdArgs) -> CmdResult {
    let place = app.active_place();
    if !place.is_local() {
        server_picker(app, place, PickFor::AddFolder(place));
        return Ok(());
    }
    open_slash(app, "/ws add ");
    Ok(())
}

/// The root under the explorer cursor (its row's menu, or the command with the explorer
/// focused on a root row); otherwise the list of roots to pick from. Nothing on disk is
/// touched and no tab closes (W-1).
///
/// Only a row of the window's own tree names one of its roots: a folder row of another
/// place's section is refused with one notice naming that place, so a server folder never
/// removes the local root of the same path (SEC-S2).
fn remove_folder(app: &mut App, _: CmdArgs) -> CmdResult {
    let row = (app.focus == Focus::Explorer)
        .then(|| app.explorer.current())
        .flatten()
        .filter(|r| r.depth == 0);
    if let Some(r) = row
        && r.place != app.explorer.place
    {
        let place = r.place;
        super::explorer::refuse_other_place(app, place);
        return Ok(());
    }
    let on_root = row.map(|r| r.path.clone());
    let Some(path) = on_root else {
        open_slash(app, "/ws remove ");
        return Ok(());
    };
    let Some(id) = app
        .workspace
        .roots()
        .iter()
        .find(|r| r.local_path() == Some(path.as_path()))
        .map(|r| r.id)
    else {
        return Ok(());
    };
    match app.remove_root(id) {
        Ok(root) => app.info(app.tf("ws.removed", &[("name", &root.name)])),
        Err(e) => app.warn(e.message(app.lang())),
    }
    Ok(())
}

fn save_as(app: &mut App, _: CmdArgs) -> CmdResult {
    open_slash(app, "/ws save ");
    Ok(())
}

fn open(app: &mut App, _: CmdArgs) -> CmdResult {
    let place = app.active_place();
    if !place.is_local() {
        server_picker(app, place, PickFor::OpenServerFolder(place));
        return Ok(());
    }
    open_slash(app, "/ws open ");
    Ok(())
}

fn open_recent(app: &mut App, _: CmdArgs) -> CmdResult {
    open_slash(app, "/ws recent ");
    Ok(())
}

/// The folder picker over SSH place `place`'s server (its helper lists the folders, nothing
/// local is read), in the parent of the place's active folder, else the server home. `why`:
/// [`PickFor::AddFolder`] adds the pick to the place's section (the AI picker's
/// [`PickFor::AiAddFolder`] then starts its session there), [`PickFor::OpenServerFolder`]
/// makes it the place's only folder. A place without a live connection (or LOCAL) opens no
/// picker: one notice says the place is not connected. Returns whether the picker opened.
pub(crate) fn server_picker(app: &mut App, place: PlaceId, why: PickFor) -> bool {
    let target = crate::ai::remote::host(app, place);
    let live = app.places.ssh(place).and_then(|s| {
        let l = s.live()?;
        Some((l.server.clone()?, l.remote.info().home.clone()))
    });
    let Some((fs, home)) = live else {
        app.warn(app.tf("ai_place.not_connected", &[("target", &target)]));
        return false;
    };
    let active = crate::commands::terminal::server_root(app, place)
        // place: own-place (the picker lists that same place's folders)
        .and_then(|r| r.on(place))
        .map(Path::to_path_buf);
    let start = start_dir(&home, active.as_deref());
    let title = match why {
        PickFor::AddFolder(_) | PickFor::AiAddFolder { .. } => {
            app.tf("rconnect.add_picker_title", &[("target", &target)])
        }
        _ => app.tf("rconnect.picker_title", &[("target", &target)]),
    };
    let reader: Reader = Arc::new(move |dir: &Path| crate::remote::browse(&fs, dir));
    let picker = FolderPicker::with_reader(&start, &home, reader, LOAD_WAIT).titled(title);
    app.show_folder_picker(picker, why);
    true
}
