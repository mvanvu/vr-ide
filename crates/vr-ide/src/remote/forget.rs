//! Forget SSH target (D126, spec P4 item 10, AC-S7): `remote.forget` and the section menu of
//! an SSH place remove everything vr-ide keeps for that place's target, so the IDE no longer
//! offers it: the place and its section (a live place is disconnected first, its helper,
//! terminals and AI sessions ending as with `remote.disconnect`), its `[[ssh]]` session entry
//! (the session is written at once), its `remote-recent` and `ssh-recent` entries, its
//! recovery copies (only those the question listed) and the helper vr-ide installed on the
//! server (over the place's own link, after the helper ended and before the link closes).
//!
//! Every step is decided here by code; the user answers one question (Forget / Cancel, Cancel
//! selected) that names what goes. Never touched: `~/.ssh` (keys, known_hosts, config: USER-4)
//! and a user's own ControlPath master (only vr-ide's own master gets `-O exit`, as on any
//! close). vr-ide keeps no passwords. Another place, LOCAL and other windows are untouched; a
//! place on the same server (the same helper install id) keeps that server's helper and
//! recovery copies, and so does a place whose server is not known yet (it may be the same
//! one). Who may still use the copies is decided again at the moment they are deleted.
//!
//! `/remote forget <target>` reaches a target without a section: every target the recent lists
//! (`remote-recent`, `ssh-recent`) save is listed once, and after one question (Forget / Cancel,
//! Cancel selected) only its entries in those lists go. A target with an open SSH place in the
//! window gets the full question above instead. `~/.ssh` is not touched there either.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use vr_remote::remote::LinkState;
use vr_remote::ssh::install::Uninstalled;
use vr_remote::ssh::scripts::InstallDir;

use crate::app::App;
use crate::commands::dialog::DialogAction;
use crate::places::PlaceId;
use crate::ssh::Target;
use crate::ui::dialog::{ConfirmDialog, DialogWidget};
use crate::ui::safe_text::sanitize;

use super::lifecycle::{self, Leave};

/// Recovery copies named one by one in the question; the rest are counted.
const LISTED: usize = 10;

/// The helper removal a forget asks of the place's close ([`super::end_place_then`]): the
/// install folder, and where its outcome goes (`None`: it failed).
pub(crate) struct Uninstall {
    pub(crate) dir: InstallDir,
    pub(crate) done: Sender<Option<Uninstalled>>,
}

/// A helper removal still running on the close's worker; [`tick`] says how it ended.
pub(crate) struct Removal {
    /// The forgotten target, as notices name it.
    target: String,
    /// The install folder, as the user wrote it (`~/.vr-ide-server`).
    dir: String,
    rx: Receiver<Option<Uninstalled>>,
}

/// What happens to the helper vr-ide installed on the place's server, decided by code.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Helper {
    /// The place's link is up: the helper goes, over that link, from this folder.
    Remove(InstallDir),
    /// No usable link (not connected, dropped, or made without the connect flow): it stays.
    Stays,
    /// Another open place (named) is on the same server and uses that helper: it stays, and so
    /// do that server's recovery copies.
    Shared(String),
}

/// Another open place (named) that may use a server's recovery copies, so none is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Holder {
    /// It is on that server (the same helper install id).
    Shared(String),
    /// Its server is not known yet ([`known_server`]): it may be that server.
    Unknown(String),
}

impl Holder {
    fn name(self) -> String {
        match self {
            Holder::Shared(n) | Holder::Unknown(n) => n,
        }
    }
}

/// `remote.forget`: asks about the command's SSH place (the active one, else the window's only
/// one; with none or several, one notice says why).
pub fn forget(app: &mut App) {
    if let Some(id) = lifecycle::command_place(app) {
        ask(app, id);
    }
}

