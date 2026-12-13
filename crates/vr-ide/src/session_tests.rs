//! Session store (D1–D3, SEC-6): the `--session` start, the debounced and quit saves, the
//! restore and the checks on the file.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vr_config::{Keymap, Settings, TerminalPosition};

use crate::app::{App, Focus, NoticeLevel};
use crate::clipboard::MemoryClipboard;
use crate::places::PlaceId;
use crate::session::{self, BAD_FILE, SESSION_FILE, Session, TabState};
use crate::workspace::Workspace;

struct Tree {
    _dir: tempfile::TempDir,
    base: PathBuf,
    state: PathBuf,
    home: PathBuf,
    api: PathBuf,
    web: PathBuf,
}

/// `home/`, `api/` (src/main.rs, src/lib.rs, docs/), `web/` (index.html) and an empty
/// state folder name under one temp dir.
fn tree() -> Tree {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let home = base.join("home");
    let api = base.join("api");
    let web = base.join("web");
    for dir in [&home, &api.join("src"), &api.join("docs"), &web] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(api.join("src/main.rs"), "fn main() {\n    run();\n}\n").unwrap();
    std::fs::write(api.join("src/lib.rs"), "pub fn run() {}\n").unwrap();
    std::fs::write(web.join("index.html"), "<p>hi</p>\n").unwrap();
    Tree {
        state: base.join("state"),
        _dir: d,
        base,
        home,
        api,
        web,
    }
}

fn app_on(ws: Workspace) -> App {
    let mut app = App::with_workspace(
        ws,
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    app
}

/// A `--session` window as `main` starts it: lock and load, the app on the session's
/// workspace, then the restore.
fn launch_plain(state: &Path) -> App {
    let started = session::start(state);
    let mut app = app_on(started.workspace);
    session::restore(&mut app, started.restore);
    app
}

/// [`launch_plain`] where a start without a saved folder gets `home` as its folder, as if the
/// user added it at once (the window most tests here need).
fn launch(state: &Path, home: &Path) -> App {
    let mut started = session::start(state);
    if started.workspace.is_empty() {
        started.workspace = Workspace::single(home.to_path_buf());
    }
    let mut app = app_on(started.workspace);
    session::restore(&mut app, started.restore);
    app
}

fn texts(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

fn close(mut app: App) {
    crate::commands::terminal::shutdown(&mut app);
}

fn write_session(state: &Path, body: &str) {
    session::create_private_dir_for_tests(state);
    let p = state.join(SESSION_FILE);
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
/// AC-1, D1: no saved session, no folder: the welcome screen and a title without a name.
fn session_without_a_saved_one_starts_without_a_folder() {
    let t = tree();
    let app = launch_plain(&t.state);
    assert!(app.workspace.is_empty(), "{:?}", app.workspace.paths());
    assert!(app.explorer.roots.is_empty());
    assert_eq!(app.title(), "vr-ide");
    assert!(app.docs.is_empty());
    assert!(app.terminal.tabs.is_empty());
    assert!(app.notices.is_empty(), "{:?}", texts(&app));
    // Nothing is written before a change or the quit.
    assert!(!t.state.join(SESSION_FILE).exists());
    close(app);
}

/// AC-4: a window that started without a folder saves none, and the next start is the empty
/// welcome again; a terminal opened there is kept in the home folder it ran in. Once a folder
/// is added the session names it, and the next start opens exactly that.
#[test]
fn a_window_without_a_folder_saves_none_and_restores_empty() {
    let t = tree();
    let mut app = launch_plain(&t.state);
    assert!(app.workspace.is_empty());
    assert_eq!(session::snapshot(&app).roots, Vec::<PathBuf>::new());
    session::save_on_quit(&mut app);
    close(app);
    let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    assert!(body.contains("roots = []"), "{body}");

    let mut app = launch_plain(&t.state);
    assert!(app.workspace.is_empty(), "{:?}", app.workspace.paths());
    assert!(app.notices.is_empty(), "{:?}", texts(&app));
    app.add_root(&t.api).unwrap();
    session::save_on_quit(&mut app);
    close(app);

    let app = launch_plain(&t.state);
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&t.api));
    close(app);
}

#[test]
fn session_restores_roots_tabs_explorer_and_terminal_layout() {
    let t = tree();
    let mut app = launch(&t.state, &t.home);
    app.add_root(&t.api).unwrap();
    app.add_root(&t.web).unwrap();
    let main_rs = t.api.join("src/main.rs");
    app.open_path(&main_rs).unwrap();
    {
        let doc = &mut app.docs[0];
        let at = doc.buffer.text().line_to_char(1) + 4;
        doc.buffer.set_selection(vr_core::Selection::point(at));
        app.views[0].top = 1;
        app.views[0].left = 2;
    }
    app.open_path(&t.web.join("index.html")).unwrap();
    app.set_active(0);
    app.sync_mode();
    app.enter_edit_mode();
    crate::commands::explorer::ensure_loaded(&mut app);
    app.explorer.expand(&t.api.join("src")).unwrap();
    app.terminal.position = TerminalPosition::Right;
    app.terminal.width_percent = 40;
    app.terminal.height_percent = 25;
    assert!(crate::commands::terminal::add_tab_in(
        &mut app,
        &t.api.join("docs")
    ));
    app.terminal.visible = true;
    session::save_on_quit(&mut app);
    close(app);

    // Edited outside vr-ide since: the tab reads the file as it is now.
    std::fs::write(&main_rs, "fresh();\nsecond line here\nthird\n").unwrap();
    let app = launch(&t.state, &t.home);
    assert_eq!(
        app.workspace.paths(),
        [t.home.clone(), t.api.clone(), t.web.clone()]
    );
    let paths: Vec<PathBuf> = app.docs.iter().map(|d| d.path.clone().unwrap()).collect();
    assert_eq!(paths, [main_rs.clone(), t.web.join("index.html")]);
    assert_eq!(app.active, 0);
    assert!(
        app.docs[0]
            .buffer
            .text()
            .to_string()
            .starts_with("fresh();")
    );
    let text = app.docs[0].buffer.text();
    let head = app.docs[0].buffer.selection().primary().head;
    assert_eq!(head, text.line_to_char(1) + 4);
    assert_eq!((app.views[0].top, app.views[0].left), (1, 2));
    assert!(app.edit_mode(), "the active tab was in edit mode");
    assert!(app.explorer.expanded.contains(&t.api.join("src")));
    assert_eq!(app.terminal.position, TerminalPosition::Right);
    assert_eq!(app.terminal.width_percent, 40);
    assert_eq!(app.terminal.height_percent, 25);
    assert!(app.terminal.visible);
    assert_eq!(app.terminal.tabs.len(), 1);
    // A fresh shell in the terminal's folder.
    let pid = app.terminal.tabs[0].pid().unwrap();
    assert_eq!(
        std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap(),
        t.api.join("docs")
    );
    assert!(app.notices.is_empty(), "{:?}", texts(&app));
    close(app);
}

#[test]
fn session_file_is_private_and_replaces_a_symlink_without_following_it() {
    let t = tree();
    let state = t.state.join("deep/er");
    // A temp file left by a window killed during a save goes when the lock is taken.
    session::create_private_dir_for_tests(&state);
    let stale = state.join(".session.toml.999999-0.tmp");
    std::fs::write(&stale, "half").unwrap();
    let mut app = launch(&state, &t.home);
    assert!(!stale.exists());
    app.open_path(&t.home.join("../api/src/lib.rs")).ok();
    session::save_on_quit(&mut app);
    let file = state.join(SESSION_FILE);
    assert_eq!(mode(&state), 0o700);
    assert_eq!(mode(&file), 0o600);
    let leftovers: Vec<_> = std::fs::read_dir(&state)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    let target = t.base.join("target.txt");
    std::fs::write(&target, "keep").unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&target, &file).unwrap();
    session::save_on_quit(&mut app);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    assert!(std::fs::symlink_metadata(&file).unwrap().is_file());
    assert_eq!(mode(&file), 0o600);
    close(app);
}

