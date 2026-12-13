//! The saved-connection store: `<state>/ssh-connections`, a TOML file of the user's own.
//!
//! ```toml
//! version = 1
//! pending_delete = ["<id>"]
//!
//! [[connection]]
//! id = "<32 hex>"
//! name = "web-prod"
//! host = "host.example"
//! port = 22
//! user = "deploy"
//! auth = "key"
//! identity_file = "/home/user/.ssh/id_example"
//! start_folder = "/srv/project-a"
//! has_password = false
//! has_passphrase = true
//!
//! [recovery]
//! "<32 hex>" = "ssh-host.example-0123456789abcdef"
//! ```
//!
//! The file never holds a secret or an install id: only whether a secret is kept in the secret
//! store (SEC-S2-2), and, under `[recovery]`, the recovery prefix of the server each entry last
//! connected to (the server's host name and a hash of the helper's install id,
//! [`crate::recovery::place_prefix`]), so that Remove of an entry that is not connected finds its
//! recovery copies. A file without `[recovery]` loads as before; a prefix of another shape or
//! of an id the file does not list is ignored. It is read only when it is the user's own regular file, not writable by
//! group or others, at most 256 KiB and 128 connections; otherwise the whole list is refused
//! with one [`Refused`] reason and the file is never rewritten (SEC-S2-1). Every change re-reads
//! the file under an exclusive `flock` and replaces it with a private temp file, synced and
//! renamed over it, so two windows never lose each other's change and a crash never leaves a
//! half-written file.
//!
//! Every field is checked when it is saved and again when it is loaded (SEC-S2-3): host and user
//! follow the [`Target`] rules, so what reaches ssh are only the words of a validated `Target`
//! ([`target`]). An entry that fails at load is kept as it is and shown as an invalid entry.

use std::collections::BTreeMap;
// place: local-state (vr-ide own state and /proc, never a server path)
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
// place: local-state (vr-ide own state and /proc, never a server path)
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// place: local-state (vr-ide own state and /proc, never a server path)
use rustix::fs::{FlockOperation, OFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::model::{AuthKind, ConnId, SavedConnection, SecretKind};
use crate::recovery::create_private_file;
use crate::ssh::{Target, host_name_ok, user_ok, v6_ok};

/// The store's file name in the state folder.
pub const FILE_NAME: &str = "ssh-connections";
/// The largest store file that is read.
pub const MAX_BYTES: u64 = 256 * 1024;
/// The most connections a store holds.
pub const MAX_ENTRIES: usize = 128;
/// The longest name, in characters.
pub const NAME_MAX: usize = 64;
/// The longest key file or start folder path, in bytes.
pub const PATH_MAX: usize = 4096;
/// The port of a connection whose port field is left empty.
pub const DEFAULT_PORT: u16 = 22;

const VERSION: i64 = 1;
const LOCK_NAME: &str = "ssh-connections.lock";
const TEMP_NAME: &str = ".ssh-connections.tmp";
/// How long a change waits for another window's change. A change holds the lock for one read
/// and one small write, so a longer wait means a stuck holder: the change then ends in
/// [`SaveError::Busy`] rather than freezing the window.
const LOCK_WAIT: Duration = Duration::from_secs(2);
/// Longest sleep between two tries of a held lock.
const LOCK_POLL_MAX: Duration = Duration::from_millis(8);

/// Why the whole store file was not read. The file is left as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A symbolic link (never followed).
    Link,
    /// A folder, a FIFO, a device or anything else that is not a regular file.
    NotRegular,
    /// Owned by another user.
    OtherOwner,
    /// Group or others may write to it (`mode & 0o022`).
    WritableByOthers,
    /// Larger than [`MAX_BYTES`].
    TooLarge,
    /// More than [`MAX_ENTRIES`] connections.
    TooMany,
    /// Not UTF-8 TOML of this layout, another version, or a connection id that is not 32 hex
    /// digits or is there twice.
    NotValid,
    /// The file exists but could not be opened or read (permissions, I/O error, swapped while
    /// it was opened).
    Unreadable,
}

/// A form field, in the form's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Name,
    Host,
    Port,
    User,
    Auth,
    KeyFile,
    StartFolder,
}