/// The one question before forgetting SSH place `id`: what goes (section, session entry,
/// recent entries, the helper or why it stays), what ends now (unsaved files are not kept),
/// the recovery copies that are deleted, and that `~/.ssh` is not touched. Forget / Cancel,
/// Cancel selected.
pub(crate) fn ask(app: &mut App, id: PlaceId) {
    if app.places.ssh(id).is_none() {
        return;
    }
    let target = crate::ai::remote::host(app, id);
    let files = recovery_files(app, id);
    let mut parts = vec![app.tf("rforget.ask", &[("target", &target)])];
    parts.push(match helper_plan(app, id) {
        Helper::Remove(_) => app.t("rforget.ask_helper").to_string(),
        Helper::Stays => app.tf("rforget.ask_helper_stays", &[("target", &target)]),
        Helper::Shared(other) => app.tf("rforget.ask_shared", &[("other", &other)]),
    });
    let ends = lifecycle::counts(app, Leave::Place(id));
    if !ends.is_empty() {
        let what = lifecycle::counts_text(app, &ends);
        parts.push(app.tf("rforget.ask_ends", &[("what", &what)]));
    }
    if !files.is_empty() {
        let n = files.len();
        let listed = listed_names(app, &files);
        let a: [(&str, &dyn std::fmt::Display); 2] = [("n", &n), ("files", &listed)];
        parts.push(crate::i18n::pick(
            n,
            app.tf("rforget.ask_recovery_one", &a),
            app.tf("rforget.ask_recovery_many", &a),
        ));
    }
    if unmatched(app, id) {
        parts.push(app.tf("rforget.ask_unmatched", &[("target", &target)]));
    }
    if let Some(other) = unmatched_other(app, id) {
        parts.push(app.tf(
            "rforget.ask_unmatched_other",
            &[("target", &target), ("other", &other)],
        ));
    }
    parts.push(app.t("rforget.ask_ssh").to_string());
    let title = app.tf("rforget.title", &[("target", &target)]);
    let buttons = [app.t("rforget.forget"), app.t("dialog.cancel")];
    let mut dialog = ConfirmDialog::new(title, parts.join(" "), &buttons);
    dialog.selected = buttons.len() - 1;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::RemoteForget { place: id, files },
    );
}

/// The file names of `files` for the question, made safe to show; past [`LISTED`] the rest
/// are counted.
fn listed_names(app: &App, files: &[PathBuf]) -> String {
    let mut names: Vec<String> = (files.iter().take(LISTED))
        .map(|f| sanitize(&f.file_name().unwrap_or_default().to_string_lossy()))
        .collect();
    if files.len() > LISTED {
        let rest = files.len() - LISTED;
        names.push(app.tf("rforget.more", &[("n", &rest)]));
    }
    names.join(", ")
}

/// Forget confirmed for SSH place `id`: (1) the place closes as on `remote.disconnect`, with
/// the helper removed over its link when it is up ([`helper_plan`]); (2) every recent entry
/// of its target goes, in memory and in both files; (3) the session is written without its
/// entry; (4) of the recovery copies the question listed (`files`), those that are still
/// copies of the place's server when they are deleted go, unless another open place may use
/// them by then ([`delete_recovery`]). A place closed meanwhile is not forgotten (nothing
/// happens). Notices say what was done.
pub fn answer(app: &mut App, id: PlaceId, files: &[PathBuf]) {
    let Some(raw) = app.places.ssh(id).map(|s| s.target.clone()) else {
        return;
    };
    let target = crate::ai::remote::host(app, id);
    let helper = helper_plan(app, id);
    let copies_unmatched = unmatched(app, id);
    let other_unmatched = unmatched_other(app, id);
    // The place leaves the window below; what names its copies is taken now.
    let server = (app.places.ssh(id))
        .filter(|s| known_server(s))
        .map(|s| (s.install_id, s.recovery_prefix()));
    let (then, removal) = match &helper {
        Helper::Remove(dir) => {
            let (tx, rx) = mpsc::channel();
            let removal = Removal {
                target: target.clone(),
                dir: dir.display(),
                rx,
            };
            let then = Uninstall {
                dir: dir.clone(),
                done: tx,
            };
            (Some(then), Some(removal))
        }
        Helper::Stays | Helper::Shared(_) => (None, None),
    };
    if !lifecycle::disconnect_place_then(app, id, then) {
        return;
    }
    app.remote_ui.removals.extend(removal);
    let recent_ok = match crate::ssh::Target::parse(&raw) {
        Some(t) => {
            let remote = app.remote_ui.forget_recent(&t);
            let plain = crate::commands::ssh::forget_target(app, &t);
            remote && plain
        }
        None => true,
    };
    crate::session::save_now(app);
    let text = app.tf("rforget.done", &[("target", &target)]);
    app.info(text);
    match helper {
        Helper::Remove(_) => {}
        Helper::Stays => {
            let text = app.tf("rforget.helper_stays", &[("target", &target)]);
            app.info(text);
        }
        Helper::Shared(other) => {
            let text = app.tf(
                "rforget.helper_shared",
                &[("target", &target), ("other", &other)],
            );
            app.info(text);
        }
    }
    let (deleted, failed, kept_for) = delete_recovery(app, id, server.as_ref(), files);
    if let Some(other) = kept_for.or(other_unmatched) {
        let text = app.tf(
            "rforget.recovery_kept",
            &[("target", &target), ("other", &other)],
        );
        app.info(text);
    }
    if deleted > 0 {
        let a: [(&str, &dyn std::fmt::Display); 2] = [("target", &target), ("n", &deleted)];
        let text = crate::i18n::pick(
            deleted,
            app.tf("rforget.recovery_done_one", &a),
            app.tf("rforget.recovery_done_many", &a),
        );
        app.info(text);
    }
    if !failed.is_empty() {
        let text = app.tf(
            "rforget.recovery_failed",
            &[("target", &target), ("files", &failed.join(", "))],
        );
        app.warn(text);
    }
    if !recent_ok {
        let text = app.tf("rforget.recent_failed", &[("target", &target)]);
        app.warn(text);
    }
    if copies_unmatched {
        let text = app.tf("rforget.recovery_unmatched", &[("target", &target)]);
        app.warn(text);
    }
}

