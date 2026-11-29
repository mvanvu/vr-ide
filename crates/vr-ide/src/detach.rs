//! Window mode leaves the terminal it was started from (D95), as `code` does: the launcher
//! starts the window in a process of its own session and waits only until the window shows.
//! Until then that process still writes to the terminal (a start error, a panic), so what goes
//! wrong at the start is read there; once the window shows it reads `/dev/null`, writes to a log
//! in the state dir, and the launcher exits 0. The shell prompt is back, and neither ctrl+c nor
//! closing that terminal reaches the window (it has no controlling terminal).
//!
//! A start error the window reports (no display server answers) brings the launcher's own
//! terminal UI up instead, as the window did before it left the terminal.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::OnceLock;

/// The first argument of the window process the launcher starts (not for people).
pub const CHILD_FLAG: &str = "--detached-window";
/// Keeps the window in the launching terminal: its output stays there and ctrl+c quits it
/// (with the quit guard), as before D95. For debugging.
pub const FOREGROUND_FLAG: &str = "--foreground";
/// The window process's stdout and stderr once it left the terminal, in the state dir.
pub const LOG_NAME: &str = "window.log";
/// A log larger than this is emptied by the next window start.
pub const LOG_LIMIT: u64 = 1 << 20;

const SHOWN: &str = "vr-ide-window-shown";
const START_ERROR: &str = "vr-ide-window-start-error ";

/// Removes [`CHILD_FLAG`] when it is the first argument (where the launcher puts it); true when
/// it was there.
pub fn take_child_flag(args: &mut Vec<OsString>) -> bool {
    if args.first().is_some_and(|a| a == CHILD_FLAG) {
        args.remove(0);
        true
    } else {
        false
    }
}

/// Removes every [`FOREGROUND_FLAG`]; true when there was one.
pub fn take_foreground_flag(args: &mut Vec<OsString>) -> bool {
    let before = args.len();
    args.retain(|a| a != FOREGROUND_FLAG);
    args.len() != before
}

/// Whether this launch leaves the terminal: a window, no `--foreground`, not a smoke run
/// (`VR_IDE_EXIT_AFTER_FIRST_FRAME`, whose exit status is the result), and a terminal on
/// stdin, stdout or stderr to leave (a desktop launcher has none: it starts as before).
pub fn wanted(window: bool, foreground: bool, smoke: bool, on_terminal: bool) -> bool {
    window && !foreground && !smoke && on_terminal
}

/// Whether stdin, stdout or stderr is a terminal.
pub fn on_terminal() -> bool {
    use std::io::IsTerminal;
    io::stdin().is_terminal() || io::stdout().is_terminal() || io::stderr().is_terminal()
}

/// What the window process told the launcher.
#[derive(Debug, PartialEq, Eq)]
pub enum Report {
    /// The window showed; the process left the terminal.
    Shown,
    /// The window could not start; the process ends.
    StartError(String),
}

/// Reads the window process's stdout until it reports; any other line but an empty one is
/// passed to `echo` (it would have reached the terminal). A report starts a line of its own:
/// the writer puts a newline before it. `None`: the process closed stdout without a report.
pub fn read_report(mut from: impl BufRead, echo: &mut dyn Write) -> Option<Report> {
    // Bytes, not text: a line that is not UTF-8 must not end the read (the launcher would then
    // hold the terminal until the window closes).
    let mut line = Vec::new();
    loop {
        line.clear();
        match from.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        if text == SHOWN.as_bytes() {
            return Some(Report::Shown);
        }
        if let Some(e) = text.strip_prefix(START_ERROR.as_bytes()) {
            return Some(Report::StartError(String::from_utf8_lossy(e).into_owned()));
        }
        if !text.is_empty() {
            let _ = echo.write_all(text);
            let _ = echo.write_all(b"\n");
        }
    }
}

/// How the launch of the window process went.
#[derive(Debug)]
pub enum Started {
    /// The window shows in process `pid`, which no longer uses the terminal.
    Shown(u32),
    /// The window could not start (the process has ended): the reason.
    StartError(String),
    /// The process ended before its window showed.
    Ended(ExitStatus),
}

