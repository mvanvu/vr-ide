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
    // The place's own SSH tab is not one of the cases' tabs; the tabs `before` made stay.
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

/// A new terminal from the panel's '+' path, focused.
fn new_terminal(app: &mut App) {
    app.run_command("terminal.new", CmdArgs::None);
    assert_eq!(app.terminal.tabs.len(), 1, "{}", notices(app));
    app.focus = crate::app::Focus::Terminal;
}

/// The server's login shell reads `$HOME`'s profile files, and the host's may start an agent or
/// ask for a passphrase. The variable can only be set for a child process (tests share one
/// environment and never call `set_var`), so the test runs itself again with `HOME` an empty
/// folder. True in the parent, after the child passed: the caller returns. False in the child.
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
    let theme = crate::theme::Theme::named("dark").unwrap();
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
fn remote_terminal_new_tab_runs_the_hosts_login_shell_in_the_workspace_folder() {
    if in_clean_home("remote_terminal_new_tab_runs_the_hosts_login_shell_in_the_workspace_folder") {
        return;
    }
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
    if in_clean_home("remote_terminal_without_a_folder_starts_in_the_servers_home") {
        return;
    }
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
    if in_clean_home("remote_terminal_start_waits_off_the_ui_thread_and_keeps_typing_for_the_shell")
    {
        return;
    }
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
    if in_clean_home("remote_terminal_typing_paste_resize_and_colours_reach_the_server_shell") {
        return;
    }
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
    if in_clean_home("remote_terminal_run_types_the_line_into_a_server_shell") {
        return;
    }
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
    if in_clean_home("remote_terminal_close_ends_the_program_on_the_server") {
        return;
    }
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
    if in_clean_home("remote_terminal_close_question_names_no_local_process_for_a_server_pid") {
        return;
    }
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
    if in_clean_home("remote_terminal_quit_question_counts_remote_terminals") {
        return;
    }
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
    if in_clean_home("remote_terminal_a_tab_closed_while_starting_leaves_no_shell_on_the_server") {
        return;
    }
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
    if in_clean_home(
        "remote_terminal_drop_shows_connection_lost_enter_says_not_connected_and_restarts_after_reconnect",
    ) {
        return;
    }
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
    if in_clean_home("remote_terminal_a_start_the_server_refuses_shows_why_in_the_tab") {
        return;
    }
    let (_d, root) = project();
    let (mut app, _s) = remote_app(&root);
    let gone = root.join("gone");
    // A server tab of the SSH place in a folder its server does not have.
    let place = app.places.all()[0].id();
    let at = vr_core::place::At::new(place, gone.clone());
    assert!(term::add_ssh_main_tab(
        &mut app,
        place,
        Some(at),
        "devbox".into()
    ));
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

// ---- SEC-R8: no local program, no local path ------------------------------------------------

#[test]
fn remote_terminal_session_snapshot_keeps_no_server_folder() {
    if in_clean_home("remote_terminal_session_snapshot_keeps_no_server_folder") {
        return;
    }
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
    if in_clean_home("remote_terminal_paste_over_the_cap_is_refused_and_the_program_lives") {
        return;
    }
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
    if in_clean_home("remote_terminal_output_reaches_neither_the_clipboard_nor_the_window_title") {
        return;
    }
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
        server: Some(fs.clone()),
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
        let start = s.rfind(&format!("{tag}:/"))? + tag.len() + 1;
        let rest = &s[start..];
        Some(rest[..rest.find(":42")?].to_string())
    };
    let screen = wait_screen(app, tag, |s| printed(s).is_some());
    printed(&screen).expect("the printed folder")
}