/// The helper of SSH place `id` (see [`Helper`]): removed only over the place's own link while
/// that link is connected and the folder its connect installed into is known; kept while
/// another open place has the same server (the same helper install id, which is also the
/// recovery prefix).
fn helper_plan(app: &App, id: PlaceId) -> Helper {
    let Some(s) = app.places.ssh(id) else {
        return Helper::Stays;
    };
    if known_server(s)
        && let Some(o) = shared_with(app, id, &s.install_id)
    {
        return Helper::Shared(crate::ai::remote::host(app, o));
    }
    let connected = s
        .live()
        .is_some_and(|l| l.link.is_some() && l.remote.state() == LinkState::Connected);
    let dir = (app.remote_ui.helper_dirs.iter())
        .find(|(p, _)| *p == id)
        .map(|(_, d)| d.clone());
    match (connected, dir) {
        (true, Some(dir)) => Helper::Remove(dir),
        _ => Helper::Stays,
    }
}

/// Whether place `s`'s server host name and helper install id (its recovery prefix) are known:
/// it connected in this run, or its session entry kept them. A place restored from an entry
/// written before they were kept has neither until it connects.
fn known_server(s: &crate::places::SshWorkspace) -> bool {
    !(s.host.is_empty() && s.install_id == [0; 16])
}

/// An open place other than `id` on the server with helper install id `install`.
fn shared_with(app: &App, id: PlaceId, install: &[u8; 16]) -> Option<PlaceId> {
    (app.places.all().iter())
        .find(|o| o.id() != id && known_server(o) && o.install_id == *install)
        .map(|o| o.id())
}

/// The open place other than `id` that may use the recovery copies of the server with helper
/// install id `install` (see [`Holder`]); a place on that server is named first. Works after
/// place `id` left the window, so it is asked again right before copies are deleted.
fn holder(app: &App, id: PlaceId, install: &[u8; 16]) -> Option<Holder> {
    if let Some(o) = shared_with(app, id, install) {
        return Some(Holder::Shared(crate::ai::remote::host(app, o)));
    }
    (app.places.all().iter())
        .find(|o| o.id() != id && !known_server(o))
        .map(|o| Holder::Unknown(crate::ai::remote::host(app, o.id())))
}

/// The recovery copies of SSH place `id`'s buffers in the recovery folder, oldest name first:
/// regular files of this user whose name carries the place's prefix
/// (`<stamp>-[<n>-]<prefix>@…`, [`crate::recovery::place_prefix`]). None while the place's
/// server is not known yet, or while another open place may use them ([`holder`]).
pub(crate) fn recovery_files(app: &App, id: PlaceId) -> Vec<PathBuf> {
    let (Some(dir), Some(s)) = (app.recovery_dir.as_deref(), app.places.ssh(id)) else {
        return Vec::new();
    };
    if !known_server(s) || holder(app, id, &s.install_id).is_some() {
        return Vec::new();
    }
    copies_with_prefix(dir, &s.recovery_prefix())
}

