//! R24: terminals and `/run` of an SSH workspace run on server PTYs (AC-R9, AC-R15, AC-R19,
//! SEC-R8, SEC-R21). The server is vr-remote's testkit helper running in this process, so its
//! "server" folders and pids are this machine's. Every test name starts with `remote_terminal_`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use vr_fs::PlaceFs;
use vr_remote::fs::RemoteFs;
use vr_remote::remote::{LinkState, Remote};
use vr_remote::supervisor::{Attempt, Clock, Connector, Stop, Supervisor};
use vr_remote::testkit::{self, ServerHandle};
use vr_term::{Color as TColor, Grid, TermStatus};

use crate::app::App;
use crate::app_tests::test_app;
use crate::commands::CmdArgs;
use crate::commands::terminal::{self as term, LineTarget, TermTab};
use crate::i18n::Lang;
use crate::places::{Live, PlaceId, SshState, SshWorkspace};
use crate::slash_tests::notices;
use crate::terminal_tests::{frame_text, tab, wait_screen, wait_text};

const WAIT: Duration = Duration::from_secs(30);

/// A remote window over the testkit helper: the connection, its install folder and the
/// window's place file system (for a supervisor).
struct Server {
    install: tempfile::TempDir,
    handle: ServerHandle,
    remote: Remote,
    fs: RemoteFs,
    clip: crate::clipboard::MemoryClipboard,
}

/// A remote window whose workspace folder is `root` on the server.
fn remote_app(root: &Path) -> (App, Server) {
    remote_app_after(root, |_| {})
}

/// [`remote_app`] whose local window is set up by `before` (the tabs it had) before it turns
/// remote.
fn remote_app_after(root: &Path, before: impl FnOnce(&mut App)) -> (App, Server) {
    let (mut app, clip) = test_app(root);
    before(&mut app);
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    // The folders LOCAL had become the SSH place's (the testkit server serves this machine's
    // paths); LOCAL keeps none.
    let roots = std::mem::replace(&mut app.workspace, crate::workspace::Workspace::empty()).paths();
    app.roots_changed();
    for r in &roots {
        fs.open_root(r).expect("the helper opens the folder");
    }
    let kept = app.terminal.tabs.len();
    crate::app_tests::ssh_place(&mut app, "devbox", remote.clone(), fs.clone(), roots);
    // The server tab the place opens with is not one of the cases' tabs; the tabs `before`
    // made stay.
    while app.terminal.tabs.len() > kept {
        term::close_tab(&mut app, kept);
    }
    (
        app,
        Server {
            install,
            handle,
            remote,
            fs,
            clip,
        },
    )
}

fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// Types `line` and Enter into the focused terminal.
fn line(app: &mut App, line: &str) {
    for c in line.chars() {
        key(app, KeyCode::Char(c));
    }
    key(app, KeyCode::Enter);
}

fn wait_until(what: &str, ok: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ok() {
        assert!(Instant::now() < deadline, "waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_status(app: &App, want: TermStatus) {
    wait_until(&format!("status {want:?}"), || tab(app).status() == want);
}

fn proc_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// The processes whose working folder is `dir` (the testkit "server" runs on this machine).
fn procs_in(dir: &Path) -> Vec<u32> {
    let mut pids: Vec<u32> = std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter(|pid| std::fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|c| c == dir))
        .collect();
    pids.sort_unstable();
    pids
}

/// The terminal panel shown with the keys (Enter on an ended tab reaches it).
fn focus_terminal(app: &mut App) {
    app.terminal.visible = true;
    app.focus = crate::app::Focus::Terminal;
}

/// A server shell of the active SSH place in a panel tab, as the place's first tab starts on
/// connect (the server-PTY mechanics; `terminal.new` itself is local, A12), focused.
fn new_terminal(app: &mut App) {
    let place = app.places.last;
    assert!(!place.is_local());
    let dir = term::server_root(app, place).map(crate::workspace::Root::at);
    assert!(term::add_place_tab(app, place, dir), "{}", notices(app));
    assert_eq!(app.terminal.tabs.len(), 1, "{}", notices(app));
    app.focus = crate::app::Focus::Terminal;
}

/// A testkit server's shells already have an empty home of their own, so only a test that also
/// starts a LOCAL terminal needs this: that shell reads the process's `$HOME` profile files, and
/// the host's may start an agent or ask for a passphrase. The variable can only be set for a
/// child process (tests share one environment and never call `set_var`), so the test runs
/// itself again with `HOME` an empty folder. True in the parent, after the child passed: the
/// caller returns. False in the child.
fn in_clean_home(test: &str) -> bool {
    if std::env::var_os("VR_RT_CLEAN_HOME").is_some() {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("remote_terminal_tests::{test}"),
            "--nocapture",
            "--test-threads=1",
        ])
        .env("VR_RT_CLEAN_HOME", "1")
        .env("HOME", home.path())
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
    true
}

/// The last row of the terminal panel drawn at `w` cells in `lang`.
fn banner(panel: &term::TerminalPanel, w: u16, lang: Lang) -> String {
    let area = Rect::new(0, 0, w, 4);
    let mut buf = Buffer::empty(area);
    let theme = crate::theme::Theme::default();
    let links = crate::links::Links::default();
    crate::ui::terminal_view::render_grid(&mut buf, area, panel, &links, "ctrl+w", lang, &theme);
    (0..w).map(|x| buf[(x, 3)].symbol().to_string()).collect()
}

fn lost_panel() -> term::TerminalPanel {
    let mut panel = term::TerminalPanel::new(30, 100);
    let grid = Grid {
        rows: 4,
        cols: 120,
        ..Grid::default()
    };
    panel
        .tabs
        .push(TermTab::fake(grid, "bash", TermStatus::ConnectionLost));
    panel
}

/// Reconnects by serving a fresh testkit helper on the same install folder (same install id).
struct Again {
    dir: PathBuf,
    kept: Vec<(Remote, ServerHandle)>,
}

