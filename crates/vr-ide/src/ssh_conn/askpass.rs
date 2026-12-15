//! The IDE side of the askpass channel (SEC-S2-15). Only the headless master ssh gets the
//! askpass variables ([`AskpassServer::master_env`]); ssh runs vr-ide itself as `SSH_ASKPASS`
//! (`askpass_child`), which sends `<WIRE_VERSION>\n<token>\n<prompt>` to the window's socket and
//! shuts its write side. The server answers `Y<reply>` or `N` and closes.
//!
//! Every accepted client must pass, in this order: `SO_PEERCRED` uid == ours and a visible pid (at
//! accept), at most [`MAX_CLIENTS`] at a time, the whole request within [`READ_LIMIT`] and
//! [`MAX_REQUEST`] bytes, a registered token (constant-time compare), and a peer whose parent is
//! the master registered for that token both at accept and when the request is complete. Anything
//! else is closed without a reply, so the child exits 1. [`AskpassServer::poll`] never blocks: a
//! slow client only waits for the next poll.
//!
//! One shape gets no reply and is still reported: a peer whose parent, the same at accept and
//! when the request is complete, runs below that master (the ProxyJump ssh the master starts
//! asks the jump host's questions through its own askpass child). It is reported as
//! [`PromptClass::JumpHost`] with a [`Replier`] that can send nothing and only closes, so the
//! attempt can say a jump host asked for input; its text is not read.
//!
//! An admitted prompt is reported only as its [`PromptClass`] (SEC-S2-16, SEC-S2-17): its text
//! is matched in place and never kept, shown or logged. [`Grants`] decides what each class gets.

use std::ffi::OsString;
use std::fmt;
// place: local-state (vr-ide own state and /proc, never a server path)
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use vr_remote::ssh::argv::ASKPASS_ENV;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use super::model::{AuthKind, SavedConnection, Secret, SecretKind};
use crate::ui::safe_text::sanitize;

/// The variable that puts a vr-ide process in askpass mode: the socket to ask.
pub const ENV_SOCK: &str = "VR_IDE_ASKPASS_SOCK";
/// The variable that carries the attempt's token (32 lowercase hex digits).
pub const ENV_TOKEN: &str = "VR_IDE_ASKPASS_TOKEN";
/// The socket's name inside the window's 0700 control folder.
pub const SOCKET_NAME: &str = "askpass";
/// The largest request (version line, token line and prompt) the server reads.
pub const MAX_REQUEST: usize = 8 * 1024;
/// How long a client has, from accept, to send its whole request.
pub const READ_LIMIT: Duration = Duration::from_secs(5);
/// How many clients may be connected and unanswered at once.
pub const MAX_CLIENTS: usize = 8;
/// The protocol and build line both sides send. The file `SSH_ASKPASS` names can be a different
/// vr-ide build than the running window; a client with another line gets no secret.
pub const WIRE_VERSION: &str = concat!("vr-ide-askpass/1/", env!("CARGO_PKG_VERSION"));
/// How long writing a reply may take.
const WRITE_LIMIT: Duration = Duration::from_secs(2);
/// New connections taken per poll; the rest wait in the backlog for the next poll.
const ACCEPTS_PER_POLL: usize = 64;
const TOKEN_LEN: usize = 16;

/// One connect attempt's 128-bit capability: valid while registered; zeroized on drop.
#[derive(Clone)]
pub struct Token([u8; TOKEN_LEN]);

impl Token {
    /// A new token from the operating system's random source.
    pub fn random() -> io::Result<Token> {
        let mut token = Token([0u8; TOKEN_LEN]);
        let mut filled = 0;
        while filled < TOKEN_LEN {
            let n = rustix::rand::getrandom(
                &mut token.0[filled..],
                rustix::rand::GetRandomFlags::empty(),
            )
            .map_err(io::Error::from)?;
            filled += n;
        }
        Ok(token)
    }