/// The other open place whose server is not known yet while SSH place `id` (server known) has
/// recovery copies: they cannot be told apart from that place's, so they are kept, and the
/// question says to connect to it and Forget again.
fn unmatched_other(app: &App, id: PlaceId) -> Option<String> {
    let (Some(dir), Some(s)) = (app.recovery_dir.as_deref(), app.places.ssh(id)) else {
        return None;
    };
    if !known_server(s) {
        return None;
    }
    let Some(Holder::Unknown(other)) = holder(app, id, &s.install_id) else {
        return None;
    };
    (!copies_with_prefix(dir, &s.recovery_prefix()).is_empty()).then_some(other)
}

/// The files of `dir` named `<…>-<prefix>@<…>` that are regular files of this user (a link
/// is never followed).
fn copies_with_prefix(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let tail = format!("-{prefix}");
    copies(dir, &|head| head.ends_with(&tail))
}

/// Whether SSH place `id`'s recovery copies cannot be told apart from other places': its
/// server is not known ([`known_server`]) while the recovery folder holds copies of some SSH
/// place. The question and a notice then say to connect and Forget again.
fn unmatched(app: &App, id: PlaceId) -> bool {
    let (Some(dir), Some(s)) = (app.recovery_dir.as_deref(), app.places.ssh(id)) else {
        return false;
    };
    !known_server(s) && !copies(dir, &|head| head.contains("-ssh-")).is_empty()
}

/// The regular files of this user in `dir` (a link is never followed) whose name has an `@`
/// and whose part before the first `@` passes `keep`, sorted.
fn copies(dir: &Path, keep: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    // place: local-state (vr-ide's own recovery folder on this machine, never a server path)
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let me = rustix::process::getuid().as_raw();
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.split_once('@'))
                .is_some_and(|(head, _)| keep(head))
        })
        .map(|e| e.path())
        .filter(|p| {
            // place: local-state (a file of vr-ide's own recovery folder; a link is not followed)
            std::fs::symlink_metadata(p).is_ok_and(|m| {
                use std::os::unix::fs::MetadataExt;
                // place: local-state (the metadata just read)
                m.file_type().is_file() && m.uid() == me
            })
        })
        .collect();
    out.sort();
    out
}

/// Deletes the copies the question listed (`files`) of forgotten place `id`, whose server
/// (helper install id, recovery prefix) was `server`, checked again now, after the question:
/// while another open place may use that server's copies ([`holder`]) none goes and that
/// place is returned; else only listed names that are still this user's regular copies with
/// that prefix in the recovery folder go. Returns how many went and the names of those that
/// could not (one already gone, or no longer such a copy, counts as neither).
fn delete_recovery(
    app: &App,
    id: PlaceId,
    server: Option<&([u8; 16], String)>,
    files: &[PathBuf],
) -> (usize, Vec<String>, Option<String>) {
    let (Some(dir), Some((install, prefix))) = (app.recovery_dir.as_deref(), server) else {
        return (0, Vec::new(), None);
    };
    if files.is_empty() {
        return (0, Vec::new(), None);
    }
    if let Some(h) = holder(app, id, install) {
        return (0, Vec::new(), Some(h.name()));
    }
    let now = copies_with_prefix(dir, prefix);
    let mut deleted = 0;
    let mut failed = Vec::new();
    for f in files {
        let name = sanitize(&f.file_name().unwrap_or_default().to_string_lossy());
        if f.parent() != Some(dir) {
            failed.push(name);
            continue;
        }
        if !now.contains(f) {
            continue;
        }
        // place: local-state (a listed copy in vr-ide's own recovery folder, checked above)
        match std::fs::remove_file(f) {
            Ok(()) => deleted += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => failed.push(name),
        }
    }
    (deleted, failed, None)
}

/// The helper removals that ended since the last tick, each told once (from `remote::tick`).
pub fn tick(app: &mut App) {
    if app.remote_ui.removals.is_empty() {
        return;
    }
    let mut ended = Vec::new();
    app.remote_ui.removals.retain(|r| match r.rx.try_recv() {
        Ok(outcome) => {
            ended.push((r.target.clone(), r.dir.clone(), outcome));
            false
        }
        Err(mpsc::TryRecvError::Empty) => true,
        Err(mpsc::TryRecvError::Disconnected) => {
            ended.push((r.target.clone(), r.dir.clone(), None));
            false
        }
    });
    for (target, dir, outcome) in ended {
        match outcome {
            Some(Uninstalled::Removed) => {
                let text = app.tf("rforget.helper_removed", &[("target", &target)]);
                app.info(text);
            }
            Some(Uninstalled::InUse) => {
                let text = app.tf(
                    "rforget.helper_in_use",
                    &[("target", &target), ("dir", &dir)],
                );
                app.info(text);
            }
            None => {
                let text = app.tf(
                    "rforget.helper_failed",
                    &[("target", &target), ("dir", &dir)],
                );
                app.warn(text);
            }
        }
        app.dirty = true;
    }
}

