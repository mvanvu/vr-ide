//! RL-1 (D116): "IDE: Reload" and `/reload`: the checks before anything ends (the binary's
//! probe among them), the foreground command of a real PTY (a lone process on the terminal,
//! never a pipeline or a redirect), the reload file and its restore (commands typed into their
//! terminals), and the restart behind its launcher seam (tests never restart).

use std::ffi::OsString;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use vr_config::{Keymap, Settings};

use crate::app::App;
use crate::app_tests::test_app;
use crate::clipboard::MemoryClipboard;
use crate::commands::CmdArgs;
use crate::reload::{self, Foreground, Launcher, Mode, Plan};
use crate::session::{
    self, AiSection, AiSession, ReloadSection, RemoteSection, Session, TerminalCommand,
};
use crate::terminal_tests::{ctrl_backtick, draw, typ};
use crate::workspace::Workspace;

const WAIT: Duration = Duration::from_secs(10);

/// A temp project and state folder; the app's terminals run `/bin/sh` with a short prompt;
/// `exe` is a stand-in binary that answers the reload probe as this build does.
struct Fx {
    _dir: tempfile::TempDir,
    base: PathBuf,
    project: PathBuf,
    state: PathBuf,
    exe: PathBuf,
    app: App,
}

fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let project = base.join("project");
    let state = base.join("state");
    std::fs::create_dir_all(&project).unwrap();
    session::create_private_dir_for_tests(&state);
    let exe = probe_script(&base, "vr-ide", &good_answer());
    let (mut app, _) = test_app(&project);
    use_sh(&mut app);
    app.ai.state_dir = Some(state.clone());
    app.recovery_dir = Some(state.join("recovery"));
    Fx {
        _dir: dir,
        base,
        project,
        state,
        exe,
        app,
    }
}

fn good_answer() -> String {
    format!("echo '{} {}'", reload::PROBE_TOKEN, reload::PROTOCOL)
}

/// A shell script named `name` in `dir` that runs `body` (any arguments).
fn probe_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    crate::ai_tests::script(dir, name, &format!("#!/bin/sh\n{body}\n"))
}

fn use_sh(app: &mut App) {
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    app.terminal.env = vec![
        (OsString::from("PS1"), OsString::from("$ ")),
        (OsString::from("ENV"), OsString::from("/dev/null")),
    ];
}

