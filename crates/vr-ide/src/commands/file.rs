//! `file.*` commands. Every write to a user file goes through `Document::save*`.
//!
//! Places (plan ssh-ws §1): a command that acts on a document (save, Save All, close, reload,
//! the questions about it) acts on the document's own place ([`doc_place`]), never on what is
//! focused; a typed path (Open File, Save As) is a path of the active document's place, else
//! of the active place ([`typed_place`]). A LOCAL document is written on this disk, a server
//! document only through its place's jobs ([`crate::place_jobs`]).

use std::path::{Path, PathBuf};

use vr_core::place::{At, PlaceId};
use vr_core::{DiskState, DiskVersion, DocError, Document};

use super::dialog::{DialogAction, DocRef, reopen_with_error};
use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::{App, Focus};
use crate::ui::dialog::{ConfirmDialog, DialogWidget, PromptDialog};

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "file.save",
        title: "Save",
        run: save,
    },
    CommandSpec {
        name: "file.save_overwrite",
        title: "Save (overwrite)",
        run: save_overwrite,
    },
    CommandSpec {
        name: "file.save_as",
        title: "Save As",
        run: save_as,
    },
    CommandSpec {
        name: "file.close",
        title: "Close File",
        run: close,
    },
    CommandSpec {
        name: "file.open",
        title: "Open File",
        run: open,
    },
    CommandSpec {
        name: "file.reload",
        title: "Reload File from Disk",
        run: reload,
    },
    OPEN_AS_TEXT,
    CommandSpec {
        name: "file.open_as_picture",
        title: "Open as Picture",
        run: as_picture,
    },
];

/// Also a row's menu item and the label under an SVG's picture, which show its title.
pub(crate) const OPEN_AS_TEXT: CommandSpec = CommandSpec {
    name: "file.open_as_text",
    title: "Open as Text",
    run: as_text,
};

fn save(app: &mut App, _: CmdArgs) -> CmdResult {
    if !app.docs.is_empty() {
        save_doc(app, app.active);
    }
    Ok(())
}

/// The place of document `i`'s file (its `View.place`), fixed when the tab opened. A tab
/// without a view (never made by the app) is LOCAL's (the window's own).
pub fn doc_place(app: &App, i: usize) -> PlaceId {
    app.views.get(i).map_or(PlaceId::LOCAL, |v| v.place)
}

/// Whether document `i` is a file of an SSH place (saved, reloaded and checked through
/// [`crate::place_jobs`], never on this disk).
fn on_server(app: &App, i: usize) -> bool {
    !doc_place(app, i).is_local()
}

/// The place a typed path names (Open File, a new untitled tab): the active document's place;
/// without one, [`App::active_place`].
pub fn typed_place(app: &App) -> PlaceId {
    let file_tab =
        app.active < app.docs.len() && app.views.get(app.active).is_some_and(|v| v.title.is_none());
    if file_tab {
        return doc_place(app, app.active);
    }
    app.active_place()
}

/// `path` typed for `place`, made absolute: LOCAL resolves as [`App::resolve`] does (its
/// active root); an SSH place against its own first folder. A relative path of a place
/// without folders stays relative (its file system refuses it).
pub fn resolve_at(app: &App, place: PlaceId, path: &Path) -> PathBuf {
    if place.is_local() {
        return app.resolve(path);
    }
    let base = crate::place_jobs::workspace_of(app, place)
        .and_then(|ws| ws.primary())
        // place: own-place (the place's first folder: the base of a path typed for that place)
        .and_then(|r| r.on(place))
        .map(Path::to_path_buf);
    match base {
        Some(b) if !path.is_absolute() => crate::workspace::normalize(&b.join(path)),
        _ => crate::workspace::normalize(path),
    }
}

/// A new untitled tab on the place a typed path would name ([`typed_place`]), made active;
/// returns its index. On an SSH place it is a server document (`Backing::External`): its
/// Save As goes to that place's file system, and a LOCAL untitled buffer can never be saved
/// to a server (the place's file system refuses a local-disk document). `None` (no tab) when
/// the server document cannot be made.
pub fn new_untitled(app: &mut App) -> Option<usize> {
    let place = typed_place(app);
    let mut doc = if place.is_local() {
        Document::untitled()
    } else {
        // An empty server buffer under no name: only its bytes and its place are known.
        let mut d = Document::from_bytes(Path::new("untitled"), Vec::new(), u64::MAX).ok()?;
        d.path = None;
        d
    };
    doc.buffer.set_options(app.buffer_options());
    app.docs.push(doc);
    app.views.push(crate::app::View {
        follow_cursor: true,
        place,
        ..Default::default()
    });
    let i = app.docs.len() - 1;
    app.set_active(i);
    app.sync_syntax();
    Some(i)
}

