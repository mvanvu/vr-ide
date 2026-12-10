//! How an agent starts (SEC-8): the program and its arguments come from `ai_tools` only, the
//! program is found in the absolute `PATH` entries (or given as an absolute path), it is started
//! as argv without a shell, in a canonical workspace folder, and its environment loses vr-ide's
//! own variables and the relative `PATH` entries.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use vr_config::AiTool;

/// Which conversation a session starts on (the picker's second step, D14).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartMode {
    /// A new conversation: the tool's `args` only.
    #[default]
    New,
    /// The last conversation: `args` then `continue_args` (restore and restart use it too).
    Continue,
    /// An earlier one, chosen in the tool's own list: `args` then `resume_args`.
    Resume,
}

impl StartMode {
    /// The picker's wording.
    pub fn title(self) -> &'static str {
        match self {
            StartMode::New => "New",
            StartMode::Continue => "Continue last",
            StartMode::Resume => "Choose earlier",
        }
    }
}

/// The modes `tool` offers, New first; a tool without resume arguments offers only New.
pub fn modes(tool: &AiTool) -> Vec<StartMode> {
    let mut out = vec![StartMode::New];
    if !tool.continue_args.is_empty() {
        out.push(StartMode::Continue);
    }
    if !tool.resume_args.is_empty() {
        out.push(StartMode::Resume);
    }
    out
}

/// The modes of a start on an SSH workspace's server (R25): New, and Continue last when the tool
/// has continue arguments. "Choose earlier" is not offered there.
pub fn remote_modes(tool: &AiTool) -> Vec<StartMode> {
    modes(tool)
        .into_iter()
        .filter(|m| *m != StartMode::Resume)
        .collect()
}

/// The arguments for a start in `mode`; a mode the tool has no arguments for is a plain start.
pub fn args(tool: &AiTool, mode: StartMode) -> Vec<String> {
    let extra: &[String] = match mode {
        StartMode::New => &[],
        StartMode::Continue => &tool.continue_args,
        StartMode::Resume => &tool.resume_args,
    };
    tool.args.iter().chain(extra).cloned().collect()
}

/// The mode a restored or exited session starts again in: Continue when the tool has it.
pub fn again_mode(tool: &AiTool) -> StartMode {
    if tool.continue_args.is_empty() {
        StartMode::New
    } else {
        StartMode::Continue
    }
}

/// The mode a restart or restore of `tool` starts in: [`again_mode`], except that codex starts
/// a new conversation: its `resume --last` takes the newest conversation of the shared sessions
/// folder, which may be another tab's. claude keeps `--continue`.
pub fn restart_mode(tool: &AiTool) -> StartMode {
    match again_mode(tool) {
        StartMode::Continue if tool.name == "codex" => StartMode::New,
        mode => mode,
    }
}

/// Whether [`restart_mode`] starts a new conversation where the tool could continue one.
pub fn restarts_new(tool: &AiTool) -> bool {
    again_mode(tool) == StartMode::Continue && restart_mode(tool) == StartMode::New
}