#[test]
fn a_change_is_saved_within_two_seconds() {
    let t = tree();
    let mut app = launch(&t.state, &t.home);
    let file = t.state.join(SESSION_FILE);
    // First the window as it opened is saved, so the change below starts from a done save.
    let t0 = Instant::now();
    let mut at = t0;
    while !file.exists() && at < t0 + Duration::from_secs(5) {
        app.tick(at);
        session::flush(&mut app);
        at += Duration::from_millis(100);
    }
    let before = std::fs::read_to_string(&file).unwrap();
    assert!(!before.contains("index.html"), "{before}");
    // A change right after that save.
    let changed = at;
    app.open_path(&t.web.join("index.html")).unwrap();
    let mut saved_at = None;
    for step in 0..=20 {
        let now = changed + Duration::from_millis(100 * step);
        app.tick(now);
        session::flush(&mut app);
        if std::fs::read_to_string(&file).unwrap() != before {
            saved_at = Some(now - changed);
            break;
        }
    }
    let took = saved_at.expect("the change was never saved");
    assert!(took < Duration::from_secs(2), "{took:?}");
    let body = std::fs::read_to_string(&file).unwrap();
    assert!(body.contains("index.html"), "{body}");
    close(app);
}

#[test]
fn a_corrupt_file_gives_one_notice_starts_without_a_folder_and_is_kept_as_bad() {
    let t = tree();
    let body = format!("roots = [\"{}\"]\n\n\n[[tabs]\n", t.api.display());
    write_session(&t.state, &body);
    let app = launch_plain(&t.state);
    assert!(app.workspace.is_empty(), "{:?}", app.workspace.paths());
    assert_eq!(
        texts(&app),
        ["Session file unreadable (line 4); started without a folder, kept it as session.toml.bad"]
    );
    assert_eq!(app.notices[0].level, NoticeLevel::Error);
    let bad = t.state.join(BAD_FILE);
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), body);
    assert_eq!(mode(&bad), 0o600);
    assert!(!t.state.join(SESSION_FILE).exists());
    close(app);

    // A number no field can hold is a parse error, never a panic.
    write_session(&t.state, "[[tabs]]\npath = \"/x\"\nline = 1e30\n");
    let app = launch_plain(&t.state);
    assert!(app.workspace.is_empty());
    assert_eq!(app.notices.len(), 1, "{:?}", texts(&app));
    assert!(texts(&app)[0].starts_with("Session file unreadable (line 3)"));
    close(app);
}

/// Puts one kind of unsafe session file in place.
type MakeFile<'a> = Box<dyn Fn() + 'a>;

#[test]
fn unsafe_session_files_are_ignored_with_one_notice() {
    let t = tree();
    let good = format!("roots = [\"{}\"]\n", t.api.display());
    let file = t.state.join(SESSION_FILE);
    let cases: Vec<(&str, MakeFile)> = vec![
        (
            "larger than 1 MiB",
            Box::new(|| {
                let mut big = good.clone();
                big.push_str(&format!("# {}\n", "x".repeat(2 << 20)));
                write_session(&t.state, &big);
            }),
        ),
        (
            "writable by others",
            Box::new(|| {
                write_session(&t.state, &good);
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o664)).unwrap();
            }),
        ),
        (
            "not a regular file",
            Box::new(|| {
                let real = t.base.join("real.toml");
                std::fs::write(&real, &good).unwrap();
                std::os::unix::fs::symlink(&real, &file).unwrap();
            }),
        ),
        (
            "not a regular file",
            Box::new(|| {
                let st = std::process::Command::new("mkfifo")
                    .arg(&file)
                    .status()
                    .unwrap();
                assert!(st.success());
            }),
        ),
    ];
    for (reason, make) in cases {
        let _ = std::fs::remove_file(&file);
        make();
        let app = launch_plain(&t.state);
        assert!(app.workspace.is_empty(), "{reason}");
        assert_eq!(
            texts(&app),
            [format!(
                "Session file ignored ({reason}); started without a folder"
            )]
        );
        close(app);
    }
}

#[test]
fn numbers_are_clamped_and_counts_capped() {
    let mut s = Session {
        roots: (0..100).map(|i| PathBuf::from(format!("/r/{i}"))).collect(),
        tabs: (0..300)
            .map(|i| TabState {
                path: PathBuf::from(format!("/r/0/{i}.rs")),
                ..TabState::default()
            })
            .collect(),
        expanded: (0..3000)
            .map(|i| PathBuf::from(format!("/r/0/{i}")))
            .collect(),
        active_tab: 999,
        ..Session::default()
    };
    s.terminal.height_percent = Some(500);
    s.terminal.width_percent = Some(1);
    s.terminal.folders = (0..100).map(|i| PathBuf::from(format!("/r/{i}"))).collect();
    s.terminal.active = 77;
    let s = session::sanitize(s);
    assert_eq!(s.roots.len(), session::MAX_ROOTS);
    assert_eq!(s.tabs.len(), session::MAX_TABS);
    assert_eq!(s.expanded.len(), session::MAX_EXPANDED);
    assert_eq!(s.active_tab, session::MAX_TABS - 1);
    assert_eq!(s.terminal.height_percent, Some(90));
    assert_eq!(s.terminal.width_percent, Some(10));
    assert_eq!(s.terminal.folders.len(), session::MAX_TERMINALS);
    assert_eq!(s.terminal.active, session::MAX_TERMINALS - 1);

    // A cursor far past the end of a file lands at its end.
    let t = tree();
    let body = format!(
        "roots = [\"{api}\"]\n[[tabs]]\npath = \"{api}/src/lib.rs\"\nline = 4000000000\n\
         column = 4000000000\ntop = 4000000000\nleft = 4000000000\n",
        api = t.api.display()
    );
    write_session(&t.state, &body);
    let app = launch(&t.state, &t.home);
    assert_eq!(app.docs.len(), 1);
    let len = app.docs[0].buffer.text().len_chars();
    assert!(app.docs[0].buffer.selection().primary().head <= len);
    assert!(app.views[0].top < app.docs[0].buffer.text().len_lines());
    close(app);
}