/// What [`save_doc`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// The file changed on disk: the external-change prompt is open instead (AC-7).
    Prompted,
    /// An error notice was shown.
    Failed,
    /// A remote save still runs on a place job; its answer comes later (R23).
    Pending,
}

/// Saves document `i` through `Document::save`. A file changed on disk is never replaced
/// here: the external-change prompt opens and the user decides (D64).
pub fn save_doc(app: &mut App, i: usize) -> SaveOutcome {
    if crate::media::refuse(app, i) {
        return SaveOutcome::Failed;
    }
    // A server document saves on a place job of its own place, through the server (R23),
    // whatever is focused.
    if on_server(app, i) {
        return crate::place_jobs::save_remote(app, i, crate::place_jobs::AfterSave::Nothing);
    }
    let Some(doc) = app.docs.get(i) else {
        return SaveOutcome::Failed;
    };
    let name = doc.path.as_deref().map_or_else(
        || app.t("file.untitled").to_string(),
        |p| app.display_path(p),
    );
    let doc = &mut app.docs[i];
    doc.buffer.break_undo_group();
    #[cfg(test)]
    {
        seam::before_commit();
    }
    // place: guarded (a server document returned above; its `Backing::External` writes nothing)
    let result = doc.save();
    match result {
        Ok(saved) => {
            if let Some(p) = app.docs[i].path.clone() {
                after_local_write(app, &p);
            }
            hard_link_notice(app, &name, saved);
            SaveOutcome::Saved
        }
        Err(DocError::ChangedOnDisk) => {
            prompt_external_change(app, i, true);
            SaveOutcome::Prompted
        }
        Err(DocError::NoPath) => {
            app.error(app.tf("file.no_name", &[("name", &name)]));
            SaveOutcome::Failed
        }
        Err(e) => {
            app.error(app.tf(
                "file.save_failed",
                &[
                    ("name", &name),
                    ("error", &crate::i18n::doc_error(app.lang(), &e)),
                ],
            ));
            SaveOutcome::Failed
        }
    }
}

/// What follows a write of a LOCAL document's file `p` (only LOCAL documents come here): the
/// window's own tree (this disk's) hears of it, and settings.toml / keymap.toml apply when
/// saved (T24; a LOCAL file only, never a server file of the same path).
fn after_local_write(app: &mut App, p: &Path) {
    super::explorer::note_written(app, p);
    app.config_file_changed(p, true);
}

fn hard_link_notice(app: &mut App, name: &str, saved: vr_core::Saved) {
    if saved.other_hard_links > 0 {
        app.warn(app.tf(
            "file.hard_links",
            &[("name", &name), ("n", &saved.other_hard_links)],
        ));
    }
}

/// Opens the external-change prompt for document `i` (AC-7). The disk version is taken
/// first, before anything else is read, so "Keep mine" replaces only that version (D64).
pub fn prompt_external_change(app: &mut App, i: usize, on_save: bool) {
    prompt_external_change_with(app, i, on_save, None);
}

/// [`prompt_external_change`] with `error` (why the last choice wrote nothing) shown first in
/// the prompt. When no version can be read now, the prompt still opens: Keep mine then writes
/// nothing and reads again.
fn prompt_external_change_with(app: &mut App, i: usize, on_save: bool, error: Option<String>) {
    if crate::media::is(app, i) {
        return;
    }
    let Some(path) = app.docs.get(i).and_then(|d| d.path.clone()) else {
        return;
    };
    let name = app.display_path(&path);
    let (seen, unread) = match doc_version(&app.docs[i]) {
        Ok(v) => (Some(v), None),
        Err(e) => (
            None,
            Some(app.tf(
                "file.unreadable",
                &[
                    ("name", &name),
                    ("error", &crate::i18n::doc_error(app.lang(), &e)),
                ],
            )),
        ),
    };
    if let Some(d) = app.docs.get_mut(i) {
        d.disk_state = DiskState::ChangedOnDisk;
    }
    let (message, buttons, default): (String, &[&str], usize) = if on_save {
        (
            app.tf("file.changed_on_save", &[("name", &name)]),
            &[
                app.t("dialog.keep_mine"),
                app.t("dialog.reload"),
                app.t("dialog.cancel"),
            ],
            2,
        )
    } else {
        (
            app.tf("file.changed_unsaved", &[("name", &name)]),
            &[app.t("dialog.reload"), app.t("dialog.keep_mine")],
            1,
        )
    };
    let message = with_errors(message, [error, unread]);
    let mut dialog = ConfirmDialog::new(app.t("file.changed_title"), message, buttons);
    dialog.selected = default;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::ExternalChange {
            doc: DocRef::of(app, i),
            seen,
            on_save,
        },
    );
}

