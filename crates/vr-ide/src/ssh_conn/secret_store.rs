//! The secret store backends: the Secret Service (the desktop keyring over libdbus) and the kernel
//! keyrings (keyutils), chosen once by [`open`].
//!
//! - Secret Service: items in the default collection with the attributes `service=vr-ide` and
//!   `account=<id>:password|<id>:passphrase`, a label without host, user or name, over the
//!   encrypted (DH) session. Every D-Bus call runs on one worker thread; the caller waits at most
//!   [`ACTIVATION_TIMEOUT`] plus a call margin, or [`UNLOCK_TIMEOUT`] plus that margin when the
//!   keyring may show an unlock prompt. A locked keyring whose prompt is dismissed or runs out is
//!   [`StoreError::Locked`], never [`StoreError::Absent`].
//! - keyutils, only when the Secret Service is absent (no session bus at all, see
//!   [`session_bus_check`], or no owner of its bus name and no activation within
//!   [`ACTIVATION_TIMEOUT`]): a `user` key `vr-ide:<id>:<kind>` with possessor-only
//!   permissions in the login session keyring, or in the process keyring (gone when vr-ide ends)
//!   when the process has only the shared user-session keyring. A new session keyring is never
//!   joined: every child (terminals, ssh) would inherit it and possess the keys.
//!
//! A stored value is the 32-byte binding digest of its connection ([`binding`]) followed by the
//! secret. [`grant`] checks the digest against the current entry and deletes a secret that does
//! not match. Every buffer that holds a value is zeroized when dropped.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use dbus_secret_service::{EncryptionType, SecretService};
use linux_keyutils::{KeyError, KeyPermissionsBuilder, KeyRing, KeyRingIdentifier, Permission};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::model::{
    AuthKind, ConnId, SavedConnection, Secret, SecretKind, SecretStore, StoreError, StoreKind,
    StoredSecret,
};
use super::store::Store;

/// The `service` attribute of every Secret Service item.
pub const SERVICE: &str = "vr-ide";
/// How long the Secret Service may take to answer, its activation included.
pub const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(5);
/// How long an unlock prompt of the keyring may stay open.
pub const UNLOCK_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest secret the store keeps.
pub const MAX_SECRET_LEN: usize = 4096;

/// Time for the D-Bus calls of one request beyond its connect or prompt bound (each call of the
/// D-Bus client has a 2 s limit; a request makes up to four).
const CALL_MARGIN: Duration = Duration::from_secs(8);
const BINDING_LEN: usize = 32;
const CONTENT_TYPE: &str = "application/octet-stream";
const IS_LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";
const NO_REPLY: &str = "org.freedesktop.DBus.Error.NoReply";
/// D-Bus error names that mean nobody provides the Secret Service.
const ABSENT_NAMES: [&str; 7] = [
    // libdbus could not parse or open the bus address; no bus was contacted.
    "org.freedesktop.DBus.Error.BadAddress",
    "org.freedesktop.DBus.Error.ServiceUnknown",
    "org.freedesktop.DBus.Error.NameHasNoOwner",
    "org.freedesktop.DBus.Error.FileNotFound",
    "org.freedesktop.DBus.Error.NoServer",
    "org.freedesktop.DBus.Error.Disconnected",
    "org.freedesktop.DBus.Error.Timeout",
];
const ABSENT_PREFIX: &str = "org.freedesktop.DBus.Error.Spawn.";
const DENIED_NAMES: [&str; 3] = [
    "org.freedesktop.DBus.Error.AccessDenied",
    "org.freedesktop.DBus.Error.AuthFailed",
    "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired",
];
const TIMEOUT_NAMES: [&str; 2] = [NO_REPLY, "org.freedesktop.DBus.Error.TimedOut"];

/// The secret store of this machine, probed once: the Secret Service when it answers (or might:
/// a service that is slow, locked or refusing is kept and reports its errors, so a secret is
/// never silently written elsewhere), else the session keyring, else the process keyring, else
/// a store that has nothing ([`StoreKind::None`]).
///
/// Blocks for up to [`ACTIVATION_TIMEOUT`] plus a call margin: call it off the UI thread, or use
/// [`open_in_background`].
pub fn open() -> Arc<dyn SecretStore> {
    open_with(DbusService::default, Limits::REAL, choose_ring)
}

/// [`open`] on its own thread; the store arrives on the channel. A disconnected channel means the
/// thread could not start.
pub fn open_in_background() -> Receiver<Arc<dyn SecretStore>> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("vr-ide-keyring-probe".into())
        .spawn(move || {
            let _ = tx.send(open());
        });
    rx
}