#[test]
fn missing_file_tabs_are_skipped_with_one_notice() {
    let t = tree();
    let api = t.api.display();
    let body = format!(
        "roots = [\"{api}\"]\nactive_tab = 1\n\
         [[tabs]]\npath = \"{api}/src/old_layout.rs\"\n\
         [[tabs]]\npath = \"{api}/src/main.rs\"\n\
         [[tabs]]\npath = \"{api}/docs/plan.md\"\n"
    );
    write_session(&t.state, &body);
    let app = launch(&t.state, &t.home);
    assert_eq!(app.docs.len(), 1);
    assert_eq!(
        app.docs[0].path.as_deref(),
        Some(t.api.join("src/main.rs").as_path())
    );
    assert_eq!(
        texts(&app),
        ["Session restored; 2 tabs skipped, files not found: src/old_layout.rs, docs/plan.md"]
    );
    assert_eq!(app.notices[0].level, NoticeLevel::Warning);
    close(app);

    // More names than fit end with a count.
    let mut body = format!("roots = [\"{api}\"]\n");
    for i in 0..9 {
        body.push_str(&format!("[[tabs]]\npath = \"{api}/gone{i}.rs\"\n"));
    }
    write_session(&t.state, &body);
    let app = launch(&t.state, &t.home);
    assert_eq!(texts(&app).len(), 1);
    let text = &texts(&app)[0];
    assert!(
        text.starts_with("Session restored; 9 tabs skipped, files not found: gone0.rs, "),
        "{text}"
    );
    assert!(text.ends_with("… +4"), "{text}");
    close(app);
}

#[test]
fn tabs_outside_the_roots_or_not_regular_files_are_skipped() {
    let t = tree();
    std::fs::write(t.base.join("outside.txt"), "x").unwrap();
    std::os::unix::fs::symlink(t.base.join("outside.txt"), t.api.join("link.txt")).unwrap();
    let st = std::process::Command::new("mkfifo")
        .arg(t.api.join("pipe"))
        .status()
        .unwrap();
    assert!(st.success());
    let api = t.api.display();
    let base = t.base.display();
    let body = format!(
        "roots = [\"{api}\", \"relative/root\"]\n\
         [[tabs]]\npath = \"{base}/outside.txt\"\n\
         [[tabs]]\npath = \"{api}/link.txt\"\n\
         [[tabs]]\npath = \"{api}/pipe\"\n\
         [[tabs]]\npath = \"{api}/src/../../outside.txt\"\n\
         [[tabs]]\npath = \"{api}/src\"\n\
         [[tabs]]\npath = \"{api}/src/lib.rs\"\n"
    );
    write_session(&t.state, &body);
    let app = launch(&t.state, &t.home);
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&t.api));
    assert_eq!(app.docs.len(), 1);
    assert_eq!(texts(&app).len(), 1, "{:?}", texts(&app));
    assert!(texts(&app)[0].starts_with("Session restored; 5 tabs skipped"));
    close(app);
}

/// A second window does not save and says so once; its files still come back. An unknown
/// table is ignored.
#[test]
fn a_second_session_window_says_it_is_not_saved() {
    let t = tree();
    let api = t.api.display();
    write_session(
        &t.state,
        &format!(
            "roots = [\"{api}\"]\n[extra]\nshown = true\n\
             [[extra.items]]\ntool = \"prog\"\nfolder = \"{api}\"\nlabel = \"fix\"\n"
        ),
    );
    let first = launch(&t.state, &t.home);
    let second = launch(&t.state, &t.home);
    assert_eq!(
        texts(&second),
        ["Another vr-ide --session window keeps the session; this one is not saved"]
    );
    assert_eq!(
        second.workspace.paths(),
        std::slice::from_ref(&t.api),
        "files still come back"
    );
    close(second);
    assert!(texts(&first).is_empty(), "{:?}", texts(&first));
    close(first);
}

/// A window that cannot take the lock does not save.
#[test]
fn a_window_that_cannot_lock_says_so() {
    let t = tree();
    let api = t.api.display();
    write_session(&t.state, &format!("roots = [\"{api}\"]\n"));
    std::fs::create_dir(t.state.join(session::LOCK_FILE)).unwrap();
    let app = launch(&t.state, &t.home);
    let notices = texts(&app);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].starts_with("Session not saved: cannot lock"),
        "{notices:?}"
    );
    close(app);
}

#[test]
fn a_second_session_window_runs_without_saving() {
    let t = tree();
    let mut first = launch(&t.state, &t.home);
    let mut second = launch(&t.state, &t.home);
    assert_eq!(
        texts(&second),
        ["Another vr-ide --session window keeps the session; this one is not saved"]
    );
    second.open_path(&t.web.join("index.html")).unwrap();
    session::save_on_quit(&mut second);
    assert!(!t.state.join(SESSION_FILE).exists());
    close(second);
    first.add_root(&t.api).unwrap();
    first.open_path(&t.api.join("src/lib.rs")).unwrap();
    session::save_on_quit(&mut first);
    let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    assert!(
        body.contains("lib.rs") && !body.contains("index.html"),
        "{body}"
    );
    close(first);
    // The lock goes with the window that held it.
    let third = launch(&t.state, &t.home);
    assert!(third.notices.is_empty(), "{:?}", texts(&third));
    close(third);
}

/// A child forked by another thread right now, kept between fork and exec for `pause`: until
/// it execs it holds a copy of every descriptor this process has open (close-on-exec ones
/// included), as a terminal started meanwhile by another window or thread does.
/// Returns once the child exists; join the handle to wait for it.
pub(crate) fn child_paused_before_exec(pause: Duration) -> std::thread::JoinHandle<()> {
    child_paused_before_exec_of(pause, &["/bin/true"])
}

/// [`child_paused_before_exec`] whose child then runs `argv` (the program and its arguments).
pub(crate) fn child_paused_before_exec_of(
    pause: Duration,
    argv: &'static [&'static str],
) -> std::thread::JoinHandle<()> {
    use std::io::Read;
    use std::os::fd::{AsRawFd, BorrowedFd};
    use std::os::unix::process::CommandExt;
    let (mut forked, tell) = std::io::pipe().unwrap();
    let child = std::thread::spawn(move || {
        let fd = tell.as_raw_fd();
        let mut cmd = std::process::Command::new(argv[0]);
        cmd.args(&argv[1..]);
        // SAFETY: only async-signal-safe calls (write, nanosleep) run in the forked child.
        unsafe {
            cmd.pre_exec(move || {
                let _ = rustix::io::write(BorrowedFd::borrow_raw(fd), b"x");
                std::thread::sleep(pause);
                Ok(())
            });
        }
        cmd.status().unwrap();
        drop(tell);
    });
    let mut b = [0u8; 1];
    forked.read_exact(&mut b).unwrap();
    child
}