/// One failed rule; each kind has its own message in the form (S3-c).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// Longer than 64 characters, blank, starting with `-`, or holding a control, direction or
    /// zero-width character. Empty is a problem only at load (Save takes the host, A5).
    NameBad,
    /// Another connection has this name (letter case ignored).
    NameTaken,
    HostMissing,
    /// Not the [`Target`] host rule.
    HostBad,
    /// An IPv6 address without brackets, or a bracketed text that is not one.
    HostV6,
    /// Not a number from 1 to 65535.
    PortBad,
    /// Not the [`Target`] user rule.
    UserBad,
    /// The file names an unknown sign-in kind.
    AuthBad,
    /// Key sign-in without an absolute key file path (or `~/…` at Save), longer than 4096
    /// bytes, or holding a control character.
    KeyFileBad,
    /// The key file is not a readable regular file on this computer (checked at Save only).
    KeyFileMissing,
    /// The key file ends in `.pub`.
    KeyFilePublic,
    /// Not empty and not an absolute path, longer than 4096 bytes, or holding a control
    /// character.
    StartFolderBad,
}

impl Problem {
    /// The field the problem is shown under.
    pub fn field(self) -> Field {
        match self {
            Problem::NameBad | Problem::NameTaken => Field::Name,
            Problem::HostMissing | Problem::HostBad | Problem::HostV6 => Field::Host,
            Problem::PortBad => Field::Port,
            Problem::UserBad => Field::User,
            Problem::AuthBad => Field::Auth,
            Problem::KeyFileBad | Problem::KeyFileMissing | Problem::KeyFilePublic => {
                Field::KeyFile
            }
            Problem::StartFolderBad => Field::StartFolder,
        }
    }
}

/// The sign-in choice of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthChoice {
    #[default]
    Default,
    Password,
    Key,
}

/// A connection as text, as the form holds it (and as an entry that failed at load is shown).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Draft {
    /// Empty takes the host at Save (A5).
    pub name: String,
    /// An IPv6 address in brackets: `[2001:db8::1]`.
    pub host: String,
    /// Empty is [`DEFAULT_PORT`] at Save.
    pub port: String,
    /// Empty: ssh's own choice.
    pub user: String,
    pub auth: AuthChoice,
    /// Used for [`AuthChoice::Key`] only; `~/…` is expanded at Save.
    pub identity_file: String,
    /// Empty: the remote home folder.
    pub start_folder: String,
    pub has_password: bool,
    pub has_passphrase: bool,
}

impl Draft {
    /// The form's text of a saved connection (Edit).
    pub fn of(c: &SavedConnection) -> Draft {
        let (auth, identity_file) = match &c.auth {
            AuthKind::Default => (AuthChoice::Default, String::new()),
            AuthKind::Password => (AuthChoice::Password, String::new()),
            AuthKind::Key { identity } => (AuthChoice::Key, path_text(identity)),
        };
        Draft {
            name: c.name.clone(),
            host: c.host.clone(),
            port: c.port.to_string(),
            user: c.user.clone().unwrap_or_default(),
            auth,
            identity_file,
            start_folder: c.start_folder.as_deref().map(path_text).unwrap_or_default(),
            has_password: c.has_password,
            has_passphrase: c.has_passphrase,
        }
    }
}

/// One connection of the list: valid, or failed at load with its problems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: ConnId,
    /// The connection, or the problems of an entry that failed at load (it never connects).
    pub conn: Result<SavedConnection, Vec<Problem>>,
    /// The entry as text, for the form (an invalid entry opens with its fields as loaded).
    pub draft: Draft,
}

impl Entry {
    pub fn name(&self) -> &str {
        &self.draft.name
    }
}

/// The store's content.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct List {
    pub entries: Vec<Entry>,
    /// Ids whose secrets are still to be deleted (SEC-S2-10), retried at each start.
    pub pending_delete: Vec<ConnId>,
}

impl List {
    pub fn get(&self, id: &ConnId) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == *id)
    }

    /// Whether another entry than `except` has `name`, letter case ignored.
    fn name_taken(&self, name: &str, except: Option<ConnId>) -> bool {
        let name = name.to_lowercase();
        self.entries
            .iter()
            .any(|e| Some(e.id) != except && e.name().to_lowercase() == name)
    }
}

/// A saved entry and the list it is part of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub conn: SavedConnection,
    pub list: List,
}

