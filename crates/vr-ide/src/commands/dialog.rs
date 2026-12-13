//! What each dialog's answer does. The widgets live in `ui::dialog`; commands open them with
//! `App::open_dialog(widget, action)` and get the answer here.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyEvent, MouseEvent};
use vr_core::place::PlaceId;

use crate::app::{App, Dialog};
use crate::ui::dialog::{DialogWidget, Outcome};

/// A document a dialog or a late job answer is about. Tabs can close or move meanwhile, so it
/// is found again by the document's id (index first, as a fast path): a path or an index alone
/// can name another tab by then (a new untitled tab at the same index).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocRef {
    pub index: usize,
    pub path: Option<PathBuf>,
    pub id: u64,
}

impl DocRef {
    pub fn of(app: &App, index: usize) -> DocRef {
        let doc = app.docs.get(index);
        DocRef {
            index,
            path: doc.and_then(|d| d.path.clone()),
            // 0 is never a document's id: a ref to no tab finds none.
            id: doc.map_or(0, vr_core::Document::id),
        }
    }

    /// Current index of the document, if it is still open.
    pub fn find(&self, app: &App) -> Option<usize> {
        if app.docs.get(self.index).is_some_and(|d| d.id() == self.id) {
            return Some(self.index);
        }
        app.docs.iter().position(|d| d.id() == self.id)
    }
}

