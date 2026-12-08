//! IDE reload (D116): "IDE: Reload" and `/reload` close this vr-ide and start the installed
//! binary again on the same window state. Nothing reloads or redraws by itself while vr-ide
//! runs; only this command restarts it.
//!
//! [`request`] decides everything before anything ends: it checks that the installed binary
//! is executable and answers [`PROBE_FLAG`] with this build's [`PROTOCOL`], keeps the unsaved
//! buffers in the recovery folder, records the foreground command of each local terminal (a
//! job the shell started whose own stdin, stdout and stderr are the terminal, argv read in
//! full from `/proc`, the shell's folder; never a pipeline, a redirect or an interactive
//! shell), and writes the snapshot to a one-shot reload
//! file in the state folder (`crate::session::start_reload` reads it, the restore removes it).
//! Any failure is an error notice and vr-ide keeps running. Then it quits as on `app.quit`:
//! the session file (of a `--session` window) is saved, terminals and AI sessions end. `main`
//! then calls [`finish`]: the App is dropped, then [`restart`]: the window
//! starts the new vr-ide without a terminal, as the desktop launcher does; the terminal UI
//! replaces itself in the same terminal (exec). The new vr-ide reopens the workspace, files,
//! layout, terminals and AI sessions (resumed by id) and types each recorded command into its
//! terminal.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use crate::app::App;
use crate::commands::terminal::TermTab;
use crate::session::{self, ReloadSection, TerminalCommand};

/// The hidden flag of a vr-ide started by a reload: `--reload <pid>` names the reload file of
/// the vr-ide with that pid.
pub const RELOAD_FLAG: &str = "--reload";

/// What a requested reload starts once this vr-ide has ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The installed binary (checked: an executable regular file).
    pub exe: PathBuf,
    /// The pid whose reload file the new vr-ide reads.
    pub pid: u32,
    /// The reload file written.
    pub file: PathBuf,
    /// Terminals whose command is typed again.
    pub commands: usize,
    /// Terminals whose command is not run again.
    pub skipped: usize,
}

/// How this vr-ide runs, so the new one runs the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Tui,
    Window,
}

/// `current_exe` names a replaced binary `<path> (deleted)`: the installed path is the one
/// without that suffix, so a reload after an install runs the new build.
pub fn strip_deleted(p: PathBuf) -> PathBuf {
    const SUFFIX: &str = " (deleted)";
    match p.to_str().and_then(|s| s.strip_suffix(SUFFIX)) {
        Some(s) => PathBuf::from(s),
        None => p,
    }
}

/// The installed binary: [`std::env::current_exe`] without the `(deleted)` suffix.
pub fn installed_exe() -> io::Result<PathBuf> {
    std::env::current_exe().map(strip_deleted)
}

/// Whether `p` can be started: an existing regular file this user may execute.
pub fn check_exe(p: &Path) -> Result<(), String> {
    let m = std::fs::metadata(p).map_err(|e| e.to_string())?;
    if !m.is_file() {
        return Err("not a regular file".into());
    }
    rustix::fs::access(p, rustix::fs::Access::EXEC_OK).map_err(|e| io::Error::from(e).to_string())
}

/// The hidden flag that asks a vr-ide binary whether it can take a reload: it prints
/// [`PROBE_TOKEN`] and [`PROTOCOL`] and exits 0, before anything else starts.
pub const PROBE_FLAG: &str = "--reload-probe";
/// What a binary answers [`PROBE_FLAG`] with, then a space and its [`PROTOCOL`].
pub const PROBE_TOKEN: &str = "vr-ide-reload-probe";
/// The reload file and `--reload <pid>` as this build writes and reads them; a binary that
/// answers another number cannot take this reload.
pub const PROTOCOL: u32 = 1;
/// How long the probe may take.
pub const PROBE_WAIT: Duration = Duration::from_secs(5);

/// `main`'s answer to [`PROBE_FLAG`] (alone): the line to print, then exit 0.
pub fn probe_reply(args: &[OsString]) -> Option<String> {
    (args.len() == 1 && args[0] == PROBE_FLAG).then(|| format!("{PROBE_TOKEN} {PROTOCOL}"))
}