/// Why a change was not written. Nothing was written in every case.
#[derive(Debug)]
pub enum SaveError {
    /// The file is refused at load: it is never rewritten.
    Refused(Refused),
    Invalid(Vec<Problem>),
    /// Already [`MAX_ENTRIES`] connections.
    Full,
    /// The new file would be larger than [`MAX_BYTES`].
    TooLarge,
    /// The entry is not in the store: another window removed it.
    Gone,
    /// Another window held the store's lock for longer than the wait.
    Busy,
    Io(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> SaveError {
        SaveError::Io(e)
    }
}

/// The ssh target of a saved connection: the only source of its ssh target words, built by
/// [`Target::parse`] from the validated fields (`-p <port> [user@]host`).
pub fn target(c: &SavedConnection) -> Option<Target> {
    let text = match &c.user {
        Some(u) => format!("{u}@{}:{}", c.host, c.port),
        None => format!("{}:{}", c.host, c.port),
    };
    Target::parse(&text)
}

/// Checks `draft` the way [`Store::save`] does, against `list` (the entry `id` is the one being
/// edited; `None` adds one). `home` expands a key file written as `~/…`.
pub fn check(
    draft: &Draft,
    id: Option<ConnId>,
    list: &List,
    home: &Path,
) -> Result<(), Vec<Problem>> {
    validate(draft, Mode::Save { home }, Some((list, id))).map(drop)
}

/// The connection [`Store::save`] writes for `draft` as the entry `id`, read the same way: an
/// empty port is 22, an empty user is ssh's choice, a key file `~/…` is expanded with `home`
/// and an empty name is the host (without the ` (n)` suffix a taken name gets from the list).
/// The draft's problems as [`check`] lists them, apart from a name another entry has.
pub fn resolve(draft: &Draft, id: ConnId, home: &Path) -> Result<SavedConnection, Vec<Problem>> {
    let valid = validate(draft, Mode::Save { home }, None)?;
    Ok(SavedConnection {
        id,
        name: valid.name.unwrap_or_else(|| valid.host.clone()),
        host: valid.host,
        port: valid.port,
        user: valid.user,
        auth: valid.auth,
        start_folder: valid.start_folder,
        has_password: valid.has_password,
        has_passphrase: valid.has_passphrase,
    })
}

/// The store of one state folder.
#[derive(Debug, Clone)]
pub struct Store {
    file: PathBuf,
    lock: PathBuf,
    wait: Duration,
}

impl Store {
    /// The store at `<state>/ssh-connections`.
    pub fn new(state: &Path) -> Store {
        Store {
            file: state.join(FILE_NAME),
            lock: state.join(LOCK_NAME),
            wait: LOCK_WAIT,
        }
    }

    /// The store file.
    pub fn path(&self) -> &Path {
        &self.file
    }

    /// The list; empty when the file does not exist yet. A refused file is left untouched.
    pub fn load(&self) -> Result<List, Refused> {
        Ok(self.read()?.map(|(_, list)| list).unwrap_or_default())
    }

    /// Saves `draft` as the entry `id`, or as a new entry with a new id when `id` is `None`.
    /// An empty name takes the host, with ` (2)`, ` (3)`, … when that name is taken (A5); a
    /// typed name another entry has is [`Problem::NameTaken`]. `home` expands a key file
    /// written as `~/…`.
    pub fn save(&self, id: Option<ConnId>, draft: &Draft, home: &Path) -> Result<Saved, SaveError> {
        let (conn, list) = self.change(|data, list| {
            let valid = validate(draft, Mode::Save { home }, Some((list, id)))
                .map_err(SaveError::Invalid)?;
            let name = match valid.name {
                Some(name) => name,
                None => unique_name(&valid.host, |n| list.name_taken(n, id)),
            };
            let id = match id {
                Some(id) if list.get(&id).is_some() => id,
                Some(_) => return Err(SaveError::Gone),
                None if list.entries.len() >= MAX_ENTRIES => return Err(SaveError::Full),
                None => new_id(list)?,
            };
            let conn = SavedConnection {
                id,
                name,
                host: valid.host,
                port: valid.port,
                user: valid.user,
                auth: valid.auth,
                start_folder: valid.start_folder,
                has_password: valid.has_password,
                has_passphrase: valid.has_passphrase,
            };
            let entry = file_entry(&conn);
            match data.connections.iter_mut().find(|e| e.id == id.to_string()) {
                Some(slot) => *slot = entry,
                None => data.connections.push(entry),
            }
            Ok(conn)
        })?;
        Ok(Saved { conn, list })
    }

    /// Takes the entry `id` and its recovery prefix out (nothing to do when it is not there).
    /// With `pending`, the id joins `pending_delete` in the same write: its secrets are still to
    /// be deleted.
    pub fn remove(&self, id: ConnId, pending: bool) -> Result<List, SaveError> {
        let text = id.to_string();
        self.change(|data, _| {
            data.connections.retain(|e| e.id != text);
            data.recovery.remove(&text);
            if pending && !data.pending_delete.contains(&text) {
                data.pending_delete.push(text.clone());
            }
            Ok(())
        })
        .map(|((), list)| list)
    }

