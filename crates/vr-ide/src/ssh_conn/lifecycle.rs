//! The life of a saved connection after its connect (plan ssh2 "Registry / attempt"):
//! Disconnect, Remove, the end of every connection when the window closes, and the pass that
//! shows each connection's link as its state.
//!
//! End order of a connection that is up (SEC-S2-10, SEC-S2-22): its terminals close, its place
//! leaves the window, then on a worker its supervisor stops, its helper ends every process of the
//! place, a removed connection's helper is removed over its link, its masters end newest first
//! (`-O exit`, then the process group, then the socket folder) and its lock goes last.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use vr_remote::error::ConnectError;
use vr_remote::remote::{FailReason, LinkState, LoginStop};
use vr_remote::ssh::scripts::InstallDir;

use super::askpass::GHost;
use super::connector::{Unanswered, lock};
use super::model::{
    AuthKind, Busy, ConnEvent, ConnId, ConnState, Fail, NoticeKind, Rejected, SavedConnection,
    SecretKind, StoreError, StoreKind, TermId,
};
use super::registry::{self, LiveConn};
use super::store::{SaveError, Store};
use crate::app::App;
use crate::places::PlaceId;

/// How long the window's close waits for each connection's end ([`disconnect_all`]): its
/// supervisor, helper and watches (each bounded by [`crate::remote::CLOSE_WAIT`] once the window
/// closes) and its masters' own end (`-O exit`, 2 s, SIGTERM, 2 s, SIGKILL).
const END_ALL_WAIT: Duration = Duration::from_secs(10);

/// How often [`disconnect_all`] looks whether the stopped attempts ended.
const ATTEMPT_CHECK: Duration = Duration::from_millis(20);

/// The lifecycle's own background work, kept on the registry.
#[derive(Default)]
pub struct LifeWork {
    /// The first pass ran (or runs) for this window.
    started: bool,
    /// The first pass's worker: stale socket folders swept.
    first: Option<Receiver<()>>,
    /// The pending secret deletions were retried (or are) in this window.
    pending_tried: bool,
    /// The worker of that retry.
    pending: Option<Receiver<()>>,
    /// Secret deletions of removed connections still on their workers.
    deletes: Vec<(ConnId, Receiver<Deleted>)>,
}

impl std::fmt::Debug for LifeWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LifeWork")
            .field("started", &self.started)
            .field("deletes", &self.deletes.len())
            .finish_non_exhaustive()
    }
}

/// How the secret deletion of a removed connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deleted {
    Done,
    /// The secret store could not delete a secret the entry had: it stays on `pending_delete`.
    Failed,
}

/// Why a removal did nothing.
#[derive(Debug)]
pub enum RemoveError {
    /// vr-ide has no state folder: there is no store to remove the entry from.
    NoState,
    /// The store refused the write; the entry, its secrets and its connection are untouched.
    Store(SaveError),
}

/// The masters, link and lock of connection `conn`, which was place `place`, taken out for the
/// place's end; the connection shows Idle. `None` when that connection is not up as that place.
pub(crate) fn take_owned(app: &mut App, conn: ConnId, place: PlaceId) -> Option<LiveConn> {
    let reg = &mut app.ssh.registry;
    let v = reg.get_mut(&conn)?;
    if v.live.as_ref().map(|l| l.place) != Some(place) {
        return None;
    }
    let live = v.take_live();
    v.state = ConnState::Idle;
    v.tabs.clear();
    reg.events.push(ConnEvent::State(conn));
    live
}

/// The install folder of the connect that made connection `conn` up as place `place` (SEC-R1):
/// what its removal cleans up on the server.
pub(crate) fn install_dir(app: &App, conn: ConnId, place: PlaceId) -> Option<InstallDir> {
    let v = app
        .ssh
        .registry
        .list()
        .iter()
        .find(|v| v.entry.id == conn)?;
    let live = v.live.as_ref().filter(|l| l.place == place)?;
    Some(live.install_dir.clone())
}

/// Disconnect of connection `id`: a running attempt is stopped, a waiting connect dropped; a
/// connection that is up ends in the module's order, its place and its terminals with it, and
/// shows Idle with a notice; the secret held in memory goes, the restarts' copy too
/// (D-SSH2-88). The question about running programs and unsaved documents is asked before this
/// (S8).
pub fn disconnect(app: &mut App, id: ConnId) {
    if let Some(v) = app.ssh.registry.get_mut(&id) {
        v.drop_held();
    }
    if end_conn(app, id) {
        let reg = &mut app.ssh.registry;
        reg.events
            .push(ConnEvent::Notice(NoticeKind::Disconnected, id));
    }
}