/// Runs `exe` [`PROBE_FLAG`] (stdin and stderr closed) and checks its answer within `wait`:
/// exit 0 and exactly `<token> <protocol>` on stdout. A probe still running then is killed.
pub fn probe(exe: &Path, wait: Duration) -> Result<(), String> {
    use std::io::Read;
    let mut cmd = Command::new(exe);
    cmd.arg(PROBE_FLAG)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // A binary just written may still be open for writing in a child another thread forked
    // (ETXTBSY until that child execs): a few short tries.
    let mut tries = 0;
    let mut child = loop {
        match cmd.spawn() {
            Ok(c) => break c,
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let end = Instant::now() + wait;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "it did not answer {PROBE_FLAG} within {} s",
                    wait.as_secs_f32()
                ));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.by_ref().take(256).read_to_string(&mut out);
    }
    if !status.success() {
        return Err(format!("{PROBE_FLAG} ended with {status}"));
    }
    let want = format!("{PROBE_TOKEN} {PROTOCOL}");
    let got = out.trim_end_matches('\n');
    if got != want {
        return Err(format!(
            "it answered {PROBE_FLAG} with {:?}, not {want:?} (another vr-ide version)",
            got.chars().take(80).collect::<String>()
        ));
    }
    Ok(())
}

/// "IDE: Reload": [`request_with`] the installed binary, or the newest install of vr-ide when
/// one was installed after it (D-WS2-25, [`crate::newest::reload_target`]).
pub fn request(app: &mut App) {
    let prefer = app.settings.prefer_newest_install;
    request_with(
        app,
        installed_exe().map(|p| crate::newest::reload_target(prefer, p)),
    );
}

/// Checks, keeps and records everything (see the module docs), then quits; on any failure an
/// error notice and vr-ide keeps running.
pub fn request_with(app: &mut App, exe: io::Result<PathBuf>) {
    if crate::commands::search::quit_block(app).is_some() {
        app.warn(app.t("reload.replace_running"));
        return;
    }
    let Some(state) = app.ai.state_dir.clone() else {
        app.error(app.t("reload.no_state"));
        return;
    };
    let exe = match exe.map(strip_deleted) {
        Ok(exe) => exe,
        Err(e) => {
            let text = app.tf(
                "reload.cannot_start",
                &[("path", &"vr-ide"), ("error", &e.to_string())],
            );
            app.error(text);
            return;
        }
    };
    if let Err(e) = check_exe(&exe).and_then(|()| probe(&exe, PROBE_WAIT)) {
        let text = app.tf(
            "reload.cannot_start",
            &[("path", &exe.display()), ("error", &e)],
        );
        app.error(text);
        return;
    }
    let all: Vec<usize> = (0..app.docs.len()).collect();
    let kept = match app.keep_discarded(&all) {
        Ok(kept) => kept,
        Err(e) => {
            app.error(e);
            return;
        }
    };
    let mut s = session::snapshot_for_reload(app);
    // A command goes with a terminal the snapshot keeps, by its index there: only LOCAL tabs
    // ([`foreground_command`]); a window whose snapshot keeps none (a remote window lists only
    // the workspace to reconnect to) records none.
    let (commands, skipped) = if s.terminal.folders.is_empty() {
        (Vec::new(), 0)
    } else {
        capture_commands(app)
    };
    let pid = std::process::id();
    let file = state.join(session::reload_file_name(pid));
    let count = commands.len();
    s.reload = Some(ReloadSection {
        keep_session: session::keeps(app),
        commands,
        kept,
        skipped,
    });
    if let Err(e) = session::write_reload(&file, &s) {
        let text = app.tf(
            "reload.write_failed",
            &[("file", &file.display()), ("error", &e)],
        );
        app.error(text);
        return;
    }
    app.reload = Some(Plan {
        exe,
        pid,
        file,
        commands: count,
        skipped,
    });
    app.quit = true;
}