/// `cond` holds within 2 s. A child another test forks in the meantime holds a copy of every
/// open fd (a flock included) until its exec closes the CLOEXEC ones, so a lock let go by a
/// test can stay held for a moment in the full parallel run; a lock really kept stays held
/// past the wait.
pub(crate) fn eventually(cond: impl Fn() -> bool) -> bool {
    let until = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        if cond() {
            return true;
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The lock is free as soon as its window quits, even while a child forked before that (by
/// another window's terminal, say) has not started its program yet.
#[test]
fn the_lock_is_free_once_its_window_quits_despite_a_forked_child() {
    let t = tree();
    let first = launch(&t.state, &t.home);
    assert!(first.notices.is_empty(), "{:?}", texts(&first));
    let child = child_paused_before_exec(Duration::from_millis(400));
    close(first);
    let second = launch(&t.state, &t.home);
    assert!(second.notices.is_empty(), "{:?}", texts(&second));
    close(second);
    child.join().unwrap();
}

/// A window that quits with a save still queued (its state folder hangs) keeps the lock until
/// that write is done: a window started meanwhile does not save, and the late write never
/// lands after another window took over.
#[test]
fn a_quit_window_keeps_the_lock_while_its_last_write_is_pending() {
    let t = tree();
    let mut first = launch(&t.state, &t.home);
    assert!(first.notices.is_empty(), "{:?}", texts(&first));
    let go = session::pause_writer_for_tests(&first);
    first.add_root(&t.api).unwrap();
    session::queue_save_for_tests(&mut first);
    close(first);
    let second = launch(&t.state, &t.home);
    assert_eq!(
        texts(&second),
        ["Another vr-ide --session window keeps the session; this one is not saved"]
    );
    close(second);
    // The folder answers again: the write lands, then the lock is free.
    drop(go);
    let lock = std::fs::File::open(t.state.join(session::LOCK_FILE)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while lock.try_lock().is_err() {
        assert!(Instant::now() < deadline, "the lock was never freed");
        std::thread::sleep(Duration::from_millis(5));
    }
    lock.unlock().unwrap();
    let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    assert!(body.contains(&*t.api.to_string_lossy()), "{body}");
    let third = launch(&t.state, &t.home);
    assert!(third.notices.is_empty(), "{:?}", texts(&third));
    close(third);
}

#[test]
fn the_file_holds_no_buffer_text_and_no_commands() {
    let t = tree();
    let mut app = launch(&t.state, &t.home);
    app.add_root(&t.api).unwrap();
    app.open_path(&t.api.join("src/lib.rs")).unwrap();
    app.docs[0]
        .buffer
        .set_selection(vr_core::Selection::point(0));
    let mut untitled = vr_core::Document::untitled();
    untitled.buffer = vr_core::Buffer::from_str("TOP-SECRET-TEXT");
    app.docs.push(untitled);
    app.views.push(crate::app::View::default());
    assert!(crate::commands::terminal::add_tab_in(&mut app, &t.api));
    crate::commands::terminal::type_line(
        &mut app,
        "echo TYPED-COMMAND",
        crate::commands::terminal::LineTarget::Active,
    )
    .ok();
    session::save_on_quit(&mut app);
    let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    assert!(!body.contains("TOP-SECRET-TEXT"), "{body}");
    assert!(!body.contains("TYPED-COMMAND"), "{body}");
    assert!(!body.contains("ssh"), "{body}");
    assert_eq!(body.matches("[[tabs]]").count(), 1, "{body}");
    close(app);
}

/// An unknown table (items, width, fields of its own) is read past and never written back.
#[test]
fn an_unknown_table_is_ignored_and_never_written_back() {
    let t = tree();
    let api = t.api.display();
    let body = format!(
        "roots = [\"{api}\"]\n[extra]\nshown = true\nwidth = 35\n\
         [[extra.items]]\ntool = \"prog\"\nuser = \"work\"\nfolder = \"{api}\"\nlabel = \"fix\"\n\
         [[extra.items]]\ntool = \"prog\"\nfolder = \"{api}\"\nlabel = \"\"\nkind = \"group\"\n\
         side_dir = \"/tmp/evil\"\n"
    );
    write_session(&t.state, &body);
    let mut app = launch(&t.state, &t.home);
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&t.api));
    session::save_on_quit(&mut app);
    let saved = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    for word in ["[extra]", "prog", "fix", "evil", "side_dir", "group"] {
        assert!(!saved.contains(word), "{word}: {saved}");
    }
    close(app);
}

#[test]
fn console_and_path_launches_never_touch_the_session() {
    let t = tree();
    let l = crate::cli::resolve(&[], &t.api).unwrap();
    assert!(!l.session);
    let l = crate::cli::resolve(&[t.web.clone().into_os_string()], &t.api).unwrap();
    assert!(!l.session);
    // Without `--session` main never starts a keeper: ticks and the quit write nothing.
    let mut app = app_on(l.workspace);
    assert!(app.session.is_none());
    app.open_path(&t.web.join("index.html")).unwrap();
    let t0 = Instant::now();
    app.tick(t0);
    app.tick(t0 + Duration::from_secs(5));
    session::save_on_quit(&mut app);
    assert!(!t.state.exists());
    close(app);
}

#[test]
fn an_open_existing_state_dir_is_tightened_to_0700() {
    let t = tree();
    std::fs::create_dir_all(&t.state).unwrap();
    std::fs::set_permissions(&t.state, std::fs::Permissions::from_mode(0o775)).unwrap();
    let mut app = launch(&t.state, &t.home);
    assert!(app.notices.is_empty(), "{:?}", texts(&app));
    assert_eq!(mode(&t.state), 0o700);
    session::save_on_quit(&mut app);
    assert_eq!(mode(&t.state.join(SESSION_FILE)), 0o600);
    close(app);
}

#[test]
fn a_symlinked_state_dir_is_never_written() {
    let t = tree();
    let real = t.base.join("real-state");
    session::create_private_dir_for_tests(&real);
    std::os::unix::fs::symlink(&real, &t.state).unwrap();
    let mut app = launch(&t.state, &t.home);
    assert_eq!(texts(&app).len(), 1, "{:?}", texts(&app));
    assert!(
        texts(&app)[0].starts_with("Session not saved: "),
        "{:?}",
        texts(&app)
    );
    app.open_path(&t.home.join("../web/index.html")).ok();
    let t0 = Instant::now();
    for step in 0..30 {
        app.tick(t0 + Duration::from_millis(100 * step));
    }
    session::save_on_quit(&mut app);
    let left: Vec<_> = std::fs::read_dir(&real).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    close(app);
}

#[test]
fn an_exited_terminal_keeps_the_folder_it_started_in() {
    let t = tree();
    let mut app = launch(&t.state, &t.home);
    app.add_root(&t.api).unwrap();
    app.terminal.shell = Some(PathBuf::from("/bin/true"));
    assert!(crate::commands::terminal::add_tab_in(
        &mut app,
        &t.api.join("docs")
    ));
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.terminal.tabs[0].running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!app.terminal.tabs[0].running());
    let s = session::snapshot(&app);
    assert_eq!(s.terminal.folders, [t.api.join("docs")]);
    close(app);
}

#[test]
fn a_failed_write_is_retried_at_the_next_check() {
    let t = tree();
    let mut app = launch(&t.state, &t.home);
    app.add_root(&t.api).unwrap();
    // The state folder becomes a file: writes fail until it is a folder again.
    std::fs::remove_dir_all(&t.state).unwrap();
    std::fs::write(&t.state, "not a folder").unwrap();
    app.open_path(&t.api.join("src/lib.rs")).unwrap();
    let t0 = Instant::now();
    for step in 0..20 {
        app.tick(t0 + Duration::from_millis(100 * step));
        session::flush(&mut app);
    }
    assert!(
        texts(&app)
            .iter()
            .any(|n| n.starts_with("Session not saved: ")),
        "{:?}",
        texts(&app)
    );
    std::fs::remove_file(&t.state).unwrap();
    let t1 = t0 + Duration::from_secs(10);
    for step in 0..20 {
        app.tick(t1 + Duration::from_millis(100 * step));
        session::flush(&mut app);
    }
    let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    assert!(body.contains("lib.rs"), "{body}");
    close(app);
}

#[test]
fn the_explorer_never_expands_through_a_link_out_of_the_root() {
    let t = tree();
    std::fs::create_dir_all(t.base.join("out/x")).unwrap();
    std::os::unix::fs::symlink(t.base.join("out"), t.api.join("inlink")).unwrap();
    let api = t.api.display();
    write_session(
        &t.state,
        &format!("roots = [\"{api}\"]\nexpanded = [\"{api}/inlink/x\", \"{api}/src\"]\n"),
    );
    let app = launch(&t.state, &t.home);
    assert!(app.explorer.expanded.contains(&t.api.join("src")));
    assert!(!app.explorer.expanded.contains(&t.api.join("inlink/x")));
    close(app);
}

#[test]
fn edit_mode_left_for_the_quit_question_is_saved_as_it_was() {
    let t = tree();
    let mut app = launch(&t.state, &t.home);
    app.add_root(&t.api).unwrap();
    app.open_path(&t.api.join("src/lib.rs")).unwrap();
    app.sync_mode();
    app.enter_edit_mode();
    app.tick(Instant::now());
    // The quit question took the keys (read mode), then quit was chosen.
    app.views[0].edit = false;
    app.quit = true;
    session::save_on_quit(&mut app);
    let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    assert!(body.contains("edit = true"), "{body}");

    // Read mode chosen by the user before the quit stays read mode.
    app.quit = false;
    app.tick(Instant::now() + Duration::from_secs(1));
    app.quit = true;
    session::save_on_quit(&mut app);
    let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    assert!(body.contains("edit = false"), "{body}");
    close(app);
}

/// Answers the open dialog the way a key press does: the dialog is taken out, answered, and
/// the mode rule runs at the end of the input.
fn answer_open_dialog(app: &mut App, button: usize) {
    let d = app.dialog.take().expect("a dialog is open");
    crate::commands::dialog::answer(app, d, crate::ui::dialog::Outcome::Chosen(button));
    app.sync_mode();
}

/// A file tab in edit mode, seen by the loop.
fn editing(t: &Tree) -> App {
    let mut app = launch(&t.state, &t.home);
    app.add_root(&t.api).unwrap();
    app.open_path(&t.api.join("src/lib.rs")).unwrap();
    app.sync_mode();
    app.enter_edit_mode();
    assert!(app.edit_mode());
    app.tick(Instant::now());
    app
}

fn quit_through_the_loop(app: &mut App) -> String {
    assert!(app.quit, "the answer quits");
    // The loop ticks once more before it sees the quit.
    app.tick(Instant::now() + Duration::from_secs(3));
    session::save_on_quit(app);
    std::fs::read_to_string(app_session_file(app)).unwrap()
}

fn app_session_file(app: &App) -> PathBuf {
    session::file_for_tests(app)
}

#[test]
fn edit_mode_is_kept_through_the_unsaved_files_question() {
    let t = tree();
    let mut app = editing(&t);
    app.handle_paste("x");
    assert!(app.docs[0].is_modified());
    app.tick(Instant::now() + Duration::from_millis(600));
    app.run_command("app.quit", crate::commands::CmdArgs::None);
    assert!(app.dialog.is_some(), "unsaved files ask first");
    answer_open_dialog(&mut app, 0);
    assert!(!app.edit_mode(), "the question left the tab in read mode");
    let body = quit_through_the_loop(&mut app);
    assert!(body.contains("edit = true"), "{body}");
    close(app);
}

#[test]
fn edit_mode_is_kept_through_the_running_terminals_question() {
    let t = tree();
    let mut app = editing(&t);
    assert!(crate::commands::terminal::add_tab_in(&mut app, &t.api));
    app.focus = crate::app::Focus::Editor;
    app.sync_mode();
    app.enter_edit_mode();
    app.tick(Instant::now() + Duration::from_millis(600));
    app.run_command("app.quit", crate::commands::CmdArgs::None);
    assert!(app.dialog.is_some(), "a running terminal asks first");
    answer_open_dialog(&mut app, 0);
    let body = quit_through_the_loop(&mut app);
    assert!(body.contains("edit = true"), "{body}");
    close(app);
}

// ---- Older SSH tables (D-SSH2-13) ---------------------------------------------------------

/// A session file with tables this version does not know still loads: its `[view]` and
/// `[extra]` tables are read past.
#[test]
fn a_session_file_with_unknown_tables_still_loads() {
    let body = "roots = []\nactive_tab = 0\n\n[view]\nkind = \"pane\"\ntask = \"P2-1\"\n\n\
                [extra]\nshown = true\n\n[[extra.items]]\ntool = \"prog\"\nuser = \"work\"\n\
                folder = \"/w\"\nlabel = \"group\"\nkind = \"group\"\n\
                run = \"0f8e2c1a7b3d4e5f\"\nsession_id = \"0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b\"\n";
    let s: Session = toml::from_str(body).unwrap();
    assert_eq!(s.roots.len(), 0);
}

/// D-SSH2-13: a session file with `[[ssh]]` and `[remote]` entries (older versions wrote them)
/// loads: its local fields restore, no SSH place or section comes back, nothing is connected
/// and a click or Enter on any row starts no connect; the next save writes neither table.
#[test]
fn legacy_ssh_and_remote_sections_restore_no_place() {
    let t = tree();
    let (web, api) = (t.web.display(), t.api.display());
    write_session(
        &t.state,
        &format!(
            "roots = [\"{web}\"]\n[[ssh]]\ntarget = \"bob@devbox\"\nfolders = [\"{api}\"]\n\
             expanded = [\"{api}/src\"]\n[remote]\nhost = \"alice@h\"\nfolders = [\"/home/a\"]\n"
        ),
    );
    // The fake ssh backend spies on every plan and connect from the restore on (SEC-S2-23).
    let fake = crate::remote_connect_tests::Fake::new(true);
    let started = session::start(&t.state);
    let mut app = app_on(started.workspace);
    app.remote_ui.backend = fake.clone();
    session::restore(&mut app, started.restore);
    assert!(app.places.all().is_empty(), "no SSH place");
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&t.web));
    app.explorer.visible = true;
    crate::commands::explorer::ensure_loaded(&mut app);
    assert!(app.explorer.rows.iter().all(|r| r.place == PlaceId::LOCAL));
    app.focus = Focus::Explorer;
    for cursor in 0..app.explorer.rows.len() {
        app.explorer.cursor = cursor;
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }
    assert_eq!(
        fake.plans.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "nothing planned"
    );
    assert!(
        fake.connects.lock().unwrap().is_empty(),
        "nothing connected"
    );
    session::save_on_quit(&mut app);
    close(app);
    let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
    assert!(
        !body.contains("ssh") && !body.contains("[remote]"),
        "{body}"
    );
}

