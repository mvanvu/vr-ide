//! The clean-up of a forgotten SSH target (D126, spec P4 item 10, AC-S7): [`cleanup`] removes
//! what vr-ide keeps of an SSH place in this window: the place and its section (a live place is
//! disconnected first, its helper and terminals ending as on a close), its recovery copies and
//! the helper vr-ide installed on the server (over the place's own link, after the helper ended
//! and before the link closes).
//!
//! Every step is decided here by code. Never touched: `~/.ssh` (keys, known_hosts, config:
//! USER-4) and a user's own ControlPath master (only vr-ide's own master gets `-O exit`, as on
//! any close). vr-ide keeps no passwords. Another place, LOCAL and other windows are
//! untouched; a place on the same server (the same helper install id) keeps that server's
//! helper and recovery copies, and so does a place whose server is not known yet (it may be the
//! same one). Who may still use the copies is decided again at the moment they are deleted.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use vr_remote::remote::LinkState;
use vr_remote::ssh::install::Uninstalled;
use vr_remote::ssh::scripts::InstallDir;

use crate::app::App;
use crate::places::PlaceId;
use crate::ssh_conn::attempt::IdLock;
use crate::ssh_conn::model::ConnId;
use crate::ui::safe_text::sanitize;

use super::lifecycle;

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

/// Cleans up after a forgotten target, for SSH place `id`: (1) the place closes as on any close,
/// with the helper removed over its link when it is up ([`helper_plan`]); (2) of its recovery
/// copies ([`recovery_files`]), those that are still copies of the place's server when they are
/// deleted go, unless another open place may use them by then ([`delete_recovery`]). Notices
/// say what was done. `false`: the place was not in the window (nothing happens).
pub fn cleanup(app: &mut App, id: PlaceId) -> bool {
    if app.places.ssh(id).is_none() {
        return false;
    }
    let files = recovery_files(app, id);
    let target = crate::remote::host(app, id);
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
        return false;
    }
    app.remote_ui.removals.extend(removal);
    match helper {
        Helper::Remove(_) => {}
        Helper::Stays => {
            let text = app.tf("ssh_conn.rm_helper_stays_notice", &[("name", &target)]);
            app.info(text);
        }
        Helper::Shared(other) => {
            let text = app.tf(
                "ssh_conn.rm_helper_shared",
                &[("name", &target), ("other", &other)],
            );
            app.info(text);
        }
    }
    let (deleted, failed, kept_for) = delete_recovery(app, id, server.as_ref(), &files);
    if let Some(other) = kept_for.or(other_unmatched) {
        let text = app.tf(
            "ssh_conn.rm_recovery_kept",
            &[("name", &target), ("other", &other)],
        );
        app.info(text);
    }
    if deleted > 0 {
        let a: [(&str, &dyn std::fmt::Display); 2] = [("name", &target), ("n", &deleted)];
        let text = crate::i18n::pick(
            deleted,
            app.tf("ssh_conn.rm_recovery_done_one", &a),
            app.tf("ssh_conn.rm_recovery_done_many", &a),
        );
        app.info(text);
    }
    if !failed.is_empty() {
        let text = app.tf(
            "ssh_conn.rm_recovery_failed",
            &[("name", &target), ("files", &failed.join(", "))],
        );
        app.warn(text);
    }
    if copies_unmatched {
        let text = app.tf("ssh_conn.rm_recovery_unmatched", &[("name", &target)]);
        app.warn(text);
    }
    true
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
        return Helper::Shared(crate::remote::host(app, o));
    }
    // A saved connection's place: its link and the install folder of its own connect are the
    // registry's (SEC-R1); another place: the link it holds and its connect's folder.
    let owned = s
        .conn
        .and_then(|c| crate::ssh_conn::lifecycle::install_dir(app, c, id));
    let connected = s.live().is_some_and(|l| {
        (l.link.is_some() || owned.is_some()) && l.remote.state() == LinkState::Connected
    });
    let dir = match s.conn {
        Some(_) => owned,
        None => (app.remote_ui.helper_dirs.iter())
            .find(|(p, _)| *p == id)
            .map(|(_, d)| d.clone()),
    };
    match (connected, dir) {
        (true, Some(dir)) => Helper::Remove(dir),
        _ => Helper::Stays,
    }
}