pub const KEEP_MINE: &str = "Keep mine";
pub const RELOAD: &str = "Reload";
pub const CANCEL: &str = "Cancel";

/// Same as Save: a file changed on disk is replaced only after the prompt (D64).
fn save_overwrite(app: &mut App, args: CmdArgs) -> CmdResult {
    save(app, args)
}

/// Without a path, asks for the file name ([`answer_save_as`]). With `CmdArgs::Path`, writes
/// there (the caller has confirmed replacing an existing file).
fn save_as(app: &mut App, args: CmdArgs) -> CmdResult {
    if app.docs.is_empty() || crate::media::refuse(app, app.active) {
        return Ok(());
    }
    let CmdArgs::Path(target) = args else {
        let name = app.active_name();
        app.open_dialog(
            DialogWidget::Prompt(PromptDialog::new(
                app.t("file.save_as_title"),
                app.t("file.save_as_label"),
                &name,
            )),
            DialogAction::SaveAs(DocRef::of(app, app.active)),
        );
        return Ok(());
    };
    // The typed target is a file of the document's own place.
    let target = resolve_at(app, doc_place(app, app.active), &target);
    if is_own_path(app, app.active, &target) {
        save_doc(app, app.active);
        return Ok(());
    }
    if on_server(app, app.active) {
        crate::place_jobs::save_as_confirmed(app, app.active, target);
        return Ok(());
    }
    match save_as_doc(app, app.active, &target, None) {
        Ok(()) => Ok(()),
        Err(SaveAsError::Changed) => Err(anyhow::anyhow!(
            "{}",
            app.tf(
                "file.changed_while_saving",
                &[("name", &app.display_path(&target))]
            )
        )),
        Err(SaveAsError::Failed(e)) => Err(anyhow::Error::msg(e)),
    }
}

/// The typed name: refused when empty or a folder; an existing other file needs a
/// Replace / Cancel confirmation first.
pub fn answer_save_as(app: &mut App, widget: DialogWidget, doc: DocRef, text: &str) {
    let Some(i) = doc.find(app) else {
        return;
    };
    if crate::media::refuse(app, i) {
        return;
    }
    let retry = |app: &mut App, w: DialogWidget, e: String| {
        reopen_with_error(app, w, DialogAction::SaveAs(doc.clone()), e);
    };
    if text.trim().is_empty() {
        return retry(app, widget, app.t("file.type_name").to_string());
    }
    // The typed name is a file of the document's own place.
    let target = resolve_at(app, doc_place(app, i), Path::new(text.trim()));
    if on_server(app, i) {
        return crate::place_jobs::save_as_remote(app, widget, doc, i, target);
    }
    // place: guarded (a server document returned above)
    if target.is_dir() {
        return retry(
            app,
            widget,
            app.tf("file.is_folder", &[("name", &app.display_path(&target))]),
        );
    }
    // The own path (also spelled differently or reached through a link) is a plain Save:
    // the snapshot check and the D81 prompt guard it like ctrl+s (D64).
    if is_own_path(app, i, &target) {
        save_doc(app, i);
        return;
    }
    if let Err(e) = check_other_tabs(app, i, &target) {
        return retry(app, widget, e);
    }
    // The version is taken before anything is shown: Replace (or the write of a new name)
    // replaces only this version and never one written later (D87).
    let seen = match take_version(app, i, &target) {
        Ok(v) => v,
        Err(e) => return retry(app, widget, format!("{}: {e}", app.display_path(&target))),
    };
    // place: guarded (a server document returned above)
    if target.symlink_metadata().is_ok() {
        return open_replace(app, i, target, Some(seen), None);
    }
    match save_as_doc(app, i, &target, Some(&seen)) {
        Ok(()) => {}
        // Created on disk since the name was typed: ask before replacing it.
        Err(SaveAsError::Changed) => {
            let msg = app.tf(
                "file.created_meanwhile",
                &[("name", &app.display_path(&target))],
            );
            app.warn(msg.clone());
            reopen_replace(app, i, target, msg);
        }
        Err(SaveAsError::Failed(e)) => retry(app, widget, e),
    }
}