impl Connector for Again {
    fn master_alive(&mut self) -> bool {
        true
    }
    fn launch(&mut self, _may_install: bool, _stop: &Stop) -> Attempt {
        let (remote, handle) = testkit::remote(&self.dir);
        let result = remote
            .session()
            .map(|s| (s, remote.info().clone()))
            .map_err(|_| vr_remote::error::ConnectError::MasterGone);
        self.kept.push((remote, handle));
        Attempt {
            result,
            installed: false,
        }
    }
}

struct NoWait;

impl Clock for NoWait {
    fn wait(&mut self, _: Duration, _: &Stop) {}
}

// ---- AC-R9: the shell runs on the server -----------------------------------------------------

#[test]
fn remote_terminal_new_tab_runs_the_servers_shell_in_the_workspace_folder() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    new_terminal(&mut app);
    let t = tab(&app);
    assert!(
        t.is_remote(),
        "a terminal of an SSH workspace is a server PTY"
    );
    assert_eq!(
        t.cwd.as_deref(),
        Some(root.as_path()),
        "started in the folder"
    );
    line(&mut app, "echo R24:$PWD:$((6*7))");
    wait_text(&app, &format!("R24:{}:42", root.display()));
    // A test server starts a plain `/bin/sh` (vr_server::pty::TestShell). With SHELL=/bin/sh
    // `$0` cannot tell it from vr-ide's local shell; the `t.is_remote()` check does.
    line(&mut app, "echo R24shell:$0:$((3*3))");
    let screen = wait_text(&app, "R24shell:sh:9");
    assert!(
        !screen.contains("R24shell:-"),
        "not a login shell:\n{screen}"
    );
}

#[test]
fn remote_terminal_without_a_folder_starts_in_the_servers_home() {
    let (_d, root) = project();
    let (mut app, s) = remote_app(&root);
    // The SSH place holds no folder (S10a2: the folders are the place's, not the window's).
    let place = app.places.all()[0].id();
    app.places.ssh_mut(place).unwrap().ws = crate::workspace::Workspace::empty();
    new_terminal(&mut app);
    assert_eq!(
        tab(&app).cwd,
        None,
        "no local folder is named for the server"
    );
    line(&mut app, "echo R24home:$PWD:$((1+1))");
    let home = s.remote.info().home.display().to_string();
    wait_text(&app, &format!("R24home:{home}:2"));
}

/// The value variable `name` had when process `pid` was started.
fn started_with(pid: u32, name: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let prefix = format!("{name}=");
    environ
        .split(|b| *b == 0)
        .find_map(|kv| kv.strip_prefix(prefix.as_bytes()))
        .map(|v| PathBuf::from(std::ffi::OsStr::from_bytes(v)))
}

/// A server shell of a test starts in a home of its test server and with no variable naming a
/// start-up file elsewhere, whatever home the test process has: no test runs the profile files
/// of the account the tests run as. Not run through [`in_clean_home`], on purpose.
#[test]
fn remote_terminal_server_shell_starts_in_a_home_of_its_test_server() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    new_terminal(&mut app);
    line(&mut app, "echo up-$((1+8))");
    wait_text(&app, "up-9");
    let pid = tab(&app)
        .pid()
        .expect("the server reported the shell's pid");
    let home = started_with(pid, "HOME").expect("the shell has a HOME");
    assert_ne!(
        Some(&home),
        std::env::var_os("HOME").map(PathBuf::from).as_ref(),
        "the shell does not start in the test process's home"
    );
    assert!(home.is_dir(), "{}", home.display());
    for name in ["ENV", "BASH_ENV", "ZDOTDIR"] {
        assert_eq!(started_with(pid, name), None, "{name}");
    }
}

#[test]
fn remote_terminal_start_waits_off_the_ui_thread_and_keeps_typing_for_the_shell() {
    let (_d, root) = project();
    let (mut app, s) = remote_app(&root);
    // The helper does not answer while the link is held: the start blocks in its thread.
    s.handle.cut();
    let t0 = Instant::now();
    new_terminal(&mut app);
    assert!(
        t0.elapsed() < crate::git_tests::REMOTE_NO_WAIT,
        "the UI thread never waits for the server: {:?}",
        t0.elapsed()
    );
    assert!(tab(&app).running(), "the tab is there at once, starting");
    line(&mut app, "echo early-$((20+4))");
    s.handle.heal();
    wait_text(&app, "early-24");
}

#[test]
fn remote_terminal_typing_paste_resize_and_colours_reach_the_server_shell() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    new_terminal(&mut app);
    term::paste(&mut app, "echo pasted-$((3+4))");
    key(&mut app, KeyCode::Enter);
    wait_text(&app, "pasted-7");
    tab(&app).resize(101, 33, (0, 0));
    // The resize travels on the link's control channel and typing through the input pipe, so
    // a line typed at once may reach the shell first: ask again until the size is there.
    let deadline = Instant::now() + WAIT;
    loop {
        line(&mut app, "stty size");
        let asked = Instant::now();
        while asked.elapsed() < Duration::from_millis(500) {
            if tab(&app).screen_text().contains("33 101") {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let screen = tab(&app).screen_text();
        if screen.contains("33 101") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the resize never reached the server:\n{screen}"
        );
    }
    line(&mut app, "printf 'R24\\033[31mRED\\033[0m\\n'");
    let screen = wait_text(&app, "R24RED");
    let g = tab(&app).grid_now();
    // A line typed before the shell printed its next prompt is echoed by the terminal at once
    // and the answer follows that prompt (`$ R24RED`), so the column of `RED` comes from the row.
    let (r, c) = (0..g.rows)
        .find_map(|r| {
            let t = g.row_text(r);
            t.find("R24RED").map(|i| (r, t[..i].chars().count() + 3))
        })
        .unwrap_or_else(|| panic!("no R24RED row:\n{screen}"));
    assert_eq!(
        g.cell(r, c).unwrap().fg,
        TColor::Indexed(1),
        "red reaches the grid"
    );
}