/// The binding digest of a secret of `entry`: sha256 over the id, host, port, user, sign-in kind
/// and, for a passphrase, the key file. Any change of these makes a stored secret unusable.
pub fn binding(entry: &SavedConnection, kind: SecretKind) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"vr-ide ssh secret binding v1\0");
    h.update(entry.id.0);
    field(&mut h, entry.host.as_bytes());
    h.update(entry.port.to_be_bytes());
    match &entry.user {
        None => h.update([0]),
        Some(user) => {
            h.update([1]);
            field(&mut h, user.as_bytes());
        }
    }
    h.update([match entry.auth {
        AuthKind::Default => 0,
        AuthKind::Password => 1,
        AuthKind::Key { .. } => 2,
    }]);
    if kind == SecretKind::Passphrase {
        match &entry.auth {
            AuthKind::Key { identity } => {
                h.update([1]);
                field(&mut h, identity.as_os_str().as_bytes());
            }
            _ => h.update([0]),
        }
    }
    h.finalize().into()
}

/// A length-prefixed field, so that no two different entries hash the same bytes.
fn field(h: &mut Sha256, bytes: &[u8]) {
    h.update((bytes.len() as u64).to_be_bytes());
    h.update(bytes);
}

/// Why [`grant`] gave no secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantError {
    /// The store did not answer.
    Store(StoreError),
    /// The stored secret was saved for other connection details: it is not given out and was
    /// deleted, unless `delete_error` says why that failed.
    Mismatch {
        kind: SecretKind,
        delete_error: Option<StoreError>,
    },
    /// The stored secret is bound to the entry as it is saved now, which is newer than the copy
    /// asked for (the entry was edited since that copy was taken): it is not given out and is
    /// kept (SEC-S2-9).
    Newer { kind: SecretKind },
}

/// The stored secret of `entry`, if its binding digest matches the entry as it is. A mismatch
/// deletes the secret and is never granted.
pub fn grant(
    store: &dyn SecretStore,
    entry: &SavedConnection,
    kind: SecretKind,
) -> Result<Option<Secret>, GrantError> {
    grant_unless(store, entry, kind, |_| false)
}

/// [`grant`] for a copy of the entry that may be older than the saved one (a running attempt's,
/// a live connection's restarts): on a mismatch the entry is read again from the store in
/// `state_dir`, and a secret bound to that saved entry is refused but kept
/// ([`GrantError::Newer`]). Only a secret that matches neither is deleted; an unreadable store
/// leaves [`grant`]'s rule.
pub fn grant_current(
    store: &dyn SecretStore,
    entry: &SavedConnection,
    kind: SecretKind,
    state_dir: Option<&std::path::Path>,
) -> Result<Option<Secret>, GrantError> {
    grant_unless(store, entry, kind, |found| {
        let saved = state_dir.and_then(|dir| super::store::Store::new(dir).load().ok());
        let now = saved.as_ref().and_then(|l| l.get(&entry.id));
        now.and_then(|e| e.conn.as_ref().ok())
            .is_some_and(|c| binding(c, kind) == *found)
    })
}

/// [`grant`], where `newer` says whether a mismatched digest is that of a newer saved entry.
fn grant_unless(
    store: &dyn SecretStore,
    entry: &SavedConnection,
    kind: SecretKind,
    newer: impl FnOnce(&[u8; 32]) -> bool,
) -> Result<Option<Secret>, GrantError> {
    let Some(stored) = store.get(&entry.id, kind).map_err(GrantError::Store)? else {
        return Ok(None);
    };
    let StoredSecret {
        binding: found,
        secret,
    } = stored;
    if found == binding(entry, kind) {
        return Ok(Some(secret));
    }
    drop(secret);
    if newer(&found) {
        return Err(GrantError::Newer { kind });
    }
    Err(GrantError::Mismatch {
        kind,
        delete_error: store.delete(&entry.id, kind).err(),
    })
}

/// For a secret stored while another window removed its entry from `file`; returns whether the
/// secret is gone. One that cannot be deleted joins the pending deletions, so it is tried again.
pub fn take_back(store: &dyn SecretStore, file: &Store, id: &ConnId, kind: SecretKind) -> bool {
    let gone = store.delete(id, kind).is_ok();
    if !gone {
        let _ = file.remove(*id, true);
    }
    gone
}

/// Deletes both secrets of each id of the `pending_delete` list and returns the ids still to
/// delete, in order. A locked, absent or silent store stops the run and keeps the rest.
///
/// An id leaves the list only through the Secret Service (deleted, or not found there): a
/// secret saved there must not be orphaned by a run that reached only keyutils. A keyutils
/// store deletes its own copies (best effort, errors ignored) and keeps every id.
pub fn retry_pending_deletes(store: &dyn SecretStore, ids: &[ConnId]) -> Vec<ConnId> {
    match store.kind() {
        StoreKind::SecretService => {}
        StoreKind::SessionKeyring | StoreKind::RunKeyring => {
            for id in ids {
                for kind in [SecretKind::Password, SecretKind::Passphrase] {
                    let _ = store.delete(id, kind);
                }
            }
            return ids.to_vec();
        }
        StoreKind::None => return ids.to_vec(),
    }
    let mut left = Vec::new();
    for (n, id) in ids.iter().enumerate() {
        let failed = [SecretKind::Password, SecretKind::Passphrase]
            .into_iter()
            .find_map(|kind| store.delete(id, kind).err());
        match failed {
            None => {}
            Some(StoreError::Locked | StoreError::Absent | StoreError::Timeout) => {
                left.extend_from_slice(&ids[n..]);
                return left;
            }
            Some(_) => left.push(*id),
        }
    }
    left
}