/// The foreground command of each local terminal the session keeps, by its index there, and
/// how many terminals ran a command that is not run again.
fn capture_commands(app: &App) -> (Vec<TerminalCommand>, usize) {
    let mut commands = Vec::new();
    let mut skipped = 0;
    for (at, i) in session::kept_terminals(app).into_iter().enumerate() {
        match foreground_command(&app.terminal.tabs[i]) {
            Foreground::Idle => {}
            Foreground::Skipped => skipped += 1,
            Foreground::Recorded(mut c) => {
                c.terminal = at;
                commands.push(c);
            }
        }
    }
    (commands, skipped)
}

/// What a terminal runs in its foreground, as a reload sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Foreground {
    /// The tab's own shell (or nothing: an exited, SSH or server tab).
    Idle,
    /// A command that is run again: one process, on the terminal, read in full.
    Recorded(TerminalCommand),
    /// A command that is not: a pipeline, a redirect, an interactive shell, or one whose
    /// argv or ids cannot be read in full. Never half-replayed.
    Skipped,
}

/// What runs in the foreground of `tab` (see [`Foreground`]).
pub fn foreground_command(tab: &TermTab) -> Foreground {
    // Only a program of this machine is read and run again: a tab on any SSH place has a
    // server pid.
    let local = tab.place().is_local();
    if !local || tab.ssh.is_some() || tab.connect_login.is_some() || !tab.running() {
        return Foreground::Idle;
    }
    let (Some(shell), Some(pgid)) = (tab.pid(), tab.foreground_pgid()) else {
        return Foreground::Idle;
    };
    if pgid == shell {
        return Foreground::Idle;
    }
    match read_command(pgid, shell) {
        Some(c) => Foreground::Recorded(c),
        None => Foreground::Skipped,
    }
}

/// The command of process `pid` when it leads its own process group in the session of
/// `shell`, is a direct child of `shell` (a pid reused by another program is not), and its
/// own stdin, stdout and stderr are the shell's terminal, from `/proc`. Children it started in
/// its group are fine (`npm run dev`, `make`, `cargo watch` run again); a pipeline (the
/// leader's stdout is a pipe), a redirect and a background job are not recorded. The folder is
/// the shell's: where the line was typed, whatever the program changed to since.
pub(crate) fn read_command(pid: u32, shell: u32) -> Option<TerminalCommand> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (ppid, pgrp, sid) = stat_ids(&stat)?;
    // The shell started it (a job of that shell, not something a program of it started).
    if pgrp != pid || sid != shell || ppid != shell {
        return None;
    }
    let tty = std::fs::read_link(format!("/proc/{shell}/fd/0")).ok()?;
    if !tty.starts_with("/dev/") {
        return None;
    }
    for fd in 0..3 {
        if std::fs::read_link(format!("/proc/{pid}/fd/{fd}")).ok()? != tty {
            return None;
        }
    }
    let argv = parse_cmdline(&std::fs::read(format!("/proc/{pid}/cmdline")).ok()?)?;
    if interactive_shell(&argv) {
        return None;
    }
    let cwd = std::fs::read_link(format!("/proc/{shell}/cwd")).ok()?;
    let c = TerminalCommand {
        terminal: 0,
        argv,
        cwd,
    };
    c.typable().then_some(c)
}

/// Every process of process group `pgid`, from a scan of `/proc` (sorted; tests wait on it).
#[cfg(test)]
pub(crate) fn group_members(pgid: u32) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out: Vec<u32> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|s| stat_ids(&s))
                .is_some_and(|(_, pgrp, _)| pgrp == pgid)
        })
        .collect();
    out.sort_unstable();
    out
}

/// Parent, process group and session of a `/proc/<pid>/stat` line (after the name in
/// parentheses, which may hold anything: the fields start after its last `)`).
fn stat_ids(stat: &str) -> Option<(u32, u32, u32)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut f = rest.split_whitespace();
    // state, ppid, pgrp, session
    let ppid = f.nth(1)?.parse().ok()?;
    let pgrp = f.next()?.parse().ok()?;
    let sid = f.next()?.parse().ok()?;
    Some((ppid, pgrp, sid))
}

