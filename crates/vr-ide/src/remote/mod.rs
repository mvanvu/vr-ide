//! The SSH places of a window (02_plan-remote.md): the window's remote state, a started
//! helper becoming a place, and a place's life after a drop and at its end. The place itself
//! (`App::place`) and the command guard live in [`crate::place`] and [`crate::place_table`].
//!
//! [`start_handover`] takes a started helper ([`connect::Connected`]) and [`tick`], from
//! `App::tick`, turns it into an SSH place once its folders are open; [`lifecycle`] follows
//! the place's link and [`end_place_then`] / [`shutdown`] end its connection.

pub mod connect;
pub mod forget;
pub mod lifecycle;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::app::App;
use crate::ssh_conn::registry::LiveConn;
use connect::{Backend, Connected, Link, SshBackend};
use vr_remote::fs::RemoteFs;
use vr_remote::remote::Remote;
use vr_remote::ssh::scripts::InstallDir;

use crate::commands::terminal;

/// What the remote side of the UI keeps besides the places, on `App::remote_ui`.
pub struct RemoteUi {
    /// Runs ssh; tests put a fake here.
    pub backend: Arc<dyn Backend>,
    /// A started helper on its way into the window (its folders opening).
    pub handover: Option<Handover>,
    /// A quit or a place close whose Save all still waits for server saves (R29).
    pub leaving: Option<lifecycle::Leave>,
    /// The input count of the window and when it last changed, for the question after a drop
    /// ([`lifecycle::tick`]).
    pub(crate) input_seen: (u64, Option<Instant>),
    /// The ends of closed places still running on their workers ([`end_place_then`]): the
    /// window's close waits for them, so no `ssh -O exit` is cut off by the exit.
    closing: Vec<Receiver<()>>,
    /// Set when the window closes: the ends still running stop waiting for their supervisors and
    /// helpers past [`CLOSE_WAIT`] ([`end_later`]).
    window_closing: Arc<AtomicBool>,
    /// The install folder each SSH place's helper was started from (its connect's
    /// `remote.install_dir`): what the clean-up of a removed connection removes on the server
    /// ([`forget::cleanup`]).
    pub(crate) helper_dirs: Vec<(crate::places::PlaceId, InstallDir)>,
    /// Helper removals of forgotten targets still running on their workers ([`forget::tick`]).
    pub(crate) removals: Vec<forget::Removal>,
}

impl Default for RemoteUi {
    fn default() -> Self {
        RemoteUi {
            backend: Arc::new(SshBackend),
            handover: None,
            leaving: None,
            input_seen: (0, None),
            closing: Vec::new(),
            window_closing: Arc::new(AtomicBool::new(false)),
            helper_dirs: Vec::new(),
            removals: Vec::new(),
        }
    }
}

impl std::fmt::Debug for RemoteUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteUi")
            .field("handover", &self.handover.as_ref().map(|h| &h.target))
            .finish_non_exhaustive()
    }
}