fn kind_word(kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::Password => "password",
        SecretKind::Passphrase => "passphrase",
    }
}

/// The `account` attribute of a Secret Service item.
pub(crate) fn account(id: &ConnId, kind: SecretKind) -> String {
    format!("{id}:{}", kind_word(kind))
}

/// The label a keyring manager shows for an item: no host, user or connection name.
pub(crate) fn label(id: &ConnId, kind: SecretKind) -> String {
    format!("vr-ide SSH {} {id}", kind_word(kind))
}

/// The description of a keyutils key.
pub(crate) fn key_name(id: &ConnId, kind: SecretKind) -> String {
    format!("vr-ide:{id}:{}", kind_word(kind))
}

/// `binding || secret` in a buffer that is wiped when dropped.
pub(crate) fn encode(stored: &StoredSecret) -> Result<Zeroizing<Vec<u8>>, StoreError> {
    let secret = stored.secret.expose();
    if secret.len() > MAX_SECRET_LEN {
        return Err(StoreError::Other(format!(
            "the secret is longer than {MAX_SECRET_LEN} bytes"
        )));
    }
    let mut value = Zeroizing::new(Vec::with_capacity(BINDING_LEN + secret.len()));
    value.extend_from_slice(&stored.binding);
    value.extend_from_slice(secret);
    Ok(value)
}

/// A stored value read back. A value too short to hold a binding, or longer than any value the
/// store writes, gets an all-zero binding: it matches no entry, so [`grant`] deletes it.
pub(crate) fn decode(value: &[u8]) -> StoredSecret {
    if value.len() < BINDING_LEN || value.len() > BINDING_LEN + MAX_SECRET_LEN {
        return StoredSecret {
            binding: [0; BINDING_LEN],
            secret: Secret::new(Vec::new()),
        };
    }
    let mut binding = [0; BINDING_LEN];
    binding.copy_from_slice(&value[..BINDING_LEN]);
    StoredSecret {
        binding,
        secret: Secret::new(value[BINDING_LEN..].to_vec()),
    }
}

// ---------------------------------------------------------------------------------------------
// Secret Service

/// How long a caller waits for the worker.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// A request that shows no prompt.
    pub quick: Duration,
    /// A request from the point where the keyring may show a prompt.
    pub prompt: Duration,
}

impl Limits {
    pub(crate) const REAL: Limits = Limits {
        quick: Duration::from_secs(ACTIVATION_TIMEOUT.as_secs() + CALL_MARGIN.as_secs()),
        prompt: Duration::from_secs(UNLOCK_TIMEOUT.as_secs() + CALL_MARGIN.as_secs()),
    };
}

/// What a Secret Service call failed with, before it becomes a [`StoreError`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SsError {
    /// A D-Bus error, by name only (its message may quote anything).
    Dbus(String),
    /// The provider was not found.
    Unavailable,
    /// A prompt was dismissed or ran out of time.
    Prompt,
    /// The object is locked.
    Locked,
    /// There is no default collection.
    NoCollection,
    /// Anything else, as a fixed text.
    Other(&'static str),
}

/// One item lookup.
pub(crate) enum Lookup {
    Found(Zeroizing<Vec<u8>>),
    Locked,
    Missing,
}

/// The Secret Service as the worker uses it: libdbus in [`DbusService`], fakes in tests. Each
/// method may block, each within its own bound; `connect` comes first in every request and
/// `close` last.
pub(crate) trait Service {
    /// Connects within [`ACTIVATION_TIMEOUT`] (a service started on demand included).
    fn connect(&mut self) -> Result<(), SsError>;
    fn read(&mut self, account: &str) -> Result<Lookup, SsError>;
    /// Unlocks the items of `account`, or the default collection; the prompt stays at most
    /// [`UNLOCK_TIMEOUT`].
    fn unlock(&mut self, account: Option<&str>) -> Result<(), SsError>;
    /// Creates or replaces the item; a locked collection is an error, never a prompt.
    fn write(&mut self, account: &str, label: &str, value: &[u8]) -> Result<(), SsError>;
    /// Deletes every item of `account`; a locked one is an error.
    fn remove(&mut self, account: &str) -> Result<(), SsError>;
    fn close(&mut self);
}

enum Op {
    Probe,
    Get(String),
    Set {
        account: String,
        label: String,
        value: Zeroizing<Vec<u8>>,
    },
    Delete(String),
}

enum Reply {
    /// The keyring may show a prompt next: the caller waits up to [`Limits::prompt`] from this
    /// reply on.
    Prompting,
    Done(Result<Option<Zeroizing<Vec<u8>>>, StoreError>),
}

struct Job {
    op: Op,
    /// Set by the caller when it stopped waiting: a job not started is skipped, and the write or
    /// delete of a started one is not done.
    abandoned: Arc<AtomicBool>,
    reply: Sender<Reply>,
}