/// The arguments of a `/proc/<pid>/cmdline`, only when read in full: each one ends with a NUL
/// (a program that rewrote its arguments usually leaves one string without), all UTF-8.
/// Trailing empty arguments (the NUL padding of a rewritten argv) are dropped.
pub(crate) fn parse_cmdline(bytes: &[u8]) -> Option<Vec<String>> {
    let body = bytes.strip_suffix(b"\0")?;
    if body.is_empty() || body.len() > session::MAX_ARGV_BYTES {
        return None;
    }
    let mut argv: Vec<String> = body
        .split(|b| *b == 0)
        .map(|a| String::from_utf8(a.to_vec()).ok())
        .collect::<Option<_>>()?;
    while argv.last().is_some_and(String::is_empty) {
        argv.pop();
    }
    (!argv.is_empty()).then_some(argv)
}

/// Shells that would wait for input when run again with no script or command.
const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ksh", "mksh", "tcsh", "csh", "nu", "elvish", "xonsh",
];

/// An interactive shell: a known shell given only options (a nested `bash`, `zsh -l`).
pub(crate) fn interactive_shell(argv: &[String]) -> bool {
    let Some(first) = argv.first() else {
        return false;
    };
    let name = first.rsplit('/').next().unwrap_or(first);
    let name = name.trim_start_matches('-');
    SHELLS.contains(&name) && argv[1..].iter().all(|a| a.starts_with('-'))
}

/// The line typed into a restored terminal for `c`: its arguments shell-quoted, and Enter.
/// `c.cwd` is the folder the shell had; only when the restored shell starts elsewhere (its
/// folder fell back to a root) a `cd` into it goes first. `None` when it is not safe to type
/// or that folder is gone.
pub fn command_line(c: &TerminalCommand, shell_dir: &Path) -> Option<String> {
    if !c.typable() {
        return None;
    }
    let mut line = String::new();
    if c.cwd != shell_dir {
        // A reload records the commands of local terminals only.
        if !c.cwd.is_dir() {
            return None;
        }
        line.push_str("cd -- ");
        line.push_str(&crate::ssh::args::quote(c.cwd.to_str()?));
        line.push_str(" && ");
    }
    let words: Vec<String> = c.argv.iter().map(|a| crate::ssh::args::quote(a)).collect();
    line.push_str(&words.join(" "));
    line.push('\r');
    Some(line)
}

/// Removes `--reload <pid>` from `args`: `Some(pid)` when it was there. It stands alone (only
/// `--tui`, already taken, may come with it).
pub fn take_flag(args: &mut Vec<OsString>) -> Result<Option<u32>, String> {
    let Some(at) = args.iter().position(|a| a == RELOAD_FLAG) else {
        return Ok(None);
    };
    let pid = args
        .get(at + 1)
        .and_then(|p| p.to_str())
        .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|p| p.parse::<u32>().ok())
        .filter(|p| *p > 0)
        .ok_or_else(|| format!("{RELOAD_FLAG} takes the pid of the vr-ide that reloaded"))?;
    args.drain(at..at + 2);
    if !args.is_empty() {
        return Err(format!("{RELOAD_FLAG} takes no other argument"));
    }
    Ok(Some(pid))
}

/// The command that starts the new vr-ide for `plan` in `mode`.
pub fn command(plan: &Plan, mode: Mode) -> Command {
    let mut cmd = Command::new(&plan.exe);
    if mode == Mode::Tui {
        cmd.arg(crate::cli::TUI_FLAG);
    }
    cmd.arg(RELOAD_FLAG).arg(plan.pid.to_string());
    cmd
}

/// Starts processes for [`restart`]; tests record instead (they never restart).
pub trait Launcher {
    /// Replaces this process with `cmd` (the terminal UI); returns only on failure.
    fn exec(&mut self, cmd: Command) -> io::Error;
    /// Starts `cmd` as the new window, on its own, without a terminal.
    fn spawn(&mut self, cmd: Command) -> io::Result<()>;
}

/// The real [`Launcher`]: `log` takes the new window's output (the window log).
pub struct System {
    pub log: PathBuf,
}

impl Launcher for System {
    fn exec(&mut self, mut cmd: Command) -> io::Error {
        use std::os::unix::process::CommandExt;
        cmd.exec()
    }

