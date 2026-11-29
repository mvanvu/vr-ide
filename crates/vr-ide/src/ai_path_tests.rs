//! A5: an agent installed in a folder that only the user's shell puts on `PATH` (`~/.local/bin`,
//! nvm, pnpm) is found the same whatever started vr-ide. A desktop launch gets the session's
//! `PATH`, which lacks those folders; the login shell's `PATH` read at startup fills the gap.
//! Every entry point — the picker with its saved accounts, a session start, an account login and
//! restore — looks the tool up on that `PATH`, and the agent runs with it.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::AiTool;

use crate::ai::accounts;
use crate::ai::picker::Row;
use crate::ai::spawn::{self, LoginPath};
use crate::app::App;
use crate::app_tests::test_app;
use crate::session::{AiSection, AiSession};

const WAIT: Duration = Duration::from_secs(10);

/// A bare command name that no folder of the test process's own `PATH` has.
const COMMAND: &str = "vr-a5-login-path-agent";

/// Prints the `PATH` and account variable it got, then waits for input.
const AGENT: &str = "#!/bin/sh\nprintf 'PATH:%s|\\n' \"$PATH\"; \
                     printf 'CCD:%s|\\n' \"${CLAUDE_CONFIG_DIR-unset}\"; exec cat\n";

struct Env {
    _dir: tempfile::TempDir,
    bin: PathBuf,
    app: App,
}

fn script(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// claude by bare name, installed in a folder off the process `PATH`, with accounts alpha and
/// beta; `login`: the login shell's `PATH` has that folder.
fn setup(login: bool) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("user-bin");
    std::fs::create_dir(&bin).unwrap();
    script(&bin, COMMAND, AGENT);
    let own = std::env::var_os("PATH");
    assert!(
        spawn::resolve(COMMAND, own.as_deref()).is_none(),
        "precondition: the process PATH does not have the agent"
    );
    let state = dir.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    accounts::create(&state, "claude", "alpha").unwrap();
    accounts::create(&state, "claude", "beta").unwrap();
    let (mut app, _) = test_app(dir.path());
    app.settings.ai_tools = vec![AiTool {
        name: "claude".into(),
        command: COMMAND.into(),
        args: vec![],
        continue_args: vec!["--continue".into()],
        resume_args: vec![],
    }];
    app.ai.state_dir = Some(state);
    if login {
        app.ai.login_path = LoginPath::ready(Some(OsString::from(format!(
            "{}:/usr/bin:/bin",
            bin.display()
        ))));
    }
    Env {
        _dir: dir,
        bin,
        app,
    }
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn wait_screen(text: impl Fn() -> String, want: &str) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let t = text();
        if t.contains(want) {
            return t;
        }
        assert!(Instant::now() < deadline, "timed out; screen:\n{t}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The `PATH:` line the agent printed.
fn printed_path(screen: &str) -> String {
    screen
        .lines()
        .find_map(|l| l.strip_prefix("PATH:"))
        .unwrap()
        .trim_end()
        .to_string()
}

fn account_rows(app: &App) -> Vec<String> {
    app.ai
        .picker
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Choice {
                account: Some(a), ..
            } => Some(a.clone()),
            _ => None,
        })
        .collect()
}

/// The user's report: the picker shows the saved accounts only when the tool is found, and a
/// desktop launch's `PATH` does not find it; with the login shell's `PATH` it does.
#[test]
fn picker_lists_saved_accounts_of_a_tool_on_the_login_shell_path() {
    let mut e = setup(false);
    press(&mut e.app, KeyCode::F(12));
    let p = e.app.ai.picker.as_ref().unwrap();
    assert_eq!(p.missing, ["claude"], "own PATH only: not found");
    assert!(account_rows(&e.app).is_empty());

    let mut e = setup(true);
    press(&mut e.app, KeyCode::F(12));
    let p = e.app.ai.picker.as_ref().unwrap();
    assert!(p.missing.is_empty(), "{:?}", p.missing);
    assert_eq!(account_rows(&e.app), ["alpha", "beta"]);
}

/// A session started on an account finds the program the same way and runs with that `PATH`
/// (an agent that is a node script needs `node` from it).
#[test]
fn session_starts_from_the_login_shell_path_and_gets_it() {
    let mut e = setup(true);
    crate::ai::open_tool(&mut e.app, "claude @alpha").unwrap();
    assert_eq!(e.app.ai.sessions.len(), 1, "{:?}", notices(&e.app));
    let app = &e.app;
    let screen = wait_screen(|| app.ai.sessions[0].tab.screen_text(), "CCD:");
    let path = printed_path(&screen);
    assert!(
        path.split(':').next() == Some(e.bin.to_str().unwrap()),
        "login shell folders first: {path}"
    );
    assert!(screen.contains("accounts/alpha|"), "{screen}");
}

