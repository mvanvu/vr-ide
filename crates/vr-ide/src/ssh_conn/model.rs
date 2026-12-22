//! The contract of saved SSH connections: entries, secrets, states, events and actions.
//!
//! Every other `ssh_conn` module and every screen is written against these types. A secret is
//! the [`Secret`] type only: it prints as `Secret(***)`, cannot be copied, displayed or
//! serialized, and is wiped from memory when dropped (SEC-S2-2, SEC-S2-8).
//!
//! `Secret` does not implement `Serialize`:
//!
//! ```compile_fail
//! fn needs_serialize<T: serde::Serialize>() {}
//! needs_serialize::<vr_ide::ssh_conn::model::Secret>();
//! ```
//!
//! The same probe passes for a type that does implement it, so the failure above comes from
//! `Secret` and not from a wrong path:
//!
//! ```
//! fn needs_serialize<T: serde::Serialize>() {}
//! needs_serialize::<String>();
//! ```
//!
//! `Secret` is not `Clone` either:
//!
//! ```compile_fail
//! fn needs_clone<T: Clone>() {}
//! needs_clone::<vr_ide::ssh_conn::model::Secret>();
//! ```
//!
//! The same probe passes for a type of this module, and a `Secret` is built through the same path:
//!
//! ```
//! fn needs_clone<T: Clone>() {}
//! needs_clone::<vr_ide::ssh_conn::model::ConnId>();
//! let s = vr_ide::ssh_conn::model::Secret::new(b"x".to_vec());
//! assert_eq!(format!("{s:?}"), "Secret(***)");
//! ```

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use vr_core::place::PlaceId;
use zeroize::Zeroizing;

/// The id of one saved connection: 16 random bytes, written as 32 lowercase hex digits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnId(pub [u8; 16]);

impl ConnId {
    /// A new random id from the operating system's random source.
    pub fn random() -> std::io::Result<ConnId> {
        let mut bytes = [0u8; 16];
        let mut filled = 0;
        while filled < bytes.len() {
            let n = rustix::rand::getrandom(
                &mut bytes[filled..],
                rustix::rand::GetRandomFlags::empty(),
            )
            .map_err(std::io::Error::from)?;
            filled += n;
        }
        Ok(ConnId(bytes))
    }
}

impl fmt::Display for ConnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ConnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ConnId({self})")
    }
}

/// The text is not 32 lowercase hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadConnId;

impl fmt::Display for BadConnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a connection id is 32 lowercase hex digits")
    }
}

impl std::error::Error for BadConnId {}

impl FromStr for ConnId {
    type Err = BadConnId;

    /// Exactly 32 digits of `0-9a-f`: no sign, no space, no upper case.
    fn from_str(s: &str) -> Result<ConnId, BadConnId> {
        let digits = s.as_bytes();
        if digits.len() != 32 {
            return Err(BadConnId);
        }
        let mut bytes = [0u8; 16];
        for (i, slot) in bytes.iter_mut().enumerate() {
            let hi = hex_value(digits[2 * i]).ok_or(BadConnId)?;
            let lo = hex_value(digits[2 * i + 1]).ok_or(BadConnId)?;
            *slot = hi << 4 | lo;
        }
        Ok(ConnId(bytes))
    }
}

fn hex_value(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// How a connection logs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthKind {
    /// ssh's own choice (agent, default keys, config).
    Default,
    Password,
    /// A private key file (absolute path).
    Key {
        identity: PathBuf,
    },
}

/// Which secret of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKind {
    Password,
    Passphrase,
}

/// One saved connection as the store holds it. Never a secret, only whether one is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedConnection {
    pub id: ConnId,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub auth: AuthKind,
    pub start_folder: Option<PathBuf>,
    pub has_password: bool,
    pub has_passphrase: bool,
}

/// A password or passphrase: wiped on drop, printed as `Secret(***)`, no `Clone`, `Display`
/// or `Serialize`.
pub struct Secret(Zeroizing<Vec<u8>>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Secret {
        Secret(Zeroizing::new(bytes))
    }

    /// The secret's bytes; the only way to read them.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// A secret as kept in the secret store: the binding digest of the entry it belongs to, then the
/// secret itself.
#[derive(Debug)]
pub struct StoredSecret {
    pub binding: [u8; 32],
    pub secret: Secret,
}

/// Which backend holds the secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreKind {
    SecretService,
    /// The login session's keyring (keyutils).
    SessionKeyring,
    /// The process keyring: gone when vr-ide ends.
    RunKeyring,
    None,
}