#[test]
fn remote_terminal_run_types_the_line_into_a_server_shell() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    term::type_line(&mut app, "echo run-$((2+3))", LineTarget::Active).unwrap();
    assert_eq!(app.terminal.tabs.len(), 1);
    assert!(tab(&app).is_remote());
    wait_text(&app, "run-5");
    // The next `/run` reuses the idle server shell.
    term::type_line(&mut app, "echo run-$((3+3))", LineTarget::Active).unwrap();
    wait_text(&app, "run-6");
    assert_eq!(app.terminal.tabs.len(), 1);
}

#[test]
fn remote_terminal_close_ends_the_program_on_the_server() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    new_terminal(&mut app);
    line(&mut app, "echo up-$((1+8))");
    wait_text(&app, "up-9");
    let pid = tab(&app)
        .pid()
        .expect("the server reported the shell's pid");
    assert!(proc_alive(pid));
    term::close_tab(&mut app, 0);
    assert!(app.terminal.tabs.is_empty());
    wait_until("the shell gone on the server", || !proc_alive(pid));
}

#[test]
fn remote_terminal_close_question_names_no_local_process_for_a_server_pid() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    new_terminal(&mut app);
    line(&mut app, "sleep 30");
    wait_until("sleep holds the terminal", || {
        !tab(&app).shell_in_foreground() && tab(&app).running()
    });
    // The pid is the server's: no local /proc entry is read for it.
    assert_eq!(tab(&app).foreground_name(), None);
    term::close_tab_asking(&mut app, 0);
    let d = app.dialog.as_ref().expect("the close question");
    let crate::ui::dialog::DialogWidget::Confirm(c) = &d.widget else {
        panic!("a confirm dialog");
    };
    assert!(
        c.message.starts_with("A program is running"),
        "{}",
        c.message
    );
}

#[test]
fn remote_terminal_quit_question_counts_remote_terminals() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    new_terminal(&mut app);
    let place = app.places.last;
    assert!(term::add_place_tab(&mut app, place, None));
    assert_eq!(app.terminal.tabs.len(), 2);
    assert!(!term::quit_allowed(&mut app));
    let d = app.dialog.as_ref().expect("the quit question");
    let crate::ui::dialog::DialogWidget::Confirm(c) = &d.widget else {
        panic!("a confirm dialog");
    };
    assert_eq!(
        c.message,
        "2 remote terminals still running; quitting ends them."
    );
}

#[test]
fn remote_terminal_quit_question_counts_only_running_remote_tabs_as_remote() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app_after(&root, |app| {
        // A local terminal left running from before the window turned remote.
        let t = TermTab::fake(Grid::default(), "bash", TermStatus::Running);
        app.terminal.tabs.push(t);
    });
    let place = app.places.last;
    assert!(term::add_place_tab(&mut app, place, None));
    assert_eq!(app.terminal.tabs.len(), 2, "{}", notices(&app));
    assert!(!term::quit_allowed(&mut app));
    let d = app.dialog.as_ref().expect("the quit question");
    let crate::ui::dialog::DialogWidget::Confirm(c) = &d.widget else {
        panic!("a confirm dialog");
    };
    assert_eq!(
        c.message,
        "1 remote terminal still running; quitting ends it. \
         1 terminal still running; quitting ends it."
    );
}

#[test]
fn remote_terminal_a_tab_closed_while_starting_leaves_no_shell_on_the_server() {
    let (_d, root) = project();
    let (mut app, s) = remote_app(&root);
    // The start waits on the held link; the tab closes before the server answers.
    s.handle.cut();
    new_terminal(&mut app);
    assert!(tab(&app).running(), "starting");
    term::close_tab(&mut app, 0);
    assert!(app.terminal.tabs.is_empty());
    s.handle.heal();
    // A second start on the same link is answered after the first one, so once its shell
    // runs the first start has reached the server too.
    new_terminal(&mut app);
    line(&mut app, "echo second-$((6+6))");
    wait_text(&app, "second-12");
    let pid = tab(&app).pid().expect("the second shell's pid");
    wait_until("only the second shell left in the folder", || {
        procs_in(&root) == vec![pid]
    });
}

// ---- AC-R15 (D32): a drop ends the tab, Enter restarts after the reconnect ------------------

#[test]
fn remote_terminal_drop_shows_connection_lost_enter_says_not_connected_and_restarts_after_reconnect()
 {
    let (_d, root) = project();
    let sub = root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let (mut app, s) = remote_app(&root);
    new_terminal(&mut app);
    line(&mut app, "cd sub && echo before-$((5*5))");
    wait_text(&app, "before-25");
    let old = tab(&app).pid().unwrap();

    s.handle.kill();
    wait_status(&app, TermStatus::ConnectionLost);
    let screen = tab(&app).screen_text();
    assert!(
        screen.contains("before-25"),
        "the last screen stays:\n{screen}"
    );
    let t = crate::terminal_tests::draw(&mut app, 100, 30);
    let text = frame_text(&t);
    assert!(
        text.contains("[ended: connection lost] — Enter to restart"),
        "{text}"
    );

    // Enter while the link is down: one notice, nothing started, the tab kept as it is.
    key(&mut app, KeyCode::Enter);
    // Nothing is queued: the notice asks for Enter again rather than promising a start.
    assert!(
        notices(&app).contains(&format!(
            "not connected to {}: press Enter again",
            crate::ui::safe_text::sanitize(&s.remote.info().host)
        )),
        "{}",
        notices(&app)
    );
    assert_eq!(tab(&app).status(), TermStatus::ConnectionLost);

    let sup = Supervisor::start(
        s.fs.clone(),
        Box::new(Again {
            dir: s.install.path().to_path_buf(),
            kept: Vec::new(),
        }),
        Box::new(NoWait),
    );
    wait_until("reconnected", || s.remote.state() == LinkState::Connected);
    key(&mut app, KeyCode::Enter);
    assert!(tab(&app).running(), "{}", notices(&app));
    line(&mut app, "echo again:$PWD:$((7*7))");
    // A new login shell in the tab's start folder (the old shell's `cd` is gone with it).
    wait_text(&app, &format!("again:{}:49", root.display()));
    assert_ne!(tab(&app).pid(), Some(old));
    drop(sup);
}

