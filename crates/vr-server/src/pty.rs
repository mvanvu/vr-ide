//! Terminal and agent processes on server PTYs (SEC-R18, SEC-R19, SEC-R20, SEC-R29).
//!
//! `PtyOpen` starts the user's login shell, or `claude` / `codex` found on an absolute entry of the
//! server's `PATH`, as argv on a new PTY, in its own session with the PTY as controlling terminal.
//! The child gets the PTY as fd 0/1/2 and no other descriptor of the helper: fd 0/1 of the helper
//! are the transport and carry no close-on-exec flag, so stdio is always set explicitly and every
//! other descriptor is marked close-on-exec just before exec.
//!
//! A PTY stream: `Evt(PtyStarted)`, then Data both ways and `Evt(PtyFg)` on a foreground change,
//! then `Res(PtyExit)`. Output is read only while the client has given credit (initial 256 KiB,
//! plan P-12) and not after a drop (`procs::stop_reading`): the child then blocks on a full PTY.
//! Input goes through a writer thread and is paced by input credit (PROTO 2): the client starts
//! with 256 KiB and gets bytes back in `InputCredit` grants only once they were written to the
//! PTY, so a program that reads nothing makes the client wait instead of filling the helper.
//! Input past the credit ends the stream with `Busy` and closes the session (a client that breaks
//! the contract). A Cancel (tab closed) runs the kill ladder on the session.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{Mode, OFlags, ResolveFlags};
use rustix::io::{Errno, FdFlags};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};
use rustix::pty::OpenptFlags;
use rustix::termios::Winsize;
use vr_proto::limits::INITIAL_PTY_INPUT_CREDIT;
use vr_proto::msg::{AgentTool, Event, Program, PtySig, Request, Response, RpcError};

use crate::dispatch::{Ctx, Inbound, Input, Lane, Stream, rpc_io};
use crate::limits::{MAX_DATA, MAX_PTYS};
use crate::{hello, procs};

/// Output bytes the server may send before the client's first Credit (plan P-12).
pub const INITIAL_CREDIT: u64 = 262_144;
/// Input bytes a client may have sent and not yet got back as `InputCredit`: its starting input
/// credit. More ends the stream with `Busy` (plan P-12); a client that keeps to the credit never
/// gets there, whatever the program does with its input.
pub const INPUT_CREDIT: usize = INITIAL_PTY_INPUT_CREDIT as usize;
/// Written input is granted back once this much has collected, so typing costs no grant per key;
/// the client keeps at least three quarters of its credit while the program reads.
pub const INPUT_GRANT_BATCH: usize = INPUT_CREDIT / 4;
/// The terminal type every child gets; the client's own `TERM` is never used (SEC-R19).
pub const TERM: &str = "xterm-256color";
/// How often the PTY loop looks at cancel, exit and the foreground group.
const TICK: Duration = Duration::from_millis(100);
/// After the program exits, output still arriving is passed on for at most this long (a
/// background job may keep the PTY open).
const EXIT_DRAIN: Duration = Duration::from_millis(500);
/// Descriptors above this are not walked when marking close-on-exec.
const FD_WALK_MAX: u64 = 65_536;

/// The umask children get: the helper's own from before `main` hardened it to 077. Unset when the
/// helper never hardened itself (in-process tests): children then inherit the current one.
static CHILD_UMASK: OnceLock<u32> = OnceLock::new();

/// Records the umask the helper started with, for the terminals it starts: a remote shell must
/// create files as a plain `ssh` login would (0644 under 022), not 0600.
pub fn set_child_umask(mask: u32) {
    let _ = CHILD_UMASK.set(mask & 0o777);
}

/// The umask recorded by [`set_child_umask`]; also what files made for the user follow (fs_write).
pub fn child_umask() -> Option<u32> {
    CHILD_UMASK.get().copied()
}

/// Per-connection state of this module: the open PTYs by the id of their `PtyOpen` stream.
#[derive(Debug, Default)]
pub struct State {
    open: Mutex<BTreeMap<u32, Handle>>,
    slots: AtomicUsize,
}