/// The action behind an open dialog; each variant has a match arm in
/// [`answer`].
#[derive(Debug, Clone)]
pub enum DialogAction {
    /// Unsaved files on quit: Save all / Discard / Cancel.
    Quit,
    /// Unsaved file on close: Save / Discard / Cancel.
    CloseTab(DocRef),
    /// File name prompt for Save As.
    SaveAs(DocRef),
    /// Save As target exists: Replace / Cancel. `seen` is the target's version when the
    /// prompt opened; Replace overwrites only that one (D87). `None`: no version could be
    /// read (the file kept changing); Replace then writes nothing, reads again and asks again.
    ReplaceFile {
        doc: DocRef,
        target: PathBuf,
        seen: Option<vr_core::DiskVersion>,
    },
    /// File name prompt for Open File.
    OpenFile,
    /// line[:col] prompt.
    GotoLine,
    /// AC-7: the file changed on disk while the buffer has unsaved changes. `seen` is the
    /// disk version the prompt is about (D64); `on_save` when the user was saving. `None`:
    /// no version could be read; Keep mine then writes nothing, reads again and asks again.
    ExternalChange {
        doc: DocRef,
        seen: Option<vr_core::DiskVersion>,
        on_save: bool,
    },
    /// The file was deleted on disk while the buffer has unsaved changes.
    Deleted(DocRef),
    /// A remote file is a link that leads out of the workspace folder (SEC-R12): Open / Cancel,
    /// Cancel first. Open reads it through the link and the answer counts for that link for the
    /// rest of the session. The file of SSH place `.0`, reopened on that place only.
    OpenOutside(vr_core::place::PlaceId, PathBuf),
    /// [`DialogAction::ExternalChange`] of a remote file: `seen` is the server version the
    /// prompt is about (a token); Keep mine replaces only that one, a newer one asks again.
    RemoteChange {
        doc: DocRef,
        seen: Option<vr_fs::Seen>,
        on_save: bool,
    },
    /// [`DialogAction::ReplaceFile`] of a remote Save As target, with the server version seen.
    RemoteReplace {
        doc: DocRef,
        target: PathBuf,
        seen: Option<vr_fs::Seen>,
    },
    /// Explorer: name of a new file or folder in `dir` of `place` (the place of the row the
    /// command started from, fixed here: whatever is focused when it is answered).
    NewEntry {
        place: PlaceId,
        dir: PathBuf,
        folder: bool,
    },
    /// Explorer: File / Folder for a new entry in `dir` of `place` (ctrl+n in the explorer).
    NewKind { place: PlaceId, dir: PathBuf },
    /// Explorer: new name for `place`'s `path`.
    Rename(PlaceId, PathBuf),
    /// Explorer: folder of `place` to move its `paths` into.
    MoveTo(PlaceId, Vec<PathBuf>),
    /// Explorer: Move to Trash (Delete Permanently on a server place) / Cancel for `place`'s
    /// `paths` (D9, D35).
    Trash(PlaceId, Vec<PathBuf>),
    /// Search panel: Replace / Cancel for the checked files of the replace preview (AC-12).
    ReplaceInFiles,
    /// Quit while a cancelled project replace has not stopped (its worker is blocked in
    /// I/O): Quit anyway / Cancel.
    QuitStuckReplace,
    /// Quit while terminals run (M5): Quit anyway / Cancel, Cancel first.
    QuitTerminals,
    /// `/q!` (T20, D268): [`DialogAction::QuitStuckReplace`] whose Quit anyway goes on
    /// discarding the unsaved files (recovery copy kept), never asking about them.
    QuitStuckReplaceDiscard,
    /// `/q!`: [`DialogAction::QuitTerminals`] whose Quit anyway goes on discarding.
    QuitTerminalsDiscard,
    /// Quit while saved SSH connections are open (S10, SEC-S2-23): Quit anyway / Cancel, Cancel
    /// first, input guard; `discard`: the quit of `/q!`.
    QuitConnections { discard: bool },
    /// `ide.reload` while saved SSH connections are open (S10, SEC-S2-22): Reload / Cancel,
    /// Cancel first, input guard.
    Reload,
    /// A terminal tab's 'x' while a program holds it (D296): Close / Cancel; its terminal.
    CloseTerminal(crate::ssh_conn::model::TermId),
    /// Find box, File scope (D279): Replace: One / All / Cancel.
    ReplaceInFile,
    /// Unsaved files before the roots are replaced (W-1): Save all / Discard / Cancel.
    OpenWorkspace(Box<crate::workspace::Workspace>),
    /// Terminals are open before the roots are replaced: Continue (closes
    /// them with the switch) / Cancel, Cancel first. Asked before [`DialogAction::OpenWorkspace`].
    OpenWorkspaceSessions(Box<crate::workspace::Workspace>),
    /// The one question before the window quits or an SSH place closes (AC-R16): Save all /
    /// Discard / Cancel with unsaved files, else Close (Disconnect) / Cancel; Cancel first.
    RemoteLeave(crate::remote::lifecycle::Leave),
    /// The reconnect of SSH place `.0` reached another server or folder (AC-R18): Disconnect
    /// (that place) / Keep open, Keep open first.
    RemoteNotSame(crate::places::PlaceId),
    /// Disk Cleanup's Remove / Cancel, Cancel first (D129): Remove runs exactly the items the
    /// dialog listed.
    CleanupRun(Vec<crate::cleanup::cat::Item>),
    /// Disk Cleanup's Clean all (D-WS2-7, D129): Remove all runs `all`, "Only the regenerable
    /// ones" runs `regenerable` (the button is shown exactly when `regenerable` is not empty:
    /// beside items that may hold data), Cancel (last, selected first) runs nothing.
    CleanupRunAll {
        all: Vec<crate::cleanup::cat::Item>,
        regenerable: Vec<crate::cleanup::cat::Item>,
    },
    /// A saved SSH connection's dialog (S4, S5, S7, S8, S9): every answer, Esc and Cancel
    /// included, goes to [`super::ssh_dialogs::answer`].
    Ssh(super::ssh_dialogs::SshAsk),
}