pub const REPLACE: &str = "Replace";

/// Replace / Cancel for an existing Save As target (default Cancel); `seen` is the version
/// the user is asked about, `error` why the last choice wrote nothing (shown first).
fn open_replace(
    app: &mut App,
    i: usize,
    target: PathBuf,
    seen: Option<DiskVersion>,
    error: Option<String>,
) {
    let name = app.display_path(&target);
    let message = match seen {
        Some(_) => app.tf("file.exists_replace", &[("name", &name)]),
        None => app.tf("file.exists_unreadable", &[("name", &name)]),
    };
    let mut confirm = ConfirmDialog::new(
        app.t("file.replace_title"),
        with_errors(message, [error]),
        &[app.t("dialog.replace"), app.t("dialog.cancel")],
    );
    confirm.selected = 1;
    app.open_dialog(
        DialogWidget::Confirm(confirm),
        DialogAction::ReplaceFile {
            doc: DocRef::of(app, i),
            target,
            seen,
        },
    );
}

/// The Replace prompt again with `error`, about the version on disk now; when none can be
/// read (the file keeps changing, D78) it says so and Replace stays refused.
fn reopen_replace(app: &mut App, i: usize, target: PathBuf, error: String) {
    match take_version(app, i, &target) {
        Ok(seen) => open_replace(app, i, target, Some(seen), Some(error)),
        Err(e) => {
            let error = format!("{error}\n{}: {e}", app.display_path(&target));
            open_replace(app, i, target, None, Some(error));
        }
    }
}

/// Replace chosen: writes only over the version the prompt was about. Any refusal (a newer
/// version, a conflict copy, an error, no version read) brings the prompt back with the
/// reason in it; nothing is written without a version the user was asked about.
pub fn answer_replace(app: &mut App, doc: &DocRef, target: PathBuf, seen: Option<&DiskVersion>) {
    let Some(i) = doc.find(app) else {
        return;
    };
    if crate::media::refuse(app, i) {
        return;
    }
    // A server document replaces through `place_jobs`; no local stat or write (SEC-R8).
    if on_server(app, i) {
        let msg = crate::place::not_available(app.lang(), "This command");
        app.warn(msg);
        return;
    }
    let name = app.display_path(&target);
    let Some(seen) = seen else {
        return reopen_replace(
            app,
            i,
            target,
            app.tf("file.read_again", &[("name", &name)]),
        );
    };
    match save_as_doc(app, i, &target, Some(seen)) {
        Ok(()) => {}
        Err(SaveAsError::Changed) => {
            let msg = app.tf("file.changed_nothing_replaced", &[("name", &name)]);
            app.warn(msg.clone());
            reopen_replace(app, i, target, msg);
        }
        Err(SaveAsError::Failed(e)) => reopen_replace(app, i, target, e),
    }
}

/// `message` with the non-empty `errors` in front (each on its own line).
pub(crate) fn with_errors<const N: usize>(message: String, errors: [Option<String>; N]) -> String {
    let mut lines: Vec<String> = errors.into_iter().flatten().collect();
    if lines.is_empty() {
        return message;
    }
    lines.push(String::new());
    lines.push(message);
    lines.join("\n")
}

/// The version of `path` now, the Save As target of document `i` (`DiskVersion::of_local`;
/// the test seam can make it fail). Only a LOCAL document's target is read on this disk; a
/// server document's is `NotLocal` with no I/O (its Save As goes through `place_jobs`).
fn take_version(app: &App, i: usize, path: &Path) -> Result<DiskVersion, DocError> {
    #[cfg(test)]
    if seam::version_fails() {
        return Err(keeps_changing());
    }
    let local = At::new(doc_place(app, i), path)
        .local()
        .ok_or(DocError::NotLocal)?;
    // place: local (a LocalPath: the target of a LOCAL document)
    DiskVersion::of_local(&local)
}