// ---- `/remote forget`: a saved target without a section (FT-FORGET) ----------------------------

/// A target `/remote forget` lists: the validated target as first seen, and how many entries
/// of each recent list reach it (the same matches the forget takes out).
#[derive(Debug, Clone)]
pub(crate) struct Saved {
    pub(crate) target: Target,
    /// `remote-recent` entries of the target ([`crate::ssh::Target::same_place`]).
    pub(crate) workspaces: usize,
    /// `ssh-recent` lines that run ssh to it ([`crate::ssh::recent::reaches`]).
    pub(crate) lines: usize,
    /// An open SSH place of the window with that target: the full Forget question goes there.
    pub(crate) place: Option<PlaceId>,
}

/// The open SSH place of the window whose target is `t` (however either was written).
fn open_place(app: &App, t: &Target) -> Option<PlaceId> {
    (app.places.all().iter())
        .find(|s| Target::parse(&s.target).is_some_and(|o| o.same_place(t)))
        .map(|s| s.id())
}

/// Every target vr-ide has saved for this window, each once: the targets of `remote-recent`,
/// then the destinations of `ssh-recent` lines, then open SSH places not in either; most
/// recent first within each list.
pub(crate) fn saved(app: &App) -> Vec<Saved> {
    let remote = (app.remote_ui.recent.iter()).filter_map(|e| Target::parse(&e.host));
    let lines = crate::commands::ssh::recent_lines(app)
        .iter()
        .filter_map(|e| crate::ssh::args::Line::parse(&e.text, None).ok())
        .filter_map(|l| l.destination());
    let places = (app.places.all().iter()).filter_map(|s| Target::parse(&s.target));
    let mut out: Vec<Saved> = Vec::new();
    for t in remote.chain(lines).chain(places) {
        if out.iter().any(|s| s.target.same_place(&t)) {
            continue;
        }
        let workspaces = (app.remote_ui.recent.iter())
            .filter(|e| Target::parse(&e.host).is_some_and(|h| h.same_place(&t)))
            .count();
        let lines = crate::commands::ssh::recent_lines(app)
            .iter()
            .filter(|e| crate::ssh::recent::reaches(e, &t))
            .count();
        let place = open_place(app, &t);
        out.push(Saved {
            target: t,
            workspaces,
            lines,
            place,
        });
    }
    out
}

/// The list rows of `/remote forget <typed>` as (value, label): the saved targets whose text
/// holds what is typed (any case), a typed form of a saved target first; each label says
/// where it is saved and whether a place of it is open. Typed text that names no saved target
/// comes first as an info row (empty value: Enter runs what was typed, which says nothing is
/// saved for it or that it is not a valid target), so Enter never asks about a target that
/// merely holds the typed text; those stay below, reached with Down.
pub(crate) fn rows(app: &App, typed: &str) -> Vec<(String, String)> {
    let typed = typed.trim();
    let needle = typed.to_lowercase();
    let exact = Target::parse(typed);
    let mut list = saved(app);
    list.retain(|s| {
        exact.as_ref().is_some_and(|t| t.same_place(&s.target))
            || s.target.as_str().to_lowercase().contains(&needle)
    });
    list.sort_by_key(|s| !exact.as_ref().is_some_and(|t| t.same_place(&s.target)));
    let named = (exact.as_ref()).is_some_and(|t| list.iter().any(|s| t.same_place(&s.target)));
    let typed_row = (!typed.is_empty() && !named).then(|| {
        let (shown, why) = match &exact {
            Some(t) => (t.as_str().to_string(), app.t("rforget.row_nothing")),
            None => (sanitize(typed), app.t("ssh.err_not_valid")),
        };
        (String::new(), format!("{shown}  {why}"))
    });
    let saved_rows = list.iter().map(|s| {
        let mut notes = Vec::new();
        if s.workspaces > 0 {
            notes.push(app.tf("rforget.row_remote", &[("n", &s.workspaces)]));
        }
        if s.lines > 0 {
            notes.push(app.tf("rforget.row_ssh", &[("n", &s.lines)]));
        }
        if s.place.is_some() {
            notes.push(app.t("rforget.row_open").to_string());
        }
        let value = s.target.as_str().to_string();
        (value.clone(), format!("{value}  {}", notes.join(" · ")))
    });
    typed_row.into_iter().chain(saved_rows).collect()
}