/// One pass of the remote side, from `App::tick`: the ends of closed places, link events, helper
/// removals and a started helper's folders opening ([`poll_handover`]).
pub fn tick(app: &mut App, now: Instant) {
    // Ended closes are let go, so the list holds only the ones still running.
    app.remote_ui
        .closing
        .retain(|rx| matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    lifecycle::tick(app, now);
    forget::tick(app);
    poll_handover(app);
}

/// Whether the remote side waits for something the loop should look at soon (a started
/// helper's folders opening, a server file call whose answer no dialog holds back, or a question
/// about a drop still to be asked); the event loop then polls at the terminal rate.
pub fn busy(app: &App) -> bool {
    app.remote_ui.handover.is_some()
        || (crate::place_jobs::pending(app) > 0 && !crate::place_jobs::held(app))
        || lifecycle::question_due(app)
}

/// The connection of SSH place `place`, while it has one.
pub(crate) fn remote_of(app: &App, place: crate::places::PlaceId) -> Option<&Remote> {
    app.places.ssh(place)?.live().map(|l| &l.remote)
}

/// The server of `place` as notices name it: its validated ssh target, else the host the
/// server reported (sanitized: never raw server text, SEC-R10/SEC-R21/SEC-S8).
pub(crate) fn host(app: &App, place: crate::places::PlaceId) -> String {
    let target = app
        .places
        .ssh(place)
        .map(|s| s.target.as_str())
        .filter(|t| *t != crate::places::NO_TARGET);
    match (target, remote_of(app, place)) {
        (Some(t), _) => crate::ui::safe_text::sanitize(t),
        (None, Some(r)) => crate::ui::safe_text::sanitize(&r.info().host),
        (None, None) => "?".to_string(),
    }
}

// ---- the window's side of the connect (R28d) ------------------------------------------------

/// A started helper on its way into the window.
pub struct Handover {
    /// The validated target (the place).
    pub target: String,
    link: Link,
    remote: Remote,
    /// The server's file system the window will use; the folders are opened in it.
    fs: RemoteFs,
    /// The connect's options, for the reconnect supervisor of the window.
    reconnect: vr_remote::ssh::install::ConnectOptions,
    pub phase: Phase,
}

/// Where a [`Handover`] is.
pub enum Phase {
    /// The folders are being opened on the helper (off the UI thread); once open they become
    /// a new SSH place of the window (`add_place`).
    Opening(Receiver<Result<Opened, String>>),
}

/// What the helper made of a connect's folders: those it opened (their real paths), and those
/// the server does not have (never created), each with its error text.
pub struct Opened {
    folders: Vec<PathBuf>,
    missing: Vec<(PathBuf, String)>,
}
/// The SSH place already on `target`: a started helper for that target fills it again instead
/// of adding a second place (one place per target, SEC-S7); one whose dropped link came back
/// meanwhile (a shared user ControlPath answers the old supervisor too) is filled all the same,
/// so the window never holds two live places on one target ([`add_place`] retires the old
/// link).
fn place_of_target(app: &App, target: &str) -> Option<crate::places::PlaceId> {
    app.places
        .all()
        .iter()
        .find(|s| s.target == target)
        .map(|s| s.id())
}

/// The place-from-Connected step: the started helper `c` becomes an SSH place of the window.
/// Its folders are opened on it off the UI thread (a slow link must not freeze the window);
/// [`tick`] adds the place once they are open ([`poll_handover`]).
pub fn start_handover(app: &mut App, c: Connected) {
    let Connected {
        target,
        link,
        remote,
        folders,
        reconnect,
        ..
    } = c;
    let fs = RemoteFs::new(remote.clone());
    let (tx, rx) = mpsc::channel();
    let opener = fs.clone();
    std::thread::spawn(move || {
        let _ = tx.send(open_each(&opener, &folders));
    });
    app.remote_ui.handover = Some(Handover {
        target,
        link,
        remote,
        fs,
        reconnect,
        phase: Phase::Opening(rx),
    });
    app.dirty = true;
}

/// Opens each folder on the helper (a worker's call): a folder the server does not have (not
/// found, or not a folder) is set aside as missing and never created; any other error ends
/// the opening with its text (made safe to show).
fn open_each(fs: &RemoteFs, folders: &[PathBuf]) -> Result<Opened, String> {
    use vr_proto::msg::RpcError;
    use vr_remote::error::RemoteError;
    let mut out = Opened {
        folders: Vec::new(),
        missing: Vec::new(),
    };
    for f in folders {
        match fs.open_root(f) {
            Ok(real) => out.folders.push(real),
            Err(e) => {
                let text = format!(
                    "{}: {}",
                    crate::ui::safe_text::sanitize(&f.to_string_lossy()),
                    crate::ui::safe_text::sanitize(&e.to_string())
                );
                if !matches!(e, RemoteError::Rpc(RpcError::NotFound | RpcError::NotDir)) {
                    return Err(text);
                }
                out.missing.push((f.clone(), text));
            }
        }
    }
    Ok(out)
}

/// The opened folders become the SSH place (`add_place`). A connect that fills a place
/// without a connection again keeps going with the folders the server has, the others shown
/// missing (none at all: the place's tab starts in the server home); a new place needs every
/// folder, else the connect ends with the first missing one named.
fn poll_handover(app: &mut App) {
    let lang = app.lang();
    let Some(h) = app.remote_ui.handover.as_mut() else {
        return;
    };
    match &h.phase {
        Phase::Opening(rx) => {
            let opened = match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(crate::i18n::t(lang, "rconnect.err_worker").to_string())
                }
            };
            let target = h.target.clone();
            let refill = place_of_target(app, &target);
            let opened = opened.and_then(|o| match (refill, o.missing.first()) {
                (None, Some((_, e))) => Err(e.clone()),
                _ => Ok(o),
            });
            match opened {
                Ok(o) => {
                    let folders = distinct_folders(o.folders);
                    let missing = o.missing.into_iter().map(|(p, _)| p).collect();
                    match (refill, folders) {
                        (Some(id), folders) => {
                            add_place(app, Some(id), folders.unwrap_or_default(), missing)
                        }
                        (None, Some(folders)) => add_place(app, None, folders, missing),
                        // A new place needs a folder: the connect ends and says so.
                        (None, None) => {
                            let e = app.t("rconnect.err_no_folder").to_string();
                            open_failed(app, &target, &e);
                        }
                    }
                }
                Err(e) => open_failed(app, &target, &e),
            }
        }
    }
}