    fn spawn(&mut self, mut cmd: Command) -> io::Result<()> {
        use std::os::unix::process::CommandExt;
        // As the desktop launcher starts it: no terminal (so it opens its window at once and
        // reads the login shell's PATH), its own session, its output in the window log.
        let (out, err) = match crate::detach::open_log(&self.log) {
            Ok(f) => (Stdio::from(f.try_clone()?), Stdio::from(f)),
            Err(_) => (Stdio::null(), Stdio::null()),
        };
        cmd.stdin(Stdio::null()).stdout(out).stderr(err);
        // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
        unsafe {
            cmd.pre_exec(|| {
                rustix::process::setsid()
                    .map(|_| ())
                    .map_err(io::Error::from)
            });
        }
        cmd.spawn().map(drop)
    }
}

/// Starts the new vr-ide once this one has ended (terminal restored, session lock released).
pub fn restart(plan: &Plan, mode: Mode, launcher: &mut dyn Launcher) -> io::Result<()> {
    let cmd = command(plan, mode);
    match mode {
        Mode::Tui => Err(launcher.exec(cmd)),
        Mode::Window => launcher.spawn(cmd),
    }
}

/// The command line that starts the reload by hand, quoted for a shell.
pub fn recovery_command(plan: &Plan, mode: Mode) -> String {
    let cmd = command(plan, mode);
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|a| crate::ssh::args::quote(&a.to_string_lossy()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// After the exit sequence (`event_loop::exit*`) of a vr-ide that asked for a reload: the App
/// is dropped first, so the session lock, the orchestrator lock, its MCP socket, its workers
/// and every other file it holds are let go before the new vr-ide starts (exec runs no
/// destructor). A start that still fails is an error naming the reload file and the command
/// that restores it by hand.
pub fn finish(
    mut app: App,
    result: anyhow::Result<()>,
    mode: Mode,
    launcher: &mut dyn Launcher,
) -> anyhow::Result<()> {
    let Some(plan) = app.reload.take() else {
        return result;
    };
    result?;
    // The repo whose orchestrator lock this window holds: the new vr-ide takes it over.
    let held = app
        .orch
        .get()
        .filter(|o| o.lock().is_some())
        .map(|o| o.repo().to_path_buf());
    drop(app);
    if let Some(repo) = held
        && !wait_lock_free(&repo, LOCK_WAIT)
    {
        // Started anyway: the new window is then a viewer until the lock comes free.
        eprintln!(
            "vr-ide: the orchestrator lock of {} was still held after {} s; starting anyway",
            repo.display(),
            LOCK_WAIT.as_secs()
        );
    }
    restart(&plan, mode, launcher).map_err(|e| {
        anyhow::anyhow!(
            "cannot start {} again: {e}; the window state is kept in {}; to restore it, run: {}",
            plan.exe.display(),
            plan.file.display(),
            recovery_command(&plan, mode)
        )
    })
}

/// How long [`finish`] waits for the orchestrator lock to come free before it starts the new
/// vr-ide anyway.
pub const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Waits up to `wait` until the orchestrator lock of `repo` can be taken (it is let go again at
/// once): a thread of the dropped App, or a child another thread forked, may still hold it for
/// a moment. True when it came free.
pub fn wait_lock_free(repo: &Path, wait: Duration) -> bool {
    let end = Instant::now() + wait;
    loop {
        match crate::orch::store::OrchestratorLock::try_acquire(repo) {
            Ok(Some(lock)) => {
                lock.release();
                return true;
            }
            // The folder is gone or unreadable: nothing to wait for.
            Err(_) => return true,
            Ok(None) if Instant::now() >= end => return false,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Reload files older than this are removed at start.
pub const STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// At start: removes the reload files in `state` older than [`STALE_AFTER`], whatever their
/// pid. A younger one stays, whether its vr-ide is alive or not: a start that failed or
/// crashed leaves it for its `--reload <pid>` recovery command. Returns how many went.
pub fn sweep(state: &Path, now: SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(state.join(session::RELOAD_DIR)) else {
        return 0;
    };
    let mut removed = 0;
    for e in entries.flatten() {
        let name = e.file_name();
        let is_reload_file = name
            .to_str()
            .and_then(|n| n.strip_suffix(".toml"))
            .is_some_and(|n| n.parse::<u32>().is_ok());
        if !is_reload_file {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > STALE_AFTER));
        if old && std::fs::remove_file(e.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}