/// The version of document `doc`'s file now (`Document::disk_version`).
fn doc_version(doc: &vr_core::Document) -> Result<DiskVersion, DocError> {
    #[cfg(test)]
    if seam::version_fails() {
        return Err(keeps_changing());
    }
    // place: guarded (callers are the local save prompt; a remote window returned before)
    doc.disk_version()
}

#[cfg(test)]
fn keeps_changing() -> DocError {
    DocError::Io(std::io::Error::other(
        "the file keeps changing on disk; try again",
    ))
}

/// An error the test seam injects in place of a commit's result. Called right before the
/// commit, so it also runs the seam's `on_next_commit` hook there.
fn injected_commit_error() -> Option<DocError> {
    #[cfg(test)]
    {
        seam::before_commit();
        if let Some(msg) = seam::commit_error() {
            return Some(DocError::Io(std::io::Error::other(msg)));
        }
    }
    None
}

/// Why [`save_as_doc`] wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveAsError {
    /// The target is no longer the version that was seen; nothing was replaced.
    Changed,
    /// The message to show.
    Failed(String),
}

/// True when `target`, a path of document `i`'s place, names the file of document `i`: the
/// same path, or the same location once links and `.`/`..` are resolved.
fn is_own_path(app: &App, i: usize, target: &Path) -> bool {
    let Some(own) = app.docs.get(i).and_then(|d| d.path.as_deref()) else {
        return false;
    };
    // A server path is compared as written: canonicalize would ask this disk (SEC-R8).
    if on_server(app, i) {
        return own == target;
    }
    own == target || location(own).is_some_and(|l| location(target) == Some(l))
}

/// Other tabs open on `target` (the same location) of document `i`'s place: a tab of another
/// place on the same path is another file (SEC-S2), never closed or renamed by this one's
/// Save As.
pub(crate) fn other_tabs_on(app: &App, i: usize, target: &Path) -> Vec<usize> {
    let place = doc_place(app, i);
    (0..app.docs.len())
        .filter(|&j| j != i && doc_place(app, j) == place && is_own_path(app, j, target))
        .collect()
}

/// Save As must not replace a file whose other tab holds unsaved changes.
pub(crate) fn check_other_tabs(app: &App, i: usize, target: &Path) -> Result<(), String> {
    match other_tabs_on(app, i, target)
        .into_iter()
        .find(|&j| app.docs[j].is_modified())
    {
        Some(_) => Err(app.tf(
            "file.other_tab_unsaved",
            &[("name", &app.display_path(target))],
        )),
        None => Ok(()),
    }
}

/// Canonical location of a path whose file may not exist (its folder must).
fn location(p: &Path) -> Option<PathBuf> {
    // place: guarded (is_own_path, LOCAL-place documents only)
    p.canonicalize()
        .ok()
        // place: guarded (is_own_path, LOCAL-place documents only)
        .or_else(|| Some(p.parent()?.canonicalize().ok()?.join(p.file_name()?)))
}

/// Writes document `i` to `target` and makes it the document's path. Another (unmodified)
/// tab on `target` is closed afterwards, so one path never has two tabs. With `seen`, only
/// that version of `target` is replaced (`Document::save_as_seen_local`); without, the
/// version found when the write begins (`Document::save_as_local`, D89).
pub fn save_as_doc(
    app: &mut App,
    i: usize,
    target: &Path,
    seen: Option<&DiskVersion>,
) -> Result<(), SaveAsError> {
    if let Some(text) = crate::media::refusal(app, i) {
        return Err(SaveAsError::Failed(text));
    }
    // `target` on the document's own place: a path of this disk for a LOCAL document only.
    let Some(local) = At::new(doc_place(app, i), target).local() else {
        // A server document saves through `place_jobs` (the server's file): this local write
        // is never reached for a server path (SEC-R8), whoever calls it.
        return Err(SaveAsError::Failed(crate::place::not_available(
            app.lang(),
            "This command",
        )));
    };
    let name = app.display_path(target);
    check_other_tabs(app, i, target).map_err(SaveAsError::Failed)?;
    if i >= app.docs.len() {
        return Ok(());
    }
    // The tab takes `target`: a running project replace must leave that file alone.
    let claim = super::search::before_tab_opens(app, target).map_err(SaveAsError::Failed)?;
    let doc = &mut app.docs[i];
    let old = doc.path.clone();
    doc.buffer.break_undo_group();
    let result = match (seen, injected_commit_error()) {
        (Some(_), Some(e)) => Err(e),
        // place: local (a LocalPath: the target of a LOCAL document, see the top)
        (Some(seen), None) => doc.save_as_seen_local(&local, seen),
        // place: local (a LocalPath: the target of a LOCAL document, see the top)
        (None, _) => doc.save_as_local(&local),
    };
    if result.is_err()
        && let Some((gate, c)) = &claim
    {
        gate.open_failed(c);
    }
    let saved = match result {
        Ok(saved) => saved,
        Err(DocError::ChangedOnDisk) => return Err(SaveAsError::Changed),
        Err(e) => return Err(SaveAsError::Failed(format!("{name}: {e}"))),
    };
    // Close the other tabs before watching the new path: closing one unwatches its path.
    for j in other_tabs_on(app, i, target).into_iter().rev() {
        app.close_doc(j);
    }
    // A LOCAL document: `rewatch` goes to LOCAL's watcher.
    app.rewatch(PlaceId::LOCAL, old.as_deref(), target);
    hard_link_notice(app, &name, saved);
    after_local_write(app, target);
    app.dirty = true;
    Ok(())
}