    /// The token as the child receives it in [`ENV_TOKEN`].
    pub fn hex(&self) -> Zeroizing<String> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut out = Zeroizing::new(String::with_capacity(TOKEN_LEN * 2));
        for b in self.0 {
            out.push(char::from(DIGITS[usize::from(b >> 4)]));
            out.push(char::from(DIGITS[usize::from(b & 0xf)]));
        }
        out
    }

    /// Parses exactly 32 lowercase hex digits.
    fn from_hex(text: &[u8]) -> Option<Token> {
        if text.len() != TOKEN_LEN * 2 {
            return None;
        }
        let mut token = Token([0u8; TOKEN_LEN]);
        for (i, pair) in text.as_chunks::<2>().0.iter().enumerate() {
            token.0[i] = (hex_digit(pair[0])? << 4) | hex_digit(pair[1])?;
        }
        Some(token)
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl ZeroizeOnDrop for Token {}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// Compares two tokens in time that does not depend on where they differ.
pub(crate) fn same_token(a: &Token, b: &Token) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.0.iter().zip(b.0.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// The names `ssh -G -N` resolved for a saved connection (the master's config read). ssh builds
/// its prompts from these, so a prompt is matched against them; nothing in a prompt is ever
/// taken as a name.
pub type GHost = vr_remote::ssh::master::SshNames;

/// The host in ssh's password and keyboard-interactive prompts.
fn prompt_host(g_host: &GHost) -> &str {
    g_host.host_key_alias.as_deref().unwrap_or(&g_host.hostname)
}

/// The name ssh stores and looks up the host key under, as its unknown-host-key question shows
/// it: the alias as set, else the hostname, as `[hostname]:port` for a port other than 22.
fn host_key_name(g_host: &GHost) -> String {
    match &g_host.host_key_alias {
        Some(alias) => alias.clone(),
        None if g_host.port == 22 => g_host.hostname.clone(),
        None => format!("[{}]:{}", g_host.hostname, g_host.port),
    }
}

/// What a prompt asks, decided by [`classify`]. The prompt's text is not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptClass {
    /// ssh's password prompt, or the keyboard-interactive `Password:` prompt, for the
    /// connection's own user and host.
    Password,
    /// ssh's passphrase prompt for the connection's own identity file.
    Passphrase,
    /// ssh's unknown-host-key question for the connection's own host, with the key's type
    /// (`ED25519`) and SHA256 fingerprint as parsed from it.
    HostKey {
        key_type: String,
        fingerprint: String,
    },
    /// Anything else: vr-ide refuses it.
    Other,
    /// The client is a different vr-ide build than this window (its version line differs): it
    /// gets no answer, and the attempt fails with a "restart vr-ide" message.
    OtherBuild,
    /// A prompt of a jump host: the client's parent is a process below the master, not the
    /// master. Its replier never sends anything: it only closes, and the child exits 1.
    JumpHost,
}

/// One question from the master of a registered attempt, with the way to answer it.
#[derive(Debug)]
pub struct Prompt {
    pub attempt: u64,
    pub class: PromptClass,
    pub reply: Replier,
}

const HOST_KEY_LAST: &str = "Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
const HOST_KEY_DNS_MATCH: &str = "Matching host key fingerprint found in DNS.";
const HOST_KEY_DNS_NO_MATCH: &str = "No matching host key fingerprint found in DNS.";
const HOST_KEY_NO_OTHER_NAMES: &str = "This key is not known by any other names.";
const HOST_KEY_OTHER_NAMES: &str = "This host key is known by the following other names/addresses:";
const KEY_TYPE_MAX: usize = 32;
/// ssh prints at most this many bytes of the identity path in its passphrase prompt (`%.100s`).
const PASSPHRASE_PATH_MAX: usize = 100;
const SHA256_LEN: usize = 43;

/// The class of ssh's askpass prompt for the attempt on `entry`, whose names ssh resolved to
/// `g_host`. Only the exact forms OpenSSH prints are recognized, with no trimming: the password
/// prompt `<user>@<host>'s password: `, keyboard-interactive `(<user>@<host>) Password: `, the
/// passphrase prompt for the entry's absolute identity path (cut to 100 bytes as ssh cuts it), and
/// the unknown-host-key question naming the entry's host and port. Everything else is
/// [`PromptClass::Other`].
pub fn classify(prompt: &str, entry: &SavedConnection, g_host: &GHost) -> PromptClass {
    let (user, host) = (g_host.user.as_str(), prompt_host(g_host));
    let names_ok =
        !user.is_empty() && !host.is_empty() && entry.user.as_deref().is_none_or(|u| u == user);
    if names_ok
        && (prompt == format!("{user}@{host}'s password: ")
            || prompt == format!("({user}@{host}) Password: "))
    {
        return PromptClass::Password;
    }
    if let AuthKind::Key { identity } = &entry.auth
        && identity.is_absolute()
        && let Some(path) = identity.to_str()
        && prompt.as_bytes() == passphrase_prompt(path)
    {
        return PromptClass::Passphrase;
    }
    host_key_question(prompt, entry, g_host).unwrap_or(PromptClass::Other)
}

/// ssh's passphrase prompt for `path`, built as ssh's `"Enter passphrase for key '%.100s': "`
/// builds it: the path cut to its first [`PASSPHRASE_PATH_MAX`] bytes. A cut inside a multibyte
/// character gives bytes that are not UTF-8, which no prompt text equals.
fn passphrase_prompt(path: &str) -> Vec<u8> {
    let cut = &path.as_bytes()[..path.len().min(PASSPHRASE_PATH_MAX)];
    [&b"Enter passphrase for key '"[..], cut, b"': "].concat()
}

/// The unknown-host-key question, in this order and nothing else:
/// `The authenticity of host '<host> (<address>)' can't be established.`,
/// ssh's fingerprint line ([`fingerprint_line`]), at most one VerifyHostKeyDNS line
/// (`Matching host key fingerprint found in DNS.` or `No matching host key fingerprint found
/// in DNS.`), then either
/// `This key is not known by any other names.` or the other-names heading followed by one or
/// more lines indented by four spaces (or neither), and the closing question.
fn host_key_question(prompt: &str, entry: &SavedConnection, g_host: &GHost) -> Option<PromptClass> {
    if g_host.port != entry.port || g_host.hostname.is_empty() {
        return None;
    }
    let mut lines = prompt.split('\n');
    let quoted = lines
        .next()?
        .strip_prefix("The authenticity of host '")?
        .strip_suffix("' can't be established.")?;
    let address = quoted
        .strip_prefix(host_key_name(g_host).as_str())?
        .strip_prefix(" (")?
        .strip_suffix(')')?;
    if !is_host_address(address) {
        return None;
    }
    let (key_type, fingerprint) = fingerprint_line(lines.next()?)?;
    let mut rest: Vec<&str> = lines.collect();
    if rest.pop()? != HOST_KEY_LAST {
        return None;
    }
    let mut at = usize::from(matches!(
        rest.first().copied(),
        Some(HOST_KEY_DNS_MATCH | HOST_KEY_DNS_NO_MATCH)
    ));
    match rest.get(at).copied() {
        None => {}
        Some(HOST_KEY_NO_OTHER_NAMES) => at += 1,
        Some(HOST_KEY_OTHER_NAMES) => {
            let names = rest[at + 1..]
                .iter()
                .take_while(|l| is_other_name(l))
                .count();
            if names == 0 {
                return None;
            }
            at += 1 + names;
        }
        Some(_) => return None,
    }
    (at == rest.len()).then_some(PromptClass::HostKey {
        key_type: key_type.to_owned(),
        fingerprint: fingerprint.to_owned(),
    })
}

/// ssh's fingerprint line in one of its two fixed forms, with nothing before or after:
/// `<TYPE> key fingerprint is SHA256:<43 base64 characters>.` (OpenSSH 9.x, `"%s key
/// fingerprint is %s."`) or `<TYPE> key fingerprint is: SHA256:<43 base64 characters>`
/// (OpenSSH 10.x, `"%s key fingerprint is: %s"`).
fn fingerprint_line(line: &str) -> Option<(&str, &str)> {
    let (key_type, rest) = line.split_once(" key fingerprint is")?;
    let type_ok = !key_type.is_empty()
        && key_type.len() <= KEY_TYPE_MAX
        && key_type
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-');
    let fingerprint = match rest.strip_prefix(": ") {
        Some(fingerprint) => fingerprint,
        None => rest.strip_prefix(' ')?.strip_suffix('.')?,
    };
    let body = fingerprint.strip_prefix("SHA256:")?;
    let body_ok = body.len() == SHA256_LEN
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    (type_ok && body_ok).then_some((key_type, fingerprint))
}

/// The address part of the host line: ssh's text for a proxied connection, or an IPv4/IPv6
/// address (with an optional `%scope`), bare or as `[address]:port`.
fn is_host_address(text: &str) -> bool {
    text == "<no hostip for proxy command>"
        || (!text.is_empty()
            && text.len() <= 64
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".:%[]-_".contains(&b)))
}