/// AC-S1: with an SSH place active, a new terminal is a server PTY of that place in its first
/// folder; the terminal focus keeps new tabs on the active tab's place; a LOCAL one still
/// starts on this machine; Enter on an ended tab starts it again on its own place.
#[test]
fn remote_terminal_new_terminal_in_ssh_place_starts_on_server() {
    if in_clean_home("remote_terminal_new_terminal_in_ssh_place_starts_on_server") {
        return;
    }
    use crate::app::Focus;
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_app_with_place(&local, &[&server]);

    new_tab_from(&mut app, Focus::Editor, id);
    let t = tab(&app);
    assert_eq!(t.place(), id, "{}", notices(&app));
    assert!(t.is_remote());
    assert_eq!(t.cwd.as_deref(), Some(server.as_path()));
    assert_eq!(shell_pwd(&mut app, "s1"), server.display().to_string());

    // The terminal focus: the active tab's place, whatever was last active elsewhere.
    new_tab_from(&mut app, Focus::Terminal, PlaceId::LOCAL);
    assert_eq!(tab(&app).place(), id);
    assert_eq!(tab(&app).cwd.as_deref(), Some(server.as_path()));

    new_tab_from(&mut app, Focus::Editor, PlaceId::LOCAL);
    let t = tab(&app);
    assert_eq!(t.place(), PlaceId::LOCAL);
    assert!(!t.is_remote());
    assert_eq!(t.cwd.as_deref(), Some(local.as_path()));
    assert_eq!(shell_pwd(&mut app, "l1"), local.display().to_string());

    // Restart per place: the server tab again on its place in its folder.
    app.terminal.active = 1;
    line(&mut app, "exit");
    wait_status(&app, TermStatus::Exited(0));
    app.places.last = PlaceId::LOCAL;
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

/// SEC-S6: a server PTY gets only a folder of its own place, a local one only a local folder.
/// Without a server folder the server shell starts in its home, never in the local root; a
/// local document lying in a folder named like a server root (the testkit server is this
/// machine) never picks that server folder; a local terminal never starts in a server folder.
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

    // A place without folders: the server's home, never the LOCAL root.
    let (mut app, _s, bare) = local_app_with_place(&local, &[]);
    new_tab_from(&mut app, Focus::Editor, bare);
    assert_eq!(tab(&app).place(), bare);
    assert_eq!(tab(&app).cwd, None, "no folder of the place: nothing sent");
    assert_ne!(shell_pwd(&mut app, "h"), local.display().to_string());
    term::shutdown(&mut app);

    let (mut app, _s, id) = local_app_with_place(&local, &[&first, &decoy]);
    new_tab_from(&mut app, Focus::Editor, id);
    assert_eq!(tab(&app).cwd.as_deref(), Some(first.as_path()));
    // A LOCAL document inside the server's second folder (same path on this machine).
    let doc = decoy.join("x.txt");
    std::fs::write(&doc, "local\n").unwrap();
    app.open_path(&doc).unwrap();
    assert_eq!(app.views[app.active].place, PlaceId::LOCAL);
    // From the SSH tab: the place's own first folder, not the local document's folder.
    new_tab_from(&mut app, Focus::Terminal, PlaceId::LOCAL);
    assert_eq!(tab(&app).place(), id);
    assert_eq!(tab(&app).cwd.as_deref(), Some(first.as_path()));
    assert_eq!(shell_pwd(&mut app, "f"), first.display().to_string());
    // From the local document: a local shell in the LOCAL root, never a server folder.
    new_tab_from(&mut app, Focus::Editor, id);
    assert_eq!(tab(&app).place(), PlaceId::LOCAL);
    assert_eq!(tab(&app).cwd.as_deref(), Some(local.as_path()));
    term::shutdown(&mut app);
}

/// Opens `path` (written first) as a document of `place` (the testkit server is this machine).
fn open_doc_in_place(app: &mut App, path: &Path, place: PlaceId) {
    std::fs::write(path, "x\n").unwrap();
    app.open_path(path).unwrap();
    let a = app.active;
    app.views[a].place = place;
}

/// With a document of the SSH place active, a new terminal starts on that server in the
/// place's folder, whatever place was last active.
#[test]
fn remote_terminal_ssh_doc_active_starts_on_server_in_place_folder() {
    if in_clean_home("remote_terminal_ssh_doc_active_starts_on_server_in_place_folder") {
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
    assert_eq!(t.place(), id, "{}", notices(&app));
    assert!(t.is_remote());
    assert_eq!(t.cwd.as_deref(), Some(server.as_path()));
    assert_eq!(shell_pwd(&mut app, "q1"), server.display().to_string());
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

/// Decoys: an SSH document whose path lies under the LOCAL root still starts the server shell
/// in the place's own folder; a LOCAL document under the server folder starts a local shell
/// in the local root.
#[test]
fn remote_terminal_decoys_never_cross_places() {
    if in_clean_home("remote_terminal_decoys_never_cross_places") {
        return;
    }
    use crate::app::Focus;
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_app_with_place(&local, &[&server]);
    open_doc_in_place(&mut app, &local.join("decoy.txt"), id);
    app.focus = Focus::Editor;
    app.run_command("terminal.new", CmdArgs::None);
    focus_terminal(&mut app);
    assert_eq!(tab(&app).place(), id, "{}", notices(&app));
    assert_eq!(tab(&app).cwd.as_deref(), Some(server.as_path()));
    assert_ne!(tab(&app).cwd.as_deref(), Some(local.as_path()));
    open_doc_in_place(&mut app, &server.join("decoy2.txt"), PlaceId::LOCAL);
    app.focus = Focus::Editor;
    app.run_command("terminal.new", CmdArgs::None);
    focus_terminal(&mut app);
    assert_eq!(tab(&app).place(), PlaceId::LOCAL, "{}", notices(&app));
    assert_eq!(tab(&app).cwd.as_deref(), Some(local.as_path()));
    term::shutdown(&mut app);
}

/// A server tab of an SSH place running a program is never recorded for a reload.
#[test]
fn remote_terminal_reload_never_records_a_server_tab_command() {
    if in_clean_home("remote_terminal_reload_never_records_a_server_tab_command") {
        return;
    }
    use crate::app::Focus;
    let (_l, local) = project();
    let (_d, server) = project();
    let (mut app, _s, id) = local_app_with_place(&local, &[&server]);
    open_doc_in_place(&mut app, &server.join("a.txt"), id);
    app.focus = Focus::Editor;
    app.run_command("terminal.new", CmdArgs::None);
    focus_terminal(&mut app);
    assert_eq!(tab(&app).place(), id);
    line(&mut app, "sleep 100");
    std::thread::sleep(Duration::from_millis(500));
    assert!(matches!(
        crate::reload::foreground_command(tab(&app)),
        crate::reload::Foreground::Idle
    ));
    term::shutdown(&mut app);
}