fn bare_app(ws: Workspace) -> App {
    let mut app = App::with_workspace(
        ws,
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    use_sh(&mut app);
    app
}

/// The app a reload starts, as `main` builds it on [`session::start_reload`].
fn reloaded_app(state: &Path, pid: u32) -> App {
    let started = session::start_reload(state, pid);
    let mut app = bare_app(started.workspace);
    app.remote_ui.load(state);
    session::restore(&mut app, started.restore);
    app
}

fn texts(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn wait_tab(app: &App, i: usize, what: &str, ok: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let s = app.terminal.tabs[i].screen_text();
        if ok(&s) {
            return s;
        }
        assert!(Instant::now() < deadline, "{what}; screen:\n{s}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Types `line` with job control on into the active terminal and waits until a group of
/// `members` processes led by `name` holds the terminal.
fn start_job(app: &mut App, line: &str, name: &str, members: usize) {
    typ(app, &format!("set -m; {line}\n"));
    let deadline = Instant::now() + WAIT;
    let i = app.terminal.active;
    loop {
        let t = &app.terminal.tabs[i];
        let pgid = t.foreground_pgid();
        let ready = t.foreground_name().as_deref() == Some(name)
            && pgid.is_some_and(|g| reload::group_members(g).len() == members);
        if ready {
            return;
        }
        assert!(Instant::now() < deadline, "{line}: never took the terminal");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits until the shell of the active terminal is up and idle.
fn wait_idle(app: &App) {
    let i = app.terminal.active;
    let deadline = Instant::now() + WAIT;
    while !app.terminal.tabs[i].shell_in_foreground() {
        assert!(Instant::now() < deadline, "the shell never came up");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A shown terminal panel with one idle shell.
fn first_terminal(app: &mut App) {
    app.keyboard_enhanced = true;
    draw(app, 80, 24);
    ctrl_backtick(app);
    wait_idle(app);
}

fn reload_files(state: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(state.join(session::RELOAD_DIR))
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

// ---- commands -----------------------------------------------------------------------------

#[test]
fn reload_ide_reload_is_a_palette_command_and_slash_reload_runs_it() {
    let spec = crate::commands::find("ide.reload").expect("ide.reload is registered");
    assert_eq!(spec.title, "IDE: Reload");
    assert_eq!(
        crate::commands::slash::lookup("/reload").map(|(c, _)| c.name),
        Some("reload")
    );
    assert_eq!(
        crate::commands::slash::lookup("/reload-file").map(|(c, _)| c.name),
        Some("reload-file")
    );
    // `/reload` runs the palette command; without a state folder it says so and stays.
    let (mut app, _) = test_app(Path::new("/p"));
    crate::slash_tests::slash(&mut app, "/reload");
    crate::slash_tests::key(&mut app, crossterm::event::KeyCode::Enter);
    assert!(app.ran.iter().any(|c| c == "ide.reload"), "{:?}", app.ran);
    assert!(!app.quit);
    assert!(
        texts(&app).iter().any(|t| t.contains("no state folder")),
        "{:?}",
        texts(&app)
    );
}

// ---- foreground command -------------------------------------------------------------------

#[test]
fn reload_foreground_command_of_a_real_pty_running_sleep() {
    let mut f = fx();
    first_terminal(&mut f.app);
    // The tab's own shell is never recorded.
    assert_eq!(
        reload::foreground_command(&f.app.terminal.tabs[0]),
        Foreground::Idle
    );
    start_job(&mut f.app, "sleep 30", "sleep", 1);
    let Foreground::Recorded(c) = reload::foreground_command(&f.app.terminal.tabs[0]) else {
        panic!("sleep is recorded");
    };
    assert_eq!(c.argv, ["sleep", "30"]);
    assert_eq!(c.cwd, f.project);
    // A pid that is not a group leader of the shell's session is not read.
    let shell = f.app.terminal.tabs[0].pid().unwrap();
    assert_eq!(reload::read_command(std::process::id(), shell), None);
    crate::commands::terminal::shutdown(&mut f.app);
}

#[test]
fn reload_reruns_a_job_with_children_and_skips_pipelines_and_redirects() {
    let mut f = fx();
    std::fs::write(f.project.join("x"), "a\n").unwrap();
    first_terminal(&mut f.app);
    start_job(&mut f.app, "tail -f x | grep y", "tail", 2);
    assert_eq!(
        reload::foreground_command(&f.app.terminal.tabs[0]),
        Foreground::Skipped,
        "a pipeline"
    );
    f.app.run_command("terminal.new", CmdArgs::None);
    wait_idle(&f.app);
    start_job(&mut f.app, "sleep 30 > log", "sleep", 1);
    assert_eq!(
        reload::foreground_command(&f.app.terminal.tabs[1]),
        Foreground::Skipped,
        "a redirect"
    );
    f.app.run_command("terminal.new", CmdArgs::None);
    wait_idle(&f.app);
    start_job(&mut f.app, "sleep 30 2>err", "sleep", 1);
    assert_eq!(
        reload::foreground_command(&f.app.terminal.tabs[2]),
        Foreground::Skipped,
        "stderr redirected"
    );
    // Like `npm run dev`: a parent that keeps a child of its own in its group, every one on
    // the terminal. It runs again.
    f.app.run_command("terminal.new", CmdArgs::None);
    wait_idle(&f.app);
    start_job(&mut f.app, "sh -c 'sleep 31; :'", "sh", 2);
    let Foreground::Recorded(c) = reload::foreground_command(&f.app.terminal.tabs[3]) else {
        panic!("a parent with its child is recorded");
    };
    assert_eq!(c.argv, ["sh", "-c", "sleep 31; :"]);
    reload::request_with(&mut f.app, Ok(f.exe.clone()));
    let plan = f.app.reload.clone().expect("a plan");
    assert_eq!((plan.commands, plan.skipped), (1, 3));
    crate::commands::terminal::shutdown(&mut f.app);
    let mut app = reloaded_app(&f.state, plan.pid);
    let t = texts(&app);
    assert!(
        t.iter()
            .any(|t| t.starts_with("Reloaded: 1 terminal re-ran its command")
                && t.contains("3 commands not run again")),
        "{t:?}"
    );
    wait_tab(&app, 3, "the parent typed into tab 3", |s| {
        s.contains("sleep 31; :")
    });
    crate::commands::terminal::shutdown(&mut app);
}

#[test]
fn reload_records_the_shells_folder_not_the_one_the_program_moved_to() {
    let mut f = fx();
    std::fs::create_dir(f.project.join("sub")).unwrap();
    first_terminal(&mut f.app);
    // Like `make -C sub`: the program changes its own folder.
    start_job(&mut f.app, "sh -c 'cd sub && exec sleep 30'", "sleep", 1);
    let Foreground::Recorded(c) = reload::foreground_command(&f.app.terminal.tabs[0]) else {
        panic!("recorded");
    };
    assert_eq!(c.argv, ["sleep", "30"]);
    assert_eq!(c.cwd, f.project, "the shell's folder");
    // Restored in that folder, no `cd` is typed.
    assert_eq!(reload::command_line(&c, &f.project).unwrap(), "sleep 30\r");
    crate::commands::terminal::shutdown(&mut f.app);
}

#[test]
fn reload_interactive_shells_and_partial_argv_are_not_recorded() {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(reload::interactive_shell(&v(&["bash"])));
    assert!(reload::interactive_shell(&v(&["-zsh"])));
    assert!(reload::interactive_shell(&v(&["/usr/bin/fish", "-l"])));
    assert!(!reload::interactive_shell(&v(&["bash", "build.sh"])));
    assert!(!reload::interactive_shell(&v(&["sleep", "30"])));
    assert_eq!(
        reload::parse_cmdline(b"sleep\x0030\x00"),
        Some(v(&["sleep", "30"]))
    );
    // The NUL padding of a rewritten argv: trailing empty arguments go.
    assert_eq!(
        reload::parse_cmdline(b"nginx\x00\x00\x00"),
        Some(v(&["nginx"]))
    );
    assert_eq!(reload::parse_cmdline(b"\x00\x00"), None);
    // A program that rewrote its arguments leaves no final NUL.
    assert_eq!(reload::parse_cmdline(b"nginx: worker process"), None);
    assert_eq!(reload::parse_cmdline(b""), None);
    assert_eq!(reload::parse_cmdline(b"\xff\x00"), None);
    // Control characters would act as keys in the shell.
    let c = TerminalCommand {
        terminal: 0,
        argv: v(&["echo", "a\tb"]),
        cwd: PathBuf::from("/tmp"),
    };
    assert!(!c.typable());
}

#[test]
fn reload_command_line_quotes_the_argv_and_enters_its_folder_only_on_a_fallback() {
    let d = tempfile::tempdir().unwrap();
    let here = d.path().canonicalize().unwrap();
    let sub = here.join("my dir");
    std::fs::create_dir(&sub).unwrap();
    let c = TerminalCommand {
        terminal: 0,
        argv: vec!["cargo".into(), "run".into(), "it's".into()],
        cwd: here.clone(),
    };
    assert_eq!(
        reload::command_line(&c, &here).unwrap(),
        "cargo run 'it'\\''s'\r"
    );
    // The restored shell fell back to another folder: `cd` to the recorded one first.
    let c = TerminalCommand { cwd: sub, ..c };
    assert_eq!(
        reload::command_line(&c, &here).unwrap(),
        format!(
            "cd -- '{}/my dir' && cargo run 'it'\\''s'\r",
            here.display()
        )
    );
    let gone = TerminalCommand {
        cwd: here.join("gone"),
        ..c
    };
    assert_eq!(reload::command_line(&gone, &here), None);
}

// ---- the installed binary -----------------------------------------------------------------

#[test]
fn reload_current_exe_deleted_suffix_is_stripped() {
    assert_eq!(
        reload::strip_deleted(PathBuf::from("/home/u/.cargo/bin/vr-ide (deleted)")),
        PathBuf::from("/home/u/.cargo/bin/vr-ide")
    );
    assert_eq!(
        reload::strip_deleted(PathBuf::from("/usr/bin/vr-ide")),
        PathBuf::from("/usr/bin/vr-ide")
    );
}

#[test]
fn reload_probe_answer_is_the_token_and_the_protocol() {
    let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
    assert_eq!(
        reload::probe_reply(&os(&["--reload-probe"])),
        Some(format!("vr-ide-reload-probe {}", reload::PROTOCOL))
    );
    assert_eq!(reload::probe_reply(&os(&["--reload-probe", "x"])), None);
    assert_eq!(reload::probe_reply(&os(&[])), None);
    let d = tempfile::tempdir().unwrap();
    let good = probe_script(d.path(), "good", &good_answer());
    assert_eq!(reload::probe(&good, WAIT), Ok(()));
    let hang = probe_script(d.path(), "hang", "exec sleep 30");
    let e = reload::probe(&hang, Duration::from_millis(300)).unwrap_err();
    assert!(e.contains("did not answer"), "{e}");
}

#[test]
fn reload_that_cannot_start_the_binary_keeps_the_ide_running() {
    let mut f = fx();
    let plain = f.project.join("not-executable");
    std::fs::write(&plain, "x").unwrap();
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
    let missing = f.project.join("missing");
    let wrong_token = probe_script(&f.base, "wrong-token", "echo 'something else'");
    let other_version = probe_script(
        &f.base,
        "other-version",
        &format!("echo '{} {}'", reload::PROBE_TOKEN, reload::PROTOCOL + 1),
    );
    let fails = probe_script(&f.base, "fails", &format!("{}; exit 1", good_answer()));
    for exe in [
        Ok(missing),
        Ok(plain),
        Ok(f.project.clone()),
        Ok(wrong_token),
        Ok(other_version),
        Ok(fails),
        Err(io::Error::other("no /proc/self/exe")),
    ] {
        reload::request_with(&mut f.app, exe);
        assert!(!f.app.quit, "the IDE quit");
        assert!(f.app.reload.is_none());
        let last = texts(&f.app).pop().unwrap_or_default();
        assert!(last.starts_with("Cannot reload"), "{last}");
    }
    assert!(
        reload_files(&f.state).is_empty(),
        "a reload file was written"
    );
}

#[test]
fn reload_with_unsaved_changes_that_cannot_be_kept_is_cancelled() {
    let mut f = fx();
    let doc = f.project.join("a.txt");
    std::fs::write(&doc, "one\n").unwrap();
    f.app.open_path(&doc).unwrap();
    f.app.docs[0].buffer.insert_text("changed ");
    // The recovery folder cannot be made: its parent is a file.
    std::fs::write(f.base.join("blocker"), "").unwrap();
    f.app.recovery_dir = Some(f.base.join("blocker/recovery"));
    reload::request_with(&mut f.app, Ok(f.exe.clone()));
    assert!(!f.app.quit, "the IDE quit");
    assert!(f.app.reload.is_none());
    assert!(f.app.docs[0].is_modified(), "the edit is still there");
    assert!(
        reload_files(&f.state).is_empty(),
        "a reload file was written"
    );
}

// ---- the reload file and its restore ------------------------------------------------------

#[test]
fn reload_section_round_trips_and_the_session_file_never_runs_commands() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().canonicalize().unwrap();
    let mut s = Session {
        roots: vec![state.clone()],
        reload: Some(ReloadSection {
            keep_session: true,
            commands: vec![TerminalCommand {
                terminal: 0,
                argv: vec!["make".into(), "watch".into()],
                cwd: state.clone(),
            }],
            kept: vec![state.join("recovery/x")],
            skipped: 1,
        }),
        ..Session::default()
    };
    s.terminal.folders = vec![state.clone()];
    let text = toml::to_string(&s).unwrap();
    let back: Session = toml::from_str(&text).unwrap();
    assert_eq!(session::sanitize(back), s);
    // The section in the session file itself is dropped on load: nothing is typed.
    session::write_reload(&state.join(session::SESSION_FILE), &s).unwrap();
    let started = session::start(&state);
    let mut app = bare_app(started.workspace);
    session::restore(&mut app, started.restore);
    assert!(
        !texts(&app).iter().any(|t| t.starts_with("Reloaded")),
        "{:?}",
        texts(&app)
    );
    crate::commands::terminal::shutdown(&mut app);
}

#[test]
fn reload_types_the_recorded_command_into_its_tab_and_not_into_an_idle_shell() {
    let mut f = fx();
    let doc = f.project.join("a.txt");
    std::fs::write(&doc, "one\n").unwrap();
    f.app.open_path(&doc).unwrap();
    f.app.docs[0].buffer.insert_text("changed ");
    assert!(f.app.docs[0].is_modified());
    // Tab 0 runs sleep; tab 1 is an idle shell.
    first_terminal(&mut f.app);
    start_job(&mut f.app, "sleep 30", "sleep", 1);
    f.app.run_command("terminal.new", CmdArgs::None);
    wait_idle(&f.app);
    assert_eq!(f.app.terminal.tabs.len(), 2);

    reload::request_with(&mut f.app, Ok(f.exe.clone()));
    assert!(f.app.quit, "{:?}", texts(&f.app));
    let plan = f.app.reload.clone().expect("a plan");
    assert_eq!((plan.commands, plan.skipped), (1, 0), "only the sleep");
    assert_eq!(plan.pid, std::process::id());
    assert!(plan.file.starts_with(&f.state));
    crate::commands::terminal::shutdown(&mut f.app);

    // Read at start, removed only once the restore is done.
    let started = session::start_reload(&f.state, plan.pid);
    assert!(plan.file.exists(), "removed before the restore");
    let mut app = bare_app(started.workspace);
    session::restore(&mut app, started.restore);
    assert!(!plan.file.exists(), "the reload file is read once");
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(
        app.docs.first().and_then(|d| d.path.clone()),
        Some(doc.clone())
    );
    let t = texts(&app);
    assert!(
        t.iter()
            .any(|t| t.starts_with("Reloaded: 1 terminal re-ran its command")
                && t.contains("unsaved changes kept in recovery")),
        "{t:?}"
    );
    wait_tab(&app, 0, "sleep typed into tab 0", |s| {
        s.contains("sleep 30")
    });
    // The idle shell's tab gets nothing: its prompt shows and no command line follows.
    let s1 = wait_tab(&app, 1, "tab 1 prompt", |s| s.contains('$'));
    assert!(!s1.contains("sleep"), "{s1}");
    crate::commands::terminal::shutdown(&mut app);
}

/// The AI section of a window that did not keep the session still reopens after its reload.
#[test]
fn reload_of_a_plain_window_reopens_its_ai_sessions() {
    let f = fx();
    let s = Session {
        roots: vec![f.project.clone()],
        ai: AiSection {
            shown: true,
            width: None,
            sessions: vec![AiSession {
                tool: "claude".into(),
                folder: f.project.clone(),
                ..AiSession::default()
            }],
        },
        reload: Some(ReloadSection::default()),
        ..Session::default()
    };
    let pid = 4_000_000_001;
    session::write_reload(&f.state.join(session::reload_file_name(pid)), &s).unwrap();
    let mut app = reloaded_app(&f.state, pid);
    assert!(
        !session::keeps(&app),
        "a plain window never keeps the session"
    );
    let ai = session::take_restored_ai(&mut app).expect("the AI section is handed out");
    assert_eq!(ai.sessions.len(), 1);
    assert_eq!(ai.sessions[0].tool, "claude");
}

#[test]
fn reload_of_a_remote_window_lists_its_workspace_to_reconnect() {
    let f = fx();
    let s = Session {
        remote: Some(RemoteSection {
            host: "bob@h".into(),
            folders: vec![PathBuf::from("/home/bob/proj")],
        }),
        reload: Some(ReloadSection::default()),
        ..Session::default()
    };
    let pid = 4_000_000_002;
    session::write_reload(&f.state.join(session::reload_file_name(pid)), &s).unwrap();
    let app = reloaded_app(&f.state, pid);
    assert!(!app.is_remote(), "nothing connects by itself");
    assert!(app.workspace.is_empty());
    let first = app.remote_ui.recent.first().expect("a recent remote row");
    assert_eq!(first.host, "bob@h");
    assert_eq!(first.folders, vec![PathBuf::from("/home/bob/proj")]);
    assert!(
        texts(&app).iter().any(|t| t.starts_with("Reloaded")),
        "{:?}",
        texts(&app)
    );
}

/// S5 reload per place: a tab on an SSH place has a server pid, so its program is never read
/// nor run again; a LOCAL tab beside it still re-runs its command in its own tab.
#[test]
fn reload_records_only_commands_of_local_tabs() {
    let mut f = fx();
    first_terminal(&mut f.app);
    start_job(&mut f.app, "sleep 30", "sleep", 1);
    f.app.run_command("terminal.new", CmdArgs::None);
    wait_idle(&f.app);
    start_job(&mut f.app, "sleep 31", "sleep", 1);
    assert!(matches!(
        reload::foreground_command(&f.app.terminal.tabs[1]),
        Foreground::Recorded(_)
    ));
    // The same tab as a server PTY of an SSH place.
    let server = f.app.places.test_add("devbox");
    f.app.terminal.tabs[1].set_place(server);
    assert_eq!(
        reload::foreground_command(&f.app.terminal.tabs[1]),
        Foreground::Idle,
        "a server pid is never read"
    );
    reload::request_with(&mut f.app, Ok(f.exe.clone()));
    let plan = f.app.reload.clone().expect("a plan");
    assert_eq!(
        (plan.commands, plan.skipped),
        (1, 0),
        "only the LOCAL sleep"
    );
    crate::commands::terminal::shutdown(&mut f.app);
    let mut app = reloaded_app(&f.state, plan.pid);
    assert_eq!(app.terminal.tabs.len(), 1, "the server tab is not kept");
    wait_tab(&app, 0, "sleep typed into the LOCAL tab", |s| {
        s.contains("sleep 30")
    });
    crate::commands::terminal::shutdown(&mut app);
}

/// A remote window keeps no terminal in its snapshot, so its reload records no command, not
/// even of a LOCAL tab left from before the window turned remote.
#[test]
fn reload_of_a_remote_window_records_no_terminal_command() {
    let mut f = fx();
    first_terminal(&mut f.app);
    start_job(&mut f.app, "sleep 30", "sleep", 1);
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs = vr_remote::fs::RemoteFs::new(remote.clone());
    f.app
        .become_remote(crate::place::RemotePlace::new(
            remote,
            std::sync::Arc::new(fs),
        ))
        .expect("a local window turns remote");
    assert!(matches!(
        reload::foreground_command(&f.app.terminal.tabs[0]),
        Foreground::Recorded(_)
    ));
    reload::request_with(&mut f.app, Ok(f.exe.clone()));
    let plan = f.app.reload.clone().expect("a plan");
    assert_eq!((plan.commands, plan.skipped), (0, 0), "{:?}", texts(&f.app));
    let s: Session = toml::from_str(&std::fs::read_to_string(&plan.file).unwrap()).unwrap();
    assert!(s.terminal.folders.is_empty());
    assert!(s.reload.expect("a reload section").commands.is_empty());
    crate::commands::terminal::shutdown(&mut f.app);
}

#[test]
fn reload_file_that_is_a_link_or_writable_by_others_is_refused_and_removed() {
    let f = fx();
    let good = Session {
        roots: vec![f.project.clone()],
        reload: Some(ReloadSection::default()),
        ..Session::default()
    };
    let target = f.base.join("elsewhere.toml");
    session::write_reload(&target, &good).unwrap();
    let pid = 4_000_000_003;
    let file = f.state.join(session::reload_file_name(pid));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&target, &file).unwrap();
    let app = reloaded_app(&f.state, pid);
    assert!(app.workspace.is_empty(), "a link is never followed");
    assert!(
        std::fs::symlink_metadata(&file).is_err(),
        "the link is removed"
    );
    assert!(target.exists(), "its target is left alone");

    session::write_reload(&file, &good).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    let app = reloaded_app(&f.state, pid);
    assert!(
        app.workspace.is_empty(),
        "a file others may write is refused"
    );
    assert!(!file.exists(), "the refused file is removed");
}

#[test]
fn reload_of_a_session_window_hands_the_session_on() {
    let f = fx();
    let started = session::start(&f.state);
    let mut app = bare_app(Workspace::single(f.project.clone()));
    app.ai.state_dir = Some(f.state.clone());
    session::restore(&mut app, started.restore);
    assert!(session::keeps(&app));
    reload::request_with(&mut app, Ok(f.exe.clone()));
    let plan = app.reload.clone().expect("a plan");
    // `finish` drops the App before the restart: the lock is free for the new window.
    let mut r = Recorder::default();
    assert!(reload::finish(app, Ok(()), Mode::Tui, &mut r).is_err());
    assert_eq!(r.exec.len(), 1);
    let next = reloaded_app(&f.state, plan.pid);
    assert!(session::keeps(&next), "{:?}", texts(&next));
    assert_eq!(next.workspace.paths(), vec![f.project.clone()]);
}

#[test]
fn reload_sweep_removes_only_files_older_than_a_day() {
    let f = fx();
    let dir = f.state.join(session::RELOAD_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    let dead = dir.join(format!("{}.toml", 4_000_000_010u32));
    let own = dir.join(format!("{}.toml", std::process::id()));
    let old = dir.join(format!("{}.toml", 4_000_000_011u32));
    for p in [&dead, &own, &old] {
        std::fs::write(p, "").unwrap();
    }
    std::fs::write(dir.join("notes.txt"), "").unwrap();
    let now = SystemTime::now();
    let two_days = Duration::from_secs(2 * 24 * 60 * 60);
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(now - two_days)
        .unwrap();
    // A normal start: only the file older than a day goes.
    assert_eq!(reload::sweep(&f.state, now), 1);
    assert!(!old.exists(), "older than a day");
    assert!(
        dead.exists(),
        "a dead pid's fresh file stays for its recovery command"
    );
    assert!(own.exists(), "this process's own");
    assert!(dir.join("notes.txt").exists(), "not a reload file");
    // A day later the rest are stale too.
    let later = now + reload::STALE_AFTER + Duration::from_secs(60);
    assert_eq!(reload::sweep(&f.state, later), 2);
    assert!(dir.join("notes.txt").exists(), "not a reload file");
}

// ---- the restart seam ---------------------------------------------------------------------

#[derive(Default)]
struct Recorder {
    exec: Vec<(OsString, Vec<OsString>)>,
    spawn: Vec<(OsString, Vec<OsString>)>,
    /// For each call: whether the repo's orchestrator lock could be taken then.
    lock_free: Vec<bool>,
    repo: Option<PathBuf>,
}

fn parts(cmd: &Command) -> (OsString, Vec<OsString>) {
    (
        cmd.get_program().to_owned(),
        cmd.get_args().map(|a| a.to_owned()).collect(),
    )
}

impl Recorder {
    fn look(&mut self) {
        if let Some(repo) = &self.repo {
            let got = crate::orch::store::OrchestratorLock::try_acquire(repo).unwrap();
            self.lock_free.push(got.is_some());
        }
    }
}

impl Launcher for Recorder {
    fn exec(&mut self, cmd: Command) -> io::Error {
        self.look();
        self.exec.push(parts(&cmd));
        io::Error::other("recorded")
    }

    fn spawn(&mut self, cmd: Command) -> io::Result<()> {
        self.look();
        self.spawn.push(parts(&cmd));
        Ok(())
    }
}

fn plan(exe: &str) -> Plan {
    Plan {
        exe: PathBuf::from(exe),
        pid: 4242,
        file: PathBuf::from("/s/reload/4242.toml"),
        commands: 0,
        skipped: 0,
    }
}

#[test]
fn reload_restart_goes_through_the_launcher() {
    let plan = plan("/opt/vr-ide");
    let mut r = Recorder::default();
    assert!(reload::restart(&plan, Mode::Tui, &mut r).is_err());
    reload::restart(&plan, Mode::Window, &mut r).unwrap();
    let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
    assert_eq!(
        r.exec,
        [(
            OsString::from("/opt/vr-ide"),
            os(&["--tui", "--reload", "4242"])
        )]
    );
    assert_eq!(
        r.spawn,
        [(OsString::from("/opt/vr-ide"), os(&["--reload", "4242"]))]
    );
    assert_eq!(
        reload::recovery_command(&plan, Mode::Tui),
        "/opt/vr-ide --tui --reload 4242"
    );
}

/// RL-1b: the wait before the start sees a held lock as held (bounded) and a released one as
/// free.
#[test]
fn reload_waits_for_the_orchestrator_lock_to_come_free() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(repo.join(".ai-dev-team")).unwrap();
    let held = crate::orch::store::OrchestratorLock::try_acquire(&repo)
        .unwrap()
        .unwrap();
    let start = Instant::now();
    assert!(!reload::wait_lock_free(&repo, Duration::from_millis(200)));
    assert!(
        start.elapsed() >= Duration::from_millis(200),
        "bounded, not skipped"
    );
    held.release();
    assert!(reload::wait_lock_free(&repo, Duration::from_millis(200)));
}

#[test]
fn reload_finish_drops_the_app_before_the_launcher_and_names_the_way_back() {
    let dir = tempfile::Builder::new()
        .prefix("rl1")
        .tempdir_in("/tmp")
        .unwrap();
    let base = dir.path().canonicalize().unwrap();
    let repo = base.join("repo");
    std::fs::create_dir_all(repo.join(".ai-dev-team/workspace")).unwrap();
    let (mut app, _) = test_app(&repo);
    app.orch = crate::orch::runtime::Runtime::for_test(crate::orch::runtime::Paths {
        run_dir: base.join("run"),
        log_dir: base.join("logs"),
        state_dir: base.join("state"),
    });
    app.orch.step(false, Some(&repo), Instant::now());
    assert!(
        app.orch.get().is_some_and(|o| o.lock().is_some()),
        "this window orchestrates the repo"
    );
    assert_eq!(
        crate::orch::store::OrchestratorLock::try_acquire(&repo)
            .unwrap()
            .map(|_| ()),
        None,
        "held while the App lives"
    );
    app.reload = Some(plan("/opt/vr-ide"));
    let mut r = Recorder {
        repo: Some(repo.clone()),
        ..Recorder::default()
    };
    let e = reload::finish(app, Ok(()), Mode::Window, &mut r);
    assert!(e.is_ok());
    assert_eq!(r.lock_free, [true], "the lock is let go before the start");

    // A start that fails names the reload file and the command that restores it.
    let mut app = test_app(&repo).0;
    app.reload = Some(plan("/opt/vr-ide"));
    let e = reload::finish(app, Ok(()), Mode::Tui, &mut Recorder::default())
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("/s/reload/4242.toml") && e.contains("/opt/vr-ide --tui --reload 4242"),
        "{e}"
    );
    // Without a reload, the result passes through and nothing starts.
    let mut r = Recorder::default();
    assert!(reload::finish(test_app(&repo).0, Ok(()), Mode::Tui, &mut r).is_ok());
    assert!(r.exec.is_empty());
}

#[test]
fn reload_flag_takes_one_pid_and_stands_alone() {
    let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
    let mut a = os(&["--reload", "42"]);
    assert_eq!(reload::take_flag(&mut a), Ok(Some(42)));
    assert!(a.is_empty());
    let mut a = os(&["src"]);
    assert_eq!(reload::take_flag(&mut a), Ok(None));
    assert_eq!(a, os(&["src"]));
    for bad in [
        &["--reload"][..],
        &["--reload", "x"],
        &["--reload", "0"],
        &["--reload", "-1"],
        &["--reload", "42", "src"],
    ] {
        assert!(reload::take_flag(&mut os(bad)).is_err(), "{bad:?}");
    }
}