/// A line of the other-names list: four spaces, then text without control characters.
fn is_other_name(line: &str) -> bool {
    line.strip_prefix("    ")
        .is_some_and(|l| !l.trim().is_empty() && !l.chars().any(char::is_control))
}

/// What an attempt does with a classified prompt ([`Grants::decide`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Answer with the connection's stored or typed secret of this kind.
    Secret(SecretKind),
    /// Show the unknown-host-key dialog (host and port from the saved entry); accept answers
    /// with [`Replier::confirm`].
    AskHostKey {
        key_type: String,
        fingerprint: String,
    },
    /// Answer with [`Replier::refuse`].
    Refuse(Refusal),
}

/// Why [`Grants::decide`] refused a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not a prompt vr-ide answers ([`PromptClass::Other`]).
    NotAsked,
    /// A different vr-ide build asked ([`PromptClass::OtherBuild`]).
    OtherBuild,
    /// The connection lets ssh choose how to log in: it never gets a secret.
    DefaultAuth,
    /// A password prompt on a key connection, or a passphrase prompt on a password connection.
    WrongSecret,
    /// The attempt already had a secret prompt.
    SecondSecret,
    /// A host-key question in an attempt the user did not start (automatic reconnect).
    HostKeyNotUserStarted,
    /// A host-key question after a secret prompt of the same attempt.
    HostKeyAfterSecret,
    /// The attempt already asked about the host key.
    SecondHostKey,
    /// A jump host asked ([`PromptClass::JumpHost`]): vr-ide answers only the saved host.
    JumpHost,
}

/// The grant policy of one connect attempt (SEC-S2-16, SEC-S2-17, SEC-S2-19): at most one
/// secret prompt is answered, only with the secret of the connection's own kind, never for a
/// connection on ssh's own choice; the host-key question only in an attempt the user started,
/// once, and before any secret prompt.
#[derive(Debug)]
pub struct Grants {
    /// The secret the connection's login uses; `None` for ssh's own choice.
    secret: Option<SecretKind>,
    user_started: bool,
    secret_asked: bool,
    host_key_asked: bool,
}