#[test]
fn remote_terminal_lost_banner_keeps_enter_and_close_at_every_width_in_both_languages() {
    let panel = lost_panel();
    for lang in [Lang::En, Lang::Vi] {
        for w in [120, 60, 36] {
            let row = banner(&panel, w, lang);
            assert!(row.contains("Enter"), "{lang:?} {w}: {row:?}");
            assert!(row.contains("ctrl+w"), "{lang:?} {w}: {row:?}");
        }
    }
    assert!(banner(&panel, 120, Lang::En).contains("[ended: connection lost] — Enter to restart"));
    assert!(banner(&panel, 120, Lang::Vi).contains("mất kết nối"));
}

#[test]
fn remote_terminal_lost_tab_label_is_translated() {
    let (_d, root) = project();
    let (mut app, _s) = test_app(&root);
    app.terminal = lost_panel();
    let bar = crate::ui::terminal_view::tab_bar(&app, 100);
    assert!(
        bar.tabs[0].label.contains("[connection lost]"),
        "{}",
        bar.tabs[0].label
    );
    app.settings.language = Lang::Vi;
    let bar = crate::ui::terminal_view::tab_bar(&app, 100);
    assert!(
        bar.tabs[0].label.contains("[mất kết nối]"),
        "{}",
        bar.tabs[0].label
    );
}

#[test]
fn remote_terminal_a_start_the_server_refuses_shows_why_in_the_tab() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    let gone = root.join("gone");
    // A server tab of the SSH place in a folder its server does not have.
    let place = app.places.all()[0].id();
    let at = vr_core::place::At::new(place, gone.clone());
    assert!(term::add_place_tab(&mut app, place, Some(at)));
    wait_status(&app, TermStatus::Exited(vr_remote::pty::END_UNKNOWN));
    // The tab ends as soon as the reason is written to its pipe; the emulator may draw the
    // text a little later.
    wait_text(&app, "could not start on the server: not found");
}

#[test]
fn remote_terminal_while_disconnected_no_tab_is_started() {
    let (_d, root) = project();
    let (mut app, s) = remote_app(&root);
    s.handle.kill();
    wait_until("the drop seen", || s.remote.state() != LinkState::Connected);
    let place = app.places.last;
    assert!(!term::add_place_tab(&mut app, place, None));
    assert!(app.terminal.tabs.is_empty());
    assert!(notices(&app).contains("not connected"), "{}", notices(&app));
    assert!(term::type_line(&mut app, "echo x", LineTarget::Active).is_err());
    assert!(app.terminal.tabs.is_empty());
}

// ---- SEC-R8: no local program, no local path ------------------------------------------------

#[test]
fn remote_terminal_session_snapshot_keeps_no_server_folder() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    new_terminal(&mut app);
    line(&mut app, "echo snap-$((4+4))");
    wait_text(&app, "snap-8");
    let snap = crate::session::snapshot(&app);
    assert!(
        snap.terminal.folders.is_empty(),
        "{:?}",
        snap.terminal.folders
    );
}

#[test]
fn remote_terminal_paste_over_the_cap_is_refused_and_the_program_lives() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    new_terminal(&mut app);
    line(&mut app, "echo pre-$((9+9))");
    wait_text(&app, "pre-18");
    let big = "x".repeat(term::REMOTE_PASTE_MAX + 1);
    term::paste(&mut app, &big);
    assert!(
        notices(&app).contains("not sent to the server terminal"),
        "{}",
        notices(&app)
    );
    line(&mut app, "echo post-$((10+9))");
    wait_text(&app, "post-19");
    assert!(tab(&app).running());
}

// ---- SEC-R21: server output stays inside the tab --------------------------------------------