/// Closing a tab with unsaved changes asks: Save / Discard / Cancel ([`answer_close`]).
fn close(app: &mut App, _: CmdArgs) -> CmdResult {
    request_close(app, app.active);
    Ok(())
}

/// ctrl+w on tab `i` and the tab's x button: closes it or asks first; the active tab stays.
pub fn request_close(app: &mut App, i: usize) {
    let Some(doc) = app.docs.get(i) else {
        return;
    };
    if !doc.is_modified() {
        app.close_doc(i);
        return;
    }
    let name = doc
        .path
        .as_deref()
        .map(|p| app.display_path(p))
        .unwrap_or_default();
    let message = app.tf("file.close_unsaved", &[("name", &name)]);
    app.open_dialog(
        DialogWidget::Confirm(ConfirmDialog::new(
            app.t("file.close_title"),
            message,
            &[
                app.t("dialog.save"),
                app.t("dialog.discard"),
                app.t("dialog.cancel"),
            ],
        )),
        DialogAction::CloseTab(DocRef::of(app, i)),
    );
}

pub const SAVE: &str = "Save";

pub fn answer_close(app: &mut App, doc: &DocRef, button: usize) {
    let Some(i) = doc.find(app) else {
        return;
    };
    match button {
        // A server tab closes once its server confirmed the write.
        0 if on_server(app, i) => {
            crate::place_jobs::save_remote(app, i, crate::place_jobs::AfterSave::Close);
        }
        0 => {
            if save_doc(app, i) == SaveOutcome::Saved {
                app.close_doc(i);
            }
        }
        1 => discard_and_close(app, i),
        _ => {}
    }
}

/// Closes tab `i` after writing its unsaved changes to the recovery folder; when that write
/// fails the tab stays open and the error is shown.
pub fn discard_and_close(app: &mut App, i: usize) {
    match app.keep_discarded(&[i]) {
        Ok(files) => {
            if let Some(f) = files.first() {
                app.info(app.tf("file.kept_in", &[("path", &f.display())]));
            }
            app.close_doc(i);
        }
        Err(e) => app.error(e),
    }
}

/// Opens the typed `path` on the place it names ([`typed_place`]): a server place's file on
/// that place's job (the tab of that place's file when one is open, never a tab of the same
/// path on another place), a LOCAL file through [`App::open_path`].
fn open_typed(app: &mut App, path: &Path) -> anyhow::Result<()> {
    let place = typed_place(app);
    if place.is_local() {
        return app.open_path(path);
    }
    let path = resolve_at(app, place, path);
    match crate::place_jobs::open_at(app, place, path, false) {
        Some(Err(msg)) => Err(anyhow::Error::msg(msg)),
        _ => Ok(()),
    }
}

/// Without a path, asks for one ([`answer_open`]).
fn open(app: &mut App, args: CmdArgs) -> CmdResult {
    match args {
        CmdArgs::Path(p) => {
            if let Err(e) = open_typed(app, &p) {
                super::search::report_open_error(app, &e);
            }
            Ok(())
        }
        CmdArgs::None => {
            app.open_dialog(
                DialogWidget::Prompt(PromptDialog::new(
                    "Open File",
                    "File path (relative to the project folder)",
                    "",
                )),
                DialogAction::OpenFile,
            );
            Ok(())
        }
    }
}