/// `+ Add account…` runs the tool's login from the same `PATH`.
#[test]
fn account_login_runs_from_the_login_shell_path() {
    let mut e = setup(true);
    press(&mut e.app, KeyCode::F(12));
    let p = e.app.ai.picker.as_mut().unwrap();
    p.selected = p
        .rows
        .iter()
        .position(|r| matches!(r, Row::Add { tool } if tool == "claude"))
        .unwrap();
    press(&mut e.app, KeyCode::Enter);
    type_text(&mut e.app, "gamma");
    press(&mut e.app, KeyCode::Enter);
    assert_eq!(e.app.terminal.tabs.len(), 1, "{:?}", notices(&e.app));
    let app = &e.app;
    let screen = wait_screen(|| app.terminal.tabs[0].screen_text(), "CCD:");
    assert!(
        printed_path(&screen).starts_with(e.bin.to_str().unwrap()),
        "{screen}"
    );
}

/// A desktop launch with `--session` reopens its saved agents from the same `PATH`.
#[test]
fn restore_reopens_from_the_login_shell_path() {
    let mut e = setup(true);
    let root = e.app.workspace.roots()[0].path.canonicalize().unwrap();
    let state = AiSection {
        shown: true,
        sessions: vec![AiSession {
            tool: "claude".into(),
            folder: root,
            account: "beta".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    crate::ai::restore::restore(&mut e.app, &state);
    assert_eq!(e.app.ai.sessions.len(), 1, "{:?}", notices(&e.app));
    let app = &e.app;
    let screen = wait_screen(|| app.ai.sessions[0].tab.screen_text(), "CCD:");
    assert!(screen.contains("accounts/beta|"), "{screen}");
}

/// The login shell's folders first (what the user's terminal finds), then vr-ide's own entries
/// it lacks; relative and empty entries never (SEC-8), no folder twice.
#[test]
fn tool_path_puts_the_login_shell_first_and_drops_relative_entries() {
    let merged = spawn::tool_path(
        Some(OsStr::new("/home/u/.local/bin:bin::/usr/bin")),
        Some(OsStr::new("/usr/bin:.:/snap/bin:/home/u/.local/bin")),
    );
    assert_eq!(
        merged.as_deref(),
        Some(OsStr::new("/home/u/.local/bin:/usr/bin:/snap/bin"))
    );
    assert_eq!(
        spawn::tool_path(None, Some(OsStr::new("/usr/bin:."))).as_deref(),
        Some(OsStr::new("/usr/bin"))
    );
    assert_eq!(spawn::tool_path(None, None), None);
}

/// The probe runs the shell as a login, interactive shell (where `~/.bashrc` adds its folders),
/// in the home folder, and takes the `PATH` printed between its markers: what the rc files print
/// around it is ignored.
#[test]
fn login_shell_path_is_read_between_markers() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().display();
    // Writes only under the temp folder: the test process's HOME is the real one.
    let shell = script(
        dir.path(),
        "fake-shell",
        &format!(
            "#!/bin/sh\necho \"args:$1 $2 $3\" > '{out}/args'\npwd > '{out}/cwd'\n\
         echo 'Welcome banner from the rc file'\n\
         PATH=/opt/a5-login/bin:/usr/bin:/bin; export PATH\neval \"$4\"\necho trailing noise\n",
        ),
    );
    let got = spawn::login_shell_path(&shell, Some(dir.path()), Duration::from_secs(5));
    assert_eq!(
        got.as_deref(),
        Some(OsStr::new("/opt/a5-login/bin:/usr/bin:/bin"))
    );
    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    assert_eq!(args.trim(), "args:-l -i -c");
    let cwd = std::fs::read_to_string(dir.path().join("cwd")).unwrap();
    assert_eq!(
        Path::new(cwd.trim()).canonicalize().unwrap(),
        dir.path().canonicalize().unwrap()
    );
    // A shell that prints no markers gives nothing.
    let mute = script(dir.path(), "mute-shell", "#!/bin/sh\necho hello\n");
    assert_eq!(
        spawn::login_shell_path(&mute, Some(dir.path()), Duration::from_secs(5)),
        None
    );
}

/// An rc file that never returns does not hold vr-ide: the probe gives up after its timeout and
/// the shell's whole process group is gone.
#[test]
fn a_hung_login_shell_times_out_and_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let shell = script(
        dir.path(),
        "hung-shell",
        &format!(
            "#!/bin/sh\nsleep 30 &\necho $! > '{}'\nwait\n",
            pid_file.display()
        ),
    );
    let started = Instant::now();
    let got = spawn::login_shell_path(&shell, Some(dir.path()), Duration::from_millis(500));
    assert_eq!(got, None);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let deadline = Instant::now() + WAIT;
    while Path::new(&format!("/proc/{pid}")).exists()
        && !std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .is_ok_and(|s| s.split_whitespace().nth(2) == Some("Z"))
    {
        assert!(Instant::now() < deadline, "the rc file's child still runs");
        std::thread::sleep(Duration::from_millis(10));
    }
}