    /// Takes `id` off `pending_delete`: its secrets are deleted.
    pub fn pending_done(&self, id: ConnId) -> Result<List, SaveError> {
        let text = id.to_string();
        self.change(|data, _| {
            data.pending_delete.retain(|p| *p != text);
            Ok(())
        })
        .map(|((), list)| list)
    }

    /// Records whether the secret store holds the entry's password or passphrase.
    pub fn set_secret_flag(
        &self,
        id: ConnId,
        kind: SecretKind,
        has: bool,
    ) -> Result<List, SaveError> {
        let text = id.to_string();
        self.change(|data, _| {
            let entry = data
                .connections
                .iter_mut()
                .find(|e| e.id == text)
                .ok_or(SaveError::Gone)?;
            match kind {
                SecretKind::Password => entry.has_password = has,
                SecretKind::Passphrase => entry.has_passphrase = has,
            }
            Ok(())
        })
        .map(|((), list)| list)
    }

    /// The recovery prefix saved with each entry of the file: only an entry the file lists,
    /// only a prefix of the shape [`crate::recovery::place_prefix`] makes ([`prefix_ok`]).
    /// Empty when the file is missing or refused.
    pub fn recovery_prefixes(&self) -> Vec<(ConnId, String)> {
        let Ok(Some((data, list))) = self.read() else {
            return Vec::new();
        };
        (data.recovery.iter())
            .filter(|(_, p)| prefix_ok(p))
            .filter_map(|(id, p)| Some((id.parse::<ConnId>().ok()?, p.clone())))
            .filter(|(id, _)| list.get(id).is_some())
            .collect()
    }

    /// Saves `prefix` as the recovery prefix of entry `id` (the server it connected to). No
    /// write when it is already saved; a prefix of another shape is never written.
    pub fn set_recovery_prefix(&self, id: ConnId, prefix: &str) -> Result<(), SaveError> {
        if !prefix_ok(prefix) {
            return Err(SaveError::Invalid(Vec::new()));
        }
        if (self.recovery_prefixes().iter()).any(|(i, p)| *i == id && p == prefix) {
            return Ok(());
        }
        let text = id.to_string();
        self.change(|data, list| {
            if list.get(&id).is_none() {
                return Err(SaveError::Gone);
            }
            data.recovery.insert(text, prefix.to_string());
            Ok(())
        })
        .map(drop)
    }

    /// Reads the file, then runs `f` on its content and writes the result, all under the lock,
    /// so a change another window made meanwhile is part of what `f` sees. Nothing is written
    /// when `f` fails, the file is refused or the result would be too large.
    fn change<T>(
        &self,
        f: impl FnOnce(&mut FileData, &List) -> Result<T, SaveError>,
    ) -> Result<(T, List), SaveError> {
        self.with_lock(|| {
            let (mut data, list) = match self.read() {
                Ok(Some(read)) => read,
                Ok(None) => (FileData::default(), List::default()),
                Err(r) => return Err(SaveError::Refused(r)),
            };
            let out = f(&mut data, &list)?;
            let body = toml::to_string(&data).map_err(io::Error::other)?;
            if body.len() as u64 > MAX_BYTES {
                return Err(SaveError::TooLarge);
            }
            let list = to_list(&data).map_err(SaveError::Refused)?;
            self.write(body.as_bytes())?;
            Ok((out, list))
        })
    }

    /// The file's content and list, `None` when it does not exist.
    fn read(&self) -> Result<Option<(FileData, List)>, Refused> {
        self.read_with(&|| {})
    }

