//! In-process helper for tests and for TUI screens built against it.
//!
//! The real `vr_server::serve` runs on a thread behind a relay that can hold the link (`cut`),
//! release it (`heal`) or end it for good (`kill`), so drop handling is exercised with the real
//! server on the other side and without a process or a socket path.
//!
//! The server's programs are this machine's and inherit the test process's environment. Its
//! terminals run a plain `/bin/sh` in place of the account's login shell, with an empty home of
//! the server's own, so no test runs the start-up files of the account the tests run as;
//! [`remote_at_in_process_home`] is the one way around the home (and starts `/bin/sh` as a login
//! shell there).

use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use vr_server::{End, ServeOptions};

use crate::remote::Remote;
use crate::session::SessionOptions;
use crate::transport;

/// Chunk size of the relay; small enough that a cut lands between frames of a larger transfer.
const RELAY_CHUNK: usize = 8 * 1024;
/// Grace of the in-process server after a drop; short so a test never waits a minute.
const TEST_GRACE: Duration = Duration::from_millis(300);

#[derive(Default)]
struct GateState {
    cut: bool,
    /// Only what the server sends is held.
    answers_cut: bool,
    killed: bool,
}

struct Gate {
    state: Mutex<GateState>,
    cv: Condvar,
    /// Both ends of every stream, so `kill` wakes any blocked read.
    streams: Vec<UnixStream>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Gate {
    /// Blocks while the link is cut for this direction (`answers`: from the server); `false`
    /// once it is killed.
    fn pass(&self, answers: bool) -> bool {
        let mut s = lock(&self.state);
        while (s.cut || (answers && s.answers_cut)) && !s.killed {
            s = self.cv.wait(s).unwrap_or_else(|p| p.into_inner());
        }
        !s.killed
    }

    fn kill(&self) {
        {
            let mut s = lock(&self.state);
            s.killed = true;
        }
        self.cv.notify_all();
        for st in &self.streams {
            // NotConnected after an earlier shutdown is the idempotent case.
            let _ = st.shutdown(Shutdown::Both);
        }
    }
}

/// The home of an in-process server's shells: an empty folder made for that server and
/// removed with its handle. A login shell runs the profile files of its home; in the home of the
/// account the tests run as, those may start an agent or a daemon per shell that no test ends.
struct ShellHome(PathBuf);

impl ShellHome {
    fn new() -> ShellHome {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("vr-testkit-home-{}-{n}", std::process::id());
            let path = std::env::temp_dir().join(name);
            match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return ShellHome(path),
                // A folder an ended process with this id did not get to remove: never reused.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("the shell home {}: {e}", path.display()),
            }
        }
    }
}

impl Drop for ShellHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The home of the account the process runs as, from the user database.
fn account_home() -> Option<PathBuf> {
    let uid = rustix::process::getuid().as_raw();
    let passwd = std::fs::read("/etc/passwd").ok()?;
    let entry = vr_server::hello::parse_passwd(&passwd, uid)?;
    Some(PathBuf::from(OsString::from_vec(entry.home)))
}

/// Control of the in-process server and its link.
pub struct ServerHandle {
    gate: Arc<Gate>,
    server: Option<JoinHandle<End>>,
    /// Kept for the server's shells; `None` when they have the process's own home.
    _shell_home: Option<ShellHome>,
}

impl ServerHandle {
    /// Holds the link: bytes in both directions stop arriving until [`heal`](Self::heal). Neither
    /// side sees an error, which is what a silent network drop looks like.
    pub fn cut(&self) {
        lock(&self.gate.state).cut = true;
    }

    /// Holds only what the server sends, until [`heal`](Self::heal): a request arrives and runs,
    /// its answer never comes.
    pub fn cut_answers(&self) {
        lock(&self.gate.state).answers_cut = true;
    }

    /// Releases every cut; the bytes held meanwhile are delivered in order.
    pub fn heal(&self) {
        {
            let mut s = lock(&self.gate.state);
            s.cut = false;
            s.answers_cut = false;
        }
        self.gate.cv.notify_all();
    }

    /// Ends the link for good, both ways, as a dead ssh process would. The server sees end of
    /// stream and runs its drop timer.
    pub fn kill(&self) {
        self.gate.kill();
    }