/// The Secret Service backend: requests go in order to one worker thread.
pub(crate) struct SecretServiceStore {
    jobs: Sender<Job>,
    limits: Limits,
}

impl fmt::Debug for SecretServiceStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretServiceStore")
    }
}

impl SecretServiceStore {
    pub(crate) fn start<S, F>(make: F, limits: Limits) -> SecretServiceStore
    where
        S: Service,
        F: FnOnce() -> S + Send + 'static,
    {
        let (jobs, queue) = mpsc::channel();
        // A thread that cannot start drops `queue`: every request reports it.
        let _ = thread::Builder::new()
            .name("vr-ide-keyring".into())
            .spawn(move || serve(make(), queue));
        SecretServiceStore { jobs, limits }
    }

    fn call(&self, op: Op) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
        let (reply, answers) = mpsc::channel();
        let abandoned = Arc::new(AtomicBool::new(false));
        let job = Job {
            op,
            abandoned: abandoned.clone(),
            reply,
        };
        if self.jobs.send(job).is_err() {
            return Err(worker_gone());
        }
        let mut deadline = Instant::now() + self.limits.quick;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match answers.recv_timeout(left) {
                Ok(Reply::Prompting) => deadline = Instant::now() + self.limits.prompt,
                Ok(Reply::Done(result)) => return result,
                Err(RecvTimeoutError::Timeout) => {
                    abandoned.store(true, Ordering::SeqCst);
                    return Err(StoreError::Timeout);
                }
                Err(RecvTimeoutError::Disconnected) => return Err(worker_gone()),
            }
        }
    }
}

fn worker_gone() -> StoreError {
    StoreError::Other("the keyring worker stopped".into())
}

impl SecretStore for SecretServiceStore {
    fn kind(&self) -> StoreKind {
        StoreKind::SecretService
    }

    fn get(&self, id: &ConnId, kind: SecretKind) -> Result<Option<StoredSecret>, StoreError> {
        Ok(self
            .call(Op::Get(account(id, kind)))?
            .map(|value| decode(&value)))
    }

    fn set(&self, id: &ConnId, kind: SecretKind, secret: &StoredSecret) -> Result<(), StoreError> {
        let value = encode(secret)?;
        self.call(Op::Set {
            account: account(id, kind),
            label: label(id, kind),
            value,
        })
        .map(drop)
    }

    fn delete(&self, id: &ConnId, kind: SecretKind) -> Result<(), StoreError> {
        self.call(Op::Delete(account(id, kind))).map(drop)
    }
}

fn serve<S: Service>(mut service: S, queue: Receiver<Job>) {
    for job in queue {
        if job.abandoned.load(Ordering::SeqCst) {
            continue;
        }
        let result = run(&mut service, &job);
        service.close();
        let _ = job.reply.send(Reply::Done(result));
    }
}

fn run<S: Service>(s: &mut S, job: &Job) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
    let gave_up = || job.abandoned.load(Ordering::SeqCst);
    let prompting = || {
        let _ = job.reply.send(Reply::Prompting);
    };
    s.connect().map_err(|e| map_ss_error(&e))?;
    match &job.op {
        Op::Probe => Ok(None),
        Op::Get(account) => match s.read(account).map_err(|e| map_ss_error(&e))? {
            Lookup::Found(value) => Ok(Some(value)),
            Lookup::Missing => Ok(None),
            Lookup::Locked => {
                if gave_up() {
                    return Err(StoreError::Timeout);
                }
                prompting();
                s.unlock(Some(account)).map_err(|e| map_ss_error(&e))?;
                match s.read(account).map_err(|e| map_ss_error(&e))? {
                    Lookup::Found(value) => Ok(Some(value)),
                    Lookup::Missing => Ok(None),
                    Lookup::Locked => Err(StoreError::Locked),
                }
            }
        },
        Op::Set {
            account,
            label,
            value,
        } => {
            if gave_up() {
                return Err(StoreError::Timeout);
            }
            prompting();
            match s.write(account, label, value) {
                Err(e) if is_locked(&e) => {
                    s.unlock(None).map_err(|e| map_ss_error(&e))?;
                    if gave_up() {
                        return Err(StoreError::Timeout);
                    }
                    s.write(account, label, value)
                }
                other => other,
            }
            .map_err(|e| map_ss_error(&e))?;
            Ok(None)
        }
        Op::Delete(account) => {
            if gave_up() {
                return Err(StoreError::Timeout);
            }
            prompting();
            match s.remove(account) {
                Err(e) if is_locked(&e) => {
                    s.unlock(Some(account)).map_err(|e| map_ss_error(&e))?;
                    if gave_up() {
                        return Err(StoreError::Timeout);
                    }
                    s.remove(account)
                }
                other => other,
            }
            .map_err(|e| map_ss_error(&e))?;
            Ok(None)
        }
    }
}

fn is_locked(e: &SsError) -> bool {
    match e {
        SsError::Locked => true,
        SsError::Dbus(name) => name == IS_LOCKED,
        _ => false,
    }
}

