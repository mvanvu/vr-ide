//! R24: terminals and `/run` of an SSH workspace run on server PTYs (AC-R9, AC-R15, AC-R19,
//! SEC-R8, SEC-R21). The server is vr-remote's testkit helper running in this process, so its
//! "server" folders and pids are this machine's. Every test name starts with `remote_terminal_`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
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
use crate::place::RemotePlace;
use crate::slash_tests::notices;
use crate::terminal_tests::{frame_text, tab, wait_text};

const WAIT: Duration = Duration::from_secs(10);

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
    app.become_remote(RemotePlace::new(remote.clone(), Arc::new(fs.clone())))
        .expect("a local window turns remote");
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

/// A new terminal from the panel's '+' path, focused.
fn new_terminal(app: &mut App) {
    app.run_command("terminal.new", CmdArgs::None);
    assert_eq!(app.terminal.tabs.len(), 1, "{}", notices(app));
    app.focus = crate::app::Focus::Terminal;
}

/// The last row of the terminal panel drawn at `w` cells in `lang`.
fn banner(panel: &term::TerminalPanel, w: u16, lang: Lang) -> String {
    let area = Rect::new(0, 0, w, 4);
    let mut buf = Buffer::empty(area);
    let theme = crate::theme::Theme::named("dark").unwrap();
    crate::ui::terminal_view::render_grid(&mut buf, area, panel, "ctrl+w", lang, &theme);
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
fn remote_terminal_new_tab_runs_the_hosts_login_shell_in_the_workspace_folder() {
    let (_d, root) = project();
    let (mut app, s) = remote_app(&root);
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
    // The server's login shell, not vr-ide's local `$SHELL` override.
    line(&mut app, "echo R24shell:$0");
    let screen = wait_text(&app, "R24shell:-");
    let shell = s.remote.info().shell.file_name().unwrap().to_string_lossy();
    assert!(
        screen.contains(&format!("R24shell:-{shell}")),
        "a login shell of the host ({shell}):\n{screen}"
    );
}

#[test]
fn remote_terminal_without_a_folder_starts_in_the_servers_home() {
    let (_d, root) = project();
    let (mut app, s) = remote_app(&root);
    app.workspace = crate::workspace::Workspace::empty();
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

#[test]
fn remote_terminal_start_waits_off_the_ui_thread_and_keeps_typing_for_the_shell() {
    let (_d, root) = project();
    let (mut app, s) = remote_app(&root);
    // The helper does not answer while the link is held: the start blocks in its thread.
    s.handle.cut();
    let t0 = Instant::now();
    new_terminal(&mut app);
    assert!(
        t0.elapsed() < Duration::from_secs(1),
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
    let (r, c) = (0..g.rows)
        .find_map(|r| {
            let t = g.row_text(r);
            (t.starts_with("R24RED")).then_some((r, 3))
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
    app.run_command("terminal.new", CmdArgs::None);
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
    app.run_command("terminal.new", CmdArgs::None);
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
fn remote_terminal_restart_of_a_local_tab_sends_no_local_folder_to_the_server() {
    let (_d, root) = project();
    let (_l, local) = project();
    let local_dir = local.join("only-here");
    let (mut app, _s) = remote_app_after(&root, |app| {
        // An exited local shell left from before the window turned remote.
        let mut t = TermTab::fake(Grid::default(), "bash", TermStatus::Exited(0));
        t.cwd = Some(local_dir.clone());
        app.terminal.tabs.push(t);
    });
    focus_terminal(&mut app);
    key(&mut app, KeyCode::Enter);
    let t = tab(&app);
    assert!(t.is_remote(), "{}", notices(&app));
    assert_eq!(
        t.cwd.as_deref(),
        Some(root.as_path()),
        "the server workspace folder, never the local {}",
        local_dir.display()
    );
    line(&mut app, "echo qp:$PWD:$((2*21))");
    wait_text(&app, &format!("qp:{}:42", root.display()));
}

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
    assert!(term::add_tab_in(&mut app, &gone));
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
    app.run_command("terminal.new", CmdArgs::None);
    assert!(app.terminal.tabs.is_empty());
    assert!(notices(&app).contains("not connected"), "{}", notices(&app));
    assert!(term::type_line(&mut app, "echo x", LineTarget::Active).is_err());
    assert!(app.terminal.tabs.is_empty());
}

// ---- AC-R19: no plain ssh from a remote window ----------------------------------------------

/// An `ssh` stand-in that logs each session start and fails its login.
const FAILING_SSH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
if [ "$1" = "-G" ]; then echo "permitlocalcommand no"; exit 0; fi
printf 'S %s\n' "$*" >> "$dir/log"
echo "Permission denied (publickey)."
exit 255
"#;

#[test]
fn remote_terminal_enter_on_an_ended_plain_ssh_tab_shows_the_guard_and_runs_no_ssh() {
    let (_d, root) = project();
    let fx = tempfile::tempdir().unwrap();
    let shim = fx.path().join("ssh");
    crate::ssh_tests::write_executable(&shim, FAILING_SSH);
    let home = fx.path().join("home");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/config"), "").unwrap();
    let log = fx.path().join("log");
    let starts = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let (mut app, _s) = remote_app_after(&root, |app| {
        app.ssh.bin = Some(shim.clone());
        app.ssh.home = Some(home.clone());
        app.ssh.recent_file = Some(fx.path().join("ssh-recent"));
        crate::commands::ssh::connect(app, "web1").expect("a local plain ssh tab");
        let deadline = Instant::now() + WAIT;
        while !app
            .terminal
            .tabs
            .first()
            .is_some_and(|t| t.ssh.is_some() && t.status() == TermStatus::Exited(255))
        {
            assert!(Instant::now() < deadline, "the ssh tab ends");
            term::refresh(app);
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    assert_eq!(starts(), 1);
    focus_terminal(&mut app);
    key(&mut app, KeyCode::Enter);
    let refused = crate::place::not_available(Lang::En, "A plain SSH tab");
    assert!(notices(&app).contains(&refused), "{}", notices(&app));
    assert_eq!(app.terminal.tabs.len(), 1);
    assert!(tab(&app).ssh.is_some() && !tab(&app).is_remote());
    assert_eq!(tab(&app).status(), TermStatus::Exited(255));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(starts(), 1, "no local ssh ran again");
}

// ---- SEC-R8: no local program, no local path ------------------------------------------------

#[test]
fn remote_terminal_spawn_sized_refuses_a_local_program_in_a_remote_window() {
    let (_d, root) = project();
    let (app, _s) = remote_app(&root);
    let output = Arc::new(AtomicBool::new(false));
    let marker = root.join("ran-locally");
    let r = term::spawn_program(
        &app,
        &output,
        Path::new("/bin/sh"),
        vec!["-c".into(), format!("touch {}", marker.display()).into()],
        &root,
        vr_term::SpawnExtras::default(),
    );
    assert!(
        r.is_err(),
        "a local program never starts in an SSH workspace"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert!(!marker.exists());
}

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
fn remote_terminal_output_reaches_neither_the_clipboard_nor_the_window_title() {
    use crate::clipboard::Clipboard;
    let (_d, root) = project();
    let (mut app, mut s) = remote_app(&root);
    new_terminal(&mut app);
    line(
        &mut app,
        "printf '\\033]52;c;aGVsbG8=\\007\\033]0;[SSH: bank]\\033x\\007'; echo osc-$((8*8))",
    );
    wait_text(&app, "osc-64");
    assert_eq!(s.clip.get(), None, "OSC 52 never sets the clipboard");
    app.terminal.tabs[0].refresh();
    let title = tab(&app).title();
    assert!(!title.contains('\u{1b}'), "{title:?}");
    assert!(!app.title().contains("bank"), "{}", app.title());
}
