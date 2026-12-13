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
use crate::session::{self, ReloadSection, Session, TerminalCommand};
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
    app.state_dir = Some(state.clone());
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
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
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

/// A window that did not keep the session still restores its roots after its reload; an
/// unknown table in the reload file is ignored.
#[test]
fn reload_of_a_plain_window_restores_its_roots_and_ignores_an_unknown_table() {
    let f = fx();
    let s = Session {
        roots: vec![f.project.clone()],
        reload: Some(ReloadSection::default()),
        ..Session::default()
    };
    let pid = 4_000_000_001;
    let file = f.state.join(session::reload_file_name(pid));
    session::write_reload(&file, &s).unwrap();
    let mut body = std::fs::read_to_string(&file).unwrap();
    body.push_str("[extra]\nshown = true\n[[extra.items]]\ntool = \"prog\"\n");
    std::fs::write(&file, body).unwrap();
    let app = reloaded_app(&f.state, pid);
    assert!(
        !session::keeps(&app),
        "a plain window never keeps the session"
    );
    assert!(!app.workspace.is_empty(), "the roots are restored");
}

#[test]
fn reload_of_an_old_remote_section_restores_no_place() {
    let f = fx();
    let s = Session {
        reload: Some(ReloadSection::default()),
        ..Session::default()
    };
    let pid = 4_000_000_002;
    let file = f.state.join(session::reload_file_name(pid));
    session::write_reload(&file, &s).unwrap();
    // `[remote]` is never written any more: an older vr-ide's section, added by hand.
    let mut body = std::fs::read_to_string(&file).unwrap();
    body.push_str("[remote]\nhost = \"bob@h\"\nfolders = [\"/home/bob/proj\"]\n");
    std::fs::write(&file, body).unwrap();
    let app = reloaded_app(&f.state, pid);
    assert!(
        app.places.all().is_empty(),
        "the old section restores no place"
    );
    assert!(app.workspace.is_empty());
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
    app.state_dir = Some(f.state.clone());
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
}

fn parts(cmd: &Command) -> (OsString, Vec<OsString>) {
    (
        cmd.get_program().to_owned(),
        cmd.get_args().map(|a| a.to_owned()).collect(),
    )
}

impl Launcher for Recorder {
    fn exec(&mut self, cmd: Command) -> io::Error {
        self.exec.push(parts(&cmd));
        io::Error::other("recorded")
    }