#[test]
fn remote_terminal_output_copies_to_the_clipboard_but_never_reads_it_or_sets_the_window_title() {
    use crate::clipboard::Clipboard;
    let (_d, root) = project();
    let (mut app, mut s) = remote_app(&root);
    new_terminal(&mut app);
    line(
        &mut app,
        "printf '\\033]52;c;aGVsbG8=\\007\\033]0;[SSH: bank]\\033x\\007'; echo osc-$((8*8))",
    );
    wait_text(&app, "osc-64");
    let deadline = Instant::now() + WAIT;
    while s.clip.get().as_deref() != Some("hello") {
        assert!(Instant::now() < deadline, "the copy never arrived");
        if app.terminal.take_wake() {
            term::refresh(&mut app);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    app.terminal.tabs[0].refresh();
    let title = tab(&app).title();
    assert!(!title.contains('\u{1b}'), "{title:?}");
    assert!(!app.title().contains("bank"), "{}", app.title());

    // A read sends nothing back: the shell's next input is the line typed after it.
    line(
        &mut app,
        "printf '\\033]52;c;?\\007'; read got; echo \"got-[$got]\"",
    );
    line(&mut app, "typed");
    wait_text(&app, "got-[typed]");
}

// ---- S5: terminals per place (AC-S1, SEC-S6) -------------------------------------------------

/// A local window on `local` with SSH place `bob@devbox` beside it over the testkit helper,
/// whose folders are `folders` (server paths). The window itself stays local.
fn local_app_with_place(local: &Path, folders: &[&Path]) -> (App, Server, PlaceId) {
    let (mut app, clip) = test_app(local);
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    let install = tempfile::tempdir().unwrap();
    let (remote, handle) = testkit::remote(install.path());
    let fs = RemoteFs::new(remote.clone());
    let id = app.places.reserve_id();
    let live = Live {
        remote: remote.clone(),
        fs: PlaceFs::remote(id, Arc::new(fs.clone())).expect("a server file system"),
        link: None,
        life: None,
    };
    let info = remote.info().clone();
    let mut ws = SshWorkspace::new(
        id,
        "bob@devbox",
        info.host,
        info.install_id,
        SshState::Live(Box::new(live)),
    );
    for f in folders {
        ws.ws.add_checked(f.to_path_buf()).unwrap();
    }
    app.places.insert(ws).unwrap();
    let s = Server {
        install,
        handle,
        remote,
        fs,
        clip,
    };
    (app, s, id)
}

/// `terminal.new` with `focus`, the place last active `last`: one more tab, the active one.
fn new_tab_from(app: &mut App, focus: crate::app::Focus, last: PlaceId) {
    let n = app.terminal.tabs.len();
    app.focus = focus;
    app.places.last = last;
    app.run_command("terminal.new", CmdArgs::None);
    assert_eq!(app.terminal.tabs.len(), n + 1, "{}", notices(app));
    focus_terminal(app);
}

/// The active tab's `$PWD`, as its shell prints it.
fn shell_pwd(app: &mut App, tag: &str) -> String {
    line(app, &format!("echo {tag}:$PWD:$((40+2))"));
    // Waits for this command's own output: an earlier one on the same screen also ends in `:42`,
    // and the echoed command line holds neither `{tag}:/` nor `:42`.
    let printed = |s: &str| -> Option<String> {
        let s = crate::terminal_tests::unwrapped(s);
        let start = s.rfind(&format!("{tag}:/"))? + tag.len() + 1;
        let rest = &s[start..];
        Some(rest[..rest.find(":42")?].to_string())
    };
    let screen = wait_screen(app, tag, |s| printed(s).is_some());
    printed(&screen).expect("the printed folder")
}

// ---- A12: the panel holds local terminals only -----------------------------------------------

/// A12: `terminal.new` starts a LOCAL shell in the local root whatever place is active (the
/// editor on an SSH place, the terminal focus on a server tab); Enter on an ended tab still
/// starts it again on its own place.
#[test]
fn remote_terminal_new_terminal_is_local_whatever_place_is_active() {
    if in_clean_home("remote_terminal_new_terminal_is_local_whatever_place_is_active") {
        return;
    }
    use crate::app::Focus;
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_app_with_place(&local, &[&server]);
    assert_eq!(
        crate::place_table::command("terminal.new"),
        crate::place_table::Where::Local
    );
    assert_eq!(
        crate::place_table::command("terminal.toggle"),
        crate::place_table::Where::Local
    );

    new_tab_from(&mut app, Focus::Editor, id);
    let t = tab(&app);
    assert_eq!(t.place(), PlaceId::LOCAL, "{}", notices(&app));
    assert!(!t.is_remote());
    assert_eq!(t.cwd.as_deref(), Some(local.as_path()));
    assert_eq!(shell_pwd(&mut app, "l0"), local.display().to_string());

    // A server tab of the place (as connect opens it), then `terminal.new` from it: LOCAL.
    let dir = term::server_root(&app, id).map(crate::workspace::Root::at);
    assert!(term::add_place_tab(&mut app, id, dir), "{}", notices(&app));
    focus_terminal(&mut app);
    assert_eq!(tab(&app).place(), id);
    new_tab_from(&mut app, Focus::Terminal, id);
    let t = tab(&app);
    assert_eq!(t.place(), PlaceId::LOCAL, "{}", notices(&app));
    assert_eq!(t.cwd.as_deref(), Some(local.as_path()));
    assert!(notices(&app).is_empty(), "never refused: {}", notices(&app));

    // Restart per place: the server tab again on its place in its folder.
    app.terminal.active = 1;
    line(&mut app, "exit");
    wait_status(&app, TermStatus::Exited(0));
    key(&mut app, KeyCode::Enter);
    wait_status(&app, TermStatus::Running);
    assert_eq!(tab(&app).place(), id, "{}", notices(&app));
    assert_eq!(shell_pwd(&mut app, "r1"), server.display().to_string());
    // The local tab again on this machine.
    app.terminal.active = 2;
    line(&mut app, "exit");
    wait_status(&app, TermStatus::Exited(0));
    app.places.last = id;
    key(&mut app, KeyCode::Enter);
    wait_status(&app, TermStatus::Running);
    assert_eq!(tab(&app).place(), PlaceId::LOCAL, "{}", notices(&app));
    assert_eq!(shell_pwd(&mut app, "r2"), local.display().to_string());
    term::shutdown(&mut app);
}

/// SEC-S6: a server PTY gets only a folder of its own place (another place's folder is dropped
/// and it starts in its home); a panel terminal gets only a local folder: never a server
/// folder, also not when a local document lies in a folder named like a server root (the
/// testkit server is this machine).
#[test]
fn remote_terminal_spawn_cwd_per_place() {
    if in_clean_home("remote_terminal_spawn_cwd_per_place") {
        return;
    }
    use crate::app::Focus;
    let (_l, local) = project();
    let (_d, server) = project();
    let first = server.join("first");
    let decoy = server.join("decoy");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&decoy).unwrap();

    // A place without folders: the server shell starts in its home; the panel's is LOCAL.
    let (mut app, _s, bare) = local_app_with_place(&local, &[]);
    assert!(term::add_place_tab(&mut app, bare, None));
    focus_terminal(&mut app);
    assert_eq!(tab(&app).place(), bare);
    assert_eq!(tab(&app).cwd, None, "no folder of the place: nothing sent");
    assert_ne!(shell_pwd(&mut app, "h"), local.display().to_string());
    new_tab_from(&mut app, Focus::Editor, bare);
    assert_eq!(tab(&app).place(), PlaceId::LOCAL);
    assert_eq!(tab(&app).cwd.as_deref(), Some(local.as_path()));
    term::shutdown(&mut app);

    let (mut app, _s, id) = local_app_with_place(&local, &[&first, &decoy]);
    // A LOCAL folder given for the server shell is dropped: it starts in the home there.
    let other = vr_core::place::At::new(PlaceId::LOCAL, local.clone());
    assert!(term::add_place_tab(&mut app, id, Some(other)));
    focus_terminal(&mut app);
    assert_eq!(tab(&app).place(), id);
    assert_eq!(tab(&app).cwd, None);
    // A LOCAL document inside the server's second folder (same path on this machine).
    let doc = decoy.join("x.txt");
    std::fs::write(&doc, "local\n").unwrap();
    app.open_path(&doc).unwrap();
    assert_eq!(app.views[app.active].place, PlaceId::LOCAL);
    // From the server tab and from the local document: a local shell in the LOCAL root.
    for focus in [Focus::Terminal, Focus::Editor] {
        app.terminal.active = 0;
        new_tab_from(&mut app, focus, id);
        assert_eq!(tab(&app).place(), PlaceId::LOCAL);
        assert_eq!(tab(&app).cwd.as_deref(), Some(local.as_path()));
    }
    assert_eq!(shell_pwd(&mut app, "f"), local.display().to_string());
    term::shutdown(&mut app);
}

/// Opens `path` (written first) as a document of `place` (the testkit server is this machine).
fn open_doc_in_place(app: &mut App, path: &Path, place: PlaceId) {
    std::fs::write(path, "x\n").unwrap();
    app.open_path(path).unwrap();
    let a = app.active;
    app.views[a].place = place;
}

/// A12: with a document of the SSH place active, a new panel terminal is a LOCAL shell in the
/// first local folder, never on the server or in the server folder.
#[test]
fn remote_terminal_ssh_doc_active_new_terminal_starts_locally_in_the_first_local_folder() {
    if in_clean_home(
        "remote_terminal_ssh_doc_active_new_terminal_starts_locally_in_the_first_local_folder",
    ) {
        return;
    }
    use crate::app::Focus;
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_app_with_place(&local, &[&server]);
    open_doc_in_place(&mut app, &server.join("a.txt"), id);
    app.focus = Focus::Editor;
    app.places.last = PlaceId::LOCAL;
    assert_eq!(app.active_place(), id);
    app.run_command("terminal.new", CmdArgs::None);
    focus_terminal(&mut app);
    let t = tab(&app);
    assert_eq!(t.place(), PlaceId::LOCAL, "{}", notices(&app));
    assert!(!t.is_remote());
    assert_eq!(t.cwd.as_deref(), Some(local.as_path()));
    assert_eq!(shell_pwd(&mut app, "q1"), local.display().to_string());
    term::shutdown(&mut app);
}

/// With a LOCAL document active, a new terminal starts on this machine even when an SSH
/// place was last active.
#[test]
fn remote_terminal_local_doc_active_starts_locally_even_if_last_was_ssh() {
    use crate::app::Focus;
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_app_with_place(&local, &[&server]);
    open_doc_in_place(&mut app, &local.join("b.txt"), PlaceId::LOCAL);
    app.focus = Focus::Editor;
    app.places.last = id;
    assert_eq!(app.active_place(), PlaceId::LOCAL);
    app.run_command("terminal.new", CmdArgs::None);
    focus_terminal(&mut app);
    let t = tab(&app);
    assert_eq!(t.place(), PlaceId::LOCAL, "{}", notices(&app));
    assert!(!t.is_remote());
    assert_eq!(t.cwd.as_deref(), Some(local.as_path()));
    assert_eq!(shell_pwd(&mut app, "q2"), local.display().to_string());
    term::shutdown(&mut app);
}

/// Decoys: an SSH document whose path lies under the second LOCAL root starts the panel shell
/// in the first local root, not the decoy root; a LOCAL document under the server folder
/// starts it in the local root, never the server folder.
#[test]
fn remote_terminal_decoys_never_cross_places() {
    if in_clean_home("remote_terminal_decoys_never_cross_places") {
        return;
    }
    use crate::app::Focus;
    let (_l, local) = project();
    let (_b, second) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_app_with_place(&local, &[&server]);
    app.add_root(&second).unwrap();
    open_doc_in_place(&mut app, &second.join("decoy.txt"), id);
    app.focus = Focus::Editor;
    app.run_command("terminal.new", CmdArgs::None);
    focus_terminal(&mut app);
    assert_eq!(tab(&app).place(), PlaceId::LOCAL, "{}", notices(&app));
    assert_eq!(tab(&app).cwd.as_deref(), Some(local.as_path()));
    open_doc_in_place(&mut app, &server.join("decoy2.txt"), PlaceId::LOCAL);
    app.focus = Focus::Editor;
    app.run_command("terminal.new", CmdArgs::None);
    focus_terminal(&mut app);
    assert_eq!(tab(&app).place(), PlaceId::LOCAL, "{}", notices(&app));
    assert_eq!(tab(&app).cwd.as_deref(), Some(local.as_path()));
    term::shutdown(&mut app);
}

// ---- SSH tabs (A1, S6-a..d): server shells in the editor strip --------------------------------

const WEB: crate::ssh_conn::model::ConnId = crate::ssh_conn::model::ConnId([9; 16]);

fn saved_web() -> crate::ssh_conn::model::SavedConnection {
    crate::ssh_conn::model::SavedConnection {
        id: WEB,
        name: "web-prod".into(),
        host: "devbox".into(),
        port: 22,
        user: Some("bob".into()),
        auth: crate::ssh_conn::model::AuthKind::Default,
        start_folder: None,
        has_password: false,
        has_passphrase: false,
    }
}

/// [`local_app_with_place`] whose place is saved connection "web-prod", connected.
fn ssh_app(local: &Path, folders: &[&Path]) -> (App, Server, PlaceId) {
    let (mut app, s, id) = local_app_with_place(local, folders);
    app.ssh.registry.set_entries(vec![saved_web()]);
    set_web_state(
        &mut app,
        crate::ssh_conn::model::ConnState::Connected { place: id },
    );
    app.places.ssh_mut(id).unwrap().conn = Some(WEB);
    (app, s, id)
}

fn set_web_state(app: &mut App, state: crate::ssh_conn::model::ConnState) {
    app.ssh.registry.get_mut(&WEB).unwrap().state = state;
}

/// The SSH tab shown in the editor area.
fn ssh_tab(app: &App) -> &TermTab {
    let k = term::shown_editor(app).expect("an SSH tab is shown");
    &app.terminal.editor[k]
}

/// Waits until the shown SSH tab's screen holds `needle`; returns the screen.
fn wait_ssh(app: &App, needle: &str) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let s = ssh_tab(app).screen_text();
        if crate::terminal_tests::unwrapped(&s).contains(needle) {
            return s;
        }
        assert!(
            Instant::now() < deadline,
            "waiting for {needle}; screen:\n{s}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_ssh_status(app: &App, want: TermStatus) {
    wait_until(&format!("SSH tab {want:?}"), || {
        ssh_tab(app).status() == want
    });
}

fn ctrl(app: &mut App, c: char) {
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// A1 / AC-8: an SSH tab is the host's shell on the connection's place in its folder, titled by
/// the saved name, full screen with the keys; no panel shell starts. The 17th tab of one
/// connection is refused with one notice.
#[test]
fn remote_terminal_ssh_tab_opens_on_its_connection_and_the_17th_is_refused() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = ssh_app(&local, &[&server]);
    let tid = term::open_ssh_tab(&mut app, WEB).expect("an SSH tab");
    let t = ssh_tab(&app);
    assert_eq!(t.id(), tid);
    assert_eq!(t.conn(), Some(WEB));
    assert_eq!(t.place(), id);
    assert!(t.is_remote());
    assert_eq!(t.cwd.as_deref(), Some(server.as_path()));
    assert!(term::editor_has_keys(&app));
    assert!(term::full_screen(&app));
    assert!(app.terminal.tabs.is_empty(), "no panel shell");
    let reg = crate::ssh_conn::registry::list(&app);
    assert_eq!(reg[0].tabs, vec![tid]);
    line(
        &mut app,
        "printf '\\033]0;evil-title\\007'; echo T-$PWD-$((3*3))",
    );
    wait_ssh(&app, &format!("T-{}-9", server.display()));
    // A frame snapshots the shown tab with a title the server set (the OSC 0 above, or the
    // shell's own prompt title).
    let t = crate::terminal_tests::draw(&mut app, 80, 24);
    let server_title = ssh_tab(&app).grid.title.clone().expect("a server title");
    assert_eq!(
        ssh_tab(&app).title(),
        "web-prod",
        "the remote title is never shown"
    );
    let row = crate::terminal_tests::row_text(&t, 23);
    assert!(row.starts_with(" SSH  web-prod  bob@devbox "), "{row:?}");
    assert!(
        !row.contains("evil") && !row.contains(&server_title),
        "{row:?}"
    );

    // 15 more (fakes) make 16; the 17th is refused and nothing opens.
    for _ in 1..term::MAX_SSH_TABS {
        let fake = TermTab::fake(Grid::default(), "x", TermStatus::Running);
        term::open_editor_tab(&mut app, fake, WEB, id, "web-prod");
    }
    assert_eq!(app.terminal.editor.len(), term::MAX_SSH_TABS);
    app.notices.clear();
    assert_eq!(term::open_ssh_tab(&mut app, WEB), None);
    assert_eq!(app.terminal.editor.len(), term::MAX_SSH_TABS);
    assert_eq!(
        notices(&app),
        "web-prod has 16 terminals open; close one first"
    );
    term::shutdown(&mut app);
}

/// A workspace switch closes every SSH tab without `last_tab_closed`: the user closed nothing,
/// the connection stays up silently.
#[test]
fn remote_terminal_a_workspace_switch_closes_ssh_tabs_without_a_notice() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, _id) = ssh_app(&local, &[&server]);
    term::open_ssh_tab(&mut app, WEB).unwrap();
    app.notices.clear();
    app.close_sessions();
    assert!(app.terminal.editor.is_empty());
    assert_eq!(notices(&app), "");
    term::shutdown(&mut app);
}