    /// Kills the link, waits for the server to finish and returns how it ended.
    pub fn end(mut self) -> End {
        self.gate.kill();
        match self.server.take().map(JoinHandle::join) {
            Some(Ok(end)) => end,
            _ => panic!("the in-process server thread panicked"),
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        // Not joined: the server may still be in its grace wait.
        self.gate.kill();
    }
}

/// Options a test usually wants: the version the in-process server reports and heartbeats far
/// enough apart that they never show up unless a test asks for them.
pub fn session_options() -> SessionOptions {
    let mut o = SessionOptions::new(env!("CARGO_PKG_VERSION"));
    o.start_timeout = Duration::from_secs(10);
    o.ping_every = Duration::from_secs(3600);
    o.stall_after = Duration::from_secs(7200);
    o
}

/// A connected [`Remote`] on an in-process helper whose install dir is `dir`.
pub fn remote(dir: &Path) -> (Remote, ServerHandle) {
    remote_with(dir, None, session_options())
}

/// Like [`remote`], but every absolute server path (`OpenRoot`, `Browse`, home) resolves beneath
/// `path_prefix`, so the "remote" folder can carry a path string that also exists locally as a
/// decoy (same-path case).
pub fn remote_at(server_dir: &Path, path_prefix: &Path) -> (Remote, ServerHandle) {
    remote_with(server_dir, Some(path_prefix), session_options())
}

/// Like [`remote_at`], but the server's shells keep the test process's own `HOME` instead of an
/// empty one and start as login shells (`-sh`): for a harness that gave the whole process a home
/// of its own and reads what the shells do with it (its `.profile`, its history). Refused while `HOME` is unset or the
/// account's own home, where a shell would run the user's profile files.
pub fn remote_at_in_process_home(server_dir: &Path, path_prefix: &Path) -> (Remote, ServerHandle) {
    let real = |p: PathBuf| p.canonicalize().unwrap_or(p);
    let own = std::env::var_os("HOME").map(PathBuf::from).map(real);
    assert!(
        own.is_some() && own != account_home().map(real),
        "shells in the process's HOME need a HOME that is not the account's own: {own:?}"
    );
    start(
        server_dir,
        Some(path_prefix),
        session_options(),
        |_| {},
        None,
    )
}

pub fn remote_with(
    dir: &Path,
    path_prefix: Option<&Path>,
    opts: SessionOptions,
) -> (Remote, ServerHandle) {
    remote_with_info(dir, path_prefix, opts, |_| {})
}

/// Like [`remote_with`], with the host facts the client saw in the handshake edited by `edit`
/// (a host without git, say), since the in-process server reads the test process's own `PATH`.
pub fn remote_with_info(
    dir: &Path,
    path_prefix: Option<&Path>,
    opts: SessionOptions,
    edit: impl FnOnce(&mut crate::remote::HostInfo),
) -> (Remote, ServerHandle) {
    start(dir, path_prefix, opts, edit, Some(ShellHome::new()))
}

/// Starts the in-process server and connects to it; `shell_home` is the home of its login
/// shells (`None`: the process's own).
fn start(
    dir: &Path,
    path_prefix: Option<&Path>,
    opts: SessionOptions,
    edit: impl FnOnce(&mut crate::remote::HostInfo),
    shell_home: Option<ShellHome>,
) -> (Remote, ServerHandle) {
    // The server refuses an install dir others can write; a test umask may have made it so.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .expect("install dir mode");
    let (transport, peer) = transport::pipe().expect("pipe pair");
    let (server_side, relay_side) = UnixStream::pair().expect("server pair");

    let gate = Arc::new(Gate {
        state: Mutex::new(GateState::default()),
        cv: Condvar::new(),
        streams: vec![
            peer.reader.try_clone().expect("clone"),
            peer.writer.try_clone().expect("clone"),
            server_side.try_clone().expect("clone"),
            relay_side.try_clone().expect("clone"),
        ],
    });

    // client -> server and server -> client
    let to_server = relay_side.try_clone().expect("clone");
    relay(&gate, false, peer.reader, to_server);
    relay(&gate, true, relay_side, peer.writer);

    let mut serve_opts = ServeOptions {
        install_dir: Some(PathBuf::from(dir)),
        grace: TEST_GRACE,
        ..ServeOptions::default()
    };
    serve_opts.fs_prefix = path_prefix.map(Path::to_path_buf);
    serve_opts.shell_home = shell_home.as_ref().map(|h| h.0.clone());
    // `/bin/sh` either way, never the account's login shell; a login shell only in the process's
    // own home, whose profile files the harness wrote.
    serve_opts.shell = Some(vr_server::pty::TestShell {
        login: shell_home.is_none(),
        ..vr_server::pty::TestShell::plain_sh()
    });
    let (sr, sw) = (server_side.try_clone().expect("clone"), server_side);
    let server = thread::spawn(move || vr_server::serve(sr, sw, serve_opts));

    let (session, mut info) =
        crate::session::Session::start(transport, opts).expect("in-process helper handshake");
    edit(&mut info);
    let remote = Remote::new(session, info);
    (
        remote,
        ServerHandle {
            gate,
            server: Some(server),
            _shell_home: shell_home,
        },
    )
}

/// Copies `from` to `to` through the gate; at end of stream or error both ends are shut down so
/// the other direction ends too.
fn relay(gate: &Arc<Gate>, answers: bool, mut from: UnixStream, mut to: UnixStream) {
    let gate = gate.clone();
    thread::spawn(move || {
        let mut buf = vec![0u8; RELAY_CHUNK];
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if !gate.pass(answers) {
                return;
            }
            if to.write_all(buf.get(..n).unwrap_or_default()).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
        let _ = from.shutdown(Shutdown::Both);
    });
}