/// The connect's folders did not become a place: the handover ends (its master closes) and
/// one error notice names the target and why.
fn open_failed(app: &mut App, target: &str, error: &str) {
    let text = app.tf(
        "rconnect.open_failed",
        &[("target", &target), ("error", &error)],
    );
    end_handover(app);
    app.error(text);
}

/// The opened folders without the file system (they are server paths, compared as stored like
/// `Workspace::add_checked`): a folder that repeats, sits in or holds an earlier one is left
/// out by the workspace's own nesting rule (`workspace::check_against`). `None` without a
/// folder. Never a `Workspace`: that would be LOCAL's, and its folders would come out as
/// paths of this disk.
fn distinct_folders(paths: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
    let mut kept: Vec<PathBuf> = Vec::new();
    for p in paths {
        let earlier = kept.iter().map(|k| (k.clone(), ""));
        if crate::workspace::check_against(&p, earlier).is_ok() {
            kept.push(p);
        }
    }
    (!kept.is_empty()).then_some(kept)
}

/// Ends a handover that did not reach the window: the master closes (on a worker).
fn end_handover(app: &mut App) {
    let Some(h) = app.remote_ui.handover.take() else {
        return;
    };
    let backend = Arc::clone(&app.remote_ui.backend);
    let link = h.link;
    std::thread::spawn(move || backend.close(&link));
    app.dirty = true;
}

/// The connect's folders are open on the helper (plan ssh-ws §2 Connect): the window stays
/// local and gains an SSH place for the target ([`App::add_ssh`]) with these folders, the
/// link and its reconnect supervisor, and a server tab of the place. No question is asked: the
/// local workspace and its tabs are untouched. `refill`: the place already on this target takes it
/// instead ([`App::refill_ssh`]), with `missing` as its folders the server does not have; a
/// link it still holds (dropped, or up again meanwhile) is ended first.
fn add_place(
    app: &mut App,
    refill: Option<crate::places::PlaceId>,
    folders: Vec<PathBuf>,
    missing: Vec<PathBuf>,
) {
    let Some(h) = app.remote_ui.handover.take() else {
        return;
    };
    if let Some(id) = refill {
        retire_link(app, id, None);
    }
    let helper_dir = h.reconnect.install_dir.clone();
    let connector = app.remote_ui.backend.connector(&h.link, h.reconnect);
    let life = lifecycle::life_of(&h.remote, h.fs.clone(), connector);
    let new = crate::places::NewSsh {
        target: h.target.clone(),
        remote: h.remote,
        server: h.fs,
        link: Some(h.link.clone()),
        life: Some(life),
        folders: folders.clone(),
        panel_tab: true,
    };
    let added = match refill {
        Some(id) => app.refill_ssh(id, new, missing),
        None => app.add_ssh(new),
    };
    let refused = match added {
        Ok(id) => {
            app.remote_ui.helper_dirs.retain(|(p, _)| *p != id);
            app.remote_ui.helper_dirs.push((id, helper_dir));
            crate::commands::explorer::reveal_section(app, id);
            return;
        }
        Err(refused) => *refused,
    };
    // Never reached with a server file system; ends the whole connection like a refused
    // place: on a worker the supervisor stops, the helper ends and the master closes.
    let backend = Arc::clone(&app.remote_ui.backend);
    let link = h.link;
    let sup = refused.life.and_then(|mut l| l.take_supervisor());
    let remote = refused.remote;
    std::thread::spawn(move || {
        if let Some(sup) = sup {
            sup.stop();
        }
        remote.shutdown(true);
        backend.close(&link);
    });
    let error = app.t("rconnect.err_place").to_string();
    let text = app.tf(
        "rconnect.open_failed",
        &[("target", &h.target), ("error", &error)],
    );
    app.error(text);
}