/// Saved SSH connections across a restart (AC-12, A10, A11, SEC-S2-2, SEC-S2-23): the session
/// keeps the ids of the connections that were open and their expanded server folders; the next
/// start shows every saved connection disconnected, connects nothing and reads no secret until a
/// click, and gives the folders back when that connection connects.
mod ssh_conn_restore {
    use std::collections::BTreeMap;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::Sender;
    use std::time::{Duration, Instant};

    use vr_remote::error::{ConnectError, Step};
    use vr_remote::remote::Remote;
    use vr_remote::ssh::install::ConnectOptions;
    use vr_remote::ssh::master::{MasterError, MasterSpec};

    use super::{app_on, close, texts, tree, write_session};
    use crate::app::{App, Focus};
    use crate::commands::explorer_ssh::{SshConn, SshRowKind, SshView};
    use crate::places::PlaceId;
    use crate::remote::connect::{Link, PlanRequest};
    use crate::session::{self, SESSION_FILE, Session, SshConnSection};
    use crate::ssh_conn::attempt::{Backend, MasterHandle, Questions};
    use crate::ssh_conn::model::{ConnId, ConnState, SecretKind, Started, StoreKind};
    use crate::ssh_conn::secret_store::MemoryStore;
    use crate::ssh_conn::store::{AuthChoice, Draft, FILE_NAME as STORE_FILE, Store};
    use crate::workspace::Workspace;