/// The start as a line for the screen (`claude --continue`); a word with a space or a quote is
/// shown quoted. Display only: nothing ever runs this text.
pub fn command_line(tool: &AiTool, mode: StartMode) -> String {
    std::iter::once(tool.command.clone())
        .chain(args(tool, mode))
        .map(|w| {
            if w.is_empty() || w.contains([' ', '"', '\'', '\\']) {
                format!("{w:?}")
            } else {
                w
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Where `command` is: an absolute path to an executable file, or a bare name found in an
/// absolute entry of `path`. A relative path (`./claude`, `bin/claude`) and a name found only
/// in a relative entry are never used: they would run a program of the workspace (SEC-8).
pub fn resolve(command: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    if command.is_empty() || command.chars().any(char::is_control) {
        return None;
    }
    if command.contains('/') {
        let p = Path::new(command);
        let executable = p
            // place: guarded (resolve: the AI tool's own program, local starts only)
            .metadata()
            // place: guarded (resolve: the AI tool's own program, local starts only)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        return (p.is_absolute() && executable).then(|| p.to_path_buf());
    }
    crate::ssh::find_in_path(path?, command)
}

/// `PATH` without its relative entries (empty ones included: they mean the current folder).
pub fn absolute_path(path: &OsStr) -> OsString {
    let kept: Vec<&[u8]> = path
        .as_bytes()
        .split(|&b| b == b':')
        .filter(|d| d.first() == Some(&b'/'))
        .collect();
    OsString::from(OsStr::from_bytes(&kept.join(&b':')))
}

/// The `PATH` agents are looked up on and run with: the login shell's entries first (what the
/// user's terminal finds), then vr-ide's own entries it lacks; relative and empty entries never
/// (SEC-8), no folder twice. `None` when neither has an absolute entry.
pub fn tool_path(login: Option<&OsStr>, own: Option<&OsStr>) -> Option<OsString> {
    let mut kept: Vec<&[u8]> = Vec::new();
    for p in [login, own].into_iter().flatten() {
        for d in p.as_bytes().split(|&b| b == b':') {
            if d.first() == Some(&b'/') && !kept.contains(&d) {
                kept.push(d);
            }
        }
    }
    (!kept.is_empty()).then(|| OsString::from(OsStr::from_bytes(&kept.join(&b':'))))
}

/// The login shell's `PATH` (A5): read once, in the background from startup, for a launch that
/// did not come from a terminal (the desktop icon). Such a launch gets the session's `PATH`,
/// which lacks the folders the user's shell adds (`~/.local/bin`, nvm, pnpm); a terminal launch
/// already has them (and its `nvm use`, venv or direnv choices), so it probes nothing.
#[derive(Clone, Default)]
pub struct LoginPath(std::sync::Arc<LoginPathInner>);

#[derive(Default)]
struct LoginPathInner {
    probe: std::sync::Mutex<Option<std::thread::JoinHandle<Result<OsString, String>>>>,
    value: std::sync::OnceLock<Result<OsString, String>>,
}

impl LoginPath {
    /// A known value (tests, or nothing to add); never reported as failed.
    pub fn ready(path: Option<OsString>) -> LoginPath {
        let inner = LoginPathInner::default();
        let _ = inner.value.set(path.ok_or_else(String::new));
        LoginPath(std::sync::Arc::new(inner))
    }

    /// Starts reading `shell`'s `PATH` in the background.
    pub(crate) fn probe(shell: PathBuf, home: Option<PathBuf>) -> LoginPath {
        let handle = std::thread::Builder::new()
            .name("vr-login-path".into())
            .spawn(move || {
                login_shell_path(
                    &shell,
                    home.as_deref(),
                    LOGIN_PATH_TIMEOUT,
                )
            })
            .ok();
        let inner = LoginPathInner {
            probe: std::sync::Mutex::new(handle),
            value: std::sync::OnceLock::new(),
        };
        LoginPath(std::sync::Arc::new(inner))
    }

    /// For this launch: nothing when it came from a terminal (`from_terminal`: a terminal on any
    /// standard stream, or the window process a terminal launch detached), else a probe of
    /// `shell` (`$SHELL`, absolute only).
    pub fn for_launch(
        from_terminal: bool,
        shell: Option<OsString>,
        home: Option<PathBuf>,
    ) -> LoginPath {
        match shell.map(PathBuf::from) {
            Some(shell) if !from_terminal && shell.is_absolute() => LoginPath::probe(shell, home),
            _ => LoginPath::ready(None),
        }
    }

    /// The login shell's `PATH`; waits for the probe the first time (at most its timeout).
    pub fn get(&self) -> Option<&OsStr> {
        // Joined under the lock: a second caller waits there, then finds the value. Without a
        // probe (the default) the value is "nothing", at once.
        if self.0.value.get().is_none()
            && let Ok(mut slot) = self.0.probe.lock()
            && self.0.value.get().is_none()
        {
            let found = match slot.take() {
                Some(h) => h.join().unwrap_or_else(|_| Err("the probe failed".into())),
                None => Err(String::new()),
            };
            let _ = self.0.value.set(found);
        }
        self.0.value.get()?.as_ref().ok().map(OsString::as_os_str)
    }

    /// Without waiting: `Some` with the `PATH` (or `None` for none) once the probe has ended,
    /// `None` while it still runs.
    pub fn try_get(&self) -> Option<Option<&OsStr>> {
        if self.0.value.get().is_none() {
            let finished = self
                .0
                .probe
                .try_lock()
                .ok()
                .is_some_and(|h| h.as_ref().is_none_or(|h| h.is_finished()));
            if !finished {
                return None;
            }
            return Some(self.get());
        }
        Some(self.0.value.get()?.as_ref().ok().map(OsString::as_os_str))
    }

    /// Why a started probe gave no `PATH`, once it has ended; `None` while it runs, after a
    /// `PATH` was read, or without a probe.
    pub fn failure(&self) -> Option<&str> {
        self.try_get()?;
        match self.0.value.get()? {
            Err(e) if !e.is_empty() => Some(e),
            _ => None,
        }
    }
}

// ---- the login shell's PATH (A5) -------------------------------------------------------------
// Kept with the other launch-time process of vr-ide's own: it runs once from `main`, for a local
// launch, before any window has a place ([`LoginPath::for_launch`]).

/// How long the login shell may take to print its `PATH` before it is given up on.
pub const LOGIN_PATH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// The lines the probe prints around the `PATH`, so what the rc files print is ignored.
const PATH_START: &str = "__VR_IDE_PATH_START__";
const PATH_END: &str = "__VR_IDE_PATH_END__";

/// Most output the probe reads from the shell.
const PROBE_OUTPUT_MAX: u64 = 256 * 1024;

/// The `PATH` a new terminal of the user gets: the shell run both ways a terminal may start it,
/// `shell -i -c` (an interactive shell, what most Linux terminals open: it reads `~/.bashrc`)
/// and `shell -l -i -c` (a login shell: `~/.profile`, or `~/.bash_profile` instead when that
/// exists, which then often never reads `~/.bashrc`), at the same time. The interactive shell's
/// entries come first, then the login shell's it lacks. Either one alone is enough; the error,
/// when both give nothing, is the login shell's.
pub(crate) fn login_shell_path(
    shell: &Path,
    home: Option<&Path>,
    timeout: std::time::Duration,
) -> Result<std::ffi::OsString, String> {
    let interactive = {
        let (shell, home) = (shell.to_path_buf(), home.map(Path::to_path_buf));
        std::thread::Builder::new()
            .name("vr-login-path-i".into())
            .spawn(move || shell_path(&shell, &["-i", "-c"], home.as_deref(), timeout))
    };
    let login = shell_path(shell, &["-l", "-i", "-c"], home, timeout);
    let interactive = match interactive {
        Ok(h) => h.join().unwrap_or_else(|_| Err("the probe failed".into())),
        Err(e) => Err(e.to_string()),
    };
    match (interactive, login) {
        (Ok(i), Ok(l)) => Ok(tool_path(Some(&i), Some(&l)).unwrap_or(i)),
        (Ok(p), Err(_)) | (Err(_), Ok(p)) => Ok(p),
        (Err(_), Err(e)) => Err(e),
    }
}

/// One probe of [`login_shell_path`]: `shell <args> <script>` (interactive, because the usual
/// `~/.bashrc` returns early otherwise and that is where folders such as nvm's are added), run in
/// `home` with no input, in a session of its own and without vr-ide's own variables. Nothing is
/// changed; the rc files only run as they do in a new terminal. The error says why there is no
/// `PATH`: the shell did not start, printed none, or did not answer within `timeout` (then its
/// whole process group is killed).
fn shell_path(
    shell: &Path,
    args: &[&str],
    home: Option<&Path>,
    timeout: std::time::Duration,
) -> Result<std::ffi::OsString, String> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    // The leading newline: a banner printed without one would hide the start marker.
    let script =
        format!("printf '\\n%s\\n' {PATH_START}; printenv PATH; printf '%s\\n' {PATH_END}");
    let mut cmd = Command::new(shell);
    cmd.args(args)
        .arg(&script)
        .current_dir(home.unwrap_or(Path::new("/")))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for k in crate::remote::connect::internal_vars(std::env::vars_os()) {
        cmd.env_remove(k);
    }
    // Its own session, so no controlling terminal: an interactive bash opens `/dev/tty` for job
    // control and, outside the foreground group, stops itself waiting for it (or takes the
    // terminal from vr-ide). Being a group leader, its whole group is killed on a timeout.
    // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
    unsafe {
        cmd.pre_exec(|| {
            rustix::process::setsid()
                .map(|_| ())
                .map_err(std::io::Error::from)
        });
    }
    let shown = shell.display();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{shown} did not start ({e})"))?;
    let group = rustix::process::Pid::from_child(&child);
    let mut out = child
        .stdout
        .take()
        .ok_or_else(|| format!("{shown} gave no output"))?
        .take(PROBE_OUTPUT_MAX);
    let (tx, rx) = std::sync::mpsc::channel();
    // Reads until the end marker, not to EOF: a background job the rc files start may keep the
    // pipe open long after the shell has exited.
    let reader = std::thread::Builder::new()
        .name("vr-login-path".into())
        .spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let found = loop {
                match out.read(&mut chunk) {
                    Ok(0) | Err(_) => break parse_probe(&buf),
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(p) = parse_probe(&buf) {
                            break Some(p);
                        }
                    }
                }
            };
            let _ = tx.send(found);
        });
    let found = match reader {
        Err(e) => Err(format!("{shown} could not be read ({e})")),
        Ok(_) => match rx.recv_timeout(timeout) {
            Ok(Some(p)) => Ok(p),
            Ok(None) => Err(format!("{shown} printed no PATH")),
            Err(_) => Err(format!(
                "{shown} did not answer within {} s",
                timeout.as_secs_f32()
            )),
        },
    };
    if found.is_err() {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    // Reaped off this thread: an rc file may leave the shell waiting on a job of its own.
    let _ = std::thread::Builder::new()
        .name("vr-login-reap".into())
        .spawn(move || child.wait());
    found
}

/// The `PATH` line between the probe's markers, once both were printed. The start marker may
/// end a line that an rc file began without a newline.
fn parse_probe(out: &[u8]) -> Option<std::ffi::OsString> {
    let text = String::from_utf8_lossy(out);
    let mut lines = text
        .lines()
        .skip_while(|l| !l.trim_end().ends_with(PATH_START));
    lines.next()?;
    let path = lines.next()?.trim_end();
    (lines.next()?.trim_end() == PATH_END && path != PATH_END)
        .then(|| std::ffi::OsString::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool() -> AiTool {
        AiTool {
            name: "codex".into(),
            command: "codex".into(),
            args: vec!["--model".into(), "o4 mini".into()],
            continue_args: vec!["resume".into(), "--last".into()],
            resume_args: vec!["resume".into()],
        }
    }

    #[test]
    fn args_per_mode_and_display() {
        let t = tool();
        assert_eq!(args(&t, StartMode::New), ["--model", "o4 mini"]);
        assert_eq!(
            args(&t, StartMode::Continue),
            ["--model", "o4 mini", "resume", "--last"]
        );
        assert_eq!(
            args(&t, StartMode::Resume),
            ["--model", "o4 mini", "resume"]
        );
        assert_eq!(
            command_line(&t, StartMode::Continue),
            "codex --model \"o4 mini\" resume --last"
        );
        assert_eq!(
            modes(&t),
            [StartMode::New, StartMode::Continue, StartMode::Resume]
        );
        assert_eq!(again_mode(&t), StartMode::Continue);
        let plain = AiTool {
            continue_args: vec![],
            resume_args: vec![],
            ..t
        };
        assert_eq!(modes(&plain), [StartMode::New]);
        assert_eq!(again_mode(&plain), StartMode::New);
        assert_eq!(args(&plain, StartMode::Continue), ["--model", "o4 mini"]);
    }

    #[test]
    fn resolve_uses_absolute_entries_only() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let exe = bin.join("agent");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plain = bin.join("notexec");
        std::fs::write(&plain, "x").unwrap();
        let path = OsString::from(format!("bin:.::{}", bin.display()));
        assert_eq!(resolve("agent", Some(&path)), Some(exe.clone()));
        assert_eq!(resolve("notexec", Some(&path)), None);
        // Only a relative entry has it: refused.
        let rel = OsString::from("bin:.");
        assert_eq!(resolve("agent", Some(&rel)), None);
        // Paths: absolute and executable only.
        assert_eq!(resolve(exe.to_str().unwrap(), None), Some(exe.clone()));
        assert_eq!(resolve("./agent", Some(&path)), None);
        assert_eq!(resolve("bin/agent", Some(&path)), None);
        assert_eq!(resolve(plain.to_str().unwrap(), None), None);
        assert_eq!(resolve("agent; touch /tmp/p", Some(&path)), None);
        assert_eq!(resolve("", Some(&path)), None);
        assert_eq!(resolve("agent", None), None);
    }

    #[test]
    fn path_is_cleaned() {
        assert_eq!(
            absolute_path(OsStr::new("/usr/bin::.:bin:/opt/x/bin:")),
            OsString::from("/usr/bin:/opt/x/bin")
        );
    }
}
