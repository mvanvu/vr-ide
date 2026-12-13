//! The IDE side of the askpass channel (SEC-S2-15). Only the headless master ssh gets the
//! askpass variables ([`AskpassServer::master_env`]); ssh runs vr-ide itself as `SSH_ASKPASS`
//! (`askpass_child`), which sends `<WIRE_VERSION>\n<token>\n<prompt>` to the window's socket and
//! shuts its write side. The server answers `Y<reply>` or `N` and closes.
//!
//! Every accepted client must pass, in this order: `SO_PEERCRED` uid == ours (at accept), at most
//! [`MAX_CLIENTS`] at a time, the whole request within [`READ_LIMIT`] and [`MAX_REQUEST`] bytes, a
//! registered token (constant-time compare), and a peer whose parent is the master registered for
//! that token. Anything else is closed without a reply, so the child exits 1. [`AskpassServer::poll`]
//! never blocks: a slow client only waits for the next poll.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use vr_remote::ssh::argv::ASKPASS_ENV;
use zeroize::Zeroizing;

use super::model::Secret;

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

/// One connect attempt's 128-bit capability: valid while registered.
#[derive(Clone)]
pub struct Token([u8; TOKEN_LEN]);

impl Token {
    /// A new token from the operating system's random source.
    pub fn random() -> io::Result<Token> {
        let mut bytes = [0u8; TOKEN_LEN];
        let mut filled = 0;
        while filled < bytes.len() {
            let n = rustix::rand::getrandom(
                &mut bytes[filled..],
                rustix::rand::GetRandomFlags::empty(),
            )
            .map_err(io::Error::from)?;
            filled += n;
        }
        Ok(Token(bytes))
    }

    /// The token as the child receives it in [`ENV_TOKEN`].
    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Parses exactly 32 lowercase hex digits.
    fn from_hex(text: &[u8]) -> Option<Token> {
        if text.len() != TOKEN_LEN * 2 {
            return None;
        }
        let mut bytes = [0u8; TOKEN_LEN];
        for (i, pair) in text.as_chunks::<2>().0.iter().enumerate() {
            bytes[i] = (hex_digit(pair[0])? << 4) | hex_digit(pair[1])?;
        }
        Some(Token(bytes))
    }
}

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

/// What a client that passed every check asks.
pub enum Asked {
    /// ssh's prompt (askpass `argv[1]`), valid UTF-8, unchanged.
    Text(Zeroizing<String>),
    /// The client is a different vr-ide build than this window (its version line differs): it
    /// gets no secret, and the attempt fails with a "restart vr-ide" message.
    OtherBuild,
}

impl fmt::Debug for Asked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Asked::Text(t) => write!(f, "Text({} bytes)", t.len()),
            Asked::OtherBuild => f.write_str("OtherBuild"),
        }
    }
}

/// One question from the master of a registered attempt, with the way to answer it.
#[derive(Debug)]
pub struct Prompt {
    pub attempt: u64,
    pub asked: Asked,
    pub reply: Replier,
}

/// The answer channel of one [`Prompt`]: each method answers once and closes. Dropping it
/// without an answer closes the connection, which the child takes as a refusal.
pub struct Replier {
    stream: UnixStream,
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

    /// Refuses: the child exits 1 without output.
    pub fn refuse(self) -> io::Result<()> {
        self.send(b"N")
    }