pub fn answer_open(app: &mut App, widget: DialogWidget, text: &str) {
    let err = if text.trim().is_empty() {
        Some(app.t("file.type_path").to_string())
    } else {
        open_typed(app, Path::new(text.trim()))
            .err()
            .map(|e| e.to_string())
    };
    if let Some(e) = err {
        reopen_with_error(app, widget, DialogAction::OpenFile, e);
    }
}

/// Opens the SVG `path` of `place` in the editor, in place of its picture when that is open,
/// and gives the editor the keys once the text is there.
pub(crate) fn open_as_text(app: &mut App, place: PlaceId, path: PathBuf, allow_outside: bool) {
    if place.is_local() {
        match app.open_text(&path) {
            Ok(()) => app.focus = Focus::Editor,
            Err(e) => super::search::report_open_error(app, &e),
        }
        return;
    }
    let opened =
        crate::place_jobs::open_text_at_then(app, place, path, allow_outside, |app, open| {
            if open {
                app.focus = Focus::Editor;
            }
        });
    if let Some(Err(e)) = opened {
        app.error(e);
    }
}

fn as_text(app: &mut App, _: CmdArgs) -> CmdResult {
    let i = app.active;
    let path = app.docs.get(i).and_then(|d| d.path.clone());
    match path.filter(|_| crate::media::svg_picture(app, i)) {
        Some(path) => open_as_text(app, doc_place(app, i), path, false),
        None if crate::media::svg_text(app, i) => crate::place_jobs::keep_text(app, i),
        None => app.info(app.t("media.svg_only")),
    }
    Ok(())
}

fn as_picture(app: &mut App, _: CmdArgs) -> CmdResult {
    let i = app.active;
    if crate::media::svg_text(app, i) || crate::media::svg_picture(app, i) {
        crate::place_jobs::open_as_picture(app, i);
    } else {
        app.info(app.t("media.svg_only"));
    }
    Ok(())
}

/// Replaces the buffer with the file on disk ([`reload_doc`]).
fn reload(app: &mut App, _: CmdArgs) -> CmdResult {
    if !app.docs.is_empty() {
        reload_doc(app, app.active);
    }
    Ok(())
}

/// Answer of the external-change prompt (AC-7). From an event: Reload / Keep mine (keeps the
/// buffer, the tab stays marked). On save: Keep mine (replaces only the version shown, D64;
/// a newer one asks again) / Reload / Cancel.
pub fn answer_external_change(
    app: &mut App,
    doc: &DocRef,
    seen: Option<&DiskVersion>,
    on_save: bool,
    button: usize,
) {
    let Some(i) = doc.find(app) else {
        return;
    };
    let (reload, keep) = if on_save { (1, 0) } else { (0, 1) };
    if button == reload {
        reload_doc(app, i);
    } else if button == keep && on_save {
        keep_mine(app, i, seen);
    }
}

/// Keep mine on the save prompt: replaces only `seen`. Any refusal (a newer version, a
/// conflict copy, an error, no version read) brings the prompt back with the reason in it.
fn keep_mine(app: &mut App, i: usize, seen: Option<&DiskVersion>) {
    if crate::media::refuse(app, i) {
        return;
    }
    // A server document keeps its text through `place_jobs`; no local write (SEC-R8).
    if on_server(app, i) {
        let msg = crate::place::not_available(app.lang(), "This command");
        app.warn(msg);
        return;
    }
    let name = app.docs[i]
        .path
        .as_deref()
        .map(|p| app.display_path(p))
        .unwrap_or_default();
    let Some(seen) = seen else {
        let msg = app.tf("file.read_again", &[("name", &name)]);
        return prompt_external_change_with(app, i, true, Some(msg));
    };
    let doc = &mut app.docs[i];
    doc.buffer.break_undo_group();
    let result = match injected_commit_error() {
        Some(e) => Err(e),
        // place: guarded (a remote window returned at the top)
        None => doc.save_overwrite_seen(seen),
    };
    match result {
        Ok(saved) => {
            if let Some(p) = app.docs[i].path.clone() {
                after_local_write(app, &p);
            }
            hard_link_notice(app, &name, saved);
        }
        Err(DocError::ChangedOnDisk) => {
            let msg = app.tf("file.changed_again", &[("name", &name)]);
            app.warn(msg.clone());
            prompt_external_change_with(app, i, true, Some(msg));
        }
        Err(e) => prompt_external_change_with(
            app,
            i,
            true,
            Some(app.tf(
                "file.save_failed",
                &[
                    ("name", &name),
                    ("error", &crate::i18n::doc_error(app.lang(), &e)),
                ],
            )),
        ),
    }
}

