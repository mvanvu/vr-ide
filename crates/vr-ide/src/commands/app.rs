//! `app.*` commands.

use super::dialog::DialogAction;
use super::file::{SaveOutcome, save_doc};
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use super::search::QuitBlock;
use crate::app::App;
use crate::i18n::pick;
use crate::ssh_conn::model::{Busy, ConnState};
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use std::time::Duration;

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
/// the run unseen; Stop in the view, then reload. With saved SSH connections open it asks
/// first (UI spec S10, SEC-S2-22): the reload disconnects them and does not reopen their
/// terminals.
fn reload_ide(app: &mut App, _: CmdArgs) -> CmdResult {
    if super::cleanup::running(app) {
        app.warn(app.t("reload.cleanup_running"));
        return Ok(());
    }
    if super::search::quit_block(app).is_some() {
        app.warn(app.t("reload.replace_running"));
        return Ok(());
    }
    if let Some(message) = connections_text(app, Ends::Reload) {
        let dialog = ConfirmDialog::new(
            app.t("ssh_guard.reload_title"),
            message,
            &[app.t("ssh_guard.reload"), app.t("dialog.cancel")],
        );
        open_guarded(app, dialog, DialogAction::Reload);
        return Ok(());
    }
    crate::reload::request(app);
    Ok(())
}

/// [Reload] of the SSH reload question: the reload runs as without the question (a Disk
/// Cleanup run started meanwhile still refuses it).
pub fn answer_reload(app: &mut App) {
    if super::cleanup::running(app) {
        app.warn(app.t("reload.cleanup_running"));
        return;
    }
    crate::reload::request(app);
}

/// The input guard of the SSH quit and reload questions: the host-key dialog's (UI spec
/// ConfirmDialog input guard, 500 ms after the open and after each focus move).
const GUARD: Duration = super::ssh_dialogs::HOST_KEY_GUARD;

/// What a question about open SSH connections is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    Quit,
    Reload,
}

/// The saved connections that are up (connected or reconnecting) and their terminals, as the
/// registry saw them at its last pass (editor-strip tabs and panel tabs of each place).
pub(crate) fn open_connections(app: &App) -> (usize, usize) {
    let open = (app.ssh.registry.list().iter()).filter(|v| {
        matches!(
            v.state,
            ConnState::Connected { .. } | ConnState::Busy(Busy::Reconnecting { .. })
        )
    });
    open.fold((0, 0), |(n, tabs), v| (n + 1, tabs + v.tabs.len()))
}

/// The S10 sentence naming the open connections and their terminals, by count (USER-13);
/// `None` when no connection is open.
fn connections_text(app: &App, ends: Ends) -> Option<String> {
    let (n, tabs) = open_connections(app);
    if n == 0 {
        return None;
    }
    let terminals = match tabs {
        0 => app.t("ssh_guard.terminals_none").to_string(),
        1 => app.t("ssh_guard.terminal_one").to_string(),
        k => app.tf("ssh_guard.terminals_many", &[("n", &k)]),
    };
    let a: [(&str, &dyn std::fmt::Display); 2] = [("n", &n), ("terminals", &terminals)];
    Some(match ends {
        Ends::Quit => pick(
            n,
            app.tf("ssh_guard.quit_one", &a),
            app.tf("ssh_guard.quit_many", &a),
        ),
        Ends::Reload => pick(
            n,
            app.tf("ssh_guard.reload_one", &a),
            app.tf("ssh_guard.reload_many", &a),
        ),
    })
}

/// The quit's SSH sentence, then what else the quit ends that the terminals question names:
/// running terminals of this machine and a Disk Cleanup run, unless the terminals were agreed
/// to already. The connections' own terminals are counted once, in the SSH sentence.
fn quit_work_text(app: &App, ssh: String) -> String {
    if super::terminal::unconfirmed_running_message(app).is_none() {
        return ssh;
    }
    let remote = (app.terminal.tabs.iter())
        .filter(|t| t.is_remote() && t.running())
        .count();
    let local = app.terminal.running() - remote;
    let mut parts = vec![ssh];
    match local {
        0 => {}
        1 => parts.push(app.t("terminal.quit_one").to_string()),
        n => parts.push(app.tf("terminal.quit_many", &[("n", &n)])),
    }
    if super::cleanup::running(app) {
        parts.push(app.t("quit.cleanup_running").to_string());
    }
    parts.join(" ")
}

/// Opens `dialog` on its last button ([Cancel]) behind the input guard of its first.
fn open_guarded(app: &mut App, dialog: ConfirmDialog, action: DialogAction) {
    let last = dialog.buttons.len().saturating_sub(1);
    let dialog = dialog.starting_on(last).guarded(0, GUARD, app.now());
    app.open_dialog(DialogWidget::Confirm(dialog), action);
}