/// Why the secret store did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Locked,
    Denied,
    Timeout,
    Absent,
    /// Anything else; the text is sanitized and never holds a secret.
    Other(String),
}

/// The keyring of this machine. Implementations are the Secret Service, the session keyring and
/// (tests only) an in-memory store.
pub trait SecretStore: Send + Sync {
    fn kind(&self) -> StoreKind;
    fn get(&self, id: &ConnId, kind: SecretKind) -> Result<Option<StoredSecret>, StoreError>;
    fn set(&self, id: &ConnId, kind: SecretKind, secret: &StoredSecret) -> Result<(), StoreError>;
    fn delete(&self, id: &ConnId, kind: SecretKind) -> Result<(), StoreError>;
}

/// What a connection that is working on something shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Connecting,
    HostKey,
    Keyring,
    Copying {
        percent: u8,
    },
    StartingHelper,
    /// A reconnect after a drop, once the user agreed: try `n` of 3.
    Reconnecting {
        n: u8,
    },
}

/// Which login answer ssh rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    Password,
    Key,
    Passphrase,
}

/// Why a connection is not up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    Offline,
    Rejected(Rejected),
    HostKeyUnknown,
    HostKeyChanged {
        hint: String,
    },
    /// The host's SSHFP record in DNS does not match the key it sent (ssh's own warning) and
    /// known_hosts holds no other key for the host: blocking, with no known_hosts line to
    /// remove. A changed known_hosts key is `HostKeyChanged`, whatever the SSHFP record says.
    HostKeyDnsMismatch,
    HostKeyCheckFailed,
    KeyringLocked,
    SecretMismatch(SecretKind),
    InvalidEntry,
    SshTooOld {
        version: Option<String>,
    },
    OtherWindow,
    NeedsInput {
        jump: bool,
    },
    /// The saved entry was edited since the connect, so its reconnect, or the connect while it
    /// still ran, had no sign-in to give; the server the edit names was not asked.
    Edited,
    /// A reconnect found no stored secret for the server's password or passphrase prompt.
    NoSecret(SecretKind),
    Unreachable,
    NoKeyring,
    /// `detail`: vr-ide's own text of the error (one sanitized line, at most 512 bytes), the
    /// body of its Details; ssh's output stays in [`ConnState::Failed`]'s `details`.
    ServerNotSupported {
        detail: Option<String>,
    },
    /// `detail`: as for [`Fail::ServerNotSupported`].
    HelperFailed {
        detail: Option<String>,
    },
}

/// The state of one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnState {
    Idle,
    Busy(Busy),
    Connected {
        place: PlaceId,
    },
    /// `details`: at most 512 bytes, sanitized, one line.
    Failed {
        fail: Fail,
        details: Option<String>,
    },
}

/// What an explorer row of a connection can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshAction {
    Add,
    Connect,
    Retry,
    Stop,
    Disconnect,
    NewTerminal,
    Edit,
    Details,
    Remove,
}

/// Every action, in menu order.
pub const ALL_ACTIONS: [SshAction; 9] = [
    SshAction::Add,
    SshAction::Connect,
    SshAction::Retry,
    SshAction::Stop,
    SshAction::Disconnect,
    SshAction::NewTerminal,
    SshAction::Edit,
    SshAction::Details,
    SshAction::Remove,
];

/// Who started a connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    User,
    Automatic,
}

/// Why a secret is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskWhy {
    Session,
    Run,
    Locked,
    KeyringAfterMismatch,
}

/// What a successful connection test found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestOk {
    pub user: String,
    pub host: String,
    pub root_warning: bool,
}

/// A short message shown once (the screens own the text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Saved,
    Removed,
    Disconnected,
    HostKeyCancelled,
    HostKeyTimeout,
    TooManyConnections,
    TooManyTabs,
    LastTabClosed,
    NotConnected,
    SecretNotDeleted,
}

/// What the registry tells the screens, drained once per pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnEvent {
    State(ConnId),
    AskHostKey {
        id: ConnId,
        attempt: u64,
        key_type: String,
        fingerprint: String,
    },
    AskSecret {
        id: ConnId,
        attempt: u64,
        kind: SecretKind,
        why: AskWhy,
    },
    TestDone {
        form: u64,
        result: Result<TestOk, (Fail, Option<String>)>,
    },
    Notice(NoticeKind, ConnId),
}

/// One terminal tab of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TermId(pub u64);

/// Where a terminal sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Panel,
    Editor(ConnId),
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