impl Grants {
    /// A new attempt on a connection that logs in with `auth`; `user_started` for Connect,
    /// Test connection and Retry, false for automatic reconnects.
    pub fn new(auth: &AuthKind, user_started: bool) -> Grants {
        Grants {
            secret: match auth {
                AuthKind::Default => None,
                AuthKind::Password => Some(SecretKind::Password),
                AuthKind::Key { .. } => Some(SecretKind::Passphrase),
            },
            user_started,
            secret_asked: false,
            host_key_asked: false,
        }
    }

    /// What to do with the next prompt of the attempt. A secret prompt counts as asked even
    /// when it is refused, so a second one is always refused.
    pub fn decide(&mut self, class: &PromptClass) -> Decision {
        match class {
            PromptClass::Password | PromptClass::Passphrase => {
                let asked = if *class == PromptClass::Password {
                    SecretKind::Password
                } else {
                    SecretKind::Passphrase
                };
                let first = !std::mem::replace(&mut self.secret_asked, true);
                match self.secret {
                    None => Decision::Refuse(Refusal::DefaultAuth),
                    Some(_) if !first => Decision::Refuse(Refusal::SecondSecret),
                    Some(own) if own != asked => Decision::Refuse(Refusal::WrongSecret),
                    Some(own) => Decision::Secret(own),
                }
            }
            PromptClass::HostKey {
                key_type,
                fingerprint,
            } => {
                if !self.user_started {
                    Decision::Refuse(Refusal::HostKeyNotUserStarted)
                } else if self.secret_asked {
                    Decision::Refuse(Refusal::HostKeyAfterSecret)
                } else if std::mem::replace(&mut self.host_key_asked, true) {
                    Decision::Refuse(Refusal::SecondHostKey)
                } else {
                    Decision::AskHostKey {
                        key_type: key_type.clone(),
                        fingerprint: fingerprint.clone(),
                    }
                }
            }
            PromptClass::Other => Decision::Refuse(Refusal::NotAsked),
            PromptClass::OtherBuild => Decision::Refuse(Refusal::OtherBuild),
            PromptClass::JumpHost => Decision::Refuse(Refusal::JumpHost),
        }
    }
}

/// The answer channel of one [`Prompt`]: each method answers once and closes. Dropping it
/// without an answer closes the connection, which the child takes as a refusal. A
/// [`PromptClass::JumpHost`] prompt's replier is never written to: `secret` and `confirm` fail
/// with `NotConnected` and `refuse` only closes; its connection stays open until then, so the
/// attempt records its verdict before the child exits.
pub struct Replier {
    stream: UnixStream,
    /// A jump host's prompt: nothing is ever sent on `stream`.
    jump: bool,
}

impl fmt::Debug for Replier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Replier")
    }
}

impl Replier {
    /// Sends `secret`; the server's copies (the secret and the reply buffer) are zeroized when
    /// this returns.
    pub fn secret(self, secret: Secret) -> io::Result<()> {
        let mut msg = Zeroizing::new(Vec::with_capacity(secret.len() + 1));
        msg.push(b'Y');
        msg.extend_from_slice(secret.expose());
        drop(secret);
        self.send(&msg)
    }

    /// Accepts an unknown host key: the child prints `yes`.
    pub fn confirm(self) -> io::Result<()> {
        self.send(b"Yyes")
    }

    /// Refuses: the child exits 1 without output. A jump host's prompt is closed without a byte.
    pub fn refuse(self) -> io::Result<()> {
        if self.jump {
            return self.stream.shutdown(std::net::Shutdown::Both);
        }
        self.send(b"N")
    }

    /// The only write to a client; a jump host's prompt gets none (SEC-S2-19).
    fn send(self, msg: &[u8]) -> io::Result<()> {
        if self.jump {
            return Err(io::Error::from(io::ErrorKind::NotConnected));
        }
        let mut stream = self.stream;
        stream.set_nonblocking(false)?;
        stream.set_write_timeout(Some(WRITE_LIMIT))?;
        stream.write_all(msg)?;
        stream.shutdown(std::net::Shutdown::Both)
    }
}

struct Registration {
    token: Token,
    master_pid: i32,
    attempt: u64,
    entry: SavedConnection,
    g_host: GHost,
}

struct Client {
    stream: UnixStream,
    pid: i32,
    /// The peer's parent when it connected; the request is admitted only if it is unchanged
    /// (a pid reused within the read limit cannot inherit the master's place).
    parent_at_accept: Option<i32>,
    buf: Zeroizing<Vec<u8>>,
    deadline: Instant,
}

/// What the server reads from `/proc` about a peer.
pub(crate) trait ProcView: Send + Sync {
    /// `/proc/<pid>/stat`, or `None` when it cannot be read (the process is gone, or `/proc` is
    /// mounted with `hidepid` and the peer is not dumpable).
    fn stat(&self, pid: i32) -> Option<Vec<u8>>;
    /// Every pid listed in `/proc/<pid>/task/*/children`, or `None` when none can be read.
    fn children(&self, pid: i32) -> Option<Vec<i32>>;
}