    /// [`Store::read`], running `between` after the first look at the file and before it is
    /// opened (the point a concurrent save can replace the file).
    fn read_with(&self, between: &dyn Fn()) -> Result<Option<(FileData, List)>, Refused> {
        // place: local-state (vr-ide own state and /proc, never a server path)
        let meta = match std::fs::symlink_metadata(&self.file) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Refused::Unreadable),
        };
        refused(&meta)?;
        between();
        let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        // place: local-state (vr-ide own state and /proc, never a server path)
        let mut f = match OpenOptions::new()
            .read(true)
            .custom_flags(flags.bits() as i32)
            .open(&self.file)
        {
            Ok(f) => f,
            Err(e) if e.raw_os_error() == Some(Errno::LOOP.raw_os_error()) => {
                return Err(Refused::Link);
            }
            Err(_) => return Err(Refused::Unreadable),
        };
        // The checks hold for what was opened; a save may have replaced the file since the first
        // look, which is no reason to refuse a valid file.
        // place: local-state (vr-ide own state and /proc, never a server path)
        let opened = f.metadata().map_err(|_| Refused::Unreadable)?;
        refused(&opened)?;
        let mut bytes = Vec::new();
        (&mut f)
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Refused::Unreadable)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Refused::TooLarge);
        }
        let text = String::from_utf8(bytes).map_err(|_| Refused::NotValid)?;
        let data: FileData = toml::from_str(&text).map_err(|_| Refused::NotValid)?;
        if data.version != VERSION {
            return Err(Refused::NotValid);
        }
        let list = to_list(&data)?;
        Ok(Some((data, list)))
    }

    /// Replaces the file with `body`: a private temp file in the same folder (so the rename never
    /// crosses file systems), synced, renamed over the file (a link there is replaced, never
    /// written through), then the folder is synced. Called under the lock only, which makes this
    /// the only writer: one temp name serves, and a temp left by a run that died before its
    /// rename is removed first.
    fn write(&self, body: &[u8]) -> io::Result<()> {
        let dir = self.folder()?;
        let tmp = dir.join(TEMP_NAME);
        // place: local-state (vr-ide own state and /proc, never a server path)
        let _ = std::fs::remove_file(&tmp);
        let done = (|| {
            let mut f = create_private_file(&tmp)?;
            f.write_all(body)?;
            f.sync_all()?;
            #[cfg(test)]
            if FAIL_BEFORE_RENAME.with(std::cell::Cell::get) {
                return Err(io::Error::other("test: stopped before the rename"));
            }
            // place: local-state (vr-ide own state and /proc, never a server path)
            std::fs::rename(&tmp, &self.file)
        })();
        if done.is_err() {
            // place: local-state (vr-ide own state and /proc, never a server path)
            let _ = std::fs::remove_file(&tmp);
        }
        done?;
        // place: local-state (vr-ide own state and /proc, never a server path)
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    }

    /// The state folder: created 0700 when missing, made 0700 when open, refused when a link.
    fn folder(&self) -> io::Result<&Path> {
        let dir = self
            .file
            .parent()
            .ok_or_else(|| io::Error::other("the store file has no folder"))?;
        crate::session::private_dir(dir)?;
        Ok(dir)
    }

    /// Runs `f` while holding the exclusive lock of the store (on its own file, which is never
    /// replaced), waiting at most `self.wait` for another holder; then [`SaveError::Busy`] and
    /// `f` does not run. The lock goes when the file is closed: on return, on a panic in `f`,
    /// and by the kernel for a process that dies holding it; the descriptor is close-on-exec.
    fn with_lock<T>(&self, f: impl FnOnce() -> Result<T, SaveError>) -> Result<T, SaveError> {
        self.folder()?;
        // place: local-state (vr-ide own state and /proc, never a server path)
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
            .open(&self.lock)?;
        // place: local-state (vr-ide own state and /proc, never a server path)
        let m = lock.metadata()?;
        // place: local-state (vr-ide own state and /proc, never a server path)
        if !m.file_type().is_file() || m.uid() != own_uid() {
            return Err(SaveError::Io(io::Error::other(
                "the store's lock file is not your own regular file",
            )));
        }
        take(&lock, self.wait)?;
        let out = f();
        drop(lock);
        out
    }

    /// The same store with another lock wait (tests).
    #[cfg(test)]
    pub(crate) fn with_wait(mut self, wait: Duration) -> Store {
        self.wait = wait;
        self
    }
}

/// Takes the exclusive `flock` of `lock`, trying again with a growing sleep until `wait` ends.
fn take(lock: &File, wait: Duration) -> Result<(), SaveError> {
    let deadline = Instant::now() + wait;
    let mut sleep = Duration::from_millis(1);
    loop {
        // place: local-state (vr-ide own state and /proc, never a server path)
        match rustix::fs::flock(lock, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(()),
            Err(Errno::INTR) => {}
            Err(Errno::WOULDBLOCK) => {
                let now = Instant::now();
                if now >= deadline {
                    return Err(SaveError::Busy);
                }
                std::thread::sleep(sleep.min(deadline - now));
                sleep = (sleep * 2).min(LOCK_POLL_MAX);
            }
            Err(e) => return Err(SaveError::Io(e.into())),
        }
    }
}