pub fn answer(app: &mut App, dialog: Dialog, outcome: Outcome) {
    let Dialog { widget, action } = dialog;
    match (action, outcome) {
        (_, Outcome::Pending) => {}
        (DialogAction::Ssh(ask), o) => super::ssh_dialogs::answer(app, widget, ask, o),
        // Every answer, Esc included, gives the replace row its edit mode back.
        (DialogAction::ReplaceInFile, o) => {
            let button = match o {
                Outcome::Chosen(b) => Some(b),
                _ => None,
            };
            super::find::answer_replace(app, button);
        }
        (_, Outcome::Cancelled) => {}
        (DialogAction::CleanupRun(items), Outcome::Chosen(0)) => {
            super::cleanup::confirmed(app, items);
        }
        (DialogAction::CleanupRunAll { all, .. }, Outcome::Chosen(0)) => {
            super::cleanup::confirmed(app, all);
        }
        (DialogAction::CleanupRunAll { regenerable, .. }, Outcome::Chosen(1))
            if !regenerable.is_empty() =>
        {
            super::cleanup::confirmed(app, regenerable);
        }
        (DialogAction::GotoLine, Outcome::Submitted(text)) => {
            if let Err(e) = super::nav::goto(app, &text) {
                reopen_with_error(app, widget, DialogAction::GotoLine, e);
            }
        }
        (DialogAction::Quit, Outcome::Chosen(b)) => super::app::answer_quit(app, b),
        (DialogAction::CloseTab(doc), Outcome::Chosen(b)) => {
            super::file::answer_close(app, &doc, b)
        }
        (DialogAction::SaveAs(doc), Outcome::Submitted(text)) => {
            super::file::answer_save_as(app, widget, doc, &text);
        }
        (DialogAction::ReplaceFile { doc, target, seen }, Outcome::Chosen(0)) => {
            super::file::answer_replace(app, &doc, target, seen.as_ref());
        }
        (DialogAction::OpenFile, Outcome::Submitted(text)) => {
            super::file::answer_open(app, widget, &text);
        }
        (DialogAction::ExternalChange { doc, seen, on_save }, Outcome::Chosen(b)) => {
            super::file::answer_external_change(app, &doc, seen.as_ref(), on_save, b)
        }
        (DialogAction::Deleted(doc), Outcome::Chosen(b)) => {
            super::file::answer_deleted(app, &doc, b)
        }
        (DialogAction::OpenOutside(place, path), Outcome::Chosen(0)) => {
            crate::place_jobs::open_at(app, place, path, true);
        }
        (DialogAction::RemoteChange { doc, seen, on_save }, Outcome::Chosen(b)) => {
            crate::place_jobs::answer_change(app, &doc, seen, on_save, b)
        }
        (DialogAction::RemoteReplace { doc, target, seen }, Outcome::Chosen(0)) => {
            crate::place_jobs::answer_replace(app, &doc, target, seen)
        }
        (DialogAction::NewKind { place, dir }, Outcome::Chosen(b)) => {
            super::explorer::prompt_new_in(app, place, dir, b == 1);
        }
        (DialogAction::NewEntry { place, dir, folder }, Outcome::Submitted(text)) => {
            super::explorer::answer_new_at(app, place, widget, dir, folder, &text);
        }
        (DialogAction::Rename(place, path), Outcome::Submitted(text)) => {
            super::explorer::answer_rename(app, widget, place, path, &text);
        }
        (DialogAction::MoveTo(place, paths), Outcome::Submitted(text)) => {
            super::explorer::answer_move_at(app, place, widget, paths, &text);
        }
        (DialogAction::Trash(place, paths), Outcome::Chosen(0)) => {
            super::explorer::answer_trash_at(app, place, &paths);
        }
        (DialogAction::ReplaceInFiles, Outcome::Chosen(0)) => super::search::apply(app),
        (DialogAction::QuitStuckReplace, Outcome::Chosen(0)) => super::app::answer_quit_stuck(app),
        (DialogAction::QuitTerminals, Outcome::Chosen(b)) => super::terminal::answer_quit(app, b),
        (DialogAction::QuitConnections { discard }, Outcome::Chosen(0)) => {
            super::app::answer_quit_connections(app, discard)
        }
        (DialogAction::Reload, Outcome::Chosen(0)) => super::app::answer_reload(app),
        (DialogAction::CloseTerminal(id), Outcome::Chosen(0)) => {
            super::terminal::answer_close(app, id);
        }
        (DialogAction::QuitStuckReplaceDiscard, Outcome::Chosen(0)) => {
            super::search::allow_quit(app);
            super::app::quit_discarding(app);
        }
        (DialogAction::QuitTerminalsDiscard, Outcome::Chosen(0)) => {
            super::terminal::confirm_quit(app);
            super::app::quit_discarding(app);
        }
        (DialogAction::OpenWorkspace(ws), Outcome::Chosen(b)) => app.answer_open_workspace(*ws, b),
        (DialogAction::OpenWorkspaceSessions(ws), Outcome::Chosen(0)) => {
            app.open_workspace_closing_sessions(*ws)
        }
        (DialogAction::RemoteLeave(leave), Outcome::Chosen(b)) => {
            crate::remote::lifecycle::answer_leave(app, leave, b)
        }
        (DialogAction::RemoteNotSame(place), Outcome::Chosen(0)) => {
            crate::remote::lifecycle::close_place_after_not_same(app, place)
        }
        _ => {}
    }
}

