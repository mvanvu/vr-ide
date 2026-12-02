//! `app.*` commands.

use super::dialog::DialogAction;
use super::file::{SaveOutcome, save_doc};
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use super::search::QuitBlock;
use crate::app::App;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "app.quit",
        title: "Quit",
        run: quit,
    },
    CommandSpec {
        name: "app.palette",
        title: "Command Palette",
        run: palette,
    },
    CommandSpec {
        name: "ide.reload",
        title: "IDE: Reload",
        run: reload_ide,
    },
];

/// D116: closes this vr-ide and starts the installed one again on the same window state.
/// Refused while a Disk Cleanup run removes files: a reload asks nothing, so it would stop
/// the run unseen; Stop in the view, then reload.
fn reload_ide(app: &mut App, _: CmdArgs) -> CmdResult {
    if super::cleanup::running(app) {
        app.warn(app.t("reload.cleanup_running"));
        return Ok(());
    }
    crate::reload::request(app);
    Ok(())
}

/// With unsaved changes, asks: Save all / Discard / Cancel (the answer is in [`answer_quit`]).
/// Refused while a project replace writes files: exiting would stop it with some files
/// replaced and nothing reported. A cancelled replace that has not stopped after
/// `CANCEL_WAIT` (a worker blocked in I/O) asks first, naming the file.
fn quit(app: &mut App, _: CmdArgs) -> CmdResult {
    if !quit_unblocked(app) {
        return Ok(());
    }
    // Every place's unsaved files, each named in its own place: a server file by its target
    // and its path within that place's folders, never as a path of this machine.
    let unsaved: Vec<String> = (0..app.docs.len())
        .filter(|&i| app.docs[i].is_modified())
        .map(|i| crate::remote::lifecycle::doc_name(app, i, true))
        .collect();
    // D199: running terminals and unsaved files are one question, never two in a row.
    let running = if unsaved.is_empty() {
        None
    } else {
        super::terminal::unconfirmed_running_message(app)
    };
    if running.is_none() {
        // The terminals of every place (LOCAL's and each server's) are counted in this question.
        if !super::terminal::quit_allowed(app) {
            return Ok(());
        }
        if unsaved.is_empty() {
            app.quit = true;
            return Ok(());
        }
    }
    let mut message = app.tf(
        "quit.unsaved",
        &[("n", &unsaved.len()), ("files", &unsaved.join(", "))],
    );
    // USER-13: a question that ends running work (terminals, AI sessions, a cleanup run)
    // starts on Cancel, so one Enter never saves, quits and stops them.
    let ends_work = running.is_some();
    if let Some(running) = running {
        message = format!("{running} {message}");
    }
    let mut dialog = ConfirmDialog::new(
        app.t("quit.title"),
        message,
        &[
            app.t("quit.save_all"),
            app.t("dialog.discard"),
            app.t("dialog.cancel"),
        ],
    );
    if ends_work {
        dialog.selected = 2;
    }
    app.open_dialog(DialogWidget::Confirm(dialog), DialogAction::Quit);
    Ok(())
}

/// Save all: quits once every modified file is saved (stops at a failure or a prompt; a
/// pending server save keeps the window open while the other files are still saved, and the
/// window quits by itself once the last one lands).
/// Discard: quits once the buffers are in the recovery folder (D57), and prints where after
/// the terminal is restored; when that write fails nothing is discarded.
pub fn answer_quit(app: &mut App, button: usize) {
    if !quit_unblocked(app) {
        return;
    }
    match button {
        0 => {
            // A server save still on its way never stops the tabs after it from saving: the
            // window stays open until it answers, then quits once nothing is left unsaved.
            let mut all_saved = true;
            for i in 0..app.docs.len() {
                if !app.docs[i].is_modified() {
                    continue;
                }
                match save_doc(app, i) {
                    SaveOutcome::Saved => {}
                    SaveOutcome::Pending => all_saved = false,
                    SaveOutcome::Prompted | SaveOutcome::Failed => return,
                }
            }
            if all_saved {
                app.quit = true;
            } else {
                app.remote_ui.leaving = Some(crate::remote::lifecycle::Leave::Quit);
            }
        }
        1 => {
            let all: Vec<usize> = (0..app.docs.len()).collect();
            match app.keep_discarded(&all) {
                Ok(files) => {
                    if !files.is_empty() {
                        let list: Vec<String> =
                            files.iter().map(|f| f.display().to_string()).collect();
                        app.exit_messages
                            .push(app.tf("quit.kept", &[("files", &list.join(", "))]));
                    }
                    app.quit = true;
                }
                Err(e) => app.error(e),
            }
        }
        _ => {}
    }
}

/// True when no project replace is in the way of quitting; otherwise says why (or asks).
fn quit_unblocked(app: &mut App) -> bool {
    quit_unblocked_for(app, DialogAction::QuitStuckReplace)
}

/// [`quit_unblocked`] whose question (a replace that does not stop) is answered by `action`.
fn quit_unblocked_for(app: &mut App, action: DialogAction) -> bool {
    match super::search::quit_block(app) {
        None => true,
        Some(QuitBlock::Replacing) => {
            app.warn(app.t("quit.replace_running"));
            false
        }
        Some(QuitBlock::Stuck(file)) => {
            super::search::ask_quit_stuck_for(app, file.as_deref(), action);
            false
        }
    }
}

/// `/q!` (D268): quits without the unsaved-files question, the buffers kept in the recovery
/// folder first ([`answer_quit`]'s Discard). A replace that does not stop and running
/// terminals still ask; their Quit anyway comes back here, so the discard is never lost to a
/// Save all question.
pub fn quit_discarding(app: &mut App) {
    if quit_unblocked_for(app, DialogAction::QuitStuckReplaceDiscard)
        && super::terminal::quit_allowed_for(app, DialogAction::QuitTerminalsDiscard)
    {
        answer_quit(app, 1);
    }
}

/// "Quit anyway" on a replace that does not stop: quit goes on (unsaved files still ask).
pub fn answer_quit_stuck(app: &mut App) {
    super::search::allow_quit(app);
    let _ = quit(app, CmdArgs::None);
}

fn palette(app: &mut App, _: CmdArgs) -> CmdResult {
    super::palette::open(app);
    Ok(())
}
