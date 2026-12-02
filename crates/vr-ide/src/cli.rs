//! Command-line handling: turns the launch arguments into the workspace roots and the files
//! to open.
//!
//! `vr-ide` opens the current folder; `vr-ide dir1 dir2 …` opens each folder as a root;
//! `vr-ide file` opens the file and adds its project (git work tree, else its folder) as a
//! root unless a folder argument already holds it; `vr-ide x.vr-workspace` opens the roots
//! listed in that file (alone: a workspace file is not mixed with other arguments);
//! `vr-ide --session` (alone; the desktop launcher) starts without a folder, which the saved
//! session then replaces (`crate::session`, D1).
//! `vr-ide --install-desktop` / `--uninstall-desktop` (alone) add or remove the app-menu entry.
//! `--tui` (with any of the editor forms above) runs the editor in the terminal; without it the
//! editor opens its own window when this build has one and a display is reachable. Started from
//! a terminal, the window leaves it once it shows (`crate::detach`, D95); `--foreground` keeps
//! it there.
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::detach::FOREGROUND_FLAG as FG;
use crate::workspace::{Workspace, WorkspaceError};

#[derive(Debug, PartialEq, Eq)]
pub struct Launch {
    pub workspace: Workspace,
    /// Files named on the command line, opened in this order.
    pub open_files: Vec<PathBuf>,
    /// Folders left out (nested in another root), for the startup notice.
    pub notices: Vec<WorkspaceError>,
    /// `--session`: restore the saved session and keep it (D2). Every other launch leaves
    /// the session file alone.
    pub session: bool,
}

#[derive(Debug)]
pub enum CliError {
    NotFound(PathBuf),
    TooManyArgs,
    Io(PathBuf, std::io::Error),
    Workspace(PathBuf, WorkspaceError),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::NotFound(p) => write!(f, "path does not exist: {}", p.display()),
            CliError::TooManyArgs => write!(
                f,
                "usage: vr-ide [{TUI_FLAG}] [{FG}] [<dir>|<file>]... | vr-ide [{TUI_FLAG}] [{FG}] <file>.{} | vr-ide [{TUI_FLAG}] [{FG}] {SESSION_FLAG} | vr-ide {INSTALL_DESKTOP_FLAG} | vr-ide {UNINSTALL_DESKTOP_FLAG}",
                vr_config::WORKSPACE_EXT
            ),
            CliError::Io(p, e) => write!(f, "cannot access {}: {e}", p.display()),
            CliError::Workspace(p, e) => write!(f, "{}: {e}", p.display()),
        }
    }
}

impl std::error::Error for CliError {}

/// The launcher's flag: restore and keep the session.
pub const SESSION_FLAG: &str = "--session";
pub const INSTALL_DESKTOP_FLAG: &str = "--install-desktop";
pub const UNINSTALL_DESKTOP_FLAG: &str = "--uninstall-desktop";
/// Runs the editor in the terminal even where a window could open.
pub const TUI_FLAG: &str = "--tui";

/// Removes every `--tui` from the editor's arguments; true when there was one.
pub fn take_tui_flag(args: &mut Vec<OsString>) -> bool {
    let before = args.len();
    args.retain(|a| a != TUI_FLAG);
    args.len() != before
}

/// Where the editor runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ui {
    /// Its own native window.
    Window,
    /// The terminal it was started in.
    Terminal,
}

/// The window when this build has it (`window_built`), `--tui` was not given and a display is
/// reachable; otherwise the terminal.
pub fn choose_ui(tui_flag: bool, window_built: bool, display: bool) -> Ui {
    if window_built && display && !tui_flag {
        Ui::Window
    } else {
        Ui::Terminal
    }
}