/// The quit question while saved SSH connections are open (SEC-S2-23): [Quit anyway] /
/// [Cancel], answered by [`answer_quit_connections`].
fn ask_quit_connections(app: &mut App, ssh: String, discard: bool) {
    let message = quit_work_text(app, ssh);
    let dialog = ConfirmDialog::new(
        app.t("quit.title"),
        message,
        &[app.t("quit.anyway"), app.t("dialog.cancel")],
    );
    open_guarded(app, dialog, DialogAction::QuitConnections { discard });
}

/// [Quit anyway] of the SSH quit question: it covered the running terminals too, so the quit
/// goes on without asking about them or the connections again (`/q!` still discards).
pub fn answer_quit_connections(app: &mut App, discard: bool) {
    super::terminal::confirm_quit(app);
    if discard {
        quit_discarding_asking(app, false);
    } else {
        quit_asking(app, false);
    }
}

fn quit(app: &mut App, _: CmdArgs) -> CmdResult {
    quit_asking(app, true);
    Ok(())
}

/// With unsaved changes, asks: Save all / Discard / Cancel (the answer is in [`answer_quit`]).
/// Refused while a project replace writes files: exiting would stop it with some files
/// replaced and nothing reported. A cancelled replace that has not stopped after
/// `CANCEL_WAIT` (a worker blocked in I/O) asks first, naming the file. With saved SSH
/// connections open (`ask_ssh`, until that question was answered) the question names them.
fn quit_asking(app: &mut App, ask_ssh: bool) {
    if !quit_unblocked(app) {
        return;
    }
    // Every place's unsaved files, each named in its own place: a server file by its target
    // and its path within that place's folders, never as a path of this machine.
    let unsaved: Vec<String> = (0..app.docs.len())
        .filter(|&i| app.docs[i].is_modified())
        .map(|i| crate::remote::lifecycle::doc_name(app, i, true))
        .collect();
    let ssh = if ask_ssh {
        connections_text(app, Ends::Quit)
    } else {
        None
    };
    // D199: running terminals, open connections and unsaved files are one question, never
    // two in a row.
    let running = if unsaved.is_empty() {
        None
    } else {
        super::terminal::unconfirmed_running_message(app)
    };
    let work = match ssh {
        Some(ssh) if !unsaved.is_empty() => Some(quit_work_text(app, ssh)),
        Some(ssh) => {
            ask_quit_connections(app, ssh, false);
            return;
        }
        None => None,
    };
    if running.is_none() {
        // The terminals of every place (LOCAL's and each server's) are counted in this question.
        if !super::terminal::quit_allowed(app) {
            return;
        }
        if unsaved.is_empty() {
            app.quit = true;
            return;
        }
    }
    let mut message = app.tf(
        "quit.unsaved",
        &[("n", &unsaved.len()), ("files", &unsaved.join(", "))],
    );
    // USER-13: a question that ends running work (terminals, a cleanup run, SSH connections)
    // starts on Cancel, so one Enter never saves, quits and stops them.
    let guarded = work.is_some();
    let ends_work = guarded || running.is_some();
    if let Some(work) = work.or(running) {
        message = format!("{work} {message}");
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
    if guarded {
        open_guarded(app, dialog, DialogAction::Quit);
        return;
    }
    if ends_work {
        dialog.selected = 2;
    }
    app.open_dialog(DialogWidget::Confirm(dialog), DialogAction::Quit);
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
/// folder first ([`answer_quit`]'s Discard). A replace that does not stop, open SSH
/// connections and running terminals still ask; their Quit anyway comes back here, so the
/// discard is never lost to a Save all question.
pub fn quit_discarding(app: &mut App) {
    quit_discarding_asking(app, true);
}

/// [`quit_discarding`]; `ask_ssh` until the SSH quit question was answered.
fn quit_discarding_asking(app: &mut App, ask_ssh: bool) {
    if !quit_unblocked_for(app, DialogAction::QuitStuckReplaceDiscard) {
        return;
    }
    if ask_ssh && let Some(ssh) = connections_text(app, Ends::Quit) {
        ask_quit_connections(app, ssh, true);
        return;
    }
    if super::terminal::quit_allowed_for(app, DialogAction::QuitTerminalsDiscard) {
        answer_quit(app, 1);
    }
}

/// "Quit anyway" on a replace that does not stop: quit goes on (unsaved files still ask).
pub fn answer_quit_stuck(app: &mut App) {
    super::search::allow_quit(app);
    quit_asking(app, true);
}

fn palette(app: &mut App, _: CmdArgs) -> CmdResult {
    super::palette::open(app);
    Ok(())
}