/// The store error of a Secret Service failure. Locked and a dismissed or timed-out prompt are
/// [`StoreError::Locked`]; only the names of a missing provider are [`StoreError::Absent`].
pub(crate) fn map_ss_error(e: &SsError) -> StoreError {
    match e {
        SsError::Prompt | SsError::Locked => StoreError::Locked,
        SsError::Unavailable => StoreError::Absent,
        SsError::NoCollection => StoreError::Other("the keyring has no default collection".into()),
        SsError::Other(text) => StoreError::Other((*text).into()),
        SsError::Dbus(name) => {
            let name = name.as_str();
            if name == IS_LOCKED {
                StoreError::Locked
            } else if ABSENT_NAMES.contains(&name) || name.starts_with(ABSENT_PREFIX) {
                StoreError::Absent
            } else if DENIED_NAMES.contains(&name) {
                StoreError::Denied
            } else if TIMEOUT_NAMES.contains(&name) {
                StoreError::Timeout
            } else {
                StoreError::Other(format!("keyring error {}", clean_name(name)))
            }
        }
    }
}

/// A D-Bus error name cut to its identifier characters (at most 96).
fn clean_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(96)
        .collect();
    if clean.is_empty() {
        "(unnamed)".into()
    } else {
        clean
    }
}

fn ss_error(e: dbus_secret_service::Error) -> SsError {
    use dbus_secret_service::Error as E;
    match e {
        E::Dbus(d) => SsError::Dbus(d.name().unwrap_or("").to_string()),
        E::Locked => SsError::Locked,
        E::Prompt => SsError::Prompt,
        E::NoResult => SsError::NoCollection,
        E::Unavailable => SsError::Unavailable,
        E::Crypto(_) => SsError::Other("the keyring session encryption failed"),
        E::Parse => SsError::Other("the keyring answer was not understood"),
        E::Path(_) => SsError::Other("the keyring refused an object path"),
        E::UnsupportedSecretFormat => SsError::Other("the keyring refused the secret format"),
        _ => SsError::Other("the keyring failed"),
    }
}

fn attributes(account: &str) -> HashMap<&str, &str> {
    HashMap::from([("service", SERVICE), ("account", account)])
}

/// Whether a session bus is there to connect to: a non-empty `DBUS_SESSION_BUS_ADDRESS`, or a
/// socket owned by `uid` at `$XDG_RUNTIME_DIR/bus` (the lookup the D-Bus client makes before
/// it falls back to libdbus's built-in default). Without either, the answer is
/// [`SsError::Unavailable`] and the client is never called: its default would autolaunch a bus
/// (an error without `DISPLAY`, an unbounded `dbus-launch` with it). An address whose every
/// `;` entry is `autolaunch:` is no bus either while `DISPLAY` is unset or empty (libdbus
/// refuses to autolaunch then). A `setuid` process is always [`SsError::Unavailable`]: libdbus
/// ignores its environment and uses only that default.
pub(crate) fn session_bus_check(
    getenv: impl Fn(&str) -> Option<OsString>,
    uid: u32,
    setuid: bool,
) -> Result<(), SsError> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    if setuid {
        return Err(SsError::Unavailable);
    }
    if let Some(address) = getenv("DBUS_SESSION_BUS_ADDRESS").filter(|a| !a.is_empty()) {
        let only_autolaunch = address
            .as_bytes()
            .split(|&b| b == b';')
            .filter(|entry| !entry.is_empty())
            .all(|entry| entry.starts_with(b"autolaunch:"));
        let no_display = getenv("DISPLAY").is_none_or(|d| d.is_empty());
        return if only_autolaunch && no_display {
            Err(SsError::Unavailable)
        } else {
            Ok(())
        };
    }
    let user_bus = getenv("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        // place: local-state (vr-ide own state and /proc, never a server path)
        .and_then(|dir| std::fs::symlink_metadata(std::path::Path::new(&dir).join("bus")).ok())
        .is_some_and(|meta| meta.uid() == uid && meta.file_type().is_socket());
    if user_bus {
        Ok(())
    } else {
        Err(SsError::Unavailable)
    }
}

/// Whether libdbus treats this process as setuid and ignores its environment: a secure exec
/// (setuid, setgid or file capabilities, `AT_SECURE`) or real and effective ids that differ.
fn is_setuid() -> bool {
    use rustix::process::{getegid, geteuid, getgid, getuid};
    // SAFETY: getauxval only reads the auxiliary vector; it has no preconditions.
    let at_secure = unsafe { libc::getauxval(libc::AT_SECURE) };
    secure_exec(
        at_secure,
        (getuid().as_raw(), geteuid().as_raw()),
        (getgid().as_raw(), getegid().as_raw()),
    )
}

/// [`is_setuid`] from its inputs: the `AT_SECURE` value and the (real, effective) user and
/// group ids.
pub(crate) fn secure_exec(at_secure: libc::c_ulong, uids: (u32, u32), gids: (u32, u32)) -> bool {
    at_secure != 0 || uids.0 != uids.1 || gids.0 != gids.1
}

/// An item's label and attributes.
#[cfg(test)]
pub(crate) type ItemDetails = (String, HashMap<String, String>);