/// S10: a saved connection that is not connected opens no tab, local or remote: one notice.
#[test]
fn remote_terminal_ssh_tab_of_a_connection_not_up_is_refused() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, _id) = ssh_app(&local, &[&server]);
    set_web_state(&mut app, crate::ssh_conn::model::ConnState::Idle);
    assert_eq!(term::open_ssh_tab(&mut app, WEB), None);
    assert!(app.terminal.editor.is_empty() && app.terminal.tabs.is_empty());
    assert_eq!(
        notices(&app),
        "web-prod is not connected; open it from the explorer first"
    );
}

/// S6-d: in an SSH tab, typed keys and a paste reach its server shell only; ctrl+n opens
/// another tab of the same connection (never a local shell); Enter on the ended tab starts it
/// again on the connection, or says it is not connected; ctrl+w on the last tab closes it and
/// says how to disconnect.
#[test]
fn remote_terminal_ssh_tab_keys_paste_ctrl_n_enter_and_ctrl_w_stay_on_the_connection() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = ssh_app(&local, &[&server]);
    let first = term::open_ssh_tab(&mut app, WEB).unwrap();
    line(&mut app, "echo K-$((1+1))");
    wait_ssh(&app, "K-2");
    app.handle_paste("echo P-$((2+3))");
    key(&mut app, KeyCode::Enter);
    wait_ssh(&app, "P-5");
    assert!(app.terminal.tabs.is_empty(), "no local panel shell");

    ctrl(&mut app, 'n');
    assert_eq!(app.terminal.editor.len(), 2, "{}", notices(&app));
    let second = ssh_tab(&app);
    assert_ne!(second.id(), first);
    assert_eq!(second.conn(), Some(WEB));
    assert_eq!(second.place(), id);
    assert!(app.terminal.tabs.is_empty(), "ctrl+n opened no local shell");
    let second = second.id();

    // Enter after the program ended: the same tab again on the connection.
    line(&mut app, "exit");
    wait_ssh_status(&app, TermStatus::Exited(0));
    key(&mut app, KeyCode::Enter);
    wait_ssh_status(&app, TermStatus::Running);
    assert_eq!(ssh_tab(&app).id(), second);
    assert_eq!(ssh_tab(&app).place(), id);
    line(&mut app, "echo R-$((4*4))");
    wait_ssh(&app, "R-16");
    // Not connected: one notice, nothing starts.
    line(&mut app, "exit");
    wait_ssh_status(&app, TermStatus::Exited(0));
    set_web_state(&mut app, crate::ssh_conn::model::ConnState::Idle);
    app.notices.clear();
    key(&mut app, KeyCode::Enter);
    assert_eq!(ssh_tab(&app).status(), TermStatus::Exited(0));
    assert_eq!(
        notices(&app),
        "web-prod is not connected; open it from the explorer first"
    );
    assert!(app.terminal.tabs.is_empty());

    // ctrl+w closes the ended tab; on the last one the connection stays up and says so.
    set_web_state(
        &mut app,
        crate::ssh_conn::model::ConnState::Connected { place: id },
    );
    ctrl(&mut app, 'w');
    assert_eq!(app.terminal.editor.len(), 1);
    assert_eq!(crate::ssh_conn::registry::list(&app)[0].tabs, vec![first]);
    line(&mut app, "exit");
    wait_ssh_status(&app, TermStatus::Exited(0));
    app.notices.clear();
    ctrl(&mut app, 'w');
    assert!(app.terminal.editor.is_empty());
    assert!(crate::ssh_conn::registry::list(&app)[0].tabs.is_empty());
    assert_eq!(
        notices(&app),
        "web-prod stays connected; Disconnect is in its explorer menu"
    );
    term::shutdown(&mut app);
}