/// The running system's `/proc`.
struct SystemProc;

impl ProcView for SystemProc {
    fn stat(&self, pid: i32) -> Option<Vec<u8>> {
        // place: local-state (vr-ide own state and /proc, never a server path)
        fs::read(format!("/proc/{pid}/stat")).ok()
    }

    fn children(&self, pid: i32) -> Option<Vec<i32>> {
        let mut all: Option<Vec<i32>> = None;
        // place: local-state (vr-ide own state and /proc, never a server path)
        for task in fs::read_dir(format!("/proc/{pid}/task")).ok()?.flatten() {
            // place: local-state (vr-ide own state and /proc, never a server path)
            let Ok(text) = fs::read(task.path().join("children")) else {
                continue;
            };
            all.get_or_insert_with(Vec::new)
                .extend(parse_children(&text)?);
        }
        all
    }
}

/// How far below its master a jump host's askpass child may run: its parent is the ProxyJump ssh
/// the master started, or one more ssh per further hop of a `-J a,b,…` chain.
const MAX_HOPS: usize = 8;
/// The most children lists one search below a master reads.
const MAX_VISITS: usize = 256;

/// The parent of `peer`: field 4 of its stat or, when the stat cannot be read, the process whose
/// children list holds `peer`, searched for below each of `masters` ([`parent_below`]; the
/// master and the ssh processes it starts are our own dumpable descendants, so their lists stay
/// readable under `hidepid`).
pub(crate) fn parent_of(
    proc: &dyn ProcView,
    peer: i32,
    mut masters: impl Iterator<Item = i32>,
) -> Option<i32> {
    match proc.stat(peer) {
        Some(stat) => parse_stat_ppid(&stat),
        None => masters.find_map(|m| parent_below(proc, m, peer)),
    }
}

/// The process whose children list holds `pid`, among `master` and the processes at most
/// [`MAX_HOPS`] - 1 levels below it, reading at most [`MAX_VISITS`] lists.
fn parent_below(proc: &dyn ProcView, master: i32, pid: i32) -> Option<i32> {
    let mut level = vec![master];
    let mut visits = 0;
    for _ in 0..MAX_HOPS {
        let mut next = Vec::new();
        for p in level {
            visits += 1;
            if visits > MAX_VISITS {
                return None;
            }
            let Some(kids) = proc.children(p) else {
                continue;
            };
            if kids.contains(&pid) {
                return Some(p);
            }
            next.extend(kids);
        }
        if next.is_empty() {
            return None;
        }
        level = next;
    }
    None
}

/// Whether `pid` runs below `master`, at most [`MAX_HOPS`] levels down: its stat parents are
/// followed up to `master`, or, when a stat cannot be read, `pid` is searched for in the children
/// lists below `master`.
pub(crate) fn runs_below(proc: &dyn ProcView, pid: i32, master: i32) -> bool {
    let mut cur = pid;
    for _ in 0..MAX_HOPS {
        let Some(parent) = proc.stat(cur).and_then(|s| parse_stat_ppid(&s)) else {
            return parent_below(proc, master, pid).is_some();
        };
        if parent == master {
            return true;
        }
        if parent <= 1 {
            return false;
        }
        cur = parent;
    }
    false
}

/// The pids of a `children` file: decimal numbers separated by spaces.
pub(crate) fn parse_children(text: &[u8]) -> Option<Vec<i32>> {
    std::str::from_utf8(text)
        .ok()?
        .split_ascii_whitespace()
        .map(|p| p.parse().ok().filter(|&p: &i32| p > 0))
        .collect()
}

enum ReadState {
    /// The client shut its write side: the request is complete.
    Done,
    /// More may come.
    Pending,
    /// Too much data or a read error: close without a reply.
    Refuse,
}

/// The window's askpass socket and the attempts allowed to ask through it.
pub struct AskpassServer {
    listener: UnixListener,
    path: PathBuf,
    /// Device and inode of the socket file, so drop removes only our own socket.
    file_id: (u64, u64),
    uid: u32,
    registrations: Vec<Registration>,
    clients: Vec<Client>,
    proc: Box<dyn ProcView>,
}

impl fmt::Debug for AskpassServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AskpassServer")
            .field("path", &self.path)
            .field("registrations", &self.registrations.len())
            .field("clients", &self.clients.len())
            .finish()
    }
}