/// How long the window's close waits for each `ssh -O exit` (it stays on this machine; a hung
/// one must not hold the exit).
pub const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// Runs `f` on a thread and waits for it at most [`CLOSE_WAIT`] (a hung ssh or helper must
/// not hold the window).
fn bounded(f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(CLOSE_WAIT);
}

/// How long a closed place's end waits for its helper to end every process of the place
/// (`Shutdown`): the call's own deadline, which covers the helper's whole kill ladder (SIGKILL
/// 5 s after the hang-up, SEC-R20), so the link closes and a forgotten helper is removed only
/// once the helper ended (SEC-S4).
const HELPER_END_WAIT: Duration = vr_remote::session::SHUTDOWN_DEADLINE;

/// How often the wait for a helper's end looks whether the window closes.
const WINDOW_CHECK: Duration = Duration::from_millis(50);

/// The longest a closed place's end runs on its worker ([`end_later`]): its supervisor's stop,
/// its helper's end, its watches and its link's close.
#[cfg(test)]
const END_WAIT: Duration = HELPER_END_WAIT.saturating_add(CLOSE_WAIT.saturating_mul(3));

/// Runs `f` on a thread and waits for it at most `open` while the window stays open (`None`:
/// until it ended); once `window_closing` is set, even while waiting, at most [`CLOSE_WAIT`] from
/// the start, like every other step of the window's close.
fn bounded_unless_closing(
    window_closing: &AtomicBool,
    open: Option<Duration>,
    f: impl FnOnce() + Send + 'static,
) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    let started = Instant::now();
    loop {
        let limit = if window_closing.load(Ordering::Acquire) {
            Some(CLOSE_WAIT)
        } else {
            open
        };
        let wait = match limit {
            Some(limit) => limit.saturating_sub(started.elapsed()).min(WINDOW_CHECK),
            None => WINDOW_CHECK,
        };
        if wait.is_zero() {
            return;
        }
        match rx.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Runs `backend.close(link)` and waits for it at most [`CLOSE_WAIT`].
fn close_now(backend: &Arc<dyn Backend>, link: Link) {
    let backend = Arc::clone(backend);
    bounded(move || backend.close(&link));
}

/// What ends with a place's connection, taken out of it on the UI thread: its supervisor, its
/// `Remote` (the helper and every process of the place), its ssh link, and its watches and git
/// (each release on a live link is a server call, so they go only once the helper is gone,
/// SEC-S4).
struct Ending {
    supervisor: Option<vr_remote::supervisor::Supervisor>,
    remote: Remote,
    link: Option<Link>,
    watch: Option<crate::git::PlaceGitWatch>,
    git: Option<crate::git::GitState>,
    /// The clean-up of a removed connection: the helper is removed over the link once it ended,
    /// before the link closes ([`forget`]).
    uninstall: Option<forget::Uninstall>,
    /// The masters, link and lock of a saved connection the place was: ended last, after the
    /// helper and its removal ([`crate::ssh_conn::registry::LiveConn::end`]).
    owned: Option<LiveConn>,
}

/// Takes the connection of a live place apart for [`end_later`].
fn ending_of(live: crate::places::Live) -> Ending {
    let mut live = live;
    Ending {
        supervisor: live.life.take().and_then(|mut l| l.take_supervisor()),
        remote: live.remote.clone(),
        link: live.link.take(),
        watch: None,
        git: None,
        uninstall: None,
        owned: None,
    }
}

/// Ends a place's connection on a worker (plan ssh-ws §2 Close), in this order: the supervisor
/// stops, the helper ends every process of the place (`remote.shutdown`), the watches and git
/// let go (the session is closed: nothing waits on the server), a forgotten target's helper is
/// removed over the link (its own deadline; its outcome goes back to [`forget::tick`]), then
/// the backend closes the link, which sends `ssh -O exit` only to a master vr-ide owns (with the
/// user's own ControlPath nothing is sent, m1); last a saved connection's own masters end, newest
/// first, then its socket folder and its lock go. A saved connection's supervisor is waited for
/// in full while the window stays open (its restart master ends before the lock goes); once the
/// window closes, and any other place's supervisor always, for at most [`CLOSE_WAIT`], so the
/// ordered end still runs within the window's close. The helper's end is bounded by
/// [`HELPER_END_WAIT`] (by [`CLOSE_WAIT`] once the window closes), each other server step by
/// [`CLOSE_WAIT`]; the window's close waits for the worker ([`shutdown`]).
fn end_later(app: &mut App, end: Ending) {
    let backend = Arc::clone(&app.remote_ui.backend);
    let window_closing = Arc::clone(&app.remote_ui.window_closing);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ending {
            supervisor,
            remote,
            link,
            watch,
            git,
            uninstall,
            owned,
        } = end;
        match supervisor {
            // A saved connection's lock and socket folder must outlive every master of it,
            // including a restart master the supervisor is still stopping: its thread is waited
            // for in full (each restart step ends on the stop, by the master's own end ladder)
            // until the window closes; then the rest of the end must not be cut off by the exit,
            // and a restart master still running goes with the process (PDEATHSIG).
            Some(sup) if owned.is_some() => {
                bounded_unless_closing(&window_closing, None, move || sup.stop());
            }
            Some(sup) => bounded(move || sup.stop()),
            None => {}
        }
        bounded_unless_closing(&window_closing, Some(HELPER_END_WAIT), move || {
            remote.shutdown(true);
        });
        bounded(move || drop((watch, git)));
        let over = link.as_ref().or(owned.as_ref().map(|o| &o.link));
        if let (Some(u), Some(link)) = (uninstall, over) {
            let _ = u.done.send(backend.uninstall(link, &u.dir).ok());
        }
        if let Some(link) = link {
            close_now(&backend, link);
        }
        if let Some(owned) = owned {
            owned.end();
        }
        let _ = tx.send(());
    });
    app.remote_ui.closing.push(rx);
}

