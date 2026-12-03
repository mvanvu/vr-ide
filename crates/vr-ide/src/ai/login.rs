//! What is left of the removed login window (D63, D64): an account now signs in with the
//! tool's own login in a terminal tab ([`super::accounts::login`]), and vr-ide never sets an
//! agent's `BROWSER`.
//!
//! Earlier versions gave each claude session `BROWSER=<state>/ai-login/bin/vr-ide-login.<tool>.
//! <account>`, a link to this executable, and kept web sign-in data in
//! `<state>/ai-login/<tool>-<account>/`. What may still meet those:
//! - a claude started by such a version runs the launcher: it hands its one argument to the
//!   system opener, as `xdg-open` would ([`run_launcher`]); the editor never starts under that
//!   name (`cli::login_launcher`);
//! - an inherited `BROWSER` naming a launcher is dropped for every child (SEC-38,
//!   [`is_helper_browser`]);
//! - removing an account deletes its old web data and launcher (SEC-37,
//!   [`super::accounts::remove`]), by the names below.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use super::accounts;

/// The folder of the old web data folders, their locks and the launchers, under the state folder.
pub const DIR: &str = "ai-login";
/// The launchers' folder inside [`DIR`].
pub const BIN_DIR: &str = "bin";
/// A launcher is named `vr-ide-login.<tool>.<account>`.
pub const LAUNCHER_PREFIX: &str = "vr-ide-login.";
/// The tools that had a login window. Fixed here (SEC-33): no setting adds one.
pub const TOOLS: [&str; 1] = ["claude"];
/// The old window process's flag, still recognised in an inherited `BROWSER`.
const WINDOW_FLAG: &str = "--login-window";

pub fn tool_ok(tool: &str) -> bool {
    TOOLS.contains(&tool)
}

/// `default`, or a name [`accounts::validate`] takes (SEC-15).
pub fn account_ok(account: &str) -> bool {
    account == accounts::DEFAULT || accounts::validate(account).is_ok()
}

/// SEC-38: an inherited `BROWSER` that is a launcher of an earlier version (or its window form):
/// it belonged to one claude session and is dropped for everything else vr-ide starts.
pub fn is_helper_browser(value: &OsStr) -> bool {
    let text = value.to_string_lossy();
    let launcher = |part: &str| {
        Path::new(part)
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(LAUNCHER_PREFIX))
    };
    text.contains(WINDOW_FLAG) || text.split(':').any(launcher)
}

/// The system opener, as claude would have used it without vr-ide.
pub(crate) const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// `target` for the system opener, unchanged, as one argument and without a shell. `BROWSER`
/// is removed: `xdg-open` reads it too and would start the launcher again.
pub fn opener_command(program: &str, target: &OsStr) -> Command {
    let mut c = Command::new(program);
    c.arg(target).env_remove("BROWSER");
    c
}

/// Whether the launcher may hand `target` on: `xdg-open` reads a leading `-` as an option and
/// accepts no `--`, so such an argument is never passed.
pub fn target_ok(target: &OsStr) -> bool {
    target.as_encoded_bytes().first() != Some(&b'-')
}

/// A launcher left by an earlier version (`$BROWSER <argument>`, run by a claude that version
/// started, or by a program below it): the argument goes to the system opener, which replaces
/// this process, whatever it is (a claude login opens in the system browser now). The exit
/// code is the opener's, or 1 when the argument is refused or the opener cannot run.
pub fn run_launcher(_state: &Path, _tool: &str, _account: &str, target: &OsStr) -> i32 {
    if !target_ok(target) {
        return 1;
    }
    use std::os::unix::process::CommandExt;
    let failed = opener_command(OPENER, target).exec();
    eprintln!("vr-ide: cannot run {OPENER}: {failed}");
    1
}

// ---- the login shell's PATH (A5) -------------------------------------------------------------
// Kept with the other launch-time process of vr-ide's own: it runs once from `main`, for a local
// launch, before any window has a place ([`super::spawn::LoginPath::for_launch`]).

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
        (Ok(i), Ok(l)) => Ok(super::spawn::tool_path(Some(&i), Some(&l)).unwrap_or(i)),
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
    for k in super::spawn::internal_vars(std::env::vars_os()) {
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

    /// SEC-38: what an inherited `BROWSER` of an earlier version looks like.
    #[test]
    fn helper_browser_values_are_recognised() {
        for ours in [
            "/s/ai-login/bin/vr-ide-login.claude.work",
            "vr-ide-login.claude.default",
            "/usr/bin/vr-ide --login-window claude work",
            "firefox:/s/ai-login/bin/vr-ide-login.claude.work",
            "--login-window",
        ] {
            assert!(is_helper_browser(OsStr::new(ours)), "{ours}");
        }
        for other in [
            "",
            "firefox",
            "/usr/bin/xdg-open",
            "/opt/vr-ide/bin/vr-ide",
            "true",
        ] {
            assert!(!is_helper_browser(OsStr::new(other)), "{other}");
        }
    }

    /// The system opener gets the argument unchanged and no `BROWSER`, so it cannot come back to
    /// the launcher; an argument that reads as an option is never handed on.
    #[test]
    fn opener_gets_the_argument_without_browser() {
        let c = opener_command("xdg-open", OsStr::new("https://example.com/a?b=c d"));
        assert_eq!(c.get_program(), "xdg-open");
        let args: Vec<&OsStr> = c.get_args().collect();
        assert_eq!(args, [OsStr::new("https://example.com/a?b=c d")]);
        let envs: Vec<_> = c.get_envs().collect();
        assert_eq!(envs, [(OsStr::new("BROWSER"), None)]);
        for bad in ["--help", "-oProxyCommand=x", "-https://x"] {
            assert!(!target_ok(OsStr::new(bad)), "{bad}");
        }
        assert!(target_ok(OsStr::new(
            "https://claude.com/cai/oauth/authorize?x"
        )));
    }

    #[test]
    fn names_of_the_old_data() {
        assert!(tool_ok("claude") && !tool_ok("codex"));
        assert!(account_ok("default") && account_ok("work"));
        assert!(!account_ok("../x") && !account_ok("Work"));
    }
}
