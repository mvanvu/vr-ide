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
const OPENER: &str = if cfg!(target_os = "macos") {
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