/// The Secret Service over libdbus. `quick` has the connect bound and serves calls that never
/// prompt; `prompting` is opened only after `quick` connected, and bounds every prompt to
/// [`UNLOCK_TIMEOUT`].
#[derive(Default)]
pub(crate) struct DbusService {
    quick: Option<SecretService>,
    prompting: Option<SecretService>,
}

impl DbusService {
    fn quick(&self) -> Result<&SecretService, SsError> {
        self.quick.as_ref().ok_or(SsError::Other("not connected"))
    }

    fn prompting(&mut self) -> Result<&SecretService, SsError> {
        self.quick()?;
        if self.prompting.is_none() {
            let ss = SecretService::connect_with_max_prompt_timeout(
                EncryptionType::Dh,
                UNLOCK_TIMEOUT.as_secs(),
            )
            .map_err(ss_error)?;
            self.prompting = Some(ss);
        }
        self.prompting
            .as_ref()
            .ok_or(SsError::Other("not connected"))
    }

    /// The label and attributes of the item of `account` (the live tests check them).
    #[cfg(test)]
    pub(crate) fn details(&mut self, account: &str) -> Result<Option<ItemDetails>, SsError> {
        let ss = self.quick()?;
        let found = ss.search_items(attributes(account)).map_err(ss_error)?;
        let Some(item) = found.unlocked.first().or(found.locked.first()) else {
            return Ok(None);
        };
        Ok(Some((
            item.get_label().map_err(ss_error)?,
            item.get_attributes().map_err(ss_error)?,
        )))
    }

    /// Locks the default collection (the live test of a private keyring only).
    #[cfg(test)]
    pub(crate) fn lock_default(&mut self) -> Result<(), SsError> {
        self.quick()?
            .get_default_collection()
            .map_err(ss_error)?
            .lock()
            .map_err(ss_error)
    }
}