fn refused(m: &Metadata) -> Result<(), Refused> {
    let kind = m.file_type();
    if kind.is_symlink() {
        Err(Refused::Link)
    // place: local-state (vr-ide own state and /proc, never a server path)
    } else if !kind.is_file() {
        Err(Refused::NotRegular)
    } else if m.uid() != own_uid() {
        Err(Refused::OtherOwner)
    } else if m.mode() & 0o022 != 0 {
        Err(Refused::WritableByOthers)
    } else if m.len() > MAX_BYTES {
        Err(Refused::TooLarge)
    } else {
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// The uid a file must have (tests: a foreign owner without `chown`).
    pub(crate) static TEST_UID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// Makes the writes of this thread fail after the temp file is synced, before the rename.
    pub(crate) static FAIL_BEFORE_RENAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn own_uid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = TEST_UID.with(std::cell::Cell::get) {
        return uid;
    }
    rustix::process::getuid().as_raw()
}

/// The file's layout.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct FileData {
    pub(crate) version: i64,
    #[serde(default)]
    pub(crate) pending_delete: Vec<String>,
    #[serde(default, rename = "connection")]
    pub(crate) connections: Vec<FileEntry>,
    /// Entry id → recovery prefix of the server it last connected to. A value that is not text
    /// is left out, as a text of another shape is ([`prefix_ok`]): the file still loads.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "text_values"
    )]
    pub(crate) recovery: BTreeMap<String, String>,
}

/// The `[recovery]` table's text values; a value of another type (a number, a table) is
/// dropped, never a reason to refuse the file.
fn text_values<'de, D>(d: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let table = BTreeMap::<String, toml::Value>::deserialize(d)?;
    Ok((table.into_iter())
        .filter_map(|(k, v)| match v {
            toml::Value::String(s) => Some((k, s)),
            _ => None,
        })
        .collect())
}

impl Default for FileData {
    fn default() -> FileData {
        FileData {
            version: VERSION,
            pending_delete: Vec::new(),
            connections: Vec::new(),
            recovery: BTreeMap::new(),
        }
    }
}

/// The shape of a recovery prefix ([`crate::recovery::place_prefix`]): `ssh-`, a host of 1 to
/// 32 bytes of letters, digits, `.`, `-` and `_`, then `-` and 16 lowercase hex digits. Any
/// other text could match copies that are not this server's, so it is never used.
pub(crate) fn prefix_ok(p: &str) -> bool {
    let Some(rest) = p.strip_prefix("ssh-") else {
        return false;
    };
    let Some((host, hash)) = rest.rsplit_once('-') else {
        return false;
    };
    !host.is_empty()
        && host.len() <= 32
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && hash.len() == 16
        && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// One `[[connection]]` table. A missing field reads as empty and fails validation, so the
/// entry shows as invalid instead of the whole list being refused.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct FileEntry {
    #[serde(default)]
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) host: String,
    #[serde(default)]
    pub(crate) port: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) user: Option<String>,
    #[serde(default)]
    pub(crate) auth: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) identity_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) start_folder: Option<String>,
    #[serde(default)]
    pub(crate) has_password: bool,
    #[serde(default)]
    pub(crate) has_passphrase: bool,
}

fn file_entry(c: &SavedConnection) -> FileEntry {
    let (auth, identity_file) = match &c.auth {
        AuthKind::Default => ("default", None),
        AuthKind::Password => ("password", None),
        AuthKind::Key { identity } => ("key", Some(path_text(identity))),
    };
    FileEntry {
        id: c.id.to_string(),
        name: c.name.clone(),
        host: c.host.clone(),
        port: i64::from(c.port),
        user: c.user.clone(),
        auth: auth.to_string(),
        identity_file,
        start_folder: c.start_folder.as_deref().map(path_text),
        has_password: c.has_password,
        has_passphrase: c.has_passphrase,
    }
}