/// Whether a window can open: Linux and the BSDs need X11 or Wayland (`DISPLAY` or
/// `WAYLAND_DISPLAY` set and not empty, as read by `env`); macOS and Windows always have one.
pub fn display_available(env: impl Fn(&str) -> Option<OsString>) -> bool {
    if cfg!(any(target_os = "macos", windows)) {
        return true;
    }
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|v| env(v).is_some_and(|s| !s.is_empty()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopAction {
    Install,
    Uninstall,
}

/// `--install-desktop` / `--uninstall-desktop`: each only as the single argument.
pub fn desktop_action(args: &[OsString]) -> Result<Option<DesktopAction>, CliError> {
    let action = |a: &OsString| match a.to_str() {
        Some(INSTALL_DESKTOP_FLAG) => Some(DesktopAction::Install),
        Some(UNINSTALL_DESKTOP_FLAG) => Some(DesktopAction::Uninstall),
        _ => None,
    };
    match args.iter().find_map(action) {
        None => Ok(None),
        Some(_) if args.len() > 1 => Err(CliError::TooManyArgs),
        found => Ok(found),
    }
}

/// The statusLine helper (SEC-23): `vr-ide --ai-statusline <report>`, run by claude.
pub const AI_STATUSLINE_FLAG: &str = "--ai-statusline";

/// The helper's report path, only for exactly the two arguments `--ai-statusline <path>`.
pub fn ai_statusline(args: &[OsString]) -> Option<PathBuf> {
    match args {
        [flag, report] if flag == AI_STATUSLINE_FLAG => Some(PathBuf::from(report)),
        _ => None,
    }
}

/// The workspace grant's PreToolUse hook (P4-6): `vr-ide hook-roots <session roots file>`, run
/// by claude.
pub const AI_ROOTS_HOOK: &str = "hook-roots";

/// The roots file, only for exactly the two arguments `hook-roots <path>` with an absolute path.
pub fn ai_roots_hook(args: &[OsString]) -> Option<PathBuf> {
    match args {
        [word, file] if word == AI_ROOTS_HOOK && Path::new(file).is_absolute() => {
            Some(PathBuf::from(file))
        }
        _ => None,
    }
}

/// Away mode's PreToolUse hook (AW-1): `vr-ide --ai-away-hook <away state file>`, run by claude.
pub const AI_AWAY_HOOK_FLAG: &str = "--ai-away-hook";

/// The away state file, only for exactly the two arguments `--ai-away-hook <path>` with an
/// absolute path.
pub fn ai_away_hook(args: &[OsString]) -> Option<PathBuf> {
    match args {
        [flag, state] if flag == AI_AWAY_HOOK_FLAG && Path::new(state).is_absolute() => {
            Some(PathBuf::from(state))
        }
        _ => None,
    }
}

/// Away mode's Stop hook (AW-2): `vr-ide --ai-away-stop-hook <away state file>`, run by claude.
pub const AI_AWAY_STOP_HOOK_FLAG: &str = "--ai-away-stop-hook";

/// The away state file, only for exactly the two arguments `--ai-away-stop-hook <path>` with an
/// absolute path.
pub fn ai_away_stop_hook(args: &[OsString]) -> Option<PathBuf> {
    match args {
        [flag, state] if flag == AI_AWAY_STOP_HOOK_FLAG && Path::new(state).is_absolute() => {
            Some(PathBuf::from(state))
        }
        _ => None,
    }
}

/// codex's notify program (SEC-32): `vr-ide --ai-codex-notify <report> <json>`, run by codex.
pub const AI_CODEX_NOTIFY_FLAG: &str = "--ai-codex-notify";

/// The report path and codex's payload, only for exactly the three arguments
/// `--ai-codex-notify <report> <json>`.
pub fn ai_codex_notify(args: &[OsString]) -> Option<(PathBuf, OsString)> {
    match args {
        [flag, report, payload] if flag == AI_CODEX_NOTIFY_FLAG => {
            Some((PathBuf::from(report), payload.clone()))
        }
        _ => None,
    }
}

/// The team MCP bridge (plan "Control channel"): `vr-ide mcp-bridge --socket <path>`, run by
/// claude as its `vr-ide-team` stdio server. The token comes from the environment
/// (`orch::mcp::TOKEN_ENV`), never from argv.
pub const MCP_BRIDGE_CMD: &str = "mcp-bridge";
pub const MCP_SOCKET_FLAG: &str = "--socket";

/// The socket path, only for exactly the three arguments `mcp-bridge --socket <path>` with an
/// absolute path; any other form (a folder named `mcp-bridge` included) opens the editor.
pub fn mcp_bridge(args: &[OsString]) -> Option<PathBuf> {
    match args {
        [cmd, flag, socket]
            if cmd == MCP_BRIDGE_CMD
                && flag == MCP_SOCKET_FLAG
                && Path::new(socket).is_absolute() =>
        {
            Some(PathBuf::from(socket))
        }
        _ => None,
    }
}

/// The arguments after `orch-shim` when the call is the supervision shim (`orch-shim --parent
/// ...`, started by vr-ide itself, SEC-O8); any other form (a folder named `orch-shim`
/// included) opens the editor. The rest is checked by `orch::shim::ShimArgs::parse`.
pub fn orch_shim(args: &[OsString]) -> Option<&[OsString]> {
    match args {
        [cmd, rest @ ..]
            if cmd == crate::orch::shim::SHIM_CMD
                && rest.first().is_some_and(|f| f == "--parent") =>
        {
            Some(rest)
        }
        _ => None,
    }
}

/// A call through a launcher left by an earlier version (D63; see `ai::login`): what such a
/// claude's `$BROWSER <url>` becomes.
#[derive(Debug, PartialEq, Eq)]
pub struct LoginLauncher {
    /// The state folder the launcher lies in.
    pub state: PathBuf,
    pub tool: String,
    pub account: String,
    /// The one argument: a URL, or whatever a program below claude wants opened.
    pub target: OsString,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LauncherCall {
    /// Not started under a launcher name.
    No,
    /// A launcher name in any other than the one accepted form: the caller exits; a launcher
    /// never starts the editor.
    Refused,
    Run(LoginLauncher),
}

/// claude runs `$BROWSER` as one program with the URL as its only argument, so the tool and
/// account are in the program's name: `<state>/ai-login/bin/vr-ide-login.<tool>.<account>`,
/// an absolute path, plus exactly one argument.
pub fn login_launcher(argv0: &std::ffi::OsStr, args: &[OsString]) -> LauncherCall {
    use crate::ai::login;
    let path = Path::new(argv0);
    let Some(rest) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(login::LAUNCHER_PREFIX))
    else {
        return LauncherCall::No;
    };
    let named =
        |dir: Option<&Path>, name: &str| dir.and_then(Path::file_name) == Some(name.as_ref());
    let bin = path.parent();
    let root = bin.and_then(Path::parent);
    let state = root.and_then(Path::parent);
    let account = rest
        .split_once('.')
        .filter(|(tool, account)| login::tool_ok(tool) && login::account_ok(account));
    match (state, account, args) {
        (Some(state), Some((tool, account)), [target])
            if path.is_absolute() && named(bin, login::BIN_DIR) && named(root, login::DIR) =>
        {
            LauncherCall::Run(LoginLauncher {
                state: state.to_path_buf(),
                tool: tool.to_string(),
                account: account.to_string(),
                target: target.clone(),
            })
        }
        _ => LauncherCall::Refused,
    }
}

/// Resolves launch arguments (without argv[0]) against `cwd`.
pub fn resolve(args: &[OsString], cwd: &Path) -> Result<Launch, CliError> {
    if args.iter().any(|a| a == SESSION_FLAG) {
        if args.len() > 1 {
            return Err(CliError::TooManyArgs);
        }
        return Ok(Launch {
            workspace: Workspace::empty(),
            open_files: Vec::new(),
            notices: Vec::new(),
            session: true,
        });
    }
    if args.is_empty() {
        return Ok(Launch {
            workspace: Workspace::single(canonical(cwd)?),
            open_files: Vec::new(),
            notices: Vec::new(),
            session: false,
        });
    }
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for arg in args {
        let target = cwd.join(arg);
        match std::fs::metadata(&target) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(CliError::NotFound(target));
            }
            Err(e) => return Err(CliError::Io(target, e)),
        }
        let target = canonical(&target)?;
        if target.is_dir() {
            dirs.push(target);
        } else if vr_config::is_workspace_file(&target) {
            if args.len() > 1 {
                return Err(CliError::TooManyArgs);
            }
            let (workspace, refused) = Workspace::from_file(&target)
                .map_err(|e| CliError::Workspace(target.clone(), e))?;
            return Ok(Launch {
                workspace,
                open_files: Vec::new(),
                notices: notices(refused),
                session: false,
            });
        } else {
            files.push(target);
        }
    }
    // Folders first, in order; a file adds its project only when no root holds it yet.
    let mut roots = dirs;
    for f in &files {
        if !roots.iter().any(|r| f.starts_with(r)) {
            roots.push(project_of(f));
        }
    }
    let (workspace, refused) =
        Workspace::from_paths(&roots).map_err(|e| CliError::Workspace(cwd.to_path_buf(), e))?;
    Ok(Launch {
        workspace,
        open_files: files,
        notices: notices(refused),
        session: false,
    })
}