    fn send(self, msg: &[u8]) -> io::Result<()> {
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
}

struct Client {
    stream: UnixStream,
    pid: i32,
    buf: Zeroizing<Vec<u8>>,
    deadline: Instant,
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
        let meta = fs::symlink_metadata(cm_dir)?;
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
        let ready = fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .and_then(|()| Ok(rustix::net::listen(&fd, MAX_CLIENTS as i32)?))
            .and_then(|()| fs::symlink_metadata(&path));
        let meta = match ready {
            Ok(m) => m,
            Err(e) => {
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
        })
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
            OsString::from(token.hex()),
        ];
        ASKPASS_ENV.iter().map(OsString::from).zip(values).collect()
    }

    /// Allows prompts that carry `token` from a direct child of `master_pid`, reported as
    /// `attempt`. Registering the same token again replaces its entry.
    pub fn register(&mut self, token: &Token, master_pid: i32, attempt: u64) {
        self.unregister(token);
        self.registrations.push(Registration {
            token: token.clone(),
            master_pid,
            attempt,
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
                    if let Some((attempt, asked)) = self.admit(&client.buf, client.pid) {
                        prompts.push(Prompt {
                            attempt,
                            asked,
                            reply: Replier {
                                stream: client.stream,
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
            let Ok(cred) = rustix::net::sockopt::socket_peercred(&stream) else {
                continue;
            };
            if !same_user(cred.uid.as_raw(), self.uid) || stream.set_nonblocking(true).is_err() {
                continue;
            }
            self.clients.push(Client {
                stream,
                pid: cred.pid.as_raw_nonzero().get(),
                buf: Zeroizing::new(Vec::with_capacity(MAX_REQUEST)),
                deadline: now + READ_LIMIT,
            });
        }
    }

    /// The attempt and question of a complete request, or `None` to close it without a reply.
    fn admit(&self, request: &[u8], peer_pid: i32) -> Option<(u64, Asked)> {
        let (version, rest) = split_line(request)?;
        let (token, prompt) = split_line(rest)?;
        let token = Token::from_hex(token)?;
        let mut found = None;
        for r in &self.registrations {
            if same_token(&r.token, &token) {
                found = Some(r);
            }
        }
        let reg = found?;
        if parent_pid(peer_pid)? != reg.master_pid {
            return None;
        }
        if version != WIRE_VERSION.as_bytes() {
            return Some((reg.attempt, Asked::OtherBuild));
        }
        let text = std::str::from_utf8(prompt).ok()?;
        Some((reg.attempt, Asked::Text(Zeroizing::new(text.to_owned()))))
    }
}

impl Drop for AskpassServer {
    fn drop(&mut self) {
        if let Ok(m) = fs::symlink_metadata(&self.path)
            && (m.dev(), m.ino()) == self.file_id
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(crate) fn same_user(peer: u32, ours: u32) -> bool {
    peer == ours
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

/// The parent pid of `pid` from `/proc/<pid>/stat` (field 4, after the name in parentheses).
pub(crate) fn parent_pid(pid: i32) -> Option<i32> {
    let stat = fs::read(format!("/proc/{pid}/stat")).ok()?;
    parse_stat_ppid(&stat)
}

pub(crate) fn parse_stat_ppid(stat: &[u8]) -> Option<i32> {
    let close = stat.iter().rposition(|&b| b == b')')?;
    let rest = std::str::from_utf8(&stat[close + 1..]).ok()?;
    rest.split_ascii_whitespace().nth(1)?.parse().ok()
}

/// The running binary as ssh should start it for askpass (`SSH_ASKPASS`): its resolved absolute
/// path, after [`check_exe`] for our uid. Call it at start and before each attempt; an error
/// (the running binary's file is gone, or it or a folder above it is writable by another
/// account) means saved connections refuse to connect.
pub fn askpass_exe() -> io::Result<PathBuf> {
    let exe = fs::canonicalize(std::env::current_exe()?)?;
    check_exe(&exe, rustix::process::getuid().as_raw())?;
    Ok(exe)
}

/// `exe` is a regular file owned by root or `uid` and not group/other-writable, and so is every
/// folder above it up to `/` (a root-owned sticky folder may be writable by others).
pub fn check_exe(exe: &Path, uid: u32) -> io::Result<()> {
    let owner_ok = |m: &fs::Metadata| m.uid() == 0 || m.uid() == uid;
    let meta = fs::symlink_metadata(exe)?;
    if !meta.file_type().is_file() || !owner_ok(&meta) || meta.mode() & 0o022 != 0 {
        return Err(refused("the vr-ide binary is writable by another account"));
    }
    for dir in exe
        .ancestors()
        .skip(1)
        .filter(|d| !d.as_os_str().is_empty())
    {
        let m = fs::symlink_metadata(dir)?;
        let shared_sticky = m.uid() == 0 && m.mode() & 0o1000 != 0;
        if !m.file_type().is_dir() || !owner_ok(&m) || (m.mode() & 0o022 != 0 && !shared_sticky) {
            return Err(refused(
                "a folder above the vr-ide binary is writable by another account",
            ));
        }
    }
    Ok(())
}

fn refused(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}

#[cfg(test)]
#[path = "askpass_tests.rs"]
mod tests;