/// Ends connection `id` without a notice; `true` when it was up or had a place (the one a retry
/// keeps for the next connect leaves the window too).
fn end_conn(app: &mut App, id: ConnId) -> bool {
    let Some(v) = app.ssh.registry.get_mut(&id) else {
        return false;
    };
    if v.has_attempt() || v.queued() {
        registry::stop(app, id);
        return false;
    }
    let Some(place) = registry::kept_place(app, id) else {
        return false;
    };
    if let Some(v) = app.ssh.registry.get_mut(&id) {
        v.take_refill();
    }
    if !crate::remote::lifecycle::disconnect_place_then(app, place, None) {
        // The place left the window by another way: the connection ends on its own.
        if let Some(owned) = take_owned(app, id, place) {
            crate::remote::end_owned_later(app, owned);
        }
    }
    true
}

/// Remove of connection `id`: the entry leaves the store with its id on `pending_delete` (one
/// write; a refusal changes nothing else), then the secret held in memory goes (the restarts'
/// copy too), a running attempt stops, a connection that is up ends with the forget clean-up
/// (its helper removed over its own link with the install folder of its own connect, its
/// recovery copies), and both secrets are deleted on a worker (a failure keeps the id pending and says so).
pub fn remove(app: &mut App, id: ConnId) -> Result<(), RemoveError> {
    let Some(state_dir) = app.state_dir.clone() else {
        return Err(RemoveError::NoState);
    };
    Store::new(&state_dir)
        .remove(id, true)
        .map_err(RemoveError::Store)?;
    let place = registry::kept_place(app, id);
    let view = app.ssh.registry.get_mut(&id).map(|v| {
        // D-SSH2-5: the held secret goes first, also the copy the connection's restarts read.
        v.drop_held();
        v.take_refill();
        (v.entry.clone(), v.has_attempt(), place, v.storing())
    });
    let (entry, attempt, place, storing) = match view {
        Some((e, a, p, s)) => (Some(e), a, p, s),
        None => (None, false, None, false),
    };
    if attempt {
        registry::stop(app, id);
    }
    if let Some(place) = place
        && !crate::remote::forget::cleanup(app, place)
        && let Some(owned) = take_owned(app, id, place)
    {
        crate::remote::end_owned_later(app, owned);
    }
    let reg = &mut app.ssh.registry;
    if let Some(v) = reg.get_mut(&id) {
        v.gone = true;
    }
    reg.conns.retain(|v| !(v.gone && !v.has_attempt()));
    let had = entry.is_some_and(|e| e.has_password || e.has_passphrase);
    let secrets = reg.secrets.clone();
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("vr-ide-ssh-remove-secrets".into())
        .spawn(move || {
            let store = secrets.get_or_init(super::secret_store::open).clone();
            let failed = [SecretKind::Password, SecretKind::Passphrase]
                .into_iter()
                .filter_map(|kind| store.delete(&id, kind).err())
                .find(|e| had || *e != StoreError::Absent);
            let end = match failed {
                Some(_) => Deleted::Failed,
                None => {
                    // Only the Secret Service says a secret is gone for good (see
                    // `retry_pending_deletes`); a secret on its way in, or an attempt that ran,
                    // while the entry went keeps the id pending for the next start.
                    if store.kind() == StoreKind::SecretService && !storing && !attempt {
                        let _ = Store::new(&state_dir).pending_done(id);
                    }
                    Deleted::Done
                }
            };
            let _ = tx.send(end);
        });
    if spawned.is_ok() {
        reg.life.deletes.push((id, rx));
    }
    reg.events.push(ConnEvent::Notice(NoticeKind::Removed, id));
    Ok(())
}

/// The window closes or reloads: every attempt stops, every waiting connect is dropped and every
/// connection that is up ends in the module's order; waits for those ends (each at most
/// [`END_ALL_WAIT`]) and for the stopped attempts' workers (at most
/// [`crate::remote::CLOSE_WAIT`]), which end their own masters.
pub fn disconnect_all(app: &mut App) {
    let ids: Vec<ConnId> = (app.ssh.registry.list().iter())
        .map(|v| v.entry.id)
        .collect();
    for id in ids {
        end_conn(app, id);
    }
    crate::remote::wait_closing(app, END_ALL_WAIT);
    let end = Instant::now() + crate::remote::CLOSE_WAIT;
    while app.ssh.registry.list().iter().any(|v| v.has_attempt()) && Instant::now() < end {
        registry::tick(app, Instant::now());
        thread::sleep(ATTEMPT_CHECK);
    }
}

/// One pass: the first one starts the start-up work on a worker (stale socket folders of
/// windows that are gone, never this window's or a running one's; no keyring call, SEC-S2-23);
/// secret deletions that ended are told; each connection that is up shows its link's state and
/// its terminals; removed connections whose attempt ended go.
pub fn tick(app: &mut App, _now: Instant) {
    first_pass(app);
    told_deletes(app);
    follow_links(app);
    let reg = &mut app.ssh.registry;
    reg.conns.retain(|v| !(v.gone && !v.has_attempt()));
}