impl AskpassServer {
    /// Listens on `<cm_dir>/askpass`. `cm_dir` must be our own 0700 folder; the socket is
    /// set to 0600 before it listens.
    pub fn start(cm_dir: &Path) -> io::Result<AskpassServer> {
        let uid = rustix::process::getuid().as_raw();
        // place: local-state (vr-ide own state and /proc, never a server path)
        let meta = fs::symlink_metadata(cm_dir)?;
        // place: local-state (vr-ide own state and /proc, never a server path)
        if !meta.file_type().is_dir() || meta.uid() != uid || meta.mode() & 0o777 != 0o700 {
            return Err(refused(
                "the askpass folder is not a private folder of this user",
            ));
        }
        let path = cm_dir.join(SOCKET_NAME);
        let fd: OwnedFd = rustix::net::socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        rustix::net::bind(&fd, &SocketAddrUnix::new(&path)?)?;
        // place: local-state (vr-ide own state and /proc, never a server path)
        let ready = fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .and_then(|()| Ok(rustix::net::listen(&fd, MAX_CLIENTS as i32)?))
            // place: local-state (vr-ide own state and /proc, never a server path)
            .and_then(|()| fs::symlink_metadata(&path));
        let meta = match ready {
            Ok(m) => m,
            Err(e) => {
                // place: local-state (vr-ide own state and /proc, never a server path)
                let _ = fs::remove_file(&path);
                return Err(e);
            }
        };
        Ok(AskpassServer {
            listener: UnixListener::from(fd),
            path,
            file_id: (meta.dev(), meta.ino()),
            uid,
            registrations: Vec::new(),
            clients: Vec::new(),
            proc: Box::new(SystemProc),
        })
    }

    /// Reads peers' `/proc` entries through `proc` (tests simulate hidden or changing entries).
    #[cfg(test)]
    pub(crate) fn set_proc(&mut self, proc: Box<dyn ProcView>) {
        self.proc = proc;
    }

    /// The socket's path.
    pub fn socket_path(&self) -> &Path {
        &self.path
    }

    /// The variables for the master ssh of the attempt that holds `token`, in [`ASKPASS_ENV`]
    /// order; `exe` comes from [`askpass_exe`]. No other child may get them (SEC-S2-12).
    pub fn master_env(&self, exe: &Path, token: &Token) -> Vec<(OsString, OsString)> {
        let values = [
            exe.as_os_str().to_owned(),
            OsString::from("force"),
            self.path.as_os_str().to_owned(),
            OsString::from(token.hex().as_str()),
        ];
        ASKPASS_ENV.iter().map(OsString::from).zip(values).collect()
    }

    /// Allows prompts that carry `token` from a direct child of `master_pid`, reported as
    /// `attempt` and classified against `entry` and its `ssh -G -N` names `g_host`; a prompt
    /// with `token` from deeper below `master_pid` is reported as [`PromptClass::JumpHost`].
    /// Registering the same token again replaces its entry.
    pub fn register(
        &mut self,
        token: &Token,
        master_pid: i32,
        attempt: u64,
        entry: &SavedConnection,
        g_host: &GHost,
    ) {
        self.unregister(token);
        self.registrations.push(Registration {
            token: token.clone(),
            master_pid,
            attempt,
            entry: entry.clone(),
            g_host: g_host.clone(),
        });
    }

    /// Ends `token`: requests that carry it are closed without a reply from then on (call it
    /// when the attempt succeeds, fails, is cancelled or times out).
    pub fn unregister(&mut self, token: &Token) {
        self.registrations.retain(|r| !same_token(&r.token, token));
    }

    /// Accepts and reads what is ready without blocking and returns the requests that passed
    /// every check.
    pub fn poll(&mut self) -> Vec<Prompt> {
        self.poll_at(Instant::now())
    }

    pub(crate) fn poll_at(&mut self, now: Instant) -> Vec<Prompt> {
        self.accept(now);
        let mut prompts = Vec::new();
        let mut i = 0;
        while i < self.clients.len() {
            let state = read_ready(&mut self.clients[i]);
            match state {
                ReadState::Pending if now < self.clients[i].deadline => i += 1,
                ReadState::Pending | ReadState::Refuse => drop(self.clients.swap_remove(i)),
                ReadState::Done => {
                    let client = self.clients.swap_remove(i);
                    if let Some((attempt, class)) = self.admit(&client) {
                        let jump = class == PromptClass::JumpHost;
                        prompts.push(Prompt {
                            attempt,
                            class,
                            reply: Replier {
                                stream: client.stream,
                                jump,
                            },
                        });
                    }
                }
            }
        }
        prompts
    }

    /// How many clients are connected and not yet answered or closed.
    #[cfg(test)]
    pub(crate) fn open_clients(&self) -> usize {
        self.clients.len()
    }

    fn accept(&mut self, now: Instant) {
        for _ in 0..ACCEPTS_PER_POLL {
            let stream = match self.listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            if self.clients.len() >= MAX_CLIENTS {
                continue;
            }
            let Some((pid, uid)) = peer_cred(&stream) else {
                continue;
            };
            let Some(pid) = peer_pid(pid, uid, self.uid) else {
                continue;
            };
            if stream.set_nonblocking(true).is_err() {
                continue;
            }
            let masters = self.registrations.iter().map(|r| r.master_pid);
            let parent_at_accept = parent_of(self.proc.as_ref(), pid, masters);
            self.clients.push(Client {
                stream,
                pid,
                parent_at_accept,
                buf: Zeroizing::new(Vec::with_capacity(MAX_REQUEST)),
                deadline: now + READ_LIMIT,
            });
        }
    }

