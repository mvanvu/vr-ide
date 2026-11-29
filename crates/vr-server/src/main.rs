//! The `vr-server` helper binary: `--stdio` serves one client over stdin/stdout.
//!
//! Start-up order: exact arguments, the id rule (SEC-R28, root refusal), process hardening
//! (umask 077 for the helper, not dumpable, no core files, child subreaper — SEC-R20, SEC-R26;
//! terminals get the starting umask back and may raise their core limit), the SIGHUP
//! hook, then [`vr_server::serve`] on stdin/stdout. Nothing reaches stdout before the start
//! marker; a refusal exits with its code and writes only a short fixed line to stderr.
//! SIGPIPE is already ignored by the Rust runtime, so a closed stdout is an `EPIPE` the writer
//! sees, not a kill.

use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::path::PathBuf;

use vr_server::limits::grace_from_env;
use vr_server::log::Log;
use vr_server::{End, Ids, Mode, Refusal, ServeOptions, check_ids, parse_args, serve};

const EXIT_USAGE: u8 = 2;
const EXIT_ROOT: u8 = 3;
const EXIT_ELEVATED: u8 = 4;
const EXIT_BAD_START: u8 = 5;
const EXIT_HARDENING: u8 = 6;

/// Hardens the helper itself; returns the umask it had before, which its terminals get back.
fn harden() -> io::Result<u32> {
    use rustix::process::{
        DumpableBehavior, Resource, Rlimit, getpid, getrlimit, set_child_subreaper,
        set_dumpable_behavior, setrlimit, umask,
    };
    let before = umask(rustix::fs::Mode::from_raw_mode(0o077));
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    // Only the current limit: a user's shell started on a PTY may still raise `ulimit -c`.
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: getrlimit(Resource::Core).maximum,
        },
    )?;
    set_child_subreaper(Some(getpid()))?;
    Ok(before.bits())
}

/// SIGHUP → a message on the returned channel, through a self-pipe: the handler only writes one
/// byte, which is async-signal-safe. A handler (not `SIG_IGN`) is used on purpose: exec resets
/// handled signals to the default, so PTY children still get normal hangup behaviour.
mod sighup {
    use std::io::{self, Read};
    use std::os::fd::IntoRawFd;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::mpsc::{self, Receiver};

    static PIPE: AtomicI32 = AtomicI32::new(-1);
    const SIGHUP: i32 = 1;
    const SIG_ERR: usize = usize::MAX;

    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
        fn write(fd: i32, buf: *const std::ffi::c_void, n: usize) -> isize;
    }

    extern "C" fn on_hup(_sig: i32) {
        let fd = PIPE.load(Ordering::Relaxed);
        if fd >= 0 {
            let b = 1u8;
            // SAFETY: write(2) is async-signal-safe; `b` outlives the call.
            unsafe {
                write(fd, (&raw const b).cast(), 1);
            }
        }
    }

    pub fn install() -> io::Result<Receiver<()>> {
        let (mut r, w) = io::pipe()?;
        PIPE.store(w.into_raw_fd(), Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("vr-server-sighup".into())
            .spawn(move || {
                let mut b = [0u8; 1];
                while matches!(r.read(&mut b), Ok(1)) {
                    if tx.send(()).is_err() {
                        return;
                    }
                }
            })?;
        // SAFETY: `on_hup` only loads an atomic and calls write(2).
        let prev = unsafe { signal(SIGHUP, on_hup) };
        if prev == SIG_ERR {
            return Err(io::Error::last_os_error());
        }
        Ok(rx)
    }
}

fn stdio_file(fd: std::os::fd::BorrowedFd<'_>) -> io::Result<File> {
    Ok(File::from(fd.try_clone_to_owned()?))
}

fn run(allow_root: bool) -> u8 {
    if let Err(r) = check_ids(Ids::current(), allow_root) {
        eprintln!("vr-server: {r}");
        return match r {
            Refusal::Root => EXIT_ROOT,
            Refusal::Elevated => EXIT_ELEVATED,
        };
    }
    match harden() {
        Ok(mask) => vr_server::pty::set_child_umask(mask),
        Err(_) => {
            eprintln!("vr-server: process hardening failed");
            return EXIT_HARDENING;
        }
    }
    // Without the hook a drop is still seen through stdin EOF and the heartbeat.
    let hangup = sighup::install().ok();
    // Layout: <install dir>/<version id>/vr-server.
    let exe = std::env::current_exe().ok();
    let version_dir: Option<PathBuf> = exe.as_deref().and_then(|e| e.parent()).map(Into::into);
    let install_dir = version_dir
        .as_deref()
        .and_then(|d| d.parent())
        .map(PathBuf::from);
    let log = match (&version_dir, std::env::var_os("VR_SERVER_LOG")) {
        (Some(dir), Some(v)) if v == "1" => Log::open(dir).unwrap_or_default(),
        _ => Log::off(),
    };
    let grace = grace_from_env(std::env::var("VR_SERVER_GRACE_MS").ok().as_deref());
    let (Ok(stdin), Ok(stdout)) = (
        stdio_file(io::stdin().as_fd()),
        stdio_file(io::stdout().as_fd()),
    ) else {
        return EXIT_BAD_START;
    };
    let opts = ServeOptions {
        grace,
        install_dir,
        log,
        hangup,
        ..ServeOptions::default()
    };
    match serve(stdin, stdout, opts) {
        End::BadStart(_) => EXIT_BAD_START,
        End::Shutdown | End::Dropped(_) => 0,
    }
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let code = match parse_args(&args) {
        Some(Mode::Version) => {
            println!("vr-server {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Some(Mode::Stdio { allow_root }) => run(allow_root),
        None => {
            eprintln!("usage: vr-server --stdio [--allow-root] | --version");
            EXIT_USAGE
        }
    };
    // Exit at once: a writer blocked on a dead stdout must not keep the process alive.
    std::process::exit(i32::from(code))
}