/// SSH place `ws`, already out of the window, ends: its connection, watches and git, all on a
/// worker ([`end_later`]). With `then` (the clean-up of a removed connection,
/// [`forget::cleanup`]) the place's helper is removed over its link once the helper ended; a
/// place without a connection has no link to remove it over: `then` is dropped, which its
/// receiver reads as "not removed". `owned`: the masters, link and lock of the saved connection
/// the place was, ended last on that worker.
pub(crate) fn end_place_then(
    app: &mut App,
    ws: crate::places::SshWorkspace,
    then: Option<forget::Uninstall>,
    owned: Option<LiveConn>,
) {
    let mut ws = ws;
    let watch = ws.watch.take();
    ws.watch_rx = None;
    let git = std::mem::take(&mut ws.git);
    let state = std::mem::replace(
        &mut ws.state,
        crate::places::SshState::Disconnected { gave_up: false },
    );
    let end = match state {
        crate::places::SshState::Live(live) => ending_of(*live),
        // No connection: only what it still holds goes, off the UI thread all the same.
        crate::places::SshState::Disconnected { .. } => {
            drop_later((watch, git));
            if let Some(owned) = owned {
                end_owned_later(app, owned);
            }
            return;
        }
    };
    end_later(
        app,
        Ending {
            watch,
            git: Some(git),
            uninstall: then,
            owned,
            ..end
        },
    );
}

/// Ends a saved connection's masters and lock on a worker the window's close waits for.
pub(crate) fn end_owned_later(app: &mut App, owned: LiveConn) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        owned.end();
        let _ = tx.send(());
    });
    app.remote_ui.closing.push(rx);
}

/// Drops `held` on a thread of its own (a watch release must not hold the UI thread).
fn drop_later(held: impl Send + 'static) {
    std::thread::spawn(move || drop(held));
}

/// SSH place `id` is about to take a new connection to its target: the link it still holds
/// (dropped, needing a login, or up again) ends, with its watches (released on the
/// worker, started again on the new link) and its terminal tabs (a server PTY is never
/// reattached after a drop, D32; the new connection opens the place's tab again), so one place
/// never has two connections. `owned`: the masters, link and lock of the saved connection the place
/// was, ended last.
fn retire_link(app: &mut App, id: crate::places::PlaceId, owned: Option<LiveConn>) {
    for i in (0..app.terminal.tabs.len()).rev() {
        if app.terminal.tabs[i].place() == id {
            terminal::close_tab(app, i);
        }
    }
    let Some(ws) = app.places.ssh_mut(id) else {
        return;
    };
    let state = std::mem::replace(
        &mut ws.state,
        crate::places::SshState::Disconnected { gave_up: false },
    );
    let crate::places::SshState::Live(live) = state else {
        if let Some(owned) = owned {
            end_owned_later(app, owned);
        }
        return;
    };
    let watch = ws.watch.take();
    ws.watch_rx = None;
    ws.watch_failed = false;
    crate::commands::explorer::forget_section_watches(app, id);
    let end = ending_of(*live);
    end_later(
        app,
        Ending {
            watch,
            owned,
            ..end
        },
    );
}