/// A program that asked for the mouse in an SSH tab drawn in the editor area (not full screen)
/// gets the press and the release at its own grid cell; the document under it gets nothing.
#[test]
fn remote_terminal_ssh_tab_in_the_editor_area_forwards_the_programs_mouse() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, _id) = ssh_app(&local, &[&server]);
    open_doc_in_place(&mut app, &local.join("doc.txt"), PlaceId::LOCAL);
    term::open_ssh_tab(&mut app, WEB).unwrap();
    app.handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
    assert!(!term::full_screen(&app) && term::editor_has_keys(&app));
    crate::terminal_tests::draw(&mut app, 80, 24);
    line(&mut app, "printf '\\033[?1000h\\033[?1006h'; cat -v");
    wait_until("mouse reporting", || {
        ssh_tab(&app).grid_now().modes.mouse_reporting
    });
    let area = app.layout.editor;
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse(MouseEvent {
            kind,
            column: area.x + 2,
            row: area.y + 1,
            modifiers: KeyModifiers::NONE,
        });
    }
    key(&mut app, KeyCode::Enter);
    let s = wait_ssh(&app, "[<0;3;2m");
    assert!(s.contains("[<0;3;2M"), "{s}");
    assert!(term::editor_has_keys(&app));
    assert_eq!(app.docs[0].buffer.selection().primary().head, 0);
    term::shutdown(&mut app);
}