/// The list of the file's content: every id must be 32 hex digits and unique, or the file is
/// not a valid list; each entry is validated on its own.
fn to_list(data: &FileData) -> Result<List, Refused> {
    if data.connections.len() > MAX_ENTRIES {
        return Err(Refused::TooMany);
    }
    let mut entries: Vec<Entry> = Vec::with_capacity(data.connections.len());
    for file in &data.connections {
        let id: ConnId = file.id.parse().map_err(|_| Refused::NotValid)?;
        if entries.iter().any(|e| e.id == id) {
            return Err(Refused::NotValid);
        }
        let (draft, auth_ok) = loaded_draft(file);
        let conn = match validate(&draft, Mode::Load, None) {
            Ok(v) if auth_ok => Ok(SavedConnection {
                id,
                name: v.name.unwrap_or_default(),
                host: v.host,
                port: v.port,
                user: v.user,
                auth: v.auth,
                start_folder: v.start_folder,
                has_password: v.has_password,
                has_passphrase: v.has_passphrase,
            }),
            Ok(_) => Err(vec![Problem::AuthBad]),
            Err(mut problems) => {
                if !auth_ok {
                    problems.push(Problem::AuthBad);
                    problems.sort_by_key(|p| p.field());
                }
                Err(problems)
            }
        };
        entries.push(Entry { id, conn, draft });
    }
    let pending_delete = data
        .pending_delete
        .iter()
        .map(|p| p.parse::<ConnId>().map_err(|_| Refused::NotValid))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(List {
        entries,
        pending_delete,
    })
}

/// The form text of a table, and whether its sign-in kind is a known one.
fn loaded_draft(file: &FileEntry) -> (Draft, bool) {
    let (auth, auth_ok) = match file.auth.as_str() {
        "default" => (AuthChoice::Default, true),
        "password" => (AuthChoice::Password, true),
        "key" => (AuthChoice::Key, true),
        _ => (AuthChoice::Default, false),
    };
    let draft = Draft {
        name: file.name.clone(),
        host: file.host.clone(),
        port: file.port.to_string(),
        user: file.user.clone().unwrap_or_default(),
        auth,
        identity_file: file.identity_file.clone().unwrap_or_default(),
        start_folder: file.start_folder.clone().unwrap_or_default(),
        has_password: file.has_password,
        has_passphrase: file.has_passphrase,
    };
    (draft, auth_ok)
}

#[derive(Clone, Copy)]
enum Mode<'a> {
    /// The form's Save: an empty name and an empty port take their defaults, `~/` is expanded
    /// in the key file, and the key file must be on this computer.
    Save { home: &'a Path },
    /// A table of the file: exactly what Save wrote, nothing filled in.
    Load,
}

/// The checked fields of a connection, without its id.
struct Valid {
    /// `None`: Save takes the host (A5).
    name: Option<String>,
    host: String,
    port: u16,
    user: Option<String>,
    auth: AuthKind,
    start_folder: Option<PathBuf>,
    has_password: bool,
    has_passphrase: bool,
}

/// Checks every field of `draft` and lists every problem in the form's field order. `names`:
/// the list a typed name must be new in, and the entry being edited.
fn validate(
    draft: &Draft,
    mode: Mode<'_>,
    names: Option<(&List, Option<ConnId>)>,
) -> Result<Valid, Vec<Problem>> {
    let mut problems = Vec::new();
    let save = matches!(mode, Mode::Save { .. });

    let name = if draft.name.is_empty() && save {
        None
    } else if !name_ok(&draft.name) {
        problems.push(Problem::NameBad);
        None
    } else if names.is_some_and(|(list, id)| list.name_taken(&draft.name, id)) {
        problems.push(Problem::NameTaken);
        None
    } else {
        Some(draft.name.clone())
    };

    if let Some(p) = host_problem(&draft.host) {
        problems.push(p);
    }

    let port = if draft.port.is_empty() && save {
        Some(DEFAULT_PORT)
    } else {
        port_value(&draft.port)
    };
    if port.is_none() {
        problems.push(Problem::PortBad);
    }

    let user = (!draft.user.is_empty()).then(|| draft.user.clone());
    if user.as_deref().is_some_and(|u| !user_ok(u)) {
        problems.push(Problem::UserBad);
    }

    let auth = match draft.auth {
        AuthChoice::Default => Some(AuthKind::Default),
        AuthChoice::Password => Some(AuthKind::Password),
        AuthChoice::Key => match key_file(&draft.identity_file, mode) {
            Ok(identity) => Some(AuthKind::Key { identity }),
            Err(p) => {
                problems.push(p);
                None
            }
        },
    };

    let start_folder = if draft.start_folder.is_empty() {
        None
    } else if path_ok(&draft.start_folder) {
        Some(PathBuf::from(&draft.start_folder))
    } else {
        problems.push(Problem::StartFolderBad);
        None
    };

    match (port, auth) {
        (Some(port), Some(auth)) if problems.is_empty() => Ok(Valid {
            name,
            host: draft.host.clone(),
            port,
            user,
            has_password: draft.has_password && auth == AuthKind::Password,
            has_passphrase: draft.has_passphrase && matches!(auth, AuthKind::Key { .. }),
            auth,
            start_folder,
        }),
        _ => Err(problems),
    }
}

