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
use crate::ai::login::login_shell_path;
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

/// Longest a test of this file may run: a wait that never ends fails the test instead of
/// holding the run.
const TEST_LIMIT: Duration = Duration::from_secs(60);

/// Runs `body` on its own thread and fails when it takes longer than [`TEST_LIMIT`].
fn bounded(body: impl FnOnce() + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        body();
        let _ = tx.send(());
    });
    match rx.recv_timeout(TEST_LIMIT) {
        Ok(()) => worker.join().unwrap(),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            std::panic::resume_unwind(worker.join().unwrap_err())
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!("the test did not end within {TEST_LIMIT:?}")
        }
    }
}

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
    bounded(|| {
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
    });
}

/// A session started on an account finds the program the same way and runs with that `PATH`
/// (an agent that is a node script needs `node` from it).
#[test]
fn session_starts_from_the_login_shell_path_and_gets_it() {
    bounded(|| {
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
    });
}

/// `+ Add account…` runs the tool's login from the same `PATH`.
#[test]
fn account_login_runs_from_the_login_shell_path() {
    bounded(|| {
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
    });
}

/// A desktop launch with `--session` reopens its saved agents from the same `PATH`.
#[test]
fn restore_reopens_from_the_login_shell_path() {
    bounded(|| {
        let mut e = setup(true);
        let root = e.app.workspace.roots()[0]
            .local_path()
            .unwrap()
            .canonicalize()
            .unwrap();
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
    });
}

/// The login shell's folders first (what the user's terminal finds), then vr-ide's own entries
/// it lacks; relative and empty entries never (SEC-8), no folder twice.
#[test]
fn tool_path_puts_the_login_shell_first_and_drops_relative_entries() {
    bounded(|| {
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
    });
}

/// The probe runs the shell as an interactive shell and as a login, interactive shell, in the
/// home folder, and takes the `PATH` printed between its markers: what the rc files print
/// around it is ignored.
#[test]
fn login_shell_path_is_read_between_markers() {
    bounded(|| {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().display();
        // Writes only under the temp folder: the test process's HOME is the real one.
        let shell = script(
            dir.path(),
            "fake-shell",
            &format!(
                "#!/bin/sh\nprintf 'args:%s %s\\n' \"$1\" \"$2\" >> '{out}/args'\npwd > '{out}/cwd'\n\
         echo 'Welcome banner from the rc file'\n\
         PATH=/opt/a5-login/bin:/usr/bin:/bin; export PATH\nfor a; do s=$a; done; eval \"$s\"\necho trailing noise\n",
            ),
        );
        let got = login_shell_path(&shell, Some(dir.path()), Duration::from_secs(5));
        assert_eq!(
            got.as_deref().ok(),
            Some(OsStr::new("/opt/a5-login/bin:/usr/bin:/bin"))
        );
        // Both ways a terminal starts the shell: interactive, and login.
        let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
        let mut args: Vec<&str> = args.lines().collect();
        args.sort();
        assert_eq!(args, ["args:-i -c", "args:-l -i"]);
        let cwd = std::fs::read_to_string(dir.path().join("cwd")).unwrap();
        assert_eq!(
            Path::new(cwd.trim()).canonicalize().unwrap(),
            dir.path().canonicalize().unwrap()
        );
        // A shell that prints no markers gives nothing, and says so.
        let mute = script(dir.path(), "mute-shell", "#!/bin/sh\necho hello\n");
        let err = login_shell_path(&mute, Some(dir.path()), Duration::from_secs(5)).unwrap_err();
        assert!(err.ends_with("printed no PATH"), "{err}");
    });
}

/// An rc file that never returns does not hold vr-ide: the probe gives up after its timeout and
/// the shell's whole process group is gone.
#[test]
fn a_hung_login_shell_times_out_and_is_killed() {
    bounded(|| {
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
        let err =
            login_shell_path(&shell, Some(dir.path()), Duration::from_millis(500)).unwrap_err();
        assert!(err.ends_with("did not answer within 0.5 s"), "{err}");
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
    });
}

/// A `~/.bash_profile` that never reads `~/.bashrc`: the login shell lacks the folders only the
/// interactive shell adds (`~/.local/bin`, nvm), which a new terminal has. Both are taken, the
/// interactive shell's first; one that gives nothing does not lose the other's.
#[test]
fn the_interactive_shells_folders_are_kept_when_the_login_shell_skips_bashrc() {
    bounded(|| {
        let dir = tempfile::tempdir().unwrap();
        let shell = script(
            dir.path(),
            "profile-shell",
            "#!/bin/sh\nif [ \"$1\" = -l ]; then PATH=/opt/a5-cargo/bin:/usr/bin; \
             else PATH=/opt/a5-local/bin:/usr/bin; fi; export PATH\n\
             for a; do s=$a; done; eval \"$s\"\n",
        );
        let got = login_shell_path(&shell, Some(dir.path()), Duration::from_secs(5));
        assert_eq!(
            got.as_deref().ok(),
            Some(OsStr::new("/opt/a5-local/bin:/usr/bin:/opt/a5-cargo/bin"))
        );
        let login_only = script(
            dir.path(),
            "login-only-shell",
            "#!/bin/sh\n[ \"$1\" = -l ] || exit 0\nPATH=/opt/a5-cargo/bin:/usr/bin:/bin; export PATH\n\
             for a; do s=$a; done; eval \"$s\"\n",
        );
        let got = login_shell_path(&login_only, Some(dir.path()), Duration::from_secs(5));
        assert_eq!(
            got.as_deref().ok(),
            Some(OsStr::new("/opt/a5-cargo/bin:/usr/bin:/bin"))
        );
    });
}