/// `/remote forget <target>`: the target goes through the one target validator first; an
/// open place of it gets the full Forget question ([`ask`]); otherwise its recent entries get
/// the question of [`ask_saved`]. `Err`: the message under the input (not a valid target,
/// nothing saved).
pub(crate) fn slash(app: &mut App, arg: &str) -> Result<(), String> {
    let arg = arg.trim();
    if arg.is_empty() {
        return Err(app.t("rforget.none_saved").to_string());
    }
    let Some(t) = Target::parse(arg) else {
        return Err(app.t("ssh.err_not_valid").to_string());
    };
    if let Some(id) = open_place(app, &t) {
        ask(app, id);
        return Ok(());
    }
    if !ask_saved(app, &t) {
        return Err(app.tf("rforget.nothing_saved", &[("target", &t.as_str())]));
    }
    Ok(())
}

/// The question before forgetting saved target `t` (no place of it open): the recent entries
/// that go, named one by one up to [`LISTED`] per list, that nothing else changes and that
/// `~/.ssh` is not touched. Forget / Cancel, Cancel selected. `false`: nothing is saved for
/// it (no question).
fn ask_saved(app: &mut App, t: &Target) -> bool {
    let workspaces: Vec<String> = (app.remote_ui.recent.iter())
        .filter(|e| Target::parse(&e.host).is_some_and(|h| h.same_place(t)))
        .map(|e| {
            let folders: Vec<String> = (e.folders.iter())
                .map(|f| sanitize(&f.to_string_lossy()))
                .collect();
            format!("{} {}", e.host, folders.join(", "))
        })
        .collect();
    let lines: Vec<String> = crate::commands::ssh::recent_lines(app)
        .iter()
        .filter(|e| crate::ssh::recent::reaches(e, t))
        .map(|e| sanitize(&e.text))
        .collect();
    if workspaces.is_empty() && lines.is_empty() {
        return false;
    }
    let target = t.as_str().to_string();
    let mut parts = vec![app.tf("rforget.ask_saved", &[("target", &target)])];
    if !workspaces.is_empty() {
        let rows = listed_rows(app, &workspaces);
        parts.push(app.tf("rforget.ask_saved_remote", &[("rows", &rows)]));
    }
    if !lines.is_empty() {
        let rows = listed_rows(app, &lines);
        parts.push(app.tf("rforget.ask_saved_ssh", &[("rows", &rows)]));
    }
    parts.push(app.t("rforget.ask_saved_rest").to_string());
    parts.push(app.t("rforget.ask_ssh").to_string());
    let title = app.tf("rforget.title", &[("target", &target)]);
    let buttons = [app.t("rforget.forget"), app.t("dialog.cancel")];
    let mut dialog = ConfirmDialog::new(title, parts.join(" "), &buttons);
    dialog.selected = buttons.len() - 1;
    app.open_dialog(
        DialogWidget::Confirm(dialog),
        DialogAction::RemoteForgetSaved { target },
    );
    true
}

/// `rows` joined for a question, past [`LISTED`] the rest counted.
fn listed_rows(app: &App, rows: &[String]) -> String {
    let mut shown: Vec<String> = rows.iter().take(LISTED).cloned().collect();
    if rows.len() > LISTED {
        let rest = rows.len() - LISTED;
        shown.push(app.tf("rforget.more", &[("n", &rest)]));
    }
    shown.join("; ")
}

/// Forget confirmed for saved target `target`: every entry of it leaves both recent lists, in
/// memory and in their files (each file rewritten atomically, only when it held one), and one
/// notice says so, or that a file could not be rewritten. A place of it opened while the
/// question was up gets the full Forget question instead, so its section is never left behind.
pub fn answer_saved(app: &mut App, target: &str) {
    let Some(t) = Target::parse(target) else {
        return;
    };
    if let Some(id) = open_place(app, &t) {
        ask(app, id);
        return;
    }
    let remote = app.remote_ui.forget_recent(&t);
    let plain = crate::commands::ssh::forget_target(app, &t);
    if remote && plain {
        let text = app.tf("rforget.saved_done", &[("target", &target)]);
        app.info(text);
    } else {
        let text = app.tf("rforget.recent_failed", &[("target", &target)]);
        app.warn(text);
    }
}