fn first_pass(app: &mut App) {
    let reg = &mut app.ssh.registry;
    if reg.life.started {
        return;
    }
    reg.life.started = true;
    let Some(state) = app.state_dir.clone() else {
        return;
    };
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("vr-ide-ssh-start".into())
        .spawn(move || {
            vr_remote::ssh::control::sweep_stale(&state, runtime.as_deref());
            let _ = tx.send(());
        });
    if spawned.is_ok() {
        reg.life.first = Some(rx);
    }
}

/// Retries, once per window and on a worker, the secret deletions the store still lists as
/// pending (SEC-S2-10): an id goes off the list once its secrets are gone. Called at the first
/// user action on a saved connection (connect, retry, test, form save, remove), never at start,
/// so no keyring is opened before a click (SEC-S2-23, D-SSH2-45).
pub(crate) fn retry_pending_deletes(app: &mut App) {
    let reg = &mut app.ssh.registry;
    if reg.life.pending_tried {
        return;
    }
    reg.life.pending_tried = true;
    let Some(state) = app.state_dir.clone() else {
        return;
    };
    let secrets = reg.secrets.clone();
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("vr-ide-ssh-pending".into())
        .spawn(move || {
            let store = Store::new(&state);
            let pending = store.load().map(|l| l.pending_delete).unwrap_or_default();
            if !pending.is_empty() {
                let keyring = secrets.get_or_init(super::secret_store::open).clone();
                let left = super::secret_store::retry_pending_deletes(&*keyring, &pending);
                for id in pending.iter().filter(|id| !left.contains(id)) {
                    let _ = store.pending_done(*id);
                }
            }
            let _ = tx.send(());
        });
    if spawned.is_ok() {
        reg.life.pending = Some(rx);
    }
}

/// The first pass's worker ended (tests).
#[cfg(test)]
pub(crate) fn wait_first_pass(app: &mut App) {
    if let Some(rx) = app.ssh.registry.life.first.take() {
        let _ = rx.recv_timeout(Duration::from_secs(10));
    }
}

/// The pending-deletion retry's worker ended (tests).
#[cfg(test)]
pub(crate) fn wait_pending_deletes(app: &mut App) {
    if let Some(rx) = app.ssh.registry.life.pending.take() {
        let _ = rx.recv_timeout(Duration::from_secs(10));
    }
}

/// Waits, at most `limit` in all, for every lifecycle worker of the window: the first pass, the
/// pending-deletion retry and each removed connection's secret deletion, whose last step writes
/// the store (tests: the state folder goes only after its last write). Returns the workers still
/// running at the limit; a worker that ended without a word counts as ended.
#[cfg(test)]
pub(crate) fn wait_workers(app: &mut App, limit: Duration) -> Vec<String> {
    use std::sync::mpsc::RecvTimeoutError;
    let end = Instant::now() + limit;
    let life = &mut app.ssh.registry.life;
    let mut hung = Vec::new();
    let left = || end.saturating_duration_since(Instant::now());
    if let Some(rx) = life.first.take()
        && rx.recv_timeout(left()) == Err(RecvTimeoutError::Timeout)
    {
        hung.push("first pass".to_string());
    }
    if let Some(rx) = life.pending.take()
        && rx.recv_timeout(left()) == Err(RecvTimeoutError::Timeout)
    {
        hung.push("pending-deletion retry".to_string());
    }
    for (id, rx) in std::mem::take(&mut life.deletes) {
        if let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(left()) {
            hung.push(format!("secret deletion of {id:?}"));
        }
    }
    hung
}

/// Secret deletions that failed are told once.
fn told_deletes(app: &mut App) {
    let reg = &mut app.ssh.registry;
    let mut i = 0;
    while i < reg.life.deletes.len() {
        let end = match reg.life.deletes[i].1.try_recv() {
            Ok(end) => end,
            Err(TryRecvError::Empty) => {
                i += 1;
                continue;
            }
            Err(TryRecvError::Disconnected) => Deleted::Failed,
        };
        let (id, _) = reg.life.deletes.remove(i);
        if end == Deleted::Failed {
            reg.events
                .push(ConnEvent::Notice(NoticeKind::SecretNotDeleted, id));
        }
    }
}