    const ROOT: &str = "/home/user/project-a";

    /// Counts every call of the ssh side (askpass program, plan, master, helper) and refuses it.
    #[derive(Default)]
    struct Spy {
        calls: AtomicUsize,
    }

    impl Spy {
        fn count(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        fn hit(&self) {
            self.calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Backend for Spy {
        fn askpass_exe(&self) -> io::Result<PathBuf> {
            self.hit();
            Err(io::Error::other("spy"))
        }

        fn plan(&self, _: &PlanRequest) -> Result<Link, ConnectError> {
            self.hit();
            Err(ConnectError::NoHelperBuild)
        }

        fn questions(&self, _: &Path) -> io::Result<Box<dyn Questions>> {
            self.hit();
            Err(io::Error::other("spy"))
        }

        fn spawn_master(
            &self,
            _: &Link,
            _: &MasterSpec,
            _: &AtomicBool,
        ) -> Result<Box<dyn MasterHandle>, MasterError> {
            self.hit();
            Err(MasterError::NoSsh)
        }

        fn start_helper(
            &self,
            _: &Link,
            _: ConnectOptions,
            _: Sender<Step>,
            _: Arc<AtomicBool>,
        ) -> Result<Remote, ConnectError> {
            self.hit();
            Err(ConnectError::NoHelperBuild)
        }

        fn open_root(&self, _: &Remote, _: &Path) -> Result<PathBuf, String> {
            self.hit();
            Err("spy".into())
        }
    }

    /// Saves a password connection named `name` on `host` in the store of `state`.
    fn save_conn(state: &Path, name: &str, host: &str) -> ConnId {
        session::create_private_dir_for_tests(state);
        let draft = Draft {
            name: name.into(),
            host: host.into(),
            user: "user".into(),
            auth: AuthChoice::Password,
            start_folder: ROOT.into(),
            has_password: true,
            ..Draft::default()
        };
        let store = Store::new(state);
        let id = store
            .save(None, &draft, Path::new("/home/user"))
            .unwrap()
            .conn
            .id;
        store
            .set_secret_flag(id, SecretKind::Password, true)
            .unwrap();
        id
    }

    struct Window {
        app: App,
        spy: Arc<Spy>,
        keyring: Arc<MemoryStore>,
    }

    /// A `--session` window as `main` starts it, with the ssh side and the keyring spied on
    /// from before the restore; `folder` is the window's own folder when the session has none.
    fn start(state: &Path, folder: Option<&Path>) -> Window {
        let mut started = session::start(state);
        if let Some(f) = folder.filter(|_| started.workspace.is_empty()) {
            started.workspace = Workspace::single(f.to_path_buf());
        }
        let mut app = app_on(started.workspace);
        app.state_dir = Some(state.to_path_buf());
        let spy = Arc::new(Spy::default());
        let keyring = Arc::new(MemoryStore::new(StoreKind::SecretService));
        app.ssh.registry.set_backend(spy.clone());
        app.ssh.registry.set_secret_store(keyring.clone());
        session::restore(&mut app, started.restore);
        Window { app, spy, keyring }
    }

    /// Passes of the loop, `step` apart.
    fn run(app: &mut App, passes: u32, step: Duration) {
        let mut now = Instant::now();
        for _ in 0..passes {
            app.tick(now);
            now += step;
        }
    }

    /// Connection `id` comes up as a new SSH place whose folder is [`ROOT`] (no I/O: the place
    /// has no link, as the registry's own tests' places).
    fn connect_fake(app: &mut App, id: ConnId) -> PlaceId {
        let place = app.places.test_add("host.example");
        let ws = app.places.ssh_mut(place).unwrap();
        ws.ws.add_checked(PathBuf::from(ROOT)).unwrap();
        ws.conn = Some(id);
        app.ssh.registry.get_mut(&id).unwrap().state = ConnState::Connected { place };
        crate::commands::explorer::sync_places(app);
        place
    }

    /// Connection `id` on place `place` ends: it shows Idle and the place leaves the window.
    fn disconnect_fake(app: &mut App, id: ConnId, place: PlaceId) {
        app.ssh.registry.get_mut(&id).unwrap().state = ConnState::Idle;
        app.places.remove(place);
        crate::commands::explorer::sync_places(app);
    }

    fn section_expanded(app: &App, place: PlaceId) -> Vec<PathBuf> {
        let s = app.explorer.section(place).expect("the place's section");
        let mut v: Vec<PathBuf> = s.tree.expanded.iter().cloned().collect();
        v.sort();
        v
    }

    fn section_expand(app: &mut App, place: PlaceId, dirs: &[&str]) {
        let s = (app.explorer.sections.iter_mut())
            .find(|s| s.place == place)
            .unwrap();
        for d in dirs {
            s.tree.expanded.insert(PathBuf::from(d));
        }
    }

    fn paths(v: &[&str]) -> Vec<PathBuf> {
        v.iter().map(PathBuf::from).collect()
    }

    fn session_body(id_lines: &str) -> String {
        format!("roots = []\n{id_lines}")
    }

    fn open_section(ids: &[ConnId], folders: &[(ConnId, &[&str])]) -> String {
        let open: Vec<String> = ids.iter().map(|i| format!("\"{i}\"")).collect();
        let mut s = format!("[ssh_conn]\nopen = [{}]\n", open.join(", "));
        if !folders.is_empty() {
            s.push_str("[ssh_conn.expanded]\n");
            for (id, dirs) in folders {
                let d: Vec<String> = dirs.iter().map(|d| format!("\"{d}\"")).collect();
                s.push_str(&format!("\"{id}\" = [{}]\n", d.join(", ")));
            }
        }
        s
    }

    /// SEC-S2-23: connections that were open before the restart show disconnected; the restore
    /// and the passes after it run nothing on the ssh side and ask the keyring nothing. A click
    /// (the user's connect) is the first call the spies see.
    #[test]
    fn restored_connections_show_disconnected_with_no_spawn_and_no_keyring_call() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let lab = save_conn(&t.state, "lab", "192.0.2.10");
        let src = format!("{ROOT}/src");
        write_session(
            &t.state,
            &session_body(&open_section(&[web, lab], &[(web, &[&src])])),
        );
        let Window {
            mut app,
            spy,
            keyring,
        } = start(&t.state, None);
        run(&mut app, 20, Duration::from_millis(200));
        let states: Vec<(ConnId, ConnState)> = (app.ssh.registry.list().iter())
            .map(|v| (v.entry.id, v.state.clone()))
            .collect();
        assert_eq!(
            states,
            vec![(web, ConnState::Idle), (lab, ConnState::Idle)],
            "every saved connection shows disconnected"
        );
        assert!(app.places.all().is_empty(), "no SSH place");
        assert_eq!(spy.count(), 0, "nothing on the ssh side before a click");
        assert!(keyring.calls().is_empty(), "no keyring call before a click");
        // The spies do see a connect: the user's click.
        crate::ssh_conn::registry::connect(&mut app, web, Started::User);
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end && app.ssh.registry.list().iter().any(|v| v.busy()) {
            app.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(spy.count() > 0, "the click reached the ssh side");
        close(app);
    }

    /// SEC-S2-2: the session names a connection by its id and its server folders only: no
    /// name, host, user or secret flag of the entry is written.
    #[test]
    fn the_session_keeps_connection_ids_and_server_folders_only() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        let place = connect_fake(&mut app, web);
        run(&mut app, 1, Duration::ZERO);
        section_expand(&mut app, place, &[ROOT, &format!("{ROOT}/src")]);
        session::save_on_quit(&mut app);
        close(app);
        let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
        let s: Session = toml::from_str(&body).unwrap();
        assert_eq!(s.ssh_conn.open, vec![web.to_string()]);
        assert_eq!(
            s.ssh_conn.expanded,
            BTreeMap::from([(web.to_string(), paths(&["/home/user/project-a/src"]))]),
            "the connection's own folder is its row, not an expanded folder"
        );
        for word in ["web-prod", "host.example", "user@", "password", "secret"] {
            assert!(!body.contains(word), "{word} in {body}");
        }
    }

    /// AC-12: a restored connection's folders come back once it connects (the click), once:
    /// a folder the user closes afterwards stays closed and is not saved.
    #[test]
    fn restored_folders_come_back_when_the_connection_connects() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let (src, docs) = (format!("{ROOT}/src"), format!("{ROOT}/docs"));
        write_session(
            &t.state,
            &session_body(&open_section(&[web], &[(web, &[&src, &docs])])),
        );
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        run(&mut app, 2, Duration::from_millis(600));
        let place = connect_fake(&mut app, web);
        run(&mut app, 1, Duration::ZERO);
        assert_eq!(section_expanded(&app, place), paths(&[&docs, &src]));
        (app.explorer.sections.iter_mut())
            .find(|s| s.place == place)
            .unwrap()
            .tree
            .expanded
            .remove(Path::new(&src));
        run(&mut app, 3, Duration::from_millis(600));
        assert_eq!(section_expanded(&app, place), paths(&[&docs]));
        let s = session::snapshot(&app);
        assert_eq!(s.ssh_conn.open, vec![web.to_string()]);
        assert_eq!(s.ssh_conn.expanded[&web.to_string()], paths(&[&docs]));
        close(app);
    }