/// A panel terminal opened while an SSH tab is shown (`terminal.new`, ctrl+` on a hidden panel)
/// is LOCAL in the first local folder, not the root of the local document under the SSH tab;
/// palette (f1) commands then act on the SSH tab's place (SEC-S2-25).
#[test]
fn remote_terminal_beside_an_ssh_tab_the_panel_is_local_and_f1_acts_on_the_tab() {
    if in_clean_home("remote_terminal_beside_an_ssh_tab_the_panel_is_local_and_f1_acts_on_the_tab")
    {
        return;
    }
    let (_l, local) = project();
    let (_b, second) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = ssh_app(&local, &[&server]);
    app.add_root(&second).unwrap();
    open_doc_in_place(&mut app, &second.join("under.txt"), PlaceId::LOCAL);
    term::open_ssh_tab(&mut app, WEB).unwrap();
    app.handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
    assert!(term::editor_has_keys(&app));
    assert_eq!(
        app.active_place(),
        id,
        "the SSH tab's place, not the document's"
    );
    app.handle_key(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
    assert!(app.palette.is_some());
    assert_eq!(
        app.active_place(),
        id,
        "the palette acts on the SSH tab's place"
    );
    assert!(!app.place_allows(crate::place_table::LOCAL_FOLDER));
    app.palette = None;
    app.notices.clear();

    app.run_command("terminal.toggle", CmdArgs::None);
    assert_eq!(app.terminal.tabs.len(), 1, "{}", notices(&app));
    let t = tab(&app);
    assert_eq!(t.place(), PlaceId::LOCAL);
    assert_eq!(t.cwd.as_deref(), Some(local.as_path()));
    app.focus = crate::app::Focus::Editor;
    term::new_terminal(&mut app);
    assert_eq!(app.terminal.tabs.len(), 2, "{}", notices(&app));
    assert_eq!(tab(&app).place(), PlaceId::LOCAL);
    assert_eq!(tab(&app).cwd.as_deref(), Some(local.as_path()));
    focus_terminal(&mut app);
    assert_eq!(shell_pwd(&mut app, "a12"), local.display().to_string());
    term::shutdown(&mut app);
}

/// A server program running in an SSH tab is never recorded for a reload.
#[test]
fn remote_terminal_reload_never_records_a_server_tab_command() {
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, _id) = ssh_app(&local, &[&server]);
    term::open_ssh_tab(&mut app, WEB).unwrap();
    line(&mut app, "sleep 100");
    std::thread::sleep(Duration::from_millis(500));
    assert!(matches!(
        crate::reload::foreground_command(ssh_tab(&app)),
        crate::reload::Foreground::Idle
    ));
    term::shutdown(&mut app);
}

/// The agent command in an SSH workspace runs in the server shell in the place's folder; a second
/// press focuses that tab.
#[test]
fn remote_terminal_agent_runs_on_the_server_and_a_second_press_focuses_it() {
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    app.settings.agent.command = "echo AG:$PWD:$((6*7))".to_string();
    app.run_command("terminal.agent", CmdArgs::None);
    let t = tab(&app);
    assert!(t.is_remote(), "the agent runs on the server");
    assert_eq!(t.cwd.as_deref(), Some(root.as_path()));
    assert_eq!(t.title(), "echo");
    wait_text(&app, &format!("AG:{}:42", root.display()));
    let place = app.places.last;
    let dir = term::server_root(&app, place).map(crate::workspace::Root::at);
    assert!(term::add_place_tab(&mut app, place, dir));
    assert_eq!(app.terminal.tabs.len(), 2);
    app.run_command("terminal.agent", CmdArgs::None);
    assert_eq!(app.terminal.tabs.len(), 2, "no second agent tab");
    assert_eq!(app.terminal.active, 0);
}