/// 1-64 characters, not blank, not starting with `-`, without control, direction or
/// zero-width characters.
fn name_ok(name: &str) -> bool {
    !name.trim().is_empty()
        && !name.starts_with('-')
        && name.chars().count() <= NAME_MAX
        && !name.chars().any(hidden_char)
}

/// Control, direction, zero-width and other Default_Ignorable_Code_Point characters: what the
/// screen would act on or not draw.
fn hidden_char(c: char) -> bool {
    c.is_control()
        || crate::ui::safe_text::is_unsafe_char(c)
        || matches!(c,
            '\u{00ad}'
            | '\u{200b}'..='\u{200d}'
            | '\u{034f}'
            | '\u{061c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fff8}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

fn host_problem(host: &str) -> Option<Problem> {
    if host.is_empty() {
        return Some(Problem::HostMissing);
    }
    if let Some(inner) = host.strip_prefix('[') {
        let ok = inner.strip_suffix(']').is_some_and(v6_ok);
        return (!ok).then_some(Problem::HostV6);
    }
    if host_name_ok(host) {
        None
    } else if host.contains(':') && host.parse::<std::net::Ipv6Addr>().is_ok() {
        Some(Problem::HostV6)
    } else {
        Some(Problem::HostBad)
    }
}

/// 1-5 ASCII digits naming a port from 1 to 65535.
fn port_value(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 5 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|&p| p > 0)
}

/// The key file as an absolute path: at Save `~/…` is expanded with the home folder and the
/// file must be a readable regular file of this computer; at load it must already be absolute.
fn key_file(text: &str, mode: Mode<'_>) -> Result<PathBuf, Problem> {
    let path = match (text.strip_prefix("~/"), mode) {
        (Some(rest), Mode::Save { home }) => home.join(rest),
        _ => PathBuf::from(text),
    };
    let Some(shown) = path.to_str() else {
        return Err(Problem::KeyFileBad);
    };
    if !path_ok(shown) {
        return Err(Problem::KeyFileBad);
    }
    if shown.ends_with(".pub") {
        return Err(Problem::KeyFilePublic);
    }
    if let Mode::Save { .. } = mode {
        key_on_disk(&path)?;
    }
    Ok(path)
}

/// A readable regular file (a link to one is followed). It is opened non-blocking only after
/// it is seen to be a regular file, so a FIFO or a device in its place never hangs the check.
fn key_on_disk(path: &Path) -> Result<(), Problem> {
    // place: local-state (vr-ide own state and /proc, never a server path)
    let regular = std::fs::metadata(path).is_ok_and(|m| m.file_type().is_file());
    let readable = regular
        // place: local-state (vr-ide own state and /proc, never a server path)
        && OpenOptions::new()
            .read(true)
            .custom_flags((OFlags::NONBLOCK | OFlags::CLOEXEC).bits() as i32)
            .open(path)
            // place: local-state (vr-ide own state and /proc, never a server path)
            .is_ok_and(|f| f.metadata().is_ok_and(|m| m.file_type().is_file()));
    if readable {
        Ok(())
    } else {
        Err(Problem::KeyFileMissing)
    }
}

/// An absolute path of at most 4096 bytes without control, direction or zero-width characters.
fn path_ok(text: &str) -> bool {
    text.starts_with('/') && text.len() <= PATH_MAX && !text.chars().any(hidden_char)
}

/// A path the store wrote: always UTF-8, since it was validated from text.
fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `base`, or `base (n)` with the smallest free `n` from 2, with `base` cut so the name stays
/// within [`NAME_MAX`] characters. The candidates differ from each other, so each name of a list
/// of at most [`MAX_ENTRIES`] takes at most one of them: one of the first `MAX_ENTRIES + 1` is
/// always free, and the search stops there.
fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let candidate = |n: usize| {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let room = NAME_MAX - suffix.chars().count();
        base.chars()
            .take(room)
            .chain(suffix.chars())
            .collect::<String>()
    };
    (1..=MAX_ENTRIES + 1)
        .map(candidate)
        .find(|name| !taken(name))
        .unwrap_or_else(|| candidate(MAX_ENTRIES + 2))
}

/// A random id that no entry and no pending delete has (SEC-S2-4).
fn new_id(list: &List) -> io::Result<ConnId> {
    loop {
        let id = ConnId::random()?;
        if list.get(&id).is_none() && !list.pending_delete.contains(&id) {
            return Ok(id);
        }
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