/// Replaces buffer `i` with the file on disk as one undo step. Unsaved edits are written to
/// the recovery folder first (undo alone is lost on close or quit); when that write fails
/// nothing is reloaded.
pub fn reload_doc(app: &mut App, i: usize) {
    if crate::media::is(app, i) {
        return crate::media::reload(app, i);
    }
    match app.keep_discarded(&[i]) {
        Ok(files) => {
            if let Some(f) = files.first() {
                app.info(app.tf("file.kept_in", &[("path", &f.display())]));
            }
        }
        Err(e) => return app.error(e),
    }
    if on_server(app, i) {
        return crate::place_jobs::reload_remote(app, i);
    }
    if let Some(doc) = app.docs.get_mut(i) {
        // place: guarded (a server document returned above)
        match doc.reload() {
            Ok(()) => app.syntax.reset(i),
            Err(e) => app.error(app.tf("file.reload_failed", &[("error", &e)])),
        }
    }
    app.cursor_moved();
}

/// The file of modified document `i` was deleted on disk: Save (recreate) / Close.
pub fn prompt_deleted(app: &mut App, i: usize) {
    if crate::media::is(app, i) {
        return;
    }
    let name = app.docs[i]
        .path
        .as_deref()
        .map(|p| app.display_path(p))
        .unwrap_or_default();
    // A server file was deleted on its place's server, which the question names.
    let place = app.views.get(i).map_or(PlaceId::LOCAL, |v| v.place);
    let (title, message) = crate::remote::lifecycle::deleted_wording(app, place, &name)
        .unwrap_or_else(|| {
            (
                app.t("file.deleted_title").to_string(),
                app.tf("file.deleted", &[("name", &name)]),
            )
        });
    // The prompt opens by itself, so its default writes nothing (D80).
    let mut dialog = ConfirmDialog::new(
        title,
        message,
        &[
            app.t("file.recreate"),
            app.t("file.close"),
            app.t("file.keep"),
        ],
    );
    dialog.selected = 2;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::Deleted(DocRef::of(app, i)),
    );
}

pub fn answer_deleted(app: &mut App, doc: &DocRef, button: usize) {
    let Some(i) = doc.find(app) else {
        return;
    };
    match button {
        0 => {
            save_doc(app, i);
        }
        1 => discard_and_close(app, i),
        _ => {}
    }
}

/// Test seam: makes the next version reads or the next commit fail, as a writer that keeps
/// rewriting a file (D78) or a commit that ends with a conflict copy would, or runs a hook
/// right before the next commit.
#[cfg(test)]
pub(crate) mod seam {
    use std::cell::{Cell, RefCell};

    type Hook = Box<dyn FnOnce()>;

    thread_local! {
        static FAIL_VERSIONS: Cell<u32> = const { Cell::new(0) };
        static COMMIT_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
        static BEFORE_COMMIT: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// Runs `f` once on this thread when the next Save, Save As, Replace or Keep mine reaches
    /// its commit: inside the key press, after the version to replace was taken (for Save, the
    /// snapshot the document was read or last saved at) and before the document is written.
    pub(crate) fn on_next_commit(f: impl FnOnce() + 'static) {
        BEFORE_COMMIT.with(|c| *c.borrow_mut() = Some(Box::new(f)));
    }

    pub(super) fn before_commit() {
        // Taken out before it runs: a hook that reaches a commit must not find itself borrowed.
        let f = BEFORE_COMMIT.with(|c| c.borrow_mut().take());
        if let Some(f) = f {
            f();
        }
    }

    pub(crate) fn fail_next_versions(n: u32) {
        FAIL_VERSIONS.with(|c| c.set(n));
    }

    pub(crate) fn fail_next_commit(msg: &str) {
        COMMIT_ERROR.with(|c| *c.borrow_mut() = Some(msg.to_string()));
    }

    pub(super) fn version_fails() -> bool {
        FAIL_VERSIONS.with(|c| {
            let n = c.get();
            c.set(n.saturating_sub(1));
            n > 0
        })
    }

    pub(super) fn commit_error() -> Option<String> {
        COMMIT_ERROR.with(|c| c.borrow_mut().take())
    }
}