/// [`retire_link`] of the place a saved connection became, before a new connect of that
/// connection takes the place again: its editor-strip terminals close too.
pub(crate) fn retire_owned(app: &mut App, id: crate::places::PlaceId, owned: LiveConn) {
    if let Some(conn) = app.places.ssh(id).and_then(|s| s.conn) {
        for t in app.terminal.editor_ids(conn) {
            terminal::close_by_id(app, t);
        }
    }
    retire_link(app, id, Some(owned));
}

/// The window closes with SSH places open (plan ssh-ws §2, SEC-R20, SEC-R24): each place's
/// supervisor stops and is waited for, its helper ends every process of the place, then its
/// watches and git let go on that same worker (each release on a live link is a server call,
/// so none runs on the UI thread or before the helper is gone). Each step is bounded by
/// [`CLOSE_WAIT`]. Returns the places' links for `ssh -O exit`.
fn end_places(app: &mut App) -> Vec<Link> {
    let mut links = Vec::new();
    for id in app.places.ids() {
        let Some(ws) = app.places.ssh_mut(id) else {
            continue;
        };
        let watch = ws.watch.take();
        ws.watch_rx = None;
        let git = std::mem::take(&mut ws.git);
        let crate::places::SshState::Live(live) = &mut ws.state else {
            bounded(move || drop((watch, git)));
            continue;
        };
        if let Some(sup) = live.life.take().and_then(|mut l| l.take_supervisor()) {
            bounded(move || sup.stop());
        }
        let remote = live.remote.clone();
        bounded(move || {
            remote.shutdown(true);
            drop((watch, git));
        });
        links.extend(live.link.take());
    }
    links
}

/// Waits for the ends of closed places still on their workers, each at most `each`.
pub(crate) fn wait_closing(app: &mut App, each: Duration) {
    for rx in std::mem::take(&mut app.remote_ui.closing) {
        let _ = rx.recv_timeout(each);
    }
}

/// The ends of the places closed so far have run (tests: their spies are read after this).
#[cfg(test)]
pub(crate) fn wait_closed(app: &mut App) {
    wait_closing(app, END_WAIT);
}

/// The window closes: the master of a handover or of an SSH place is closed before the process
/// goes (`-O exit`, which also removes the control folder, each bounded by [`CLOSE_WAIT`]).
/// Places closed earlier finish their own ends first, their helpers' ends now bounded by
/// [`CLOSE_WAIT`] like each of their other steps.
pub fn shutdown(app: &mut App) {
    app.remote_ui.leaving = None;
    app.remote_ui.window_closing.store(true, Ordering::Release);
    // The saved connections end first, each in its order (tabs, helper, masters, lock).
    crate::ssh_conn::lifecycle::disconnect_all(app);
    wait_closing(app, CLOSE_WAIT * 4);
    let backend = Arc::clone(&app.remote_ui.backend);
    // No reconnect may start while the master closes, and none may outlive the window.
    let mut links = end_places(app);
    if let Some(h) = app.remote_ui.handover.take() {
        links.push(h.link);
    }
    for link in links {
        close_now(&backend, link);
    }
}

#[cfg(test)]
mod distinct_folders_tests {
    use super::*;

    /// S13c: the opened server folders are deduplicated as stored, like `add_checked`: a
    /// repeat, a folder inside and a folder holding an earlier one are left out.
    #[test]
    fn distinct_folders_keeps_the_first_of_overlapping_server_folders() {
        let p = |s: &str| PathBuf::from(s);
        let got = distinct_folders(vec![
            p("/home/bob/proj"),
            p("/home/bob/proj/src"),
            p("/home/bob/web"),
            p("/home/bob/proj"),
            p("/home/bob"),
            p("/home/bob/projects"),
        ]);
        assert_eq!(
            got,
            Some(vec![
                p("/home/bob/proj"),
                p("/home/bob/web"),
                p("/home/bob/projects")
            ])
        );
        assert_eq!(distinct_folders(Vec::new()), None);
    }
}