/// Starts `cmd` (the window process: [`CHILD_FLAG`] first) in a new session, stdin from
/// `/dev/null`, stderr on the launcher's, and waits for its report.
pub fn launch(mut cmd: Command) -> io::Result<Started> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
        unsafe {
            cmd.pre_exec(|| {
                rustix::process::setsid()
                    .map(|_| ())
                    .map_err(io::Error::from)
            });
        }
    }
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let Some(out) = child.stdout.take() else {
        return Ok(Started::Ended(child.wait()?));
    };
    match read_report(BufReader::new(out), &mut io::stdout()) {
        // The launcher exits now; the window process is reparented and reaped by init.
        Some(Report::Shown) => Ok(Started::Shown(pid)),
        Some(Report::StartError(e)) => {
            let _ = child.wait();
            Ok(Started::StartError(e))
        }
        None => Ok(Started::Ended(child.wait()?)),
    }
}

/// Set in the window process ([`CHILD_FLAG`]): where its output goes once the window shows.
static CHILD_LOG: OnceLock<PathBuf> = OnceLock::new();

/// Marks this process as the window process of a launcher; `log` is its log once the window
/// shows.
pub fn become_child(log: PathBuf) {
    let _ = CHILD_LOG.set(log);
}

/// Whether this process is the window process of a launcher.
pub fn is_child() -> bool {
    CHILD_LOG.get().is_some()
}

/// The window showed: in the window process of a launcher, leave the terminal and tell the
/// launcher (once). Anywhere else, nothing.
pub fn window_shown() {
    static DONE: OnceLock<()> = OnceLock::new();
    let Some(log) = CHILD_LOG.get() else {
        return;
    };
    if DONE.set(()).is_err() {
        return;
    }
    // The report goes out last, so the launcher exits only once nothing writes to the terminal.
    let pipe = report_pipe();
    let _ = io::stdout().flush();
    if let Err(e) = leave_terminal(log) {
        eprintln!("vr-ide: cannot leave the terminal: {e}");
    }
    if let Ok(mut pipe) = pipe {
        let _ = writeln!(pipe, "\n{SHOWN}");
    }
}

/// A copy of stdout (the report pipe while the launcher waits), close-on-exec: a process
/// another thread starts meanwhile must not inherit it.
pub fn report_pipe() -> io::Result<File> {
    Ok(File::from(rustix::io::fcntl_dupfd_cloexec(
        io::stdout(),
        3,
    )?))
}

/// The window could not start: tell the launcher and end the process (it falls back to the
/// terminal UI itself).
pub fn start_error(error: &str) -> ! {
    let line = error.replace(['\n', '\r'], " ");
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "\n{START_ERROR}{line}");
    let _ = out.flush();
    std::process::exit(3)
}

/// stdin from `/dev/null`, stdout and stderr appended to `log` (only this user can read it; a
/// log over [`LOG_LIMIT`] starts again empty). Without the log, `/dev/null`.
fn leave_terminal(log: &Path) -> io::Result<()> {
    let null = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")?;
    let out = match open_log(log) {
        Ok(f) => f,
        Err(_) => null.try_clone()?,
    };
    rustix::stdio::dup2_stdin(&null)?;
    rustix::stdio::dup2_stdout(&out)?;
    rustix::stdio::dup2_stderr(&out)?;
    Ok(())
}

/// Opens the window log for appending, emptied first when it grew past [`LOG_LIMIT`]. As the
/// server's log (`vr-server` `log.rs`): a new state dir is private, a link at the path is not
/// followed, a FIFO is refused at once (never waited on: the window would freeze at its first
/// frame), the file must be this user's regular file, and its mode is set to 0600.
pub fn open_log(log: &Path) -> io::Result<File> {
    if let Some(dir) = log.parent() {
        crate::recovery::create_private_dir(dir)?;
    }
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
        );
    }
    let file = opts.open(log)?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if !meta.file_type().is_file() || meta.uid() != rustix::process::geteuid().as_raw() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the window log is not your own regular file",
            ));
        }
        if meta.permissions().mode() & 0o777 != 0o600 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
    }
    if meta.len() > LOG_LIMIT {
        file.set_len(0)?;
    }
    Ok(file)
}