    /// The attempt and the class of a complete request, or `None` to close it without a reply.
    /// The prompt is classified in place in the client's zeroized buffer and not copied. A peer
    /// whose parent runs below the master is [`PromptClass::JumpHost`], whatever it sent after
    /// the token.
    fn admit(&self, client: &Client) -> Option<(u64, PromptClass)> {
        let (version, rest) = split_line(&client.buf)?;
        let (token, prompt) = split_line(rest)?;
        let token = Token::from_hex(token)?;
        let mut found = None;
        for r in &self.registrations {
            if same_token(&r.token, &token) {
                found = Some(r);
            }
        }
        let reg = found?;
        let parent = parent_of(
            self.proc.as_ref(),
            client.pid,
            std::iter::once(reg.master_pid),
        )?;
        if client.parent_at_accept != Some(parent) {
            return None;
        }
        if parent != reg.master_pid {
            return runs_below(self.proc.as_ref(), parent, reg.master_pid)
                .then_some((reg.attempt, PromptClass::JumpHost));
        }
        if version != WIRE_VERSION.as_bytes() {
            return Some((reg.attempt, PromptClass::OtherBuild));
        }
        let text = std::str::from_utf8(prompt).ok()?;
        Some((reg.attempt, classify(text, &reg.entry, &reg.g_host)))
    }
}

impl Drop for AskpassServer {
    fn drop(&mut self) {
        // place: local-state (vr-ide own state and /proc, never a server path)
        if let Ok(m) = fs::symlink_metadata(&self.path)
            && (m.dev(), m.ino()) == self.file_id
        {
            // place: local-state (vr-ide own state and /proc, never a server path)
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// `SO_PEERCRED` of `stream` as (pid, uid), read with libc: rustix's `UCred.pid` cannot hold the
/// pid 0 the kernel reports for a peer in a pid namespace we cannot see.
fn peer_cred(stream: &UnixStream) -> Option<(i32, u32)> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let size = std::mem::size_of::<libc::ucred>();
    let mut len = libc::socklen_t::try_from(size).ok()?;
    // SAFETY: getsockopt writes at most `len` bytes into `cred`, a plain C struct of that size
    // that lives for the whole call; the fd is open while `stream` is borrowed.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        )
    };
    (rc == 0 && usize::try_from(len).ok()? == size).then_some((cred.pid, cred.uid))
}

/// The peer's pid when the peer runs as `ours` and its pid is visible (not 0 or negative).
pub(crate) fn peer_pid(pid: i32, uid: u32, ours: u32) -> Option<i32> {
    (uid == ours && pid > 0).then_some(pid)
}

/// Reads what the client has sent so far without blocking.
fn read_ready(client: &mut Client) -> ReadState {
    let mut chunk = Zeroizing::new([0u8; 1024]);
    loop {
        match client.stream.read(&mut chunk[..]) {
            Ok(0) => return ReadState::Done,
            Ok(n) if client.buf.len() + n > MAX_REQUEST => return ReadState::Refuse,
            Ok(n) => client.buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return ReadState::Pending,
            Err(_) => return ReadState::Refuse,
        }
    }
}

fn split_line(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = bytes.iter().position(|&b| b == b'\n')?;
    Some((&bytes[..at], &bytes[at + 1..]))
}

/// The parent pid in a `/proc/<pid>/stat` text (field 4, after the name in parentheses).
pub(crate) fn parse_stat_ppid(stat: &[u8]) -> Option<i32> {
    let close = stat.iter().rposition(|&b| b == b')')?;
    let rest = std::str::from_utf8(&stat[close + 1..]).ok()?;
    rest.split_ascii_whitespace().nth(1)?.parse().ok()
}

/// The running binary as ssh should start it for askpass (`SSH_ASKPASS`): its resolved absolute
/// path, after [`check_exe`] for our uid and private group. Call it at start and before each
/// attempt; an error (the running binary's file is gone, or another account could replace it)
/// means saved connections refuse to connect. A refusal's inner error is an [`ExeRefused`].
pub fn askpass_exe() -> io::Result<PathBuf> {
    // place: local-state (vr-ide own state and /proc, never a server path)
    let exe = fs::canonicalize(std::env::current_exe()?)?;
    let uid = rustix::process::getuid().as_raw();
    let gid = rustix::process::getgid().as_raw();
    // place: local-state (vr-ide own state and /proc, never a server path)
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    // place: local-state (vr-ide own state and /proc, never a server path)
    let group = fs::read_to_string("/etc/group").unwrap_or_default();
    check_exe(&exe, uid, private_group(uid, gid, &passwd, &group))?;
    Ok(exe)
}

/// Why [`check_exe`] refused a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExeProblem {
    /// The binary's path is not a regular file.
    NotAFile,
    /// A path above the binary is not a folder.
    NotAFolder,
    /// Owned by an account other than root or ours.
    OtherOwner,
    /// Writable by a group that is not our own private group.
    GroupWritable,
    /// Writable by every account.
    OtherWritable,
}