#[derive(Debug, Clone)]
struct Handle {
    pid: u32,
    master: Arc<OwnedFd>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Answers the requests `dispatch` routes here.
pub fn handle(ctx: &Arc<Ctx>, stream: Stream, req: Request) {
    match req {
        Request::Which { names } => {
            let path = std::env::var_os("PATH");
            let found = names
                .iter()
                .map(|n| find_tool(n, path.as_deref()).map(|p| p.into_os_string().into_vec()))
                .collect();
            stream.finish(Ok(Response::Found(found)));
        }
        Request::PtyOpen {
            root,
            rel,
            program,
            env,
            cols,
            rows,
            px,
        } => {
            let size = winsize(cols, rows, px);
            open(ctx, stream, root, &rel, &program, &env, size);
        }
        Request::PtyResize {
            pty,
            cols,
            rows,
            px,
        } => {
            let res = match lock(&ctx.pty.open).get(&pty) {
                Some(h) => rustix::termios::tcsetwinsize(&*h.master, winsize(cols, rows, px))
                    .map(|()| Response::Ok)
                    .map_err(|e| rpc_io(&e.into())),
                None => Err(RpcError::NotFound),
            };
            stream.finish(res);
        }
        Request::PtySignal { pty, sig } => {
            let pid = lock(&ctx.pty.open).get(&pty).map(|h| h.pid);
            let res = match pid {
                Some(pid) => {
                    match sig {
                        PtySig::Hup => procs::signal(ctx, pid, Signal::HUP),
                        PtySig::Kill => procs::kill_now(ctx, pid),
                    }
                    Ok(Response::Ok)
                }
                None => Err(RpcError::NotFound),
            };
            stream.finish(res);
        }
        _ => stream.finish(Err(RpcError::Unsupported)),
    }
}

fn winsize(cols: u16, rows: u16, px: (u16, u16)) -> Winsize {
    Winsize {
        ws_row: if rows == 0 { 24 } else { rows },
        ws_col: if cols == 0 { 80 } else { cols },
        ws_xpixel: px.0,
        ws_ypixel: px.1,
    }
}

// --- what to start ------------------------------------------------------------------------

/// A program name the client may look up: `[a-z0-9._-]{1,64}`, not `.` or `..`.
fn valid_tool_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name != "."
        && name != ".."
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// `name` in an absolute entry of `path`: an executable regular file. Relative and empty entries
/// mean a folder of the workspace and are never searched (SEC-R18).
pub fn find_tool(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    if !valid_tool_name(name) {
        return None;
    }
    path?
        .as_bytes()
        .split(|b| *b == b':')
        .filter(|d| d.starts_with(b"/"))
        .map(|d| Path::new(OsStr::from_bytes(d)).join(name))
        .find(|p| {
            std::fs::metadata(p)
                .is_ok_and(|m| m.file_type().is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// Client variables a child may get: the colour hint and the locale. Everything else the client
/// sends is dropped here too (SEC-R19).
pub fn client_var_allowed(name: &str) -> bool {
    match name {
        "COLORTERM" | "LANG" => true,
        _ => name.strip_prefix("LC_").is_some_and(|rest| {
            !rest.is_empty()
                && rest.len() <= 32
                && rest.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
        }),
    }
}

/// `PATH` without its relative entries (empty ones included: they mean the current folder).
fn absolute_path(path: &OsStr) -> OsString {
    let kept: Vec<&[u8]> = path
        .as_bytes()
        .split(|&b| b == b':')
        .filter(|d| d.starts_with(b"/"))
        .collect();
    OsString::from_vec(kept.join(&b':'))
}

/// The child's environment: the helper's own minus its private variables, `TERM` forced, and the
/// allowed client variables on top. Agents also lose the relative `PATH` entries.
pub fn child_env(
    own: impl Iterator<Item = (OsString, OsString)>,
    client: &[(String, Vec<u8>)],
    agent: bool,
) -> Vec<(OsString, OsString)> {
    let mut env: BTreeMap<OsString, OsString> = own
        .filter(|(k, _)| {
            let k = k.as_bytes();
            k != b"TERM" && !k.starts_with(b"VR_SERVER_") && !k.starts_with(b"VR_IDE_")
        })
        .collect();
    if agent && let Some(p) = env.get_mut(OsStr::new("PATH")) {
        *p = absolute_path(p);
    }
    env.insert("TERM".into(), TERM.into());
    for (k, v) in client {
        if client_var_allowed(k) && !v.contains(&0) {
            env.insert(k.into(), OsString::from_vec(v.clone()));
        }
    }
    env.into_iter().collect()
}

/// Variables that name a start-up file a shell reads from outside its home.
const STARTUP_FILE_VARS: [&str; 3] = ["ENV", "BASH_ENV", "ZDOTDIR"];

/// `env` for a login shell that reads the start-up files of `home` and of no other folder:
/// `HOME` is `home`, and the variables that point a shell at files elsewhere are dropped.
fn in_home(mut env: Vec<(OsString, OsString)>, home: &Path) -> Vec<(OsString, OsString)> {
    env.retain(|(k, _)| k != "HOME" && !STARTUP_FILE_VARS.iter().any(|v| k == *v));
    env.push((OsString::from("HOME"), home.as_os_str().to_os_string()));
    env
}

fn errno_rpc(e: Errno) -> RpcError {
    match e {
        // Leaving the base (openat2) or a link on the way (the fallback walk).
        Errno::XDEV | Errno::LOOP => RpcError::BadPath,
        other => rpc_io(&other.into()),
    }
}

/// `rel` as a directory beneath `base`: `openat2(RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS)`, or
/// on kernels without it a walk that follows no link at all (SEC-R11).
pub fn dir_beneath(base: OwnedFd, rel: &[u8]) -> Result<OwnedFd, RpcError> {
    if rel.is_empty() {
        return Ok(base);
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    match rustix::fs::openat2(
        &base,
        rel,
        flags,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS,
    ) {
        Ok(fd) => Ok(fd),
        Err(Errno::NOSYS) => dir_beneath_walk(base, rel),
        Err(e) => Err(errno_rpc(e)),
    }
}

/// The fallback of [`dir_beneath`]: one component at a time with `O_NOFOLLOW`.
pub fn dir_beneath_walk(base: OwnedFd, rel: &[u8]) -> Result<OwnedFd, RpcError> {
    if rel.is_empty() {
        return Ok(base);
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let mut fd = base;
    for part in rel.split(|b| *b == b'/') {
        if part.is_empty() || part == b"." || part == b".." || part.contains(&0) {
            return Err(RpcError::BadPath);
        }
        fd = match rustix::fs::openat(&fd, part, flags, Mode::empty()) {
            Ok(f) => f,
            // A link with O_NOFOLLOW | O_DIRECTORY gives ENOTDIR or ELOOP.
            Err(Errno::NOTDIR) => {
                let meta = rustix::fs::statat(&fd, part, rustix::fs::AtFlags::SYMLINK_NOFOLLOW);
                return Err(match meta {
                    Ok(st) if rustix::fs::FileType::from_raw_mode(st.st_mode).is_symlink() => {
                        RpcError::BadPath
                    }
                    _ => RpcError::NotDir,
                });
            }
            Err(e) => return Err(errno_rpc(e)),
        };
    }
    Ok(fd)
}

fn open_dir(path: &[u8]) -> Result<OwnedFd, RpcError> {
    rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(errno_rpc)
}

/// The directory of open root `root`, opened from the root's held `O_PATH` fd (fs_read's root
/// table), so no path is looked up again; an unknown or closed id is a bad request.
fn root_dir(ctx: &Ctx, root: u32) -> Result<OwnedFd, RpcError> {
    let r = ctx.fs_read.root(root)?;
    rustix::fs::openat(
        r.fd(),
        c".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(errno_rpc)
}

struct Launch {
    program: PathBuf,
    arg0: Option<OsString>,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    cwd: OwnedFd,
}

fn launch(
    ctx: &Ctx,
    root: Option<u32>,
    rel: &[u8],
    program: &Program,
    client_env: &[(String, Vec<u8>)],
) -> Result<Launch, RpcError> {
    let (program, arg0, args, agent) = match program {
        Program::Shell => {
            let shell = PathBuf::from(OsString::from_vec(hello::host_info(None).shell));
            // A leading `-` in argv[0] makes it a login shell.
            let mut a0 = OsString::from("-");
            a0.push(shell.file_name().unwrap_or(OsStr::new("sh")));
            (shell, Some(a0), Vec::new(), false)
        }
        Program::Agent { tool, args } => {
            let name = match tool {
                AgentTool::Claude => "claude",
                AgentTool::Codex => "codex",
            };
            let path = std::env::var_os("PATH");
            let found = find_tool(name, path.as_deref()).ok_or(RpcError::NoTool)?;
            let args = args.iter().map(|a| OsString::from_vec(a.clone())).collect();
            (found, None, args, true)
        }
    };
    let base = match root {
        Some(r) => root_dir(ctx, r)?,
        None => open_dir(&hello::host_info(None).home)?,
    };
    let cwd = dir_beneath(base, rel)?;
    let env = child_env(std::env::vars_os(), client_env, agent);
    // Only a shell reads profile files; an agent keeps the helper's home.
    let env = match ctx.shell_home() {
        Some(home) if !agent => in_home(env, home),
        _ => env,
    };
    Ok(Launch {
        program,
        arg0,
        args,
        env,
        cwd,
    })
}

/// Marks every fd from 3 up close-on-exec. The fast path lists `/proc/self/fd` (only the fds
/// that exist, a few dozen) instead of probing every number up to RLIMIT_NOFILE, which can be
/// a million. Falls back to a bounded per-fd walk when `/proc` is unavailable or `use_proc` is
/// false. Async-signal-safe: raw system calls and a stack buffer only, no allocation.
fn cloexec_from_3(nofile: i32, use_proc: bool) {
    if use_proc && cloexec_from_proc() {
        return;
    }
    for fd in 3..nofile {
        // SAFETY: only used for the flag change; a closed or invalid fd just fails.
        let _ = rustix::io::fcntl_setfd(unsafe { BorrowedFd::borrow_raw(fd) }, FdFlags::CLOEXEC);
    }
}

/// The `/proc/self/fd` listing for `cloexec_from_3`; false when it could not be completed.
fn cloexec_from_proc() -> bool {
    cloexec_from_listing(c"/proc/self/fd")
}

/// Lists `path` and marks the fds it names; false unless `path` is on procfs, so a replaced or
/// missing `/proc` can never make the sweep skip a leaked fd.
fn cloexec_from_listing(path: &std::ffi::CStr) -> bool {
    let Ok(dir) = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    match rustix::fs::fstatfs(&dir) {
        Ok(st) if st.f_type as u64 == rustix::fs::PROC_SUPER_MAGIC as u64 => {}
        _ => return false,
    }
    let mut buf = [std::mem::MaybeUninit::<u8>::uninit(); 2048];
    let mut raw = rustix::fs::RawDir::new(&dir, &mut buf);
    while let Some(entry) = raw.next() {
        let Ok(entry) = entry else {
            return false;
        };
        let name = entry.file_name().to_bytes();
        if name.is_empty() || !name.iter().all(u8::is_ascii_digit) {
            continue;
        }
        let mut fd: i32 = 0;
        for d in name {
            fd = fd.saturating_mul(10).saturating_add(i32::from(d - b'0'));
        }
        if fd >= 3 && fd != dir.as_raw_fd() {
            // SAFETY: only used for the flag change; a closed fd just fails.
            let _ =
                rustix::io::fcntl_setfd(unsafe { BorrowedFd::borrow_raw(fd) }, FdFlags::CLOEXEC);
        }
    }
    true
}

/// Opens the PTY pair and starts the child on it.
fn spawn(l: &Launch, size: Winsize) -> std::io::Result<(Child, OwnedFd)> {
    let master =
        rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    rustix::pty::grantpt(&master)?;
    rustix::pty::unlockpt(&master)?;
    let name = rustix::pty::ptsname(&master, Vec::new())?;
    let slave = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    rustix::termios::tcsetwinsize(&master, size)?;
    // Only the helper uses the master: non-blocking, so its reader and writer can stop while
    // the PTY is full or empty instead of holding the fd in a blocked call.
    let flags = rustix::fs::fcntl_getfl(&master)?;
    rustix::fs::fcntl_setfl(&master, flags | OFlags::NONBLOCK)?;

    let mut cmd = Command::new(&l.program);
    if let Some(a0) = &l.arg0 {
        cmd.arg0(a0);
    }
    cmd.args(&l.args)
        .env_clear()
        .envs(l.env.iter().map(|(k, v)| (k, v)))
        // Explicit stdio: the helper's own fd 0/1 are the transport and must never reach a child.
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    let dir = l.cwd.as_raw_fd();
    let nofile = rustix::process::getrlimit(rustix::process::Resource::Nofile)
        .current
        .unwrap_or(FD_WALK_MAX)
        .min(FD_WALK_MAX) as i32;
    let mask = CHILD_UMASK.get().map(|m| Mode::from_raw_mode(*m));
    // SAFETY: the closure runs in the forked child before exec and only makes raw system calls
    // (setsid, ioctl, fchdir, umask, fcntl), which are async-signal-safe; it allocates nothing.
    unsafe {
        cmd.pre_exec(move || {
            rustix::process::setsid()?;
            // fd 0 is the PTY slave by now (stdio is set up before this closure runs).
            rustix::process::ioctl_tiocsctty(BorrowedFd::borrow_raw(0))?;
            rustix::process::fchdir(BorrowedFd::borrow_raw(dir))?;
            if let Some(m) = mask {
                rustix::process::umask(m);
            }
            // Nothing of the helper above stdio survives exec, whoever opened it.
            cloexec_from_3(nofile, true);
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    Ok((child, master))
}

// --- one PTY ------------------------------------------------------------------------------

/// Takes one of the connection's `MAX_PTYS` slots; given back on drop.
struct Slot<'a>(&'a AtomicUsize);

impl<'a> Slot<'a> {
    fn take(n: &'a AtomicUsize) -> Option<Slot<'a>> {
        n.try_update(Ordering::AcqRel, Ordering::Acquire, |v| {
            (v < MAX_PTYS).then_some(v + 1)
        })
        .ok()
        .map(|_| Slot(n))
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What the PTY threads share.
struct Shared {
    /// The stream until the answer is sent; `None` afterwards, so late output is dropped.
    stream: Mutex<Option<Stream>>,
    credit: Mutex<u64>,
    credit_cv: Condvar,
    /// The answer was sent: the reader stops.
    done: AtomicBool,
    /// A send failed without a cancel: the connection is gone.
    lost: AtomicBool,
    /// The reader saw the end of the PTY (every slave descriptor closed).
    eof: AtomicBool,
    /// The session is closing (tab closed, Shutdown, input past its credit): queued input is
    /// dropped and the writer stops, even while the PTY is full.
    input_stop: AtomicBool,
    status: Mutex<Option<ExitStatus>>,
}

impl Shared {
    fn with_stream<T>(&self, f: impl FnOnce(&Stream) -> T) -> Option<T> {
        lock(&self.stream).as_ref().map(f)
    }

    fn wake(&self) {
        let _g = lock(&self.credit);
        self.credit_cv.notify_all();
    }
}

fn spawn_thread(name: &str, f: impl FnOnce() + Send + 'static) -> bool {
    thread::Builder::new().name(name.into()).spawn(f).is_ok()
}

fn open(
    ctx: &Arc<Ctx>,
    mut stream: Stream,
    root: Option<u32>,
    rel: &[u8],
    program: &Program,
    client_env: &[(String, Vec<u8>)],
    size: Winsize,
) {
    let Some(_slot) = Slot::take(&ctx.pty.slots) else {
        ctx.log().event("pty_busy", stream.id(), MAX_PTYS as u64);
        stream.finish(Err(RpcError::Busy("too many terminals".into())));
        return;
    };
    let l = match launch(ctx, root, rel, program, client_env) {
        Ok(l) => l,
        Err(e) => {
            stream.finish(Err(e));
            return;
        }
    };
    let (mut child, master) = match spawn(&l, size) {
        Ok(x) => x,
        Err(e) => {
            stream.finish(Err(rpc_io(&e)));
            return;
        }
    };
    drop(l);
    let pid = child.id();
    if !procs::track(ctx, pid) {
        // The connection is already cleaning up: this child must not outlive it.
        if let Some(p) = Pid::from_raw(pid as i32) {
            let _ = rustix::process::kill_process_group(p, Signal::KILL);
        }
        let _ = child.wait();
        stream.finish(Err(RpcError::Cancelled));
        return;
    }
    let id = stream.id();
    ctx.log().event("pty_open", id, u64::from(pid));
    let master = Arc::new(master);
    lock(&ctx.pty.open).insert(
        id,
        Handle {
            pid,
            master: Arc::clone(&master),
        },
    );
    let input = stream.take_input();
    let _ = stream.event(Event::PtyStarted { pid });
    let shared = Arc::new(Shared {
        stream: Mutex::new(Some(stream)),
        credit: Mutex::new(INITIAL_CREDIT),
        credit_cv: Condvar::new(),
        done: AtomicBool::new(false),
        lost: AtomicBool::new(false),
        eof: AtomicBool::new(false),
        input_stop: AtomicBool::new(false),
        status: Mutex::new(None),
    });

    // The waiter takes the child from here; if its thread cannot start, the child is still here
    // to be ended and reaped.
    let held = Arc::new(Mutex::new(Some(child)));
    let waiter = {
        let (ctx, shared, held) = (Arc::clone(ctx), Arc::clone(&shared), Arc::clone(&held));
        move || {
            if let Some(child) = lock(&held).take() {
                wait_child(&ctx, &shared, child);
            }
        }
    };
    let started = spawn_thread("vr-server-pty-wait", waiter);
    if started {
        let (ctx2, shared2, m) = (Arc::clone(ctx), Arc::clone(&shared), Arc::clone(&master));
        if !spawn_thread("vr-server-pty-read", move || read_loop(&ctx2, &shared2, &m)) {
            // Without a reader nobody sees the output: treat it like a closed tab.
            shared.eof.store(true, Ordering::Release);
        }
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let owed = Arc::new(AtomicUsize::new(0));
        let (m, o, sh) = (Arc::clone(&master), Arc::clone(&owed), Arc::clone(&shared));
        let writer = spawn_thread("vr-server-pty-write", move || write_loop(&m, &rx, &o, &sh));
        run(
            ctx,
            &shared,
            pid,
            &master,
            input,
            writer.then_some(tx),
            &owed,
        );
    } else if let Some(child) = lock(&held).take() {
        // No waiter: end the session here and reap the leader.
        procs::abandon(ctx, child);
    }
    lock(&ctx.pty.open).remove(&id);
    let status = lock(&shared.status).take();
    let res = match status {
        Some(st) => Ok(Response::PtyExit {
            code: st.code(),
            signal: st.signal(),
        }),
        None => Err(RpcError::Io {
            kind: 0,
            msg: "terminal ended".into(),
        }),
    };
    ctx.log().event("pty_exit", id, 0);
    let stream = lock(&shared.stream).take();
    shared.done.store(true, Ordering::Release);
    shared.wake();
    if let Some(s) = stream {
        s.finish(res);
    }
}

/// Reaps the leader: first only notes the exit (`WNOWAIT`) so `procs` stops signalling its pid,
/// then collects the status.
fn wait_child(ctx: &Ctx, shared: &Shared, mut child: Child) {
    if let Some(pid) = Pid::from_raw(child.id() as i32) {
        while let Err(Errno::INTR) = rustix::process::waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        ) {}
    }
    procs::exited(ctx, child.id());
    let st = child.wait().ok();
    *lock(&shared.status) = st;
}

/// The stream's control loop: client input and credit, cancel, overflow, foreground changes and
/// the end of the program.
fn run(
    ctx: &Ctx,
    shared: &Shared,
    pid: u32,
    master: &OwnedFd,
    mut input: Option<Input>,
    mut writer: Option<Sender<Vec<u8>>>,
    owed: &AtomicUsize,
) {
    let mut fg = pid;
    let mut closing = false;
    let mut exited_at: Option<Instant> = None;
    loop {
        let got = match &input {
            Some(rx) => match rx.recv_timeout(TICK) {
                Ok(i) => Some(i),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    input = None;
                    None
                }
            },
            None => {
                thread::sleep(TICK);
                None
            }
        };
        match got {
            Some(Inbound::Data(d)) if !closing => {
                let n = d.len();
                // Only this thread adds, so the check and the add cannot race; the writer only
                // takes away what it wrote, after this add.
                if owed.load(Ordering::Acquire) + n > INPUT_CREDIT {
                    if let Some(s) = lock(&shared.stream).take() {
                        ctx.log().event("pty_input_full", s.id(), n as u64);
                        s.finish(Err(RpcError::Busy("input past its credit".into())));
                    }
                    shared.wake();
                } else {
                    owed.fetch_add(n, Ordering::AcqRel);
                    if !writer.as_ref().is_some_and(|w| w.send(d).is_ok()) {
                        owed.fetch_sub(n, Ordering::AcqRel);
                    }
                }
            }
            Some(Inbound::Credit(n)) => {
                let mut c = lock(&shared.credit);
                *c = c.saturating_add(u64::from(n));
                shared.credit_cv.notify_all();
            }
            // No more input from the client; what is queued is still written.
            Some(Inbound::End) => writer = None,
            Some(Inbound::Data(_)) | None => {}
        }

        let answered = lock(&shared.stream).is_none();
        let cancelled = shared.with_stream(Stream::is_cancelled).unwrap_or(false);
        if !closing && (cancelled || answered) {
            // Tab closed, Shutdown, or the input overflowed: the session ends now.
            closing = true;
            input = None;
            writer = None;
            shared.input_stop.store(true, Ordering::Release);
            shared.wake();
            procs::close(ctx, pid);
        }

        procs::tick(ctx);
        if lock(&shared.status).is_some() {
            let at = *exited_at.get_or_insert_with(Instant::now);
            if shared.eof.load(Ordering::Acquire) || at.elapsed() >= EXIT_DRAIN || closing {
                return;
            }
        } else if !closing
            && ctx.connected()
            && !shared.lost.load(Ordering::Acquire)
            && let Ok(p) = rustix::termios::tcgetpgrp(master.as_fd())
        {
            let now = p.as_raw_nonzero().get() as u32;
            if now != fg {
                fg = now;
                let evt = Event::PtyFg {
                    shell: now == pid,
                    pgid: now,
                };
                shared.with_stream(|s| s.event(evt));
            }
        }
    }
}

/// PTY output → Data frames, only within the client's credit and never after a drop.
fn read_loop(ctx: &Ctx, shared: &Shared, master: &OwnedFd) {
    let stop = || {
        shared.done.load(Ordering::Acquire)
            || shared.lost.load(Ordering::Acquire)
            || !procs::reading(ctx)
    };
    let mut buf = vec![0u8; MAX_DATA];
    loop {
        let want = {
            let mut c = lock(&shared.credit);
            while *c == 0 && !stop() {
                c = shared
                    .credit_cv
                    .wait_timeout(c, Duration::from_millis(250))
                    .map_or_else(|e| e.into_inner().0, |r| r.0);
            }
            if stop() {
                return;
            }
            usize::try_from(*c).unwrap_or(MAX_DATA).min(MAX_DATA)
        };
        let n = match rustix::io::read(master, &mut buf[..want]) {
            Ok(0) => {
                shared.eof.store(true, Ordering::Release);
                return;
            }
            Ok(n) => n,
            Err(Errno::INTR) => continue,
            Err(Errno::AGAIN) => {
                if !ready(master, PollFlags::IN, &stop) {
                    return;
                }
                continue;
            }
            // EIO: every slave descriptor is closed.
            Err(_) => {
                shared.eof.store(true, Ordering::Release);
                return;
            }
        };
        // Read after a drop: dropped, and reading stops here.
        if stop() {
            return;
        }
        {
            let mut c = lock(&shared.credit);
            *c = c.saturating_sub(n as u64);
        }
        let sent = shared.with_stream(|s| (s.data(Lane::Interactive, &buf[..n]), s.is_cancelled()));
        match sent {
            Some((Ok(()), _)) => {}
            Some((Err(_), cancelled)) => {
                if !cancelled {
                    shared.lost.store(true, Ordering::Release);
                }
                return;
            }
            None => return,
        }
    }
}

/// Queued client input → the PTY; written bytes go back to the client as input credit in
/// batches. A program that reads nothing blocks this write, so nothing more is granted and the
/// client waits with what it has not sent. The master is non-blocking, so a closing session
/// stops this thread even while the PTY is full: it never holds the master past its stream.
fn write_loop(master: &OwnedFd, rx: &Receiver<Vec<u8>>, owed: &AtomicUsize, shared: &Shared) {
    let stop = || shared.input_stop.load(Ordering::Acquire) || shared.done.load(Ordering::Acquire);
    let mut written = 0usize;
    while let Ok(bytes) = rx.recv() {
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            if stop() {
                return;
            }
            match rustix::io::write(master, rest) {
                Ok(n) => rest = &rest[n..],
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => {
                    if !ready(master, PollFlags::OUT, &stop) {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
        written += bytes.len();
        if written >= INPUT_GRANT_BATCH {
            grant(owed, shared, written);
            written = 0;
        }
    }
}

/// How long a reader or writer waiting on the master sleeps before it looks at its stop
/// condition again.
const MASTER_WAIT: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 100_000_000,
};

/// Waits until the non-blocking master is ready for `events` (or hung up); false once `stop`
/// holds or poll fails.
fn ready(master: &OwnedFd, events: PollFlags, stop: &impl Fn() -> bool) -> bool {
    loop {
        if stop() {
            return false;
        }
        match poll(&mut [PollFd::new(master, events)], Some(&MASTER_WAIT)) {
            Ok(0) | Err(Errno::INTR) => {}
            // Ready, hung up or in error: the next read or write tells which.
            Ok(_) => return true,
            Err(_) => return false,
        }
    }
}

/// Gives `n` written bytes back to the client. They leave the owed count before the grant is
/// sent, so input that answers the grant never looks over credit. A grant that cannot be sent
/// (answered stream, dropped link) ends with the stream.
fn grant(owed: &AtomicUsize, shared: &Shared, n: usize) {
    owed.fetch_sub(n, Ordering::AcqRel);
    let bytes = u32::try_from(n).unwrap_or(u32::MAX);
    let _ = shared.with_stream(|s| s.input_credit(bytes));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// Forks a child that applies `cloexec_from_3` and reports whether `fd` is still open
    /// across exec of `sh` (exit 0 = inherited).
    fn inherited_after_cloexec(use_proc: bool) -> bool {
        use std::os::fd::{FromRawFd, IntoRawFd};
        let file = std::fs::File::open("/dev/null").unwrap();
        let fd = rustix::io::fcntl_dupfd_cloexec(&file, 10).unwrap();
        // Clear CLOEXEC on the duplicate.
        rustix::io::fcntl_setfd(&fd, FdFlags::empty()).unwrap();
        let raw = fd.into_raw_fd();
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(format!("[ -e /proc/self/fd/{raw} ]"));
        cmd.arg0("sh").env_clear();
        unsafe {
            cmd.pre_exec(move || {
                cloexec_from_3(1024, use_proc);
                Ok(())
            });
        }
        // The shell itself opens nothing at that number, so existence means inherited.
        let ok = cmd.status().unwrap().success();
        drop(unsafe { OwnedFd::from_raw_fd(raw) });
        ok
    }

    #[test]
    fn cloexec_proc_listing_stops_fd_inheritance() {
        assert!(!inherited_after_cloexec(true));
    }

    #[test]
    fn cloexec_listing_rejects_a_dir_that_is_not_procfs() {
        let d = tempfile::tempdir().unwrap();
        let c = std::ffi::CString::new(d.path().as_os_str().as_bytes()).unwrap();
        assert!(!cloexec_from_listing(&c));
        assert!(cloexec_from_listing(c"/proc/self/fd"));
    }

    #[test]
    fn cloexec_walk_fallback_stops_fd_inheritance() {
        assert!(!inherited_after_cloexec(false));
    }

    fn own(vars: &[(&str, &str)]) -> impl Iterator<Item = (OsString, OsString)> {
        vars.iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn get<'a>(env: &'a [(OsString, OsString)], k: &str) -> Option<&'a OsStr> {
        env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_os_str())
    }

    #[test]
    fn pty_env_keeps_only_allowed_client_names_and_forces_term() {
        let client: Vec<(String, Vec<u8>)> = [
            ("COLORTERM", "truecolor"),
            ("LANG", "de_DE.UTF-8"),
            ("LC_ALL", "C"),
            ("LC_", "x"),
            ("LC_lower", "x"),
            ("TERM", "dumb"),
            ("CLAUDE_CONFIG_DIR", "/home/me/.claude"),
            ("CODEX_HOME", "/home/me/.codex"),
            ("BROWSER", "firefox"),
            ("SSH_AUTH_SOCK", "/tmp/agent"),
            ("OPENAI_API_KEY", "sk-1"),
            ("GH_TOKEN", "t"),
            ("PATH", "/evil"),
            ("LD_PRELOAD", "/evil.so"),
            ("HOME", "/home/me"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.as_bytes().to_vec()))
        .collect();
        let env = child_env(
            own(&[
                ("PATH", ".:/usr/bin::bin:/bin"),
                ("HOME", "/srv/home"),
                ("TERM", "screen"),
                ("LANG", "C"),
                ("VR_SERVER_GRACE_MS", "1"),
                ("VR_IDE_STATE_DIR", "/x"),
            ]),
            &client,
            false,
        );
        assert_eq!(get(&env, "TERM"), Some(OsStr::new("xterm-256color")));
        assert_eq!(get(&env, "COLORTERM"), Some(OsStr::new("truecolor")));
        assert_eq!(get(&env, "LANG"), Some(OsStr::new("de_DE.UTF-8")));
        assert_eq!(get(&env, "LC_ALL"), Some(OsStr::new("C")));
        assert_eq!(
            get(&env, "HOME"),
            Some(OsStr::new("/srv/home")),
            "server's own"
        );
        assert_eq!(
            get(&env, "PATH"),
            Some(OsStr::new(".:/usr/bin::bin:/bin")),
            "a shell keeps the server PATH (its login files set it anyway)"
        );
        for gone in [
            "LC_",
            "LC_lower",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "BROWSER",
            "SSH_AUTH_SOCK",
            "OPENAI_API_KEY",
            "GH_TOKEN",
            "LD_PRELOAD",
            "VR_SERVER_GRACE_MS",
            "VR_IDE_STATE_DIR",
        ] {
            assert_eq!(get(&env, gone), None, "{gone}");
        }
        let agent = child_env(own(&[("PATH", ".:/usr/bin::bin:/bin")]), &[], true);
        assert_eq!(get(&agent, "PATH"), Some(OsStr::new("/usr/bin:/bin")));
    }

    #[test]
    fn pty_shell_home_replaces_home_and_drops_start_up_file_variables() {
        let env = child_env(
            own(&[
                ("PATH", "/usr/bin:/bin"),
                ("HOME", "/home/me"),
                ("ENV", "/home/me/.shrc"),
                ("BASH_ENV", "/home/me/.bashrc"),
                ("ZDOTDIR", "/home/me/.zsh"),
                ("LANG", "C"),
            ]),
            &[],
            false,
        );
        let env = in_home(env, Path::new("/tmp/empty-home"));
        assert_eq!(get(&env, "HOME"), Some(OsStr::new("/tmp/empty-home")));
        assert_eq!(
            env.iter().filter(|(k, _)| k == "HOME").count(),
            1,
            "one HOME: {env:?}"
        );
        for gone in STARTUP_FILE_VARS {
            assert_eq!(get(&env, gone), None, "{gone}");
        }
        assert_eq!(get(&env, "PATH"), Some(OsStr::new("/usr/bin:/bin")));
        assert_eq!(get(&env, "LANG"), Some(OsStr::new("C")));
        assert_eq!(get(&env, "TERM"), Some(OsStr::new(TERM)));
    }

    #[test]
    fn pty_tools_are_found_on_absolute_path_entries_only() {
        let d = tempfile::tempdir().expect("tempdir");
        let bin = d.path().join("bin");
        std::fs::create_dir(&bin).expect("mkdir");
        let tool = bin.join("claude");
        std::fs::write(&tool, "#!/bin/sh\n").expect("write");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let plain = bin.join("codex");
        std::fs::write(&plain, "not executable").expect("write");
        let path = OsString::from(format!(".:bin::{}", bin.display()));
        assert_eq!(find_tool("claude", Some(&path)), Some(tool));
        assert_eq!(find_tool("codex", Some(&path)), None, "not executable");
        let rel_only = OsString::from(".:bin:");
        assert_eq!(find_tool("claude", Some(&rel_only)), None);
        for bad in ["claude; id", "../claude", "a/b", "", ".", "..", "Claude"] {
            assert_eq!(find_tool(bad, Some(&path)), None, "{bad:?}");
        }
    }

    fn base(d: &Path) -> OwnedFd {
        open_dir(d.as_os_str().as_bytes()).expect("base")
    }

    fn real(fd: &OwnedFd) -> PathBuf {
        std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd())).expect("link")
    }

    #[test]
    fn pty_cwd_resolves_beneath_its_base_on_both_paths() {
        let d = tempfile::tempdir().expect("tempdir");
        let root = d.path().join("root");
        std::fs::create_dir_all(root.join("a/b")).expect("mkdir");
        std::fs::create_dir(d.path().join("outside")).expect("mkdir");
        symlink("../outside", root.join("out")).expect("link");
        symlink("/", root.join("abs")).expect("link");
        symlink("a", root.join("inner")).expect("link");
        std::fs::write(root.join("file"), b"x").expect("file");
        let root_real = root.canonicalize().expect("canon");
        for walk in [false, true] {
            let go = |rel: &[u8]| {
                if walk {
                    dir_beneath_walk(base(&root), rel)
                } else {
                    dir_beneath(base(&root), rel)
                }
            };
            assert_eq!(real(&go(b"").expect("root")), root_real);
            assert_eq!(real(&go(b"a/b").expect("a/b")), root_real.join("a/b"));
            assert_eq!(go(b"out").err(), Some(RpcError::BadPath), "walk={walk}");
            assert_eq!(go(b"abs").err(), Some(RpcError::BadPath), "walk={walk}");
            assert_eq!(go(b"missing").err(), Some(RpcError::NotFound));
            assert_eq!(go(b"file").err(), Some(RpcError::NotDir));
            if walk {
                assert_eq!(
                    go(b"inner").err(),
                    Some(RpcError::BadPath),
                    "no link at all"
                );
                assert_eq!(go(b"a/../..").err(), Some(RpcError::BadPath));
            } else {
                assert_eq!(real(&go(b"inner").expect("inner")), root_real.join("a"));
                assert_eq!(go(b"a/../..").err(), Some(RpcError::BadPath));
            }
        }
    }

    #[test]
    fn pty_slots_stop_at_the_cap_and_come_back() {
        let n = AtomicUsize::new(0);
        let slots: Vec<Slot<'_>> = (0..MAX_PTYS)
            .map(|_| Slot::take(&n).expect("slot"))
            .collect();
        assert!(Slot::take(&n).is_none(), "17th refused");
        drop(slots);
        assert!(Slot::take(&n).is_some());
    }
}