    fn spawn(&mut self, cmd: Command) -> io::Result<()> {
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

#[test]
fn reload_finish_drops_the_app_before_the_launcher_and_names_the_way_back() {
    let dir = tempfile::Builder::new()
        .prefix("rl1")
        .tempdir_in("/tmp")
        .unwrap();
    let base = dir.path().canonicalize().unwrap();
    let repo = base.join("repo");
    std::fs::create_dir_all(repo.join(".tool/workspace")).unwrap();
    let (mut app, _) = test_app(&repo);
    app.reload = Some(plan("/opt/vr-ide"));
    let mut r = Recorder::default();
    let e = reload::finish(app, Ok(()), Mode::Window, &mut r);
    assert!(e.is_ok());
    assert_eq!(r.spawn.len(), 1, "the new vr-ide starts");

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

/// An editor-strip terminal (an SSH tab, D1) is never handed over: the command it runs is not
/// recorded and the reloaded window gets no tab for it.
#[test]
fn reload_never_hands_over_an_editor_strip_terminal() {
    let mut f = fx();
    first_terminal(&mut f.app);
    start_job(&mut f.app, "sleep 30", "sleep", 1);
    f.app.run_command("terminal.new", CmdArgs::None);
    wait_idle(&f.app);
    // The tab running sleep becomes an editor-strip terminal; the idle shell stays in the panel.
    let tab = f.app.terminal.tabs.remove(0);
    f.app.terminal.active = 0;
    let conn = crate::ssh_conn::model::ConnId([1; 16]);
    let server = f.app.places.test_add("web-prod");
    crate::commands::terminal::open_editor_tab(&mut f.app, tab, conn, server, "web-prod");
    assert_eq!(session::kept_terminals(&f.app), [0]);

    reload::request_with(&mut f.app, Ok(f.exe.clone()));
    assert!(f.app.quit, "{:?}", texts(&f.app));
    let plan = f.app.reload.clone().expect("a plan");
    assert_eq!(
        (plan.commands, plan.skipped),
        (0, 0),
        "sleep is not handed over"
    );
    crate::commands::terminal::shutdown(&mut f.app);

    let started = session::start_reload(&f.state, plan.pid);
    let mut app = bare_app(started.workspace);
    session::restore(&mut app, started.restore);
    assert_eq!(app.terminal.tabs.len(), 1, "the panel's shell only");
    assert!(app.terminal.editor.is_empty());
    crate::commands::terminal::shutdown(&mut app);
}

// ---- saved SSH connections: the quit and reload guards, the end before the exec (S2-18b) ----

mod ssh_guards {
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use vr_remote::error::{ConnectError, Step};
    use vr_remote::remote::{FailReason, Remote};
    use vr_remote::ssh::argv::SshEndpoint;
    use vr_remote::ssh::control::ControlMaster;
    use vr_remote::ssh::install::ConnectOptions;
    use vr_remote::ssh::master::{MasterError, MasterExit, MasterSpec, SshNamesError};
    use vr_remote::supervisor::{Attempt as Launch, Connector, RestartFn, Stop};

    use super::*;
    use crate::commands::dialog::DialogAction;
    use crate::remote::connect::{Link, PlanRequest};
    use crate::ssh_conn::askpass::GHost;
    use crate::ssh_conn::attempt::{Backend, MasterHandle, Question, Questions, lock_id};
    use crate::ssh_conn::connector::Connectors;
    use crate::ssh_conn::model::{
        AuthKind, Busy, ConnId, ConnState, Fail, SavedConnection, Started, StoreKind, TermId,
    };
    use crate::ssh_conn::registry;
    use crate::ssh_conn::secret_store::MemoryStore;
    use crate::ssh_conn::store::{AuthChoice, Draft, Store};
    use crate::ui::dialog::{ConfirmDialog, DialogWidget};

    fn entry(n: u8) -> SavedConnection {
        SavedConnection {
            id: ConnId([n; 16]),
            name: format!("box{n}"),
            host: "box.example".into(),
            port: 22,
            user: Some("dev".into()),
            auth: AuthKind::Default,
            start_folder: Some(PathBuf::from("/srv/app")),
            has_password: false,
            has_passphrase: false,
        }
    }

    /// Saved connections whose rows read `rows` (state, terminals), as the registry's pass
    /// leaves them.
    fn with_rows(app: &mut App, rows: Vec<(ConnState, usize)>) {
        let entries = (1..=rows.len()).map(|n| entry(n as u8)).collect();
        app.ssh.registry.set_entries(entries);
        let mut next = 0;
        for (n, (state, tabs)) in rows.into_iter().enumerate() {
            let v = app
                .ssh
                .registry
                .get_mut(&ConnId([n as u8 + 1; 16]))
                .unwrap();
            v.state = state;
            v.tabs = (0..tabs)
                .map(|_| {
                    next += 1;
                    TermId(next)
                })
                .collect();
        }
    }

    fn connected(app: &mut App) -> ConnState {
        ConnState::Connected {
            place: app.places.test_add("web-prod"),
        }
    }

    fn confirm(app: &App) -> &ConfirmDialog {
        match &app.dialog.as_ref().expect("a dialog").widget {
            DialogWidget::Confirm(c) => c,
            DialogWidget::Prompt(_) => panic!("a prompt is open"),
        }
    }

    fn action(app: &App) -> Option<&DialogAction> {
        app.dialog.as_ref().map(|d| &d.action)
    }

    fn key_at(app: &mut App, code: KeyCode, at: Instant) {
        app.handle_key_at(KeyEvent::new(code, KeyModifiers::NONE), at);
    }

    /// Asserts the open question starts on its last button ([Cancel]) behind the 500 ms input
    /// guard of its first.
    fn assert_guarded_on_cancel(app: &App) {
        let d = confirm(app);
        assert_eq!(d.selected, d.buttons.len() - 1, "{:?}", d.buttons);
        let g = d.guard.expect("an input guard");
        assert_eq!((g.accept, g.span), (0, Duration::from_millis(500)));
        assert_eq!(g.start(), d.buttons.len() - 1);
    }

    /// SEC-S2-22/23, UI spec S10: the reload and quit questions name the open connections and
    /// their terminals by count, in plain words, start on Cancel and are guarded. A connect in
    /// progress or a failed row is not an open connection.
    #[test]
    fn reload_and_quit_guards_name_the_open_connections_and_their_terminals() {
        let (mut app, _) = test_app(Path::new("/p"));
        let up = connected(&mut app);
        with_rows(&mut app, vec![(up, 2)]);
        app.run_command("ide.reload", CmdArgs::None);
        assert!(matches!(action(&app), Some(DialogAction::Reload)));
        let d = confirm(&app);
        assert_eq!(d.title, "Reload vr-ide");
        assert_eq!(
            d.message,
            "1 SSH connection is open (2 terminals); reloading disconnects it and does not \
             reopen its terminals."
        );
        assert_eq!(d.buttons, ["Reload", "Cancel"]);
        assert_guarded_on_cancel(&app);
        assert!(
            app.reload.is_none() && !app.quit,
            "nothing ends before the answer"
        );

        let (mut app, _) = test_app(Path::new("/p"));
        let (a, b) = (connected(&mut app), connected(&mut app));
        let failed = ConnState::Failed {
            fail: Fail::Offline,
            details: None,
        };
        with_rows(
            &mut app,
            vec![
                (a, 1),
                (ConnState::Busy(Busy::Reconnecting { n: 2 }), 2),
                (ConnState::Busy(Busy::Connecting), 4),
                (failed, 5),
                (b, 0),
            ],
        );
        app.run_command("app.quit", CmdArgs::None);
        assert!(matches!(
            action(&app),
            Some(DialogAction::QuitConnections { discard: false })
        ));
        let d = confirm(&app);
        assert_eq!(d.title, "Quit");
        assert_eq!(
            d.message,
            "3 SSH connections are open (3 terminals); quitting disconnects them."
        );
        assert_eq!(d.buttons, ["Quit anyway", "Cancel"]);
        assert_guarded_on_cancel(&app);
        assert!(!app.quit);

        for (tabs, words) in [(1, "(1 terminal)"), (0, "(no terminals)")] {
            let (mut app, _) = test_app(Path::new("/p"));
            let up = connected(&mut app);
            with_rows(&mut app, vec![(up, tabs)]);
            app.run_command("app.quit", CmdArgs::None);
            assert_eq!(
                confirm(&app).message,
                format!("1 SSH connection is open {words}; quitting disconnects it.")
            );
        }
    }

    /// A project replace that writes files refuses the reload before the connections question
    /// opens.
    #[test]
    fn reload_with_a_running_replace_shows_the_refusal_and_no_question() {
        let (mut app, _) = test_app(Path::new("/p"));
        let up = connected(&mut app);
        with_rows(&mut app, vec![(up, 1)]);
        crate::commands::search::tests::stuck_job(
            &mut app,
            crate::commands::search::JobKind::Apply,
        );
        app.run_command("ide.reload", CmdArgs::None);
        assert!(app.dialog.is_none(), "no question");
        assert!(
            texts(&app)
                .iter()
                .any(|t| t.contains("while a project replace writes")),
            "{:?}",
            texts(&app)
        );
    }

    /// No open connection: neither question appears (rows that connect, failed or idle do not
    /// count); the reload and the quit go on as before.
    #[test]
    fn reload_and_quit_ask_nothing_more_without_an_open_connection() {
        let rows = || {
            vec![
                (ConnState::Idle, 0),
                (ConnState::Busy(Busy::Connecting), 1),
                (
                    ConnState::Failed {
                        fail: Fail::Offline,
                        details: None,
                    },
                    1,
                ),
            ]
        };
        let (mut app, _) = test_app(Path::new("/p"));
        with_rows(&mut app, rows());
        app.state_dir = None;
        app.run_command("ide.reload", CmdArgs::None);
        assert!(app.dialog.is_none());
        assert!(
            texts(&app).iter().any(|t| t.contains("no state folder")),
            "the reload ran: {:?}",
            texts(&app)
        );

        let (mut app, _) = test_app(Path::new("/p"));
        with_rows(&mut app, rows());
        app.run_command("app.quit", CmdArgs::None);
        assert!(app.dialog.is_none());
        assert!(app.quit, "nothing to ask: the quit goes on");
    }

    /// The reload question's input guard (UI spec, ConfirmDialog input guard): Enter in the
    /// first 500 ms and Enter on [Cancel] never reload; Left then an early Enter does nothing;
    /// Enter on [Reload] after the guard runs the reload.
    #[test]
    fn reload_guard_enter_inside_the_guard_or_on_cancel_never_reloads() {
        let (mut app, _) = test_app(Path::new("/p"));
        app.state_dir = None;
        let up = connected(&mut app);
        with_rows(&mut app, vec![(up, 0)]);
        let reloaded = |app: &App| texts(app).iter().any(|t| t.contains("no state folder"));

        let t0 = Instant::now();
        app.run_command("ide.reload", CmdArgs::None);
        let ms = |n| t0 + Duration::from_millis(n);
        key_at(&mut app, KeyCode::Enter, ms(100));
        assert!(app.dialog.is_some(), "a key inside the guard is dropped");
        key_at(&mut app, KeyCode::Enter, ms(700));
        assert!(app.dialog.is_none(), "Enter on Cancel cancels");
        assert!(!reloaded(&app));

        let t0 = Instant::now();
        app.run_command("ide.reload", CmdArgs::None);
        let ms = |n| t0 + Duration::from_millis(n);
        key_at(&mut app, KeyCode::Left, ms(700));
        assert_eq!(confirm(&app).selected, 0);
        key_at(&mut app, KeyCode::Enter, ms(800));
        assert!(app.dialog.is_some(), "the focus move restarted the guard");
        assert!(!reloaded(&app));
        key_at(&mut app, KeyCode::Enter, ms(1300));
        assert!(app.dialog.is_none());
        assert!(reloaded(&app), "Reload runs the reload: {:?}", texts(&app));
    }

    /// The quit question covers the running terminals too (one question, D199): Quit anyway
    /// quits without a second question; Esc keeps the window.
    #[test]
    fn quit_guard_names_running_local_terminals_once_and_quit_anyway_quits() {
        let mut f = fx();
        first_terminal(&mut f.app);
        let up = connected(&mut f.app);
        with_rows(&mut f.app, vec![(up, 2)]);
        let t0 = Instant::now();
        f.app.run_command("app.quit", CmdArgs::None);
        assert_eq!(
            confirm(&f.app).message,
            "1 SSH connection is open (2 terminals); quitting disconnects it. 1 terminal still \
             running; quitting ends it."
        );
        let ms = |n| t0 + Duration::from_millis(n);
        key_at(&mut f.app, KeyCode::Esc, ms(700));
        assert!(f.app.dialog.is_none() && !f.app.quit);

        let t0 = Instant::now();
        f.app.run_command("app.quit", CmdArgs::None);
        let ms = |n| t0 + Duration::from_millis(n);
        key_at(&mut f.app, KeyCode::Left, ms(700));
        key_at(&mut f.app, KeyCode::Enter, ms(1300));
        assert!(f.app.dialog.is_none(), "no second question");
        assert!(f.app.quit);
        crate::commands::terminal::shutdown(&mut f.app);
    }

    /// With unsaved files the connections join the one unsaved question, which then starts on
    /// Cancel behind the guard; `/q!` asks the connections question and then discards.
    #[test]
    fn quit_with_unsaved_files_asks_one_question_and_q_bang_still_asks_about_connections() {
        let mut f = fx();
        let file = f.project.join("a.txt");
        std::fs::write(&file, "a").unwrap();
        f.app.open_path(&file).unwrap();
        f.app.docs[0].buffer.insert_text("b");
        let up = connected(&mut f.app);
        with_rows(&mut f.app, vec![(up, 1)]);
        f.app.run_command("app.quit", CmdArgs::None);
        assert!(matches!(action(&f.app), Some(DialogAction::Quit)));
        let d = confirm(&f.app);
        assert!(
            d.message.starts_with(
                "1 SSH connection is open (1 terminal); quitting disconnects it. 1 unsaved file"
            ),
            "{}",
            d.message
        );
        assert_guarded_on_cancel(&f.app);
        f.app.dialog = None;

        crate::commands::app::quit_discarding(&mut f.app);
        assert!(matches!(
            action(&f.app),
            Some(DialogAction::QuitConnections { discard: true })
        ));
        assert_guarded_on_cancel(&f.app);
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        key_at(&mut f.app, KeyCode::Left, ms(700));
        key_at(&mut f.app, KeyCode::Enter, ms(1300));
        assert!(
            f.app.dialog.is_none(),
            "no unsaved-files question after /q!"
        );
        assert!(f.app.quit);
        assert!(
            !f.app.exit_messages.is_empty(),
            "the buffer is kept in recovery"
        );
    }

    // ---- the end before the exec, on fake connections ----

    /// What the fakes of one window share.
    struct Rig {
        state: PathBuf,
        next_pid: AtomicI32,
        /// Pids of the masters started, and of the masters whose end ran.
        started: Mutex<Vec<i32>>,
        ended: Mutex<Vec<i32>>,
        helpers: Mutex<Vec<Remote>>,
        handles: Mutex<Vec<vr_remote::testkit::ServerHandle>>,
        install: tempfile::TempDir,
        /// The supervisor's own end takes this long (a reconnect that does not stop).
        stuck: Mutex<Option<Duration>>,
    }

    struct FakeQuestions;

    impl Questions for FakeQuestions {
        fn master_env(&self, _exe: &Path) -> Vec<(OsString, OsString)> {
            Vec::new()
        }

        fn register(&mut self, _: i32, _: u64, _: &SavedConnection, _: &GHost) {}

        fn poll(&mut self) -> Vec<Question> {
            Vec::new()
        }
    }

    /// A master whose end is recorded, then removes the socket folder as a real end does.
    struct FakeMaster {
        rig: Arc<Rig>,
        pid: i32,
    }

    impl MasterHandle for FakeMaster {
        fn pid(&self) -> i32 {
            self.pid
        }

        fn names(&self) -> Result<GHost, SshNamesError> {
            Ok(GHost {
                user: "dev".into(),
                hostname: "box.example".into(),
                host_key_alias: None,
                port: 22,
            })
        }

        fn keeps_host_keys(&self) -> bool {
            true
        }

        fn wait_up(&self, _: &Link, _: Duration, _: &AtomicBool) -> Result<(), MasterExit> {
            Ok(())
        }

        fn exited(&self) -> bool {
            false
        }

        fn stderr_tail(&self) -> Vec<u8> {
            Vec::new()
        }

        fn end(self: Box<Self>, link: &Link) {
            self.rig.ended.lock().unwrap().push(self.pid);
            if let Some(dir) = link.cm.socket().and_then(Path::parent) {
                crate::ssh_conn::attempt::remove_cm_dir(dir);
            }
        }
    }

    struct FakeBackend(Arc<Rig>);

    impl Backend for FakeBackend {
        fn askpass_exe(&self) -> io::Result<PathBuf> {
            Ok(PathBuf::from("/usr/bin/vr-ide"))
        }

        fn plan(&self, req: &PlanRequest) -> Result<Link, ConnectError> {
            let cm = ControlMaster::plan_owned(&req.state_dir, None)?;
            Ok(Link {
                ep: SshEndpoint {
                    ssh: PathBuf::from("/usr/bin/ssh"),
                    target: req.words.clone(),
                    path_env: req.path_env.clone(),
                    env_remove: Vec::new(),
                    cwd: req.state_dir.clone(),
                },
                cm,
            })
        }

        fn questions(&self, _: &Path) -> io::Result<Box<dyn Questions>> {
            Ok(Box::new(FakeQuestions))
        }

        fn spawn_master(
            &self,
            _: &Link,
            _: &MasterSpec,
            _: &AtomicBool,
        ) -> Result<Box<dyn MasterHandle>, MasterError> {
            let pid = self.0.next_pid.fetch_add(1, Ordering::SeqCst);
            self.0.started.lock().unwrap().push(pid);
            Ok(Box::new(FakeMaster {
                rig: self.0.clone(),
                pid,
            }))
        }

        fn start_helper(
            &self,
            _: &Link,
            _: ConnectOptions,
            _: Sender<Step>,
            _: Arc<AtomicBool>,
        ) -> Result<Remote, ConnectError> {
            self.0
                .helpers
                .lock()
                .unwrap()
                .pop()
                .ok_or(ConnectError::MasterGone)
        }

        fn open_root(&self, _: &Remote, folder: &Path) -> Result<PathBuf, String> {
            Ok(folder.to_path_buf())
        }
    }

    /// The reconnect side of a live connection: its master stays up; its end takes
    /// [`Rig::stuck`] when set.
    struct FakeConn(Arc<Rig>);

    impl Connector for FakeConn {
        fn master_alive(&mut self) -> bool {
            true
        }

        fn launch(&mut self, _: bool, _: &Stop) -> Launch {
            Launch {
                result: Err(ConnectError::HashMismatch),
                installed: false,
            }
        }
    }

    impl Drop for FakeConn {
        fn drop(&mut self) {
            let stuck = *self.0.stuck.lock().unwrap();
            if let Some(takes) = stuck {
                std::thread::sleep(takes);
            }
        }
    }

    struct FakeConnectors(Arc<Rig>);

    impl Connectors for FakeConnectors {
        fn connector(&self, _: &Link, _: ConnectOptions, _: Box<RestartFn>) -> Box<dyn Connector> {
            Box::new(FakeConn(self.0.clone()))
        }

        fn start_master(
            &self,
            _: &Link,
            _: &MasterSpec,
            _: &Stop,
            _: &mut dyn FnMut(&dyn MasterHandle),
        ) -> Result<Box<dyn MasterHandle>, FailReason> {
            Err(FailReason::Connect(ConnectError::MasterGone))
        }
    }

    struct Window {
        app: App,
        rig: Arc<Rig>,
        /// The saved connections, in the order they connected.
        ids: Vec<ConnId>,
        _remote: Arc<crate::remote_connect_tests::Fake>,
        _state: tempfile::TempDir,
    }

    /// Saves `box{k}` for `k` in `1..=n` in the store file under `state`; their ids.
    fn save_entries(state: &Path, n: u8) -> Vec<ConnId> {
        let store = Store::new(state);
        (1..=n)
            .map(|k| {
                let d = Draft {
                    name: format!("box{k}"),
                    host: "box.example".into(),
                    port: "22".into(),
                    user: "dev".into(),
                    auth: AuthChoice::Default,
                    start_folder: "/srv/app".into(),
                    ..Draft::default()
                };
                let saved = store.save(None, &d, Path::new("/home/user")).unwrap();
                saved.conn.id
            })
            .collect()
    }

    /// A window with saved connections `box1..=boxn` in its store file, read as the window's
    /// start does, each connected on fakes (no ssh runs).
    fn window_up(n: u8) -> Window {
        let mut app = crate::app_tests::empty_app();
        let state = tempfile::Builder::new().prefix("rl-").tempdir().unwrap();
        app.state_dir = Some(state.path().to_path_buf());
        let rig = Arc::new(Rig {
            state: state.path().to_path_buf(),
            next_pid: AtomicI32::new(100),
            started: Mutex::default(),
            ended: Mutex::default(),
            helpers: Mutex::default(),
            handles: Mutex::default(),
            install: tempfile::tempdir().unwrap(),
            stuck: Mutex::new(None),
        });
        let remote = crate::remote_connect_tests::Fake::new(true);
        app.remote_ui.backend = remote.clone();
        let reg = &mut app.ssh.registry;
        reg.set_backend(Arc::new(FakeBackend(rig.clone())));
        reg.set_connectors(Arc::new(FakeConnectors(rig.clone())));
        reg.set_secret_store(Arc::new(MemoryStore::new(StoreKind::SecretService)));
        let ids = save_entries(state.path(), n);
        crate::session::load_saved_connections(&mut app);
        for (k, &id) in (1..).zip(&ids) {
            let (r, h) = vr_remote::testkit::remote(rig.install.path());
            rig.helpers.lock().unwrap().push(r);
            rig.handles.lock().unwrap().push(h);
            registry::connect(&mut app, id, Started::User);
            let end = Instant::now() + WAIT;
            while !matches!(
                registry::list(&app).iter().find(|v| v.entry.id == id),
                Some(v) if matches!(v.state, ConnState::Connected { .. })
            ) {
                assert!(Instant::now() < end, "box{k} did not connect");
                crate::ssh_conn::tick(&mut app, Instant::now());
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        Window {
            app,
            rig,
            ids,
            _remote: remote,
            _state: state,
        }
    }

    /// At the exec (or the window's start): the masters started, the masters ended and whether
    /// every connection lock is free, and the per-connection control folders left under `cm`.
    type Seen = (Vec<i32>, Vec<i32>, bool, Vec<String>);

    struct AtExec {
        rig: Arc<Rig>,
        ids: Vec<ConnId>,
        seen: Option<Seen>,
    }

    impl AtExec {
        fn look(&mut self) {
            let mut started = self.rig.started.lock().unwrap().clone();
            let mut ended = self.rig.ended.lock().unwrap().clone();
            started.sort_unstable();
            ended.sort_unstable();
            let free = (self.ids.iter()).all(|id| lock_id(&self.rig.state, id).unwrap().is_some());
            let left = std::fs::read_dir(self.rig.state.join("cm"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            self.seen = Some((started, ended, free, left));
        }
    }

    impl Launcher for AtExec {
        fn exec(&mut self, _: Command) -> io::Error {
            self.look();
            io::Error::other("recorded")
        }

        fn spawn(&mut self, _: Command) -> io::Result<()> {
            self.look();
            Ok(())
        }
    }

    /// SEC-S2-22: the exec runs only after every master of every connection ended and every
    /// connection lock is free (no orphan master, no lock left for the new vr-ide).
    #[test]
    fn reload_execs_only_after_every_master_ended_and_the_lock_is_free() {
        let mut w = window_up(2);
        assert!(
            lock_id(&w.rig.state, &w.ids[0]).unwrap().is_none(),
            "held while up"
        );
        w.app.reload = Some(plan("/opt/vr-ide"));
        let mut at = AtExec {
            rig: w.rig.clone(),
            ids: w.ids.clone(),
            seen: None,
        };
        assert!(reload::finish(w.app, Ok(()), Mode::Tui, &mut at).is_err());
        let (started, ended, free, left) = at.seen.expect("the exec ran");
        assert_eq!(started, [100, 101]);
        assert_eq!(ended, started, "every master ended before the exec");
        assert!(free, "every connection lock is free before the exec");
        assert!(
            left.is_empty(),
            "no control folder left at the exec: {left:?}"
        );
    }

    /// A connection whose end does not stop (its reconnect side hangs) holds the reload no
    /// longer than a quit: the exec still comes within the window's close bound, after the
    /// masters ended and the lock went.
    #[test]
    fn reload_with_a_stuck_supervisor_still_execs_within_the_bound() {
        let mut w = window_up(1);
        *w.rig.stuck.lock().unwrap() = Some(Duration::from_secs(15));
        w.app.reload = Some(plan("/opt/vr-ide"));
        let mut at = AtExec {
            rig: w.rig.clone(),
            ids: w.ids.clone(),
            seen: None,
        };
        let started = Instant::now();
        assert!(reload::finish(w.app, Ok(()), Mode::Window, &mut at).is_ok());
        let took = started.elapsed();
        assert!(took < Duration::from_secs(10), "bounded: {took:?}");
        let (started, ended, free, left) = at.seen.expect("the window started");
        assert_eq!(ended, started);
        assert!(free);
        assert!(
            left.is_empty(),
            "no control folder left at the start: {left:?}"
        );
    }
}