impl Service for DbusService {
    fn connect(&mut self) -> Result<(), SsError> {
        self.close();
        session_bus_check(
            |name| std::env::var_os(name),
            rustix::process::getuid().as_raw(),
            is_setuid(),
        )?;
        let start = Instant::now();
        loop {
            let left = ACTIVATION_TIMEOUT.saturating_sub(start.elapsed());
            match SecretService::connect_with_connection_timeout(
                EncryptionType::Dh,
                left.max(Duration::from_millis(100)),
            ) {
                Ok(ss) => {
                    self.quick = Some(ss);
                    return Ok(());
                }
                Err(e) => {
                    // A service started on demand answers no call until it has started.
                    let e = ss_error(e);
                    let starting = matches!(&e, SsError::Dbus(name) if name == NO_REPLY);
                    if !starting || start.elapsed() >= ACTIVATION_TIMEOUT {
                        return Err(e);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }

    fn read(&mut self, account: &str) -> Result<Lookup, SsError> {
        let ss = self.quick()?;
        let found = ss.search_items(attributes(account)).map_err(ss_error)?;
        if let Some(item) = found.unlocked.first() {
            return match item.get_secret() {
                Ok(value) => Ok(Lookup::Found(Zeroizing::new(value))),
                Err(e) => match ss_error(e) {
                    e if is_locked(&e) => Ok(Lookup::Locked),
                    e => Err(e),
                },
            };
        }
        if found.locked.is_empty() {
            Ok(Lookup::Missing)
        } else {
            Ok(Lookup::Locked)
        }
    }

    fn unlock(&mut self, account: Option<&str>) -> Result<(), SsError> {
        let ss = self.prompting()?;
        match account {
            Some(account) => {
                let found = ss.search_items(attributes(account)).map_err(ss_error)?;
                if found.locked.is_empty() {
                    return Ok(());
                }
                let items: Vec<_> = found.locked.iter().collect();
                ss.unlock_all(&items).map_err(ss_error)
            }
            None => ss
                .get_default_collection()
                .map_err(ss_error)?
                .ensure_unlocked()
                .map_err(ss_error),
        }
    }

    fn write(&mut self, account: &str, label: &str, value: &[u8]) -> Result<(), SsError> {
        let ss = self.prompting()?;
        let collection = ss.get_default_collection().map_err(ss_error)?;
        if collection.is_locked().map_err(ss_error)? {
            return Err(SsError::Locked);
        }
        collection
            .create_item(label, attributes(account), value, true, CONTENT_TYPE)
            .map_err(ss_error)
            .map(drop)
    }

    fn remove(&mut self, account: &str) -> Result<(), SsError> {
        let ss = self.prompting()?;
        let found = ss.search_items(attributes(account)).map_err(ss_error)?;
        if !found.locked.is_empty() {
            return Err(SsError::Locked);
        }
        for item in &found.unlocked {
            item.delete().map_err(ss_error)?;
        }
        Ok(())
    }

    fn close(&mut self) {
        self.quick = None;
        self.prompting = None;
    }
}

// ---------------------------------------------------------------------------------------------
// keyutils

/// Which kernel keyring holds the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RingChoice {
    Session(KeyRing),
    Process(KeyRing),
    None,
}

/// The login session keyring when the process has its own; the process keyring when it has only
/// the shared user-session keyring (`_uid_ses.<uid>`) or none; nothing when keyutils is refused.
pub(crate) fn choose_ring() -> RingChoice {
    let uid = rustix::process::getuid().as_raw();
    if let Ok(ring) = KeyRing::from_special_id(KeyRingIdentifier::Session, false)
        // place: local-state (vr-ide own state and /proc, never a server path)
        && let Ok(meta) = ring.metadata()
        && !is_user_session_ring(meta.get_description(), uid)
    {
        return RingChoice::Session(ring);
    }
    match KeyRing::from_special_id(KeyRingIdentifier::Process, true) {
        Ok(ring) => RingChoice::Process(ring),
        Err(_) => RingChoice::None,
    }
}

/// The kernel names the keyring it attaches to a process without a session keyring
/// `_uid_ses.<uid>`; every process of the user shares it.
pub(crate) fn is_user_session_ring(description: &str, uid: u32) -> bool {
    description == format!("_uid_ses.{uid}")
}

/// The keyutils backend: one `user` key per secret, possessor-only.
#[derive(Debug)]
pub(crate) struct KeyringStore {
    ring: KeyRing,
    kind: StoreKind,
}

impl KeyringStore {
    pub(crate) fn new(ring: KeyRing, kind: StoreKind) -> KeyringStore {
        KeyringStore { ring, kind }
    }
}

/// Possessor: everything; user, group, other: nothing (`/proc/keys` mask `3f000000`).
pub(crate) fn possessor_only() -> linux_keyutils::KeyPermissions {
    KeyPermissionsBuilder::builder()
        .posessor(Permission::ALL)
        .build()
}

fn key_gone(e: KeyError) -> bool {
    matches!(
        e,
        KeyError::KeyDoesNotExist
            | KeyError::KeyringDoesNotExist
            | KeyError::KeyExpired
            | KeyError::KeyRevoked
    )
}

fn map_key_error(e: KeyError) -> StoreError {
    match e {
        KeyError::AccessDenied | KeyError::PermissionDenied => StoreError::Denied,
        KeyError::QuotaExceeded => StoreError::Other("the session keyring is full".into()),
        other => StoreError::Other(format!("session keyring error {other:?}")),
    }
}

impl SecretStore for KeyringStore {
    fn kind(&self) -> StoreKind {
        self.kind
    }

    fn get(&self, id: &ConnId, kind: SecretKind) -> Result<Option<StoredSecret>, StoreError> {
        let key = match self.ring.search(&key_name(id, kind)) {
            Ok(key) => key,
            Err(e) if key_gone(e) => return Ok(None),
            Err(e) => return Err(map_key_error(e)),
        };
        let mut buf = Zeroizing::new(vec![0u8; BINDING_LEN + MAX_SECRET_LEN + 1]);
        let len = match key.read(&mut buf[..]) {
            Ok(len) => len,
            Err(e) if key_gone(e) => return Ok(None),
            Err(e) => return Err(map_key_error(e)),
        };
        // A payload longer than the buffer is not read at all; `decode` refuses its length.
        if len > buf.len() {
            return Ok(Some(decode(&[])));
        }
        Ok(Some(decode(&buf[..len])))
    }

    fn set(&self, id: &ConnId, kind: SecretKind, secret: &StoredSecret) -> Result<(), StoreError> {
        let value = encode(secret)?;
        let key = self
            .ring
            .add_key(&key_name(id, kind), &value[..])
            .map_err(map_key_error)?;
        if let Err(e) = key.set_perms(possessor_only()) {
            let _ = key.invalidate();
            let _ = self.ring.unlink_key(key);
            return Err(map_key_error(e));
        }
        Ok(())
    }

    /// Invalidate comes before unlink: the kernel refuses to invalidate a key the process does
    /// not possess, and an unlinked key is not possessed.
    fn delete(&self, id: &ConnId, kind: SecretKind) -> Result<(), StoreError> {
        let key = match self.ring.search(&key_name(id, kind)) {
            Ok(key) => key,
            Err(e) if key_gone(e) => return Ok(()),
            Err(e) => return Err(map_key_error(e)),
        };
        match key.invalidate() {
            Ok(()) => {}
            Err(e) if key_gone(e) => return Ok(()),
            Err(e) => return Err(map_key_error(e)),
        }
        // An invalidated key is out of every search; the unlink only tidies the ring.
        let _ = self.ring.unlink_key(key);
        Ok(())
    }
}

/// No secure store on this machine: nothing is kept, every call is [`StoreError::Absent`].
#[derive(Debug)]
pub(crate) struct NoStore;

impl SecretStore for NoStore {
    fn kind(&self) -> StoreKind {
        StoreKind::None
    }

    fn get(&self, _: &ConnId, _: SecretKind) -> Result<Option<StoredSecret>, StoreError> {
        Err(StoreError::Absent)
    }

    fn set(&self, _: &ConnId, _: SecretKind, _: &StoredSecret) -> Result<(), StoreError> {
        Err(StoreError::Absent)
    }

    fn delete(&self, _: &ConnId, _: SecretKind) -> Result<(), StoreError> {
        Err(StoreError::Absent)
    }
}

/// [`open`] with its parts given: the Secret Service is probed first; keyutils is consulted only
/// when the probe says the service is absent.
pub(crate) fn open_with<S, F>(
    make: F,
    limits: Limits,
    rings: impl FnOnce() -> RingChoice,
) -> Arc<dyn SecretStore>
where
    S: Service,
    F: FnOnce() -> S + Send + 'static,
{
    let ss = SecretServiceStore::start(make, limits);
    if ss.call(Op::Probe) != Err(StoreError::Absent) {
        return Arc::new(ss);
    }
    drop(ss);
    match rings() {
        RingChoice::Session(ring) => Arc::new(KeyringStore::new(ring, StoreKind::SessionKeyring)),
        RingChoice::Process(ring) => Arc::new(KeyringStore::new(ring, StoreKind::RunKeyring)),
        RingChoice::None => Arc::new(NoStore),
    }
}

// ---------------------------------------------------------------------------------------------
// Tests only: an in-memory store (never compiled into a build, SEC-S2-5).

/// Which [`MemoryStore`] call.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemOp {
    Get,
    Set,
    Delete,
}

/// An in-memory [`SecretStore`] for tests: values kept encoded as the real stores keep them,
/// every call recorded, any call made to fail. Its `Debug` shows no value.
#[cfg(test)]
pub struct MemoryStore {
    kind: StoreKind,
    state: std::sync::Mutex<MemState>,
    /// Every `get` waits here after it is recorded (see [`MemoryStore::hold_gets`]).
    gets: std::sync::Mutex<()>,
}

#[cfg(test)]
#[derive(Default)]
struct MemState {
    values: HashMap<(ConnId, SecretKind), Zeroizing<Vec<u8>>>,
    fail: HashMap<MemOp, StoreError>,
    calls: Vec<(MemOp, ConnId, SecretKind)>,
}

#[cfg(test)]
impl MemoryStore {
    pub fn new(kind: StoreKind) -> MemoryStore {
        MemoryStore {
            kind,
            state: Default::default(),
            gets: Default::default(),
        }
    }

    /// Makes every later `op` fail with `err` (`None`: they succeed).
    pub fn fail(&self, op: MemOp, err: Option<StoreError>) {
        let mut state = self.lock();
        match err {
            Some(err) => state.fail.insert(op, err),
            None => state.fail.remove(&op),
        };
    }

    /// Holds every `get` after it is recorded until the guard drops, as a keyring waits on its
    /// unlock prompt.
    pub fn hold_gets(&self) -> std::sync::MutexGuard<'_, ()> {
        self.gets.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every call so far, in order.
    pub fn calls(&self) -> Vec<(MemOp, ConnId, SecretKind)> {
        self.lock().calls.clone()
    }

    pub fn holds(&self, id: &ConnId, kind: SecretKind) -> bool {
        self.lock().values.contains_key(&(*id, kind))
    }

    /// Puts a raw value in place, as another program or an older entry could have left it.
    pub fn put_raw(&self, id: &ConnId, kind: SecretKind, value: &[u8]) {
        self.lock()
            .values
            .insert((*id, kind), Zeroizing::new(value.to_vec()));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records the call and answers its configured failure, else hands back the still-held
    /// lock so the caller's change shows together with the record: a test that sees the call
    /// also sees its effect.
    fn begin(
        &self,
        op: MemOp,
        id: &ConnId,
        kind: SecretKind,
    ) -> Result<std::sync::MutexGuard<'_, MemState>, StoreError> {
        let mut state = self.lock();
        state.calls.push((op, *id, kind));
        if let Some(err) = state.fail.get(&op).cloned() {
            return Err(err);
        }
        Ok(state)
    }
}

#[cfg(test)]
impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore")
            .field("kind", &self.kind)
            .field("values", &self.lock().values.len())
            .finish()
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn kind(&self) -> StoreKind {
        self.kind
    }

    fn get(&self, id: &ConnId, kind: SecretKind) -> Result<Option<StoredSecret>, StoreError> {
        // The lock is let go before the hold, so a test can read the calls while a get waits.
        let begun = self.begin(MemOp::Get, id, kind).map(drop);
        drop(self.hold_gets());
        begun?;
        Ok(self.lock().values.get(&(*id, kind)).map(|v| decode(v)))
    }

    fn set(&self, id: &ConnId, kind: SecretKind, secret: &StoredSecret) -> Result<(), StoreError> {
        let mut state = self.begin(MemOp::Set, id, kind)?;
        let value = encode(secret)?;
        state.values.insert((*id, kind), value);
        Ok(())
    }

    fn delete(&self, id: &ConnId, kind: SecretKind) -> Result<(), StoreError> {
        let mut state = self.begin(MemOp::Delete, id, kind)?;
        state.values.remove(&(*id, kind));
        Ok(())
    }
}

#[cfg(test)]
#[path = "secret_store_tests.rs"]
mod tests;