/// Whether place `s`'s server host name and helper install id (its recovery prefix) are known:
/// it connected in this run. A place without a connection yet has neither.
fn known_server(s: &crate::places::SshWorkspace) -> bool {
    !(s.host.is_empty() && s.install_id == [0; 16])
}

/// An open place other than `id` on the server with helper install id `install`.
pub(crate) fn shared_with(app: &App, id: PlaceId, install: &[u8; 16]) -> Option<PlaceId> {
    (app.places.all().iter())
        .find(|o| o.id() != id && known_server(o) && o.install_id == *install)
        .map(|o| o.id())
}

/// The open place other than `id` that may use the recovery copies of the server with helper
/// install id `install` (see [`Holder`]); a place on that server is named first. Works after
/// place `id` left the window, so it is asked again right before copies are deleted.
fn holder(app: &App, id: PlaceId, install: &[u8; 16]) -> Option<Holder> {
    if let Some(o) = shared_with(app, id, install) {
        return Some(Holder::Shared(crate::remote::host(app, o)));
    }
    (app.places.all().iter())
        .find(|o| o.id() != id && !known_server(o))
        .map(|o| Holder::Unknown(crate::remote::host(app, o.id())))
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
/// recovery copies: they cannot be told apart from that place's, so they are kept, and a
/// notice names that place.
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
/// place. A notice then says to connect and Forget again.
fn unmatched(app: &App, id: PlaceId) -> bool {
    app.places.ssh(id).is_some_and(|s| !known_server(s)) && holds_ssh_copies(app)
}

/// Whether the recovery folder holds recovery copies of some SSH place. A saved connection
/// that is not up has no server to match them by, so they are kept and said so.
pub(crate) fn holds_ssh_copies(app: &App) -> bool {
    (app.recovery_dir.as_deref())
        .is_some_and(|dir| !copies(dir, &|head| head.contains("-ssh-")).is_empty())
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

/// Deletes the copies `files` of forgotten place `id`, whose server (helper install id,
/// recovery prefix) was `server`, checked again now, after the place closed: while another
/// open place may use that server's copies ([`holder`]) none goes and that place is returned;
/// else only listed names that are still this user's regular copies with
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
    let (deleted, failed) = delete_listed(dir, prefix, files);
    (deleted, failed, None)
}

/// Deletes those of `files` that are still this user's regular copies named with `prefix` in
/// `dir`. Returns how many went and the names of those that could not (one already gone, or no
/// longer such a copy, counts as neither).
fn delete_listed(dir: &Path, prefix: &str, files: &[PathBuf]) -> (usize, Vec<String>) {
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
    (deleted, failed)
}

/// The recovery copies of a saved connection that is not up, found by the recovery prefix saved
/// with it (the server it last connected to; D-SSH2-51).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SavedCopies {
    /// No copy of it is in the recovery folder.
    None,
    /// These copies are its own: Remove deletes them.
    Delete(Vec<PathBuf>),
    /// SSH copies are there that cannot be told apart from another's (no prefix saved, another
    /// saved entry with the same prefix, an open place whose server is not known yet), or the
    /// entry is up in another vr-ide window (that window holds its connection lock): kept.
    Kept,
    /// An open place on the same server (named) may use them: kept.
    Shared(String),
}

/// What Remove does with the recovery copies of a saved connection that is not up, whose saved
/// recovery prefix is `prefix`; `others` are the prefixes saved with the other entries. A
/// prefix of another shape is never matched ([`crate::ssh_conn::store::prefix_ok`]); without a
/// prefix, the folder's SSH copies are kept.
pub(crate) fn saved_copies(
    app: &App,
    id: ConnId,
    prefix: Option<&str>,
    others: &[String],
) -> SavedCopies {
    let Some(dir) = app.recovery_dir.as_deref() else {
        return SavedCopies::None;
    };
    let Some(prefix) = prefix.filter(|p| crate::ssh_conn::store::prefix_ok(p)) else {
        return if holds_ssh_copies(app) {
            SavedCopies::Kept
        } else {
            SavedCopies::None
        };
    };
    let files = copies_with_prefix(dir, prefix);
    if files.is_empty() {
        return SavedCopies::None;
    }
    if let Some(holder) = saved_holder(app, prefix, others) {
        return holder;
    }
    match entry_lock(app, &id) {
        Some(_free) => SavedCopies::Delete(files),
        None => SavedCopies::Kept,
    }
}