/// An rc file that prints a banner without a newline does not hide the start marker.
#[test]
fn a_banner_without_a_newline_does_not_hide_the_path() {
    bounded(|| {
        let dir = tempfile::tempdir().unwrap();
        let shell = script(
            dir.path(),
            "banner-shell",
            "#!/bin/sh\nprintf 'Welcome'\nPATH=/opt/a5-banner/bin:/usr/bin; export PATH\nfor a; do s=$a; done; eval \"$s\"\n",
        );
        let got = login_shell_path(&shell, Some(dir.path()), Duration::from_secs(5));
        assert_eq!(
            got.as_deref().ok(),
            Some(OsStr::new("/opt/a5-banner/bin:/usr/bin"))
        );
    });
}

/// A shell that prints `$PATH` with a marker of its own and records that it ran.
fn recording_shell(dir: &Path, name: &str, path: &str, delay: &str) -> PathBuf {
    let ran = dir.join(format!("{name}.ran"));
    script(
        dir,
        name,
        &format!(
            "#!/bin/sh\ntouch '{}'\nsleep {delay}\nPATH={path}:/usr/bin:/bin; export PATH\nfor a; do s=$a; done; eval \"$s\"\n",
            ran.display()
        ),
    )
}

/// Review A5-1: a launch from a terminal (any standard stream on one, or the window process it
/// detached) keeps the terminal's PATH and starts no shell; only a launch without a terminal
/// probes, and only an absolute `$SHELL`.
#[test]
fn for_launch_probes_only_without_a_terminal() {
    bounded(|| {
        let dir = tempfile::tempdir().unwrap();
        let shell = recording_shell(dir.path(), "term-shell", "/opt/a5-term/bin", "0");
        let home = Some(dir.path().to_path_buf());
        let terminal = LoginPath::for_launch(true, Some(shell.clone().into()), home.clone());
        assert_eq!(terminal.try_get(), Some(None), "known at once: nothing");
        assert_eq!(terminal.failure(), None);
        assert!(!dir.path().join("term-shell.ran").exists(), "no shell ran");

        let relative = LoginPath::for_launch(false, Some("bash".into()), home.clone());
        assert_eq!(relative.try_get(), Some(None));
        assert_eq!(
            LoginPath::for_launch(false, None, home.clone()).try_get(),
            Some(None)
        );

        let desktop = LoginPath::for_launch(false, Some(shell.into()), home);
        assert_eq!(
            desktop.get(),
            Some(OsStr::new("/opt/a5-term/bin:/usr/bin:/bin"))
        );
        assert!(dir.path().join("term-shell.ran").exists());
        assert_eq!(desktop.failure(), None);
    });
}

/// Review A5-4: the picker never waits for the login shell; it lists what vr-ide's own PATH
/// finds and takes in the login shell's once it is read. A probe that gives nothing is said
/// once.
#[test]
fn picker_does_not_wait_for_the_probe_and_a_failed_probe_is_said_once() {
    bounded(|| {
        let mut e = setup(false);
        let shell = recording_shell(&e.bin, "slow-shell", e.bin.to_str().unwrap(), "1");
        e.app.ai.login_path = LoginPath::probe(shell, None);
        let started = Instant::now();
        press(&mut e.app, KeyCode::F(12));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "the picker waited {:?}",
            started.elapsed()
        );
        let p = e.app.ai.picker.as_ref().unwrap();
        assert!(p.path_pending);
        assert_eq!(p.missing, ["claude"]);
        // Once read, the next sync lists the tool and its accounts.
        assert!(e.app.ai.login_path.get().is_some());
        let later = Instant::now() + Duration::from_secs(5);
        assert!(crate::ai::picker::sync(&mut e.app, later));
        assert_eq!(account_rows(&e.app), ["alpha", "beta"]);
        assert!(!e.app.ai.picker.as_ref().unwrap().path_pending);
        assert!(!crate::ai::login_path_notice(&mut e.app), "read: no notice");

        let mute = script(&e.bin, "mute-shell", "#!/bin/sh\necho hello\n");
        e.app.ai.login_path = LoginPath::probe(mute, None);
        assert_eq!(e.app.ai.login_path.get(), None);
        assert!(crate::ai::login_path_notice(&mut e.app));
        assert!(!crate::ai::login_path_notice(&mut e.app), "once");
        let said: Vec<String> = notices(&e.app)
            .into_iter()
            .filter(|n| n.contains("login shell's PATH was not read"))
            .collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("printed no PATH"), "{said:?}");
    });
}