/// The same folder twice is ignored silently; nesting is said (spec W edge cases).
fn notices(refused: Vec<WorkspaceError>) -> Vec<WorkspaceError> {
    refused
        .into_iter()
        .filter(|e| !matches!(e, WorkspaceError::Duplicate { .. }))
        .collect()
}

/// A file's project is its enclosing git work tree; without one, the file's own directory.
fn project_of(file: &Path) -> PathBuf {
    let parent = file
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| file.to_path_buf());
    parent
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
        .unwrap_or(parent)
}

fn canonical(p: &Path) -> Result<PathBuf, CliError> {
    p.canonicalize()
        .map_err(|e| CliError::Io(p.to_path_buf(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn os(s: &str) -> OsString {
        OsString::from(s)
    }

    fn roots(l: &Launch) -> Vec<PathBuf> {
        l.workspace.paths()
    }

    #[test]
    fn cli_resolves_root() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();

        // no arg -> cwd
        let l = resolve(&[], &base).unwrap();
        assert_eq!(roots(&l), std::slice::from_ref(&base));
        assert!(l.open_files.is_empty());

        // dir arg -> canonical dir
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        let l = resolve(&[os("a/../a/b")], &base).unwrap();
        assert_eq!(roots(&l), [base.join("a/b")]);
        assert!(l.open_files.is_empty());

        // file inside a git repo -> repo root + file
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let st = Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(&repo)
            .status()
            .unwrap();
        assert!(st.success());
        std::fs::write(repo.join("src/x.rs"), "fn main() {}").unwrap();
        let l = resolve(&[os("repo/src/x.rs")], &base).unwrap();
        assert_eq!(roots(&l), std::slice::from_ref(&repo));
        assert_eq!(l.open_files, [repo.join("src/x.rs")]);

        // file outside git -> parent dir
        std::fs::write(base.join("a/note.txt"), "hi").unwrap();
        let l = resolve(&[os("a/note.txt")], &base).unwrap();
        assert_eq!(roots(&l), [base.join("a")]);
        assert_eq!(l.open_files, [base.join("a/note.txt")]);

        // nonexistent -> Err with a message naming the path
        let err = resolve(&[os("missing.txt")], &base).unwrap_err();
        assert!(err.to_string().contains("missing.txt"));
    }

    #[test]
    fn cli_opens_each_folder_as_a_root() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        for d in ["api/src", "web", "lib"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(base.join("api/src/main.rs"), "").unwrap();
        std::fs::write(base.join("lib/x.txt"), "").unwrap();

        let l = resolve(&[os("api"), os("web")], &base).unwrap();
        assert_eq!(roots(&l), [base.join("api"), base.join("web")]);
        assert!(l.notices.is_empty());

        // A file inside a folder argument adds no root; one elsewhere adds its folder.
        let l = resolve(&[os("api/src/main.rs"), os("api"), os("lib/x.txt")], &base).unwrap();
        assert_eq!(roots(&l), [base.join("api"), base.join("lib")]);
        assert_eq!(
            l.open_files,
            [base.join("api/src/main.rs"), base.join("lib/x.txt")]
        );

        // The same folder twice (also through a link) is ignored silently.
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("web"), base.join("web-link")).unwrap();
        let l = resolve(&[os("web"), os("./web/"), os("web-link")], &base).unwrap();
        assert_eq!(roots(&l), [base.join("web")]);
        assert!(l.notices.is_empty(), "{:?}", l.notices);

        // A nested folder is refused with a notice, whichever comes first.
        let l = resolve(&[os("api"), os("api/src")], &base).unwrap();
        assert_eq!(roots(&l), [base.join("api")]);
        assert_eq!(l.notices.len(), 1);
        assert!(
            l.notices[0].to_string().contains("nested"),
            "{:?}",
            l.notices
        );
        let l = resolve(&[os("api/src"), os("api")], &base).unwrap();
        assert_eq!(roots(&l), [base.join("api/src")]);
        assert_eq!(l.notices.len(), 1);
    }

    #[test]
    fn cli_opens_a_workspace_file_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(base.join("a")).unwrap();
        std::fs::create_dir_all(base.join("b")).unwrap();
        std::fs::write(
            base.join("team.vr-workspace"),
            "roots = [\"a\", \"b\", \"gone\"]\n",
        )
        .unwrap();
        let l = resolve(&[os("team.vr-workspace")], &base).unwrap();
        assert_eq!(
            roots(&l),
            [base.join("a"), base.join("b"), base.join("gone")]
        );
        assert!(l.workspace.roots()[2].missing());
        assert_eq!(
            l.workspace.file(),
            Some(base.join("team.vr-workspace").as_path())
        );
        assert!(matches!(
            resolve(&[os("team.vr-workspace"), os("a")], &base),
            Err(CliError::TooManyArgs)
        ));
        std::fs::write(base.join("bad.vr-workspace"), "roots = [").unwrap();
        let err = resolve(&[os("bad.vr-workspace")], &base).unwrap_err();
        assert!(err.to_string().contains("bad.vr-workspace"), "{err}");
    }

    #[test]
    fn cli_session_flag_starts_without_a_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let l = resolve(&[os("--session")], &base).unwrap();
        assert!(l.session);
        // D1: the saved session names the roots; without one there is no folder.
        assert!(roots(&l).is_empty());
        assert!(l.open_files.is_empty());
        assert!(matches!(
            resolve(&[os("--session"), os(".")], &base),
            Err(CliError::TooManyArgs)
        ));
        assert!(!resolve(&[], &base).unwrap().session);
    }

    /// AC-W1: the window needs the feature, a display and no `--tui`; `--tui` goes with every
    /// editor form and is removed before the paths are resolved.
    #[test]
    fn launch_choice_follows_the_tui_flag_the_build_and_the_display() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| OsString::from(v))
            }
        };
        let unix_desktop = !cfg!(any(target_os = "macos", windows));
        assert!(display_available(env(&[("WAYLAND_DISPLAY", "wayland-0")])));
        assert!(display_available(env(&[("DISPLAY", ":0")])));
        assert_eq!(display_available(env(&[])), !unix_desktop, "ssh: none");
        assert_eq!(
            display_available(env(&[("DISPLAY", ""), ("WAYLAND_DISPLAY", "")])),
            !unix_desktop,
            "empty values count as unset"
        );

        for (tui, built, display, want) in [
            (false, true, true, Ui::Window),
            (true, true, true, Ui::Terminal),
            (false, false, true, Ui::Terminal),
            (false, true, false, Ui::Terminal),
            (true, false, false, Ui::Terminal),
        ] {
            assert_eq!(
                choose_ui(tui, built, display),
                want,
                "{tui} {built} {display}"
            );
        }

        let base = tempfile::tempdir().unwrap();
        let mut args = vec![os("--tui"), os("--session")];
        assert!(take_tui_flag(&mut args));
        assert_eq!(args, [os("--session")]);
        assert!(resolve(&args, base.path()).unwrap().session);
        let mut args = vec![os(".")];
        assert!(!take_tui_flag(&mut args));
        assert_eq!(args, [os(".")]);
        let mut args = vec![os("--tui")];
        assert!(take_tui_flag(&mut args) && args.is_empty());
        let usage = CliError::TooManyArgs.to_string();
        assert!(usage.contains("[--tui]"), "{usage}");
    }

    #[test]
    fn cli_desktop_action_flags_are_alone() {
        assert_eq!(desktop_action(&[]).unwrap(), None);
        assert_eq!(desktop_action(&[os(".")]).unwrap(), None);
        assert_eq!(
            desktop_action(&[os("--install-desktop")]).unwrap(),
            Some(DesktopAction::Install)
        );
        assert_eq!(
            desktop_action(&[os("--uninstall-desktop")]).unwrap(),
            Some(DesktopAction::Uninstall)
        );
        for args in [
            vec![os("--install-desktop"), os(".")],
            vec![os("--session"), os("--uninstall-desktop")],
            vec![os("--install-desktop"), os("--uninstall-desktop")],
        ] {
            assert!(matches!(desktop_action(&args), Err(CliError::TooManyArgs)));
        }
    }

    #[test]
    fn mcp_bridge_takes_exactly_its_three_arguments() {
        let ok = [
            os("mcp-bridge"),
            os("--socket"),
            os("/run/user/1/vr-ide/9.sock"),
        ];
        assert_eq!(
            mcp_bridge(&ok),
            Some(PathBuf::from("/run/user/1/vr-ide/9.sock"))
        );
        for args in [
            vec![os("mcp-bridge")],
            vec![os("mcp-bridge"), os("--socket")],
            vec![os("mcp-bridge"), os("--socket"), os("rel.sock")],
            vec![os("mcp-bridge"), os("--token"), os("/s")],
            vec![os("mcp-bridge"), os("--socket"), os("/s"), os("extra")],
            vec![os("--socket"), os("/s"), os("mcp-bridge")],
        ] {
            assert_eq!(mcp_bridge(&args), None, "{args:?}");
        }
    }

    #[test]
    fn orch_shim_needs_its_parent_flag_first() {
        let args = [os("orch-shim"), os("--parent"), os("12"), os("--")];
        assert_eq!(orch_shim(&args), Some(&args[1..]));
        for args in [
            vec![os("orch-shim")],
            vec![os("orch-shim"), os("src")],
            vec![os("src"), os("orch-shim"), os("--parent")],
            vec![os("--parent"), os("orch-shim")],
        ] {
            assert_eq!(orch_shim(&args), None, "{args:?}");
        }
    }

    #[test]
    fn ai_statusline_flag_alone_with_one_arg() {
        assert_eq!(
            ai_statusline(&[os("--ai-statusline"), os("/s/ai-usage/1-1-x.report")]),
            Some(PathBuf::from("/s/ai-usage/1-1-x.report"))
        );
        for args in [
            vec![],
            vec![os("--ai-statusline")],
            vec![os("--ai-statusline"), os("a"), os("b")],
            vec![os("a"), os("--ai-statusline")],
            vec![os("--session"), os("--ai-statusline")],
            vec![os("--ai-statusline=a"), os("b")],
        ] {
            assert_eq!(ai_statusline(&args), None, "{args:?}");
        }
    }

    #[test]
    fn ai_codex_notify_flag_with_exactly_two_args() {
        assert_eq!(
            ai_codex_notify(&[
                os("--ai-codex-notify"),
                os("/s/ai-usage/1-1-x.report"),
                os("{}")
            ]),
            Some((PathBuf::from("/s/ai-usage/1-1-x.report"), os("{}")))
        );
        for args in [
            vec![],
            vec![os("--ai-codex-notify")],
            vec![os("--ai-codex-notify"), os("/r")],
            vec![os("--ai-codex-notify"), os("/r"), os("{}"), os("x")],
            vec![os("/r"), os("--ai-codex-notify"), os("{}")],
            vec![os("--ai-statusline"), os("/r"), os("{}")],
        ] {
            assert_eq!(ai_codex_notify(&args), None, "{args:?}");
        }
        // Never the statusLine helper's form either.
        assert_eq!(ai_statusline(&[os("--ai-codex-notify"), os("/r")]), None);
    }

    /// D63: claude runs `$BROWSER <url>` as one program, so the launcher is known by its name
    /// and takes exactly one argument; under that name vr-ide never starts as the editor.
    #[test]
    fn login_launcher_name_form() {
        let url = os("https://claude.ai/oauth/authorize?x=1");
        let call = |argv0: &str, args: &[OsString]| login_launcher(argv0.as_ref(), args);
        assert_eq!(
            call(
                "/s t/ai-login/bin/vr-ide-login.claude.work",
                std::slice::from_ref(&url)
            ),
            LauncherCall::Run(LoginLauncher {
                state: PathBuf::from("/s t"),
                tool: "claude".into(),
                account: "work".into(),
                target: url.clone(),
            })
        );
        assert!(matches!(
            call("/s/ai-login/bin/vr-ide-login.claude.default", &[os("/tmp/a.html")]),
            LauncherCall::Run(l) if l.account == "default" && l.target == "/tmp/a.html"
        ));
        for argv0 in [
            "vr-ide",
            "/usr/bin/vr-ide",
            "",
            "/s/ai-login/bin/vr-ide",
            "vr-ide-login",
        ] {
            assert_eq!(
                call(argv0, std::slice::from_ref(&url)),
                LauncherCall::No,
                "{argv0}"
            );
            assert_eq!(call(argv0, &[]), LauncherCall::No, "{argv0}");
        }
        let two = [url.clone(), os("x")];
        for (argv0, args) in [
            ("/s/ai-login/bin/vr-ide-login.claude.work", &[][..]),
            ("/s/ai-login/bin/vr-ide-login.claude.work", &two[..]),
            (
                "/s/ai-login/bin/vr-ide-login.codex.work",
                std::slice::from_ref(&url),
            ),
            (
                "/s/ai-login/bin/vr-ide-login.claude.Work",
                std::slice::from_ref(&url),
            ),
            (
                "/s/ai-login/bin/vr-ide-login.claude.a.b",
                std::slice::from_ref(&url),
            ),
            (
                "/s/ai-login/bin/vr-ide-login.claude.",
                std::slice::from_ref(&url),
            ),
            (
                "/s/ai-login/bin/vr-ide-login.claude",
                std::slice::from_ref(&url),
            ),
            ("/s/ai-login/bin/vr-ide-login.", std::slice::from_ref(&url)),
            (
                "/s/ai-login/vr-ide-login.claude.work",
                std::slice::from_ref(&url),
            ),
            (
                "/s/other/bin/vr-ide-login.claude.work",
                std::slice::from_ref(&url),
            ),
            ("/bin/vr-ide-login.claude.work", std::slice::from_ref(&url)),
            (
                "ai-login/bin/vr-ide-login.claude.work",
                std::slice::from_ref(&url),
            ),
            ("vr-ide-login.claude.work", std::slice::from_ref(&url)),
        ] {
            assert_eq!(call(argv0, args), LauncherCall::Refused, "{argv0} {args:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn cli_reports_permission_error_as_io() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let locked = base.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("f.txt"), "x").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root bypasses mode bits, so the scenario cannot be produced there.
        let bypassed = std::fs::metadata(locked.join("f.txt")).is_ok();
        let res = resolve(&[os("locked/f.txt")], &base);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        if bypassed {
            return;
        }
        match res {
            Err(CliError::Io(p, e)) => {
                assert!(p.ends_with("locked/f.txt"));
                assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
            }
            other => panic!("expected CliError::Io, got {other:?}"),
        }
    }
}