/// The connection lock of saved entry `id`, held while its copies are looked at or deleted.
/// `None` when another vr-ide window holds it (the entry is up or connecting there, so its place
/// may use the copies; an attempt or test of it in this window counts too) or when it cannot be
/// taken (no state folder, a lock error): the copies are then kept.
fn entry_lock(app: &App, id: &ConnId) -> Option<IdLock> {
    let state = app.state_dir.as_deref()?;
    crate::ssh_conn::attempt::lock_id(state, id).ok().flatten()
}

/// Who else may use the copies named with `prefix`: an open place on that server, or (kept
/// unnamed) another saved entry with that prefix or an open place whose server is not known.
fn saved_holder(app: &App, prefix: &str, others: &[String]) -> Option<SavedCopies> {
    let places = app.places.all();
    if let Some(o) = (places.iter()).find(|o| known_server(o) && o.recovery_prefix() == prefix) {
        return Some(SavedCopies::Shared(crate::remote::host(app, o.id())));
    }
    let unknown = places.iter().any(|o| !known_server(o));
    (unknown || others.iter().any(|p| p == prefix)).then_some(SavedCopies::Kept)
}

/// The names S7 shows for recovery copies: the file part after the place prefix (`a.txt` of
/// `<stamp>-<prefix>@a.txt`, without a `<root>+` part), sanitized.
pub(crate) fn copy_names(files: &[PathBuf]) -> Vec<String> {
    (files.iter())
        .map(|f| {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            let rest = name.split_once('@').map_or(&*name, |(_, r)| r);
            sanitize(rest.split_once('+').map_or(rest, |(_, r)| r))
        })
        .collect()
}

/// Deletes the copies `files` S7 listed for removed entry `name`, whose saved recovery prefix
/// was `prefix`, after the entry left the store (SEC-S2-10 order), checked again now: while
/// another may use them ([`saved_holder`]; `others`: the prefixes still saved; another window
/// holding the lock of `id`, [`entry_lock`]) none goes; else only listed names still this user's
/// regular copies with that prefix go, the lock held meanwhile. Notices say what was done.
pub(crate) fn delete_saved_copies(
    app: &mut App,
    id: ConnId,
    name: &str,
    prefix: &str,
    files: &[PathBuf],
    others: &[String],
) {
    let (Some(dir), true) = (app.recovery_dir.clone(), !files.is_empty()) else {
        return;
    };
    if !crate::ssh_conn::store::prefix_ok(prefix) {
        return;
    }
    let name = sanitize(name);
    match saved_holder(app, prefix, others) {
        Some(SavedCopies::Shared(other)) => {
            let text = app.tf(
                "ssh_conn.rm_recovery_kept",
                &[("name", &name), ("other", &other)],
            );
            return app.info(text);
        }
        Some(_) => {
            let text = app.tf("ssh_conn.rm_unmatched", &[("name", &name)]);
            return app.info(text);
        }
        None => {}
    }
    let Some(_held) = entry_lock(app, &id) else {
        let text = app.tf("ssh_conn.rm_unmatched", &[("name", &name)]);
        return app.info(text);
    };
    let (deleted, failed) = delete_listed(&dir, prefix, files);
    if deleted > 0 {
        let a: [(&str, &dyn std::fmt::Display); 2] = [("name", &name), ("n", &deleted)];
        let text = crate::i18n::pick(
            deleted,
            app.tf("ssh_conn.rm_recovery_done_one", &a),
            app.tf("ssh_conn.rm_recovery_done_many", &a),
        );
        app.info(text);
    }
    if !failed.is_empty() {
        let text = app.tf(
            "ssh_conn.rm_recovery_failed",
            &[("name", &name), ("files", &failed.join(", "))],
        );
        app.warn(text);
    }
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
                let text = app.tf("ssh_conn.rm_helper_removed", &[("name", &target)]);
                app.info(text);
            }
            Some(Uninstalled::InUse) => {
                let text = app.tf(
                    "ssh_conn.rm_helper_in_use",
                    &[("name", &target), ("dir", &dir)],
                );
                app.info(text);
            }
            None => {
                let text = app.tf(
                    "ssh_conn.rm_helper_failed",
                    &[("name", &target), ("dir", &dir)],
                );
                app.warn(text);
            }
        }
        app.dirty = true;
    }
}