/// Each connection that is up shows its place's link state and its terminals; one whose place
/// left the window without its end (not reached: every place end takes the connection) ends.
fn follow_links(app: &mut App) {
    let up: Vec<(ConnId, PlaceId)> = (app.ssh.registry.list().iter())
        .filter_map(|v| v.live.as_ref().map(|l| (v.entry.id, l.place)))
        .collect();
    for (id, place) in up {
        if app.places.ssh(place).is_none() {
            if let Some(owned) = take_owned(app, id, place) {
                crate::remote::end_owned_later(app, owned);
            }
            continue;
        }
        let link = crate::remote::remote_of(app, place).map(vr_remote::remote::Remote::state);
        let mut tabs: Vec<TermId> = app.terminal.editor_ids(id);
        let panel = app.terminal.tabs.iter().filter(|t| t.place() == place);
        tabs.extend(panel.map(|t| t.id()));
        let reg = &mut app.ssh.registry;
        let Some(v) = reg.get_mut(&id) else {
            continue;
        };
        v.tabs = tabs;
        // D-SSH2-5: a held secret ssh rejected on a reconnect is never sent again.
        if matches!(
            link,
            Some(LinkState::Failed(FailReason::Login(LoginStop::AuthFailed)))
        ) {
            v.drop_held();
        }
        let last = (v.live.as_ref())
            .map(|l| lock(&l.last).clone())
            .unwrap_or_default();
        let (mut state, stops) = state_of(&v.shown(), place, link, last.names.as_ref());
        if let ConnState::Failed { fail, .. } = &mut state
            && *fail == (Fail::NeedsInput { jump: false })
        {
            let kind = (v.live.as_ref()).and_then(|l| registry::expected_kind(&l.entry.auth));
            match (last.why, kind) {
                (Unanswered::Other, _) => {}
                _ if v.edited() => *fail = Fail::Edited,
                (Unanswered::NoSecret, Some(kind)) => *fail = Fail::NoSecret(kind),
                _ => {}
            }
        }
        if stops {
            v.automation_stopped = true;
        }
        if v.state != state {
            v.state = state;
            reg.events.push(ConnEvent::State(id));
        }
    }
}

/// The state connection `entry`, up as place `place`, shows for its link state (`None`: the
/// place has no link any more), and whether it stops automatic connects (SEC-S2-19). `names`:
/// ssh's, for the command of a changed host key ([`super::connector::LastStop`]).
fn state_of(
    entry: &SavedConnection,
    place: PlaceId,
    link: Option<LinkState>,
    names: Option<&GHost>,
) -> (ConnState, bool) {
    let failed = |fail: Fail, details: Option<String>| ConnState::Failed { fail, details };
    let state = match link {
        Some(LinkState::Connected) => ConnState::Connected { place },
        Some(LinkState::Reconnecting { n }) => {
            let n = u8::try_from(n.clamp(1, 3)).unwrap_or(3);
            ConnState::Busy(Busy::Reconnecting { n })
        }
        Some(LinkState::Failed(FailReason::Login(stop))) => {
            return (failed(login_fail(entry, stop, names), None), true);
        }
        // Details are ssh's own words only (D-SSH2-38).
        Some(LinkState::Failed(FailReason::Connect(ConnectError::Ssh { tail, .. }))) => {
            let details = super::attempt::text_details(&tail);
            failed(Fail::Offline, details)
        }
        Some(LinkState::Failed(FailReason::Version { .. } | FailReason::Protocol(_))) => {
            failed(Fail::ServerNotSupported { detail: None }, None)
        }
        // A drop waits for the user: `offline` with Retry until then.
        Some(LinkState::Stalled)
        | Some(LinkState::Failed(
            FailReason::GaveUp
            | FailReason::Connect(_)
            | FailReason::DifferentServer
            | FailReason::DifferentFolder,
        ))
        | Some(LinkState::Closed)
        | None => failed(Fail::Offline, None),
    };
    (state, false)
}

/// The failure a master restart that needs the user shows.
fn login_fail(entry: &SavedConnection, stop: LoginStop, names: Option<&GHost>) -> Fail {
    match stop {
        LoginStop::AuthFailed => Fail::Rejected(match entry.auth {
            AuthKind::Password => Rejected::Password,
            AuthKind::Key { .. } if entry.has_passphrase => Rejected::Passphrase,
            AuthKind::Key { .. } | AuthKind::Default => Rejected::Key,
        }),
        LoginStop::HostKeyUnknown => Fail::HostKeyUnknown,
        LoginStop::HostKeyChanged => Fail::HostKeyChanged {
            hint: super::attempt::changed_key_hint(names),
        },
        LoginStop::HostKeyDnsMismatch => Fail::HostKeyDnsMismatch,
        LoginStop::KeyringLocked => Fail::KeyringLocked,
        LoginStop::NeedsInput { jump } => Fail::NeedsInput { jump },
        LoginStop::Other => Fail::HelperFailed { detail: None },
    }
}

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;