    /// A10: a connection disconnected during the run gets its folders back at its next connect.
    #[test]
    fn a_connection_disconnected_in_the_run_gets_its_folders_back_on_the_next_connect() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        let first = connect_fake(&mut app, web);
        run(&mut app, 1, Duration::ZERO);
        let src = format!("{ROOT}/src");
        section_expand(&mut app, first, &[&src]);
        run(&mut app, 1, Duration::ZERO);
        disconnect_fake(&mut app, web, first);
        run(&mut app, 1, Duration::ZERO);
        let second = connect_fake(&mut app, web);
        assert_ne!(first, second);
        run(&mut app, 1, Duration::ZERO);
        assert_eq!(section_expanded(&app, second), paths(&[&src]));
        close(app);
    }

    /// A restart before any click keeps the restored connections open with their folders, and
    /// the start after that still gives them back.
    #[test]
    fn restored_open_connections_are_saved_again_until_they_connect() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let lab = save_conn(&t.state, "lab", "192.0.2.10");
        let src = format!("{ROOT}/src");
        write_session(
            &t.state,
            &session_body(&open_section(&[web], &[(web, &[&src])])),
        );
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        run(&mut app, 3, Duration::from_millis(600));
        session::save_on_quit(&mut app);
        close(app);
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        let s = session::snapshot(&app);
        assert_eq!(s.ssh_conn.open, vec![web.to_string()], "lab was not open");
        assert_eq!(s.ssh_conn.expanded[&web.to_string()], paths(&[&src]));
        assert!(!s.ssh_conn.expanded.contains_key(&lab.to_string()));
        let place = connect_fake(&mut app, web);
        run(&mut app, 1, Duration::ZERO);
        assert_eq!(section_expanded(&app, place), paths(&[&src]));
        close(app);
    }

    /// A connection removed meanwhile (on another window, or by hand in the store) is dropped
    /// silently with its folders: no notice, no row, nothing saved for it, no crash.
    #[test]
    fn a_connection_removed_meanwhile_is_dropped_silently() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let gone = save_conn(&t.state, "db-backup", "192.0.2.10");
        Store::new(&t.state).remove(gone, false).unwrap();
        let src = format!("{ROOT}/src");
        write_session(
            &t.state,
            &session_body(&open_section(
                &[gone, web],
                &[(gone, &[&src]), (web, &[&src])],
            )),
        );
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        run(&mut app, 3, Duration::from_millis(600));
        assert!(texts(&app).is_empty(), "{:?}", texts(&app));
        let ids: Vec<ConnId> = app.ssh.registry.list().iter().map(|v| v.entry.id).collect();
        assert_eq!(ids, vec![web]);
        let s = session::snapshot(&app);
        assert_eq!(s.ssh_conn.open, vec![web.to_string()]);
        assert_eq!(s.ssh_conn.expanded.len(), 1);
        close(app);
    }

    /// The `[ssh_conn]` section of the session file in `state`.
    fn saved_ssh_conn(state: &Path) -> SshConnSection {
        let body = std::fs::read_to_string(state.join(SESSION_FILE)).unwrap();
        toml::from_str::<Session>(&body).unwrap().ssh_conn
    }

    /// AC-12: an entry the store still lists but could not load (a bad port typed by hand) is
    /// not a removed one: its open id and folders are saved again, and once the entry is fixed
    /// its folders come back on connect.
    #[test]
    fn a_connection_that_failed_to_load_keeps_its_session_lines() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let lab = save_conn(&t.state, "lab", "192.0.2.10");
        let file = t.state.join(STORE_FILE);
        let good = std::fs::read_to_string(&file).unwrap();
        assert_eq!(good.matches("port = 22").count(), 2, "{good}");
        std::fs::write(&file, good.replacen("port = 22", "port = 70000", 1)).unwrap();
        let src = format!("{ROOT}/src");
        write_session(
            &t.state,
            &session_body(&open_section(&[web, lab], &[(web, &[&src])])),
        );
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        let ids: Vec<ConnId> = app.ssh.registry.list().iter().map(|v| v.entry.id).collect();
        assert_eq!(ids, vec![lab], "web-prod failed to load");
        run(&mut app, 3, Duration::from_millis(600));
        session::save_on_quit(&mut app);
        close(app);
        let saved = saved_ssh_conn(&t.state);
        assert_eq!(saved.open, vec![lab.to_string(), web.to_string()]);
        assert_eq!(
            saved.expanded,
            BTreeMap::from([(web.to_string(), paths(&[&src]))])
        );
        std::fs::write(&file, &good).unwrap();
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        let place = connect_fake(&mut app, web);
        run(&mut app, 1, Duration::ZERO);
        assert_eq!(section_expanded(&app, place), paths(&[&src]));
        close(app);
    }

    /// AC-12: a refused store (here: writable by others) lists nothing that can be trusted, so
    /// every open id and its folders are saved again; once the store loads, they come back.
    #[test]
    fn a_refused_store_keeps_every_session_line_until_it_loads_again() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let file = t.state.join(STORE_FILE);
        let src = format!("{ROOT}/src");
        write_session(
            &t.state,
            &session_body(&open_section(&[web], &[(web, &[&src])])),
        );
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        assert!(app.ssh.registry.list().is_empty(), "the store is refused");
        run(&mut app, 3, Duration::from_millis(600));
        session::save_on_quit(&mut app);
        close(app);
        let saved = saved_ssh_conn(&t.state);
        assert_eq!(saved.open, vec![web.to_string()]);
        assert_eq!(
            saved.expanded,
            BTreeMap::from([(web.to_string(), paths(&[&src]))])
        );
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        let place = connect_fake(&mut app, web);
        run(&mut app, 1, Duration::ZERO);
        assert_eq!(section_expanded(&app, place), paths(&[&src]));
        close(app);
    }

    /// A folder from the session that is not below the connection's start folder (another
    /// server path, a parent, the start folder itself) is not opened, and not saved again.
    #[test]
    fn only_folders_below_the_start_folder_come_back() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let src = format!("{ROOT}/src");
        write_session(
            &t.state,
            &session_body(&open_section(
                &[web],
                &[(web, &["/etc", "/home/user", ROOT, &src])],
            )),
        );
        let Window { mut app, .. } = start(&t.state, Some(&t.home));
        let place = connect_fake(&mut app, web);
        run(&mut app, 1, Duration::ZERO);
        assert_eq!(section_expanded(&app, place), paths(&[&src]));
        let s = session::snapshot(&app);
        assert_eq!(s.ssh_conn.expanded[&web.to_string()], paths(&[&src]));
        close(app);
    }

    /// A session written by an older build has no `[ssh_conn]`: it loads as before and a
    /// window with no open connection writes no such section.
    #[test]
    fn a_session_without_ssh_conn_still_loads_and_writes_none() {
        let t = tree();
        save_conn(&t.state, "web-prod", "host.example");
        write_session(
            &t.state,
            &format!(
                "roots = [\"{}\"]\nactive_tab = 0\nexpanded = []\n",
                t.web.display()
            ),
        );
        let Window { mut app, spy, .. } = start(&t.state, None);
        assert_eq!(app.workspace.paths(), std::slice::from_ref(&t.web));
        assert_eq!(app.ssh.registry.list().len(), 1);
        assert_eq!(session::snapshot(&app).ssh_conn, SshConnSection::default());
        session::save_on_quit(&mut app);
        close(app);
        assert_eq!(spy.count(), 0);
        let body = std::fs::read_to_string(t.state.join(SESSION_FILE)).unwrap();
        assert!(!body.contains("ssh_conn"), "{body}");
    }

    /// The section is checked like the rest of the file (SEC-6): ids must be connection ids,
    /// once each, at most the store's 128; folders only for an open id, plain absolute paths, at
    /// most 256 per connection.
    #[test]
    fn ssh_conn_ids_and_folders_are_checked_and_capped() {
        let id = |n: usize| format!("{n:032x}");
        let mut open = vec![
            "not-an-id".to_string(),
            "ABCDEF00000000000000000000000001".to_string(),
            id(1),
            id(1),
        ];
        open.extend((2..200).map(id));
        let mut expanded = BTreeMap::new();
        let many: Vec<PathBuf> = (0..300)
            .map(|n| PathBuf::from(format!("{ROOT}/d{n}")))
            .collect();
        expanded.insert(id(1), many);
        expanded.insert(
            id(2),
            vec![
                PathBuf::from("relative/src"),
                PathBuf::from(format!("{ROOT}/../etc")),
                PathBuf::from(format!("{ROOT}/src")),
            ],
        );
        expanded.insert(format!("{:032x}", 9999), paths(&["/home/user/project-a/x"]));
        expanded.insert("bad".into(), paths(&["/home/user/project-a/y"]));
        let s = session::sanitize(Session {
            ssh_conn: SshConnSection { open, expanded },
            ..Session::default()
        });
        assert_eq!(s.ssh_conn.open.len(), 128);
        assert_eq!(s.ssh_conn.open[0], id(1));
        assert_eq!(s.ssh_conn.open[1], id(2));
        assert_eq!(
            s.ssh_conn.expanded.len(),
            2,
            "{:?}",
            s.ssh_conn.expanded.keys()
        );
        assert_eq!(s.ssh_conn.expanded[&id(1)].len(), 256);
        assert_eq!(
            s.ssh_conn.expanded[&id(2)],
            paths(&["/home/user/project-a/src"])
        );
    }

    fn ssh_view(id: ConnId) -> SshView {
        SshView {
            store_refused: None,
            conns: vec![SshConn {
                id,
                name: "web-prod".into(),
                user: Some("user".into()),
                host: "host.example".into(),
                state: ConnState::Idle,
                place: None,
            }],
        }
    }

    /// A11: no folder and a saved connection: the explorer is shown at start with the keys,
    /// its cursor on the SSH header.
    #[test]
    fn no_folder_and_a_saved_connection_shows_the_explorer_on_the_ssh_header() {
        let t = tree();
        let web = save_conn(&t.state, "web-prod", "host.example");
        let Window {
            mut app,
            spy,
            keyring,
        } = start(&t.state, None);
        assert!(app.workspace.is_empty());
        assert!(app.explorer.visible, "explorer shown");
        assert_eq!(app.focus, Focus::Explorer, "explorer has the keys");
        app.explorer.set_ssh(Some(ssh_view(web)));
        let row = app.explorer.current().expect("a row under the cursor");
        assert_eq!(row.ssh, Some(SshRowKind::Header));
        assert_eq!(spy.count(), 0);
        assert!(keyring.calls().is_empty());
        close(app);
    }

    /// A11: no folder and no saved connection: the explorer stays hidden until ctrl+e.
    #[test]
    fn no_folder_and_no_saved_connection_keeps_the_explorer_hidden() {
        let t = tree();
        session::create_private_dir_for_tests(&t.state);
        let Window { app, .. } = start(&t.state, None);
        assert!(app.workspace.is_empty());
        assert!(!app.explorer.visible);
        assert_ne!(app.focus, Focus::Explorer);
        close(app);
    }

    /// A11: a window with a folder keeps the explorer as it was, saved connections or not.
    #[test]
    fn a_folder_keeps_the_explorer_as_it_was() {
        let t = tree();
        save_conn(&t.state, "web-prod", "host.example");
        let Window { app, .. } = start(&t.state, Some(&t.home));
        assert!(!app.workspace.is_empty());
        assert!(!app.explorer.visible);
        assert_ne!(app.focus, Focus::Explorer);
        close(app);
    }
}