/// A refusal of [`check_exe`]: the path it is about and the problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExeRefused {
    pub path: PathBuf,
    pub problem: ExeProblem,
}

/// The path through [`sanitize`]; in the chmod hint also quoted for a shell first, so no
/// control or direction character reaches the screen or a pasted command.
impl fmt::Display for ExeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = sanitize(&self.path.to_string_lossy());
        let quoted = || sanitize(&quote_argv(&[self.path.as_os_str().to_owned()]));
        match self.problem {
            ExeProblem::NotAFile => write!(f, "{p} is not a regular file"),
            ExeProblem::NotAFolder => write!(f, "{p} is not a folder"),
            ExeProblem::OtherOwner => write!(f, "{p} belongs to another account"),
            ExeProblem::GroupWritable => {
                write!(
                    f,
                    "{p} is writable by its group; run `chmod g-w {}`",
                    quoted()
                )
            }
            ExeProblem::OtherWritable => {
                write!(
                    f,
                    "{p} is writable by every account; run `chmod go-w {}`",
                    quoted()
                )
            }
        }
    }
}

impl std::error::Error for ExeRefused {}

/// `gid` when it is the user's own private group: the `/etc/group` entry with that gid is named
/// as the user (`uid`'s `/etc/passwd` name) and has no members, and no other `/etc/passwd`
/// entry has it as primary group. `None` for anything else, also when either text names extra
/// sources (`+`/`-` lines) that could hold more members.
pub(crate) fn private_group(uid: u32, gid: u32, passwd: &str, group: &str) -> Option<u32> {
    fn entries(text: &str) -> Option<Vec<Vec<&str>>> {
        let mut out = Vec::new();
        for line in text
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        {
            if line.starts_with('+') || line.starts_with('-') {
                return None;
            }
            out.push(line.split(':').collect::<Vec<_>>());
        }
        Some(out)
    }
    let users = entries(passwd)?;
    let groups = entries(group)?;
    let id = |fields: &[&str], i: usize| fields.get(i).and_then(|f| f.parse::<u32>().ok());
    let name = users.iter().find(|u| id(u, 2) == Some(uid))?[0];
    let mut same_gid = groups.iter().filter(|g| id(g, 2) == Some(gid));
    let entry = same_gid.next()?;
    let members = entry.get(3).map_or("", |m| m.trim());
    if same_gid.next().is_some() || entry[0] != name || !members.is_empty() {
        return None;
    }
    let shared = users.iter().any(|u| id(u, 3) == Some(gid) && u[0] != name);
    (!shared).then_some(gid)
}

/// `exe` is a regular file and every folder above it up to `/` is a folder; each is owned by
/// root or `uid`, not writable by others (a root-owned sticky folder excepted) and not writable
/// by a group other than `private_gid` (see [`private_group`]).
pub fn check_exe(exe: &Path, uid: u32, private_gid: Option<u32>) -> io::Result<()> {
    // place: local-state (vr-ide own state and /proc, never a server path)
    let verdict = |m: &fs::Metadata, is_file: bool| -> Option<ExeProblem> {
        let kind_ok = if is_file {
            // place: local-state (vr-ide own state and /proc, never a server path)
            m.file_type().is_file()
        } else {
            // place: local-state (vr-ide own state and /proc, never a server path)
            m.file_type().is_dir()
        };
        let shared_sticky = !is_file && m.uid() == 0 && m.mode() & 0o1000 != 0;
        if !kind_ok {
            Some(if is_file {
                ExeProblem::NotAFile
            } else {
                ExeProblem::NotAFolder
            })
        } else if m.uid() != 0 && m.uid() != uid {
            Some(ExeProblem::OtherOwner)
        } else if shared_sticky {
            None
        } else if m.mode() & 0o002 != 0 {
            Some(ExeProblem::OtherWritable)
        } else if m.mode() & 0o020 != 0 && private_gid != Some(m.gid()) {
            Some(ExeProblem::GroupWritable)
        } else {
            None
        }
    };
    let ancestors = exe.ancestors().filter(|d| !d.as_os_str().is_empty());
    for (i, path) in ancestors.enumerate() {
        // place: local-state (vr-ide own state and /proc, never a server path)
        let m = fs::symlink_metadata(path)?;
        if let Some(problem) = verdict(&m, i == 0) {
            let refusal = ExeRefused {
                path: path.to_owned(),
                problem,
            };
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, refusal));
        }
    }
    Ok(())
}

fn refused(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}

/// A shell-like quoted argv (`'a b' c`), display only.
fn quote_argv(argv: &[std::ffi::OsString]) -> String {
    argv.iter()
        .map(|a| {
            let s = a.to_string_lossy();
            if !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./=:@%+,".contains(&b))
            {
                s.into_owned()
            } else {
                format!("'{}'", s.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "askpass_tests.rs"]
mod tests;