/// A key typed at `now` for the open dialog (a guarded dialog judges it by that time). A
/// refused copy from an SSH dialog's secret field shows why; other owners read the flag
/// themselves.
pub fn handle_key(app: &mut App, key: &KeyEvent, now: Instant) -> Outcome {
    let Some(d) = app.dialog.as_mut() else {
        return Outcome::Pending;
    };
    let outcome = d.widget.handle_key_at(key, now);
    if matches!(d.action, DialogAction::Ssh(_)) && d.widget.take_copy_refused() {
        app.info(app.t("ssh_conn.secret_no_copy"));
    }
    outcome
}

/// A mouse event at `now` for the open dialog.
pub fn handle_mouse(app: &mut App, ev: &MouseEvent, now: Instant) -> Outcome {
    match app.dialog.as_mut() {
        Some(d) => d.widget.handle_mouse_at(ev, now),
        None => Outcome::Pending,
    }
}

/// A guarded dialog is drawn on every pass until this long after its guard ends, so a frame
/// shows the guarded button in its normal colour.
const GUARD_REDRAW: Duration = Duration::from_millis(250);

/// One pass of the loop: a dialog whose timeout is due answers by itself (an SSH host-key
/// dialog as Cancel with its notice, open or waiting), a guarded button is redrawn when its
/// guard ends, and a waiting SSH dialog opens once no dialog is open.
pub fn tick(app: &mut App, now: Instant) {
    if let Some(d) = app.dialog.as_mut() {
        if let DialogWidget::Confirm(c) = &d.widget
            && c.guard.is_some()
            && c.guard_running(now.checked_sub(GUARD_REDRAW).unwrap_or(now))
        {
            app.dirty = true;
        }
        let outcome = d.widget.tick(now);
        if outcome != Outcome::Pending
            && let Some(d) = app.dialog.take()
        {
            app.dirty = true;
            let Dialog { widget, action } = d;
            match action {
                DialogAction::Ssh(ask) => super::ssh_dialogs::timed_out(app, ask),
                action => answer(app, Dialog { widget, action }, outcome),
            }
        }
    }
    super::ssh_dialogs::tick_waiting(app, now);
    super::ssh_dialogs::open_waiting(app, now);
}

/// Puts a prompt back with `error` under its input (the typed text is kept).
pub fn reopen_with_error(
    app: &mut App,
    mut widget: DialogWidget,
    action: DialogAction,
    error: String,
) {
    if let DialogWidget::Prompt(p) = &mut widget {
        p.error = Some(error);
    }
    app.open_dialog(widget, action);
}
