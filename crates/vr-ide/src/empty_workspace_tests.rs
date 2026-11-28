//! A workspace without a folder (run 7 T1, D1, AC-1..AC-4): the empty `--session` start. Every
//! command, slash command, explorer key and click is safe without a root; the welcome screen's
//! Add workspace button opens a workspace; features that need a folder say so once.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use vr_config::{Keymap, Settings};

use crate::app::{App, Focus, NO_FOLDER};
use crate::clipboard::MemoryClipboard;
use crate::commands::CmdArgs;
use crate::commands::slash::{ArgKind, SLASH_COMMANDS};
use crate::folder_picker::PickFor;
use crate::ui::welcome::WelcomeHit;
use crate::workspace::Workspace;

const SIZES: [(u16, u16); 3] = [(120, 40), (80, 24), (40, 12)];

fn empty_app() -> App {
    let mut app = App::with_workspace(
        Workspace::empty(),
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app.keyboard_enhanced = true;
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    app.terminal.env = vec![
        (OsString::from("PS1"), OsString::from("$ ")),
        (OsString::from("ENV"), OsString::from("/dev/null")),
    ];
    app
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

fn screen(app: &mut App, w: u16, h: u16) -> String {
    format!("{}", draw(app, w, h).backend())
}

fn press(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, mods));
}

fn key(app: &mut App, code: KeyCode) {
    press(app, code, KeyModifiers::NONE);
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

fn click(app: &mut App, column: u16, row: u16) {
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
    }
}

fn notices(app: &App) -> Vec<String> {
    app.notices.iter().map(|n| n.text.clone()).collect()
}

/// Ends what a test started: terminals and agents.
fn close(mut app: App) {
    crate::commands::terminal::shutdown(&mut app);
    crate::ai::shutdown(&mut app);
}

fn folder(base: &Path, name: &str) -> PathBuf {
    let p = base.join(name);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("a.txt"), "a\n").unwrap();
    p
}

/// AC-1: the empty window at every size: welcome screen, title without a folder name, the
/// explorer empty with its hint; nothing panics on the way.
#[test]
fn an_empty_window_draws_the_welcome_screen_and_an_empty_explorer() {
    let mut app = empty_app();
    assert_eq!(app.title(), "vr-ide");
    for (w, h) in SIZES {
        let s = screen(&mut app, w, h);
        assert!(s.contains("Add workspace"), "{w}x{h}:\n{s}");
    }
    app.run_command("explorer.focus", CmdArgs::None);
    assert_eq!(app.focus, Focus::Explorer);
    assert!(app.explorer.rows.is_empty());
    for (w, h) in SIZES {
        let s = screen(&mut app, w, h);
        assert!(
            s.contains(crate::ui::explorer::NO_FOLDER_HINT),
            "{w}x{h}:\n{s}"
        );
    }
    close(app);
}

/// AC-17: without a folder the disk row is the filesystem of the home folder.
#[test]
fn the_disk_row_follows_the_home_folder_without_a_folder() {
    let Some(home) = crate::session::home_dir() else {
        return;
    };
    let mut app = empty_app();
    app.tick(std::time::Instant::now());
    assert_eq!(app.monitor.disk_path(), home);
    if cfg!(target_os = "linux") {
        assert!(app.monitor.reading.disk.is_some() || !app.monitor.running());
    }
    close(app);
}

/// AC-1: every key the explorer handles, and clicks on it, with no row at all.
#[test]
fn explorer_keys_and_clicks_without_a_folder_do_nothing() {
    let mut app = empty_app();
    app.run_command("explorer.focus", CmdArgs::None);
    draw(&mut app, 80, 24);
    let codes = [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Enter,
        KeyCode::Char(' '),
        KeyCode::Char('a'),
        KeyCode::Delete,
        KeyCode::F(2),
        KeyCode::Esc,
    ];
    for code in codes {
        app.run_command("explorer.focus", CmdArgs::None);
        for mods in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            press(&mut app, code, mods);
            app.dialog = None;
            app.palette = None;
            draw(&mut app, 80, 24);
        }
    }
    for c in ['n', 'c', 'x', 'v', 'a'] {
        app.run_command("explorer.focus", CmdArgs::None);
        press(&mut app, KeyCode::Char(c), KeyModifiers::CONTROL);
        app.dialog = None;
        draw(&mut app, 80, 24);
    }
    let area = app.layout.explorer;
    for (dx, dy) in [(1, 0), (1, 1), (2, 3)] {
        click(&mut app, area.x + dx, area.y + dy);
        app.explorer.menu = None;
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: area.x + dx,
            row: area.y + dy,
            modifiers: KeyModifiers::NONE,
        });
        draw(&mut app, 80, 24);
    }
    assert!(app.workspace.is_empty());
    close(app);
}

/// AC-1, AC-3: every registered command runs without a folder (one app each, so one cannot
/// hide another), and the screen draws after it at every size.
#[test]
fn every_command_runs_without_a_folder() {
    for name in crate::commands::command_names() {
        let mut app = empty_app();
        draw(&mut app, 80, 24);
        app.run_command(name, CmdArgs::None);
        for (w, h) in SIZES {
            draw(&mut app, w, h);
        }
        assert!(app.workspace.is_empty(), "{name}");
        close(app);
    }
}

/// AC-1, AC-3: every slash command typed in the command line without a folder, with no
/// argument and with a sample one, then Enter; nothing panics and the screen draws.
#[test]
fn every_slash_command_runs_without_a_folder() {
    for c in SLASH_COMMANDS {
        // Commands that would end the test process or wait on a real network.
        if matches!(c.name, "q" | "q!" | "ssh") {
            continue;
        }
        let sample = match c.arg {
            ArgKind::None => vec![""],
            _ => vec!["", "x", "1"],
        };
        for arg in sample {
            let mut app = empty_app();
            key(&mut app, KeyCode::F(1));
            typ(&mut app, format!("/{} {arg}", c.name).trim_end());
            key(&mut app, KeyCode::Enter);
            for (w, h) in SIZES {
                draw(&mut app, w, h);
            }
            close(app);
        }
    }
}

/// AC-2 (D5): a click on the button and its key both open the folder picker popup titled
/// "Add Workspace"; both go through `App::add_workspace_action`. Esc closes it and changes
/// nothing.
#[test]
fn the_add_workspace_button_and_its_key_open_the_folder_picker() {
    for (w, h) in SIZES {
        let mut app = empty_app();
        draw(&mut app, w, h);
        let (r, _) = *app
            .welcome_hits
            .iter()
            .find(|(_, hit)| *hit == WelcomeHit::AddWorkspace)
            .unwrap_or_else(|| panic!("{w}x{h}: no button"));
        click(&mut app, r.x + r.width - 1, r.y);
        let (p, why) = app.folder_picker.as_ref().expect("the picker is open");
        assert_eq!((p.title(), why), ("Add Workspace", &PickFor::OpenWorkspace));
        assert!(app.palette.is_none(), "{w}x{h}: no command line");
        let s = screen(&mut app, w, h);
        assert!(
            s.contains("Add Workspace") && s.contains("Open this folder"),
            "{w}x{h}:\n{s}"
        );
        key(&mut app, KeyCode::Esc);
        assert!(app.folder_picker.is_none(), "{w}x{h}");
        assert!(app.workspace.is_empty());
        assert!(!screen(&mut app, w, h).contains("Open this folder"));
        // Outside the button: nothing.
        let mut app = empty_app();
        draw(&mut app, w, h);
        click(&mut app, r.x + r.width, r.y);
        assert!(
            app.folder_picker.is_none() && app.palette.is_none(),
            "{w}x{h}"
        );
    }
    let mut app = empty_app();
    press(&mut app, KeyCode::F(1), KeyModifiers::SHIFT);
    let (p, _) = app
        .folder_picker
        .as_ref()
        .expect("the key opens the picker");
    // No folder yet: the home folder.
    let home = crate::session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    assert_eq!(p.dir(), crate::workspace::normalize(&home));
    // Its Cancel button closes it too.
    draw(&mut app, 80, 24);
    let b = app.folder_picker.as_ref().unwrap().0.geometry.cancel_button;
    click(&mut app, b.x, b.y);
    assert!(app.folder_picker.is_none());
}

/// AC-2 / AC-8: the picked folder becomes the workspace through the `/ws open` code path, by
/// ctrl+o and by the Open button.
#[test]
fn a_folder_picked_in_the_popup_opens_as_the_workspace() {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let api = folder(&base, "api");
    folder(&base, "web");
    for by_button in [false, true] {
        let mut app = empty_app();
        press(&mut app, KeyCode::F(1), KeyModifiers::SHIFT);
        // A pasted path, Enter to go there: the list shows its sub-folders.
        app.handle_paste(&base.display().to_string());
        key(&mut app, KeyCode::Enter);
        let s = screen(&mut app, 80, 24);
        assert!(s.contains("api/") && s.contains("web/"), "{s}");
        // Enter on the highlighted `api`, then pick it.
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.folder_picker.as_ref().unwrap().0.dir(), api);
        if by_button {
            draw(&mut app, 40, 12);
            let b = app.folder_picker.as_ref().unwrap().0.geometry.open_button;
            click(&mut app, b.x + 1, b.y);
        } else {
            press(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
        }
        assert!(app.folder_picker.is_none(), "closed after the pick");
        assert!(app.dialog.is_none(), "nothing runs: no question");
        assert_eq!(
            app.workspace.paths(),
            vec![api.clone()],
            "{:?}",
            notices(&app)
        );
        assert_eq!(app.explorer.roots.len(), 1);
        // With a folder, the picker starts in its parent; the same folder again gives the
        // `/ws open` notice.
        press(&mut app, KeyCode::F(1), KeyModifiers::SHIFT);
        assert_eq!(app.folder_picker.as_ref().unwrap().0.dir(), base);
        app.handle_paste(&api.display().to_string());
        press(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
        assert!(
            notices(&app)
                .iter()
                .any(|n| n.contains("already the open workspace")),
            "{:?}",
            notices(&app)
        );
        close(app);
    }
}

/// A pick that `/ws open` refuses is reported, and the workspace stays as it was.
#[test]
fn a_refused_pick_is_reported_and_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("notes.txt");
    std::fs::write(&file, "x").unwrap();
    let mut app = empty_app();
    press(&mut app, KeyCode::F(1), KeyModifiers::SHIFT);
    app.handle_paste(&file.display().to_string());
    press(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert!(app.folder_picker.is_none());
    assert!(app.workspace.is_empty());
    let n = notices(&app);
    assert!(n.iter().any(|t| t.starts_with("Add workspace:")), "{n:?}");
}

/// The AI accounts folder (and anything under it) is never opened as a workspace, even when
/// its path is typed and picked: the picker refuses to list it, the pick is refused too.
#[test]
fn a_pick_at_or_under_the_accounts_folder_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    let accounts = crate::ai::accounts::accounts_dir(&state);
    std::fs::create_dir_all(accounts.join("work")).unwrap();
    for target in [accounts.clone(), accounts.join("work")] {
        let mut app = empty_app();
        app.ai.state_dir = Some(state.clone());
        press(&mut app, KeyCode::F(1), KeyModifiers::SHIFT);
        app.handle_paste(&target.display().to_string());
        press(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
        assert!(app.folder_picker.is_none());
        assert!(app.workspace.is_empty(), "{target:?} was opened");
        let n = notices(&app);
        assert!(n.iter().any(|t| t.contains("private folder")), "{n:?}");
    }
}

/// Unsaved work: the pick asks first, as `/ws open` does.
#[test]
fn a_pick_with_unsaved_work_asks_first() {
    let (_d, _p, mut app, _) = crate::app_tests::app_with_file("a\n");
    typ(&mut app, "x");
    let other = tempfile::tempdir().unwrap();
    press(&mut app, KeyCode::F(1), KeyModifiers::SHIFT);
    assert!(app.folder_picker.is_some());
    app.handle_paste(&other.path().display().to_string());
    press(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert!(app.folder_picker.is_none());
    assert!(app.dialog.is_some(), "{:?}", notices(&app));
    close(app);
}

/// While open the popup takes every key, paste and click: nothing reaches the command line
/// or the welcome screen behind it.
#[test]
fn the_folder_picker_is_modal() {
    let mut app = empty_app();
    draw(&mut app, 80, 24);
    press(&mut app, KeyCode::F(1), KeyModifiers::SHIFT);
    key(&mut app, KeyCode::F(1));
    assert!(app.palette.is_none(), "F1 does not open the command line");
    typ(&mut app, "zz");
    assert_eq!(app.folder_picker.as_ref().unwrap().0.input.text(), "zz");
    app.handle_paste("/q");
    assert_eq!(app.folder_picker.as_ref().unwrap().0.input.text(), "zz/q");
    // A click on the welcome screen's rows behind the popup does nothing.
    draw(&mut app, 80, 24);
    let hits = app.welcome_hits.clone();
    for (r, _) in hits {
        click(&mut app, r.x, r.y);
    }
    assert!(app.folder_picker.is_some() && app.palette.is_none());
    assert!(app.docs.is_empty());
    // Run from the command line, the popup replaces it.
    key(&mut app, KeyCode::Esc);
    crate::commands::palette::open(&mut app);
    assert!(app.palette.is_some());
    app.run_command(crate::ui::welcome::ADD_WORKSPACE_COMMAND, CmdArgs::None);
    assert!(app.palette.is_none());
    assert!(app.folder_picker.is_some());
}

/// A slow folder is picked up by the event loop's background pass, which asks for a redraw.
#[test]
fn the_background_pass_picks_up_a_slow_folder() {
    use std::sync::{Arc, Mutex, mpsc};
    let (tx, rx) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(Some(rx)));
    let reader: crate::folder_picker::Reader = Arc::new(move |_: &Path| {
        let rx = gate.lock().unwrap().take();
        if let Some(rx) = rx {
            let _ = rx.recv();
        }
        Ok((vec![crate::folder_picker::Entry::new("late")], false))
    });
    let mut app = empty_app();
    let p = crate::folder_picker::FolderPicker::with_reader(
        Path::new("/slow"),
        Path::new("/home/u"),
        reader,
        Duration::from_millis(10),
    );
    app.folder_picker = Some((p, PickFor::OpenWorkspace));
    assert!(screen(&mut app, 80, 24).contains("reading…"));
    tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.folder_picker.as_ref().unwrap().0.loading() {
        app.dirty = false;
        crate::event_loop::background_pass(&mut app, Instant::now());
        assert!(Instant::now() < deadline, "no answer");
        std::thread::yield_now();
    }
    assert!(app.dirty, "the answer asks for a redraw");
    assert!(screen(&mut app, 80, 24).contains("late/"));
}

/// AC-3: `/ws open <dir>`, `/ws open <x>.vr-workspace`, `/ws add <dir>` and a recent workspace
/// row each give a working workspace, without the open-sessions question.
#[test]
fn an_empty_window_opens_a_workspace_four_ways_without_a_question() {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let (api, web) = (folder(&base, "api"), folder(&base, "web"));
    let file = base.join("team.vr-workspace");
    std::fs::write(
        &file,
        Workspace::from_paths(&[api.clone(), web.clone()])
            .unwrap()
            .0
            .to_toml(&file),
    )
    .unwrap();

    let ways: Vec<(&str, Vec<PathBuf>)> = vec![
        ("/ws open {api}", vec![api.clone()]),
        ("/ws open {file}", vec![api.clone(), web.clone()]),
        ("/ws add {web}", vec![web.clone()]),
    ];
    for (line, want) in ways {
        let mut app = empty_app();
        let line = line
            .replace("{api}", &api.display().to_string())
            .replace("{web}", &web.display().to_string())
            .replace("{file}", &file.display().to_string());
        key(&mut app, KeyCode::F(1));
        typ(&mut app, &line);
        key(&mut app, KeyCode::Enter);
        assert!(app.dialog.is_none(), "{line}: no question");
        assert_eq!(app.workspace.paths(), want, "{line}: {:?}", notices(&app));
        assert_eq!(app.explorer.roots.len(), want.len(), "{line}");
        assert_ne!(app.title(), "vr-ide", "{line}");
        app.open_path(&want[0].join("a.txt")).unwrap();
        close(app);
    }

    // A recent workspace row on the welcome screen.
    let mut app = empty_app();
    app.recent_workspaces.push(vr_config::RecentWorkspace {
        file: None,
        roots: vec![web.clone()],
    });
    draw(&mut app, 120, 40);
    let (r, _) = *app
        .welcome_hits
        .iter()
        .find(|(_, hit)| *hit == WelcomeHit::Recent(0))
        .expect("the recent workspace row");
    click(&mut app, r.x, r.y);
    assert!(app.dialog.is_none());
    assert_eq!(app.workspace.paths(), std::slice::from_ref(&web));
    close(app);
}

/// AC-3: a terminal opened without a folder starts in the home folder, and switching to a
/// workspace then asks the usual question (a terminal would close).
#[test]
fn a_terminal_without_a_folder_starts_in_the_home_folder() {
    let mut app = empty_app();
    app.run_command("terminal.toggle", CmdArgs::None);
    assert_eq!(app.terminal.tabs.len(), 1);
    let home = crate::session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let pid = app.terminal.tabs[0].pid().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let cwd = loop {
        if let Ok(c) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
            break c;
        }
        assert!(Instant::now() < deadline, "no cwd for the shell");
        std::thread::yield_now();
    };
    assert_eq!(cwd, home.canonicalize().unwrap_or(home));
    close(app);
}

/// One way of reaching a feature, driven on the app.
type Step = Box<dyn Fn(&mut App)>;

/// AC-3: features that only work on a project folder say once that one must be added; none
/// panics and none starts anything.
#[test]
fn features_that_need_a_folder_say_so_once() {
    let checks: Vec<(&str, Step)> = vec![
        (
            "search",
            Box::new(|app: &mut App| {
                app.run_command("search.project", CmdArgs::None);
            }),
        ),
        (
            "ai",
            Box::new(|app: &mut App| {
                app.run_command("ai.new", CmdArgs::None);
            }),
        ),
        (
            "/ai",
            Box::new(|app: &mut App| {
                key(app, KeyCode::F(1));
                typ(app, "/ai");
                key(app, KeyCode::Enter);
            }),
        ),
        (
            "/ai tool",
            Box::new(|app: &mut App| {
                app.settings.ai_tools = vec![vr_config::AiTool {
                    name: "sh".into(),
                    command: "/bin/sh".into(),
                    args: Vec::new(),
                    continue_args: Vec::new(),
                    resume_args: Vec::new(),
                }];
                key(app, KeyCode::F(1));
                typ(app, "/ai sh");
                key(app, KeyCode::Enter);
            }),
        ),
        (
            "replace in project",
            Box::new(|app: &mut App| {
                app.run_command("search.replace_project", CmdArgs::None);
            }),
        ),
    ];
    for (what, run) in checks {
        let mut app = empty_app();
        run(&mut app);
        let said: Vec<String> = notices(&app)
            .into_iter()
            .chain(app.palette.as_ref().and_then(|p| p.error.clone()))
            .filter(|n| n.contains(NO_FOLDER))
            .collect();
        assert_eq!(said.len(), 1, "{what}: {:?}", notices(&app));
        assert!(app.ai.sessions.is_empty(), "{what}");
        assert!(app.terminal.tabs.is_empty(), "{what}");
        close(app);
    }
}

/// AC-3: `/run` without a folder works from the home folder, like a new terminal: the line is
/// typed into a terminal started there.
#[test]
fn run_without_a_folder_types_into_a_terminal_in_the_home_folder() {
    let mut app = empty_app();
    key(&mut app, KeyCode::F(1));
    typ(&mut app, "/run echo hi");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.terminal.tabs.len(), 1, "{:?}", notices(&app));
    let home = crate::session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    assert_eq!(app.terminal.tabs[0].cwd.as_deref(), Some(home.as_path()));
    close(app);
}

/// AC-3: the first folder added to an open, empty explorer shows expanded at once; the window
/// remembers that workspace, and an empty one is never listed.
#[test]
fn the_first_folder_fills_the_explorer_and_the_recent_list() {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let api = folder(&base, "api");
    let mut app = empty_app();
    app.remember_workspace();
    assert!(app.recent_workspaces.entries.is_empty());
    app.run_command("explorer.focus", CmdArgs::None);
    draw(&mut app, 80, 24);
    key(&mut app, KeyCode::F(1));
    typ(&mut app, &format!("/ws add {}", api.display()));
    key(&mut app, KeyCode::Enter);
    let rows: Vec<PathBuf> = app.explorer.rows.iter().map(|r| r.path.clone()).collect();
    assert_eq!(rows, [api.clone(), api.join("a.txt")]);
    assert_eq!(
        app.recent_workspaces.entries[0].roots,
        std::slice::from_ref(&api)
    );
    let s = screen(&mut app, 80, 24);
    assert!(s.contains("a.txt"), "{s}");
    assert!(!s.contains(crate::ui::explorer::NO_FOLDER_HINT), "{s}");
    close(app);
}

/// AC-1: the startup steps `main` runs after the first frame (folder watches, file index,
/// git, recent list) and a few loop passes, without a folder.
#[test]
fn the_startup_steps_run_without_a_folder() {
    let mut app = empty_app();
    draw(&mut app, 80, 24);
    app.start_watcher();
    app.watch_root();
    app.start_index();
    app.start_git();
    app.remember_workspace();
    let now = Instant::now();
    for i in 0..3 {
        app.drain_index();
        app.drain_fs_events();
        app.tick(now + Duration::from_secs(i));
        draw(&mut app, 120, 40);
    }
    assert!(crate::git::status_label(&app).is_none());
    assert!(app.workspace.is_empty());
    close(app);
}

/// AC-3: without a folder the explorer has nowhere to create, paste or move to: new file /
/// folder say so once and open no prompt, so nothing lands in the process's own folder.
#[test]
fn new_entries_without_a_folder_say_so_and_create_nothing() {
    for name in [
        "explorer.new_file",
        "explorer.new_folder",
        "explorer.new",
        "explorer.paste",
    ] {
        let mut app = empty_app();
        app.run_command("explorer.focus", CmdArgs::None);
        if name == "explorer.paste" {
            // Something remembered from before (it cannot be, but the paste target is what
            // matters): the paste is refused for want of a folder.
            app.explorer.copied = vec![PathBuf::from("/etc/hostname")];
        }
        app.run_command(name, CmdArgs::None);
        assert!(app.dialog.is_none(), "{name}: no prompt");
        let said = notices(&app)
            .iter()
            .filter(|n| n.contains(NO_FOLDER))
            .count();
        assert_eq!(said, 1, "{name}: {:?}", notices(&app));
        close(app);
    }
}

/// QC D-1: without a folder no go-to-file index is built, so no empty "go to file:" warning
/// sits in front of the real notices; an index error without text never makes a notice.
#[test]
fn an_empty_start_builds_no_index_and_shows_no_notice() {
    let mut app = empty_app();
    app.start_index();
    assert!(app.index_rx.is_none(), "no index build without a folder");
    crate::commands::palette::open_files(&mut app);
    for _ in 0..3 {
        app.drain_index();
    }
    assert!(notices(&app).is_empty(), "{:?}", notices(&app));
    close(app);

    let mut app = empty_app();
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(vr_fs::IndexMsg::Error(String::new())).unwrap();
    app.index_rx = Some(rx);
    app.drain_index();
    assert!(app.index_rx.is_none());
    assert!(notices(&app).is_empty(), "{:?}", notices(&app));
    close(app);
}

/// Review minor 1: one helper says "<what>: add a workspace folder first" once and tells the
/// caller to stop; with a folder it says nothing.
#[test]
fn needs_folder_says_so_once_only_without_a_folder() {
    let mut app = empty_app();
    assert!(app.needs_folder("Search in Project"));
    assert_eq!(
        notices(&app),
        vec![format!("Search in Project: {NO_FOLDER}")]
    );
    close(app);

    let tmp = tempfile::tempdir().unwrap();
    let mut app = empty_app();
    app.add_root_checked(&folder(tmp.path(), "proj"))
        .unwrap()
        .unwrap();
    assert!(!app.needs_folder("AI"));
    assert!(notices(&app).iter().all(|n| !n.contains(NO_FOLDER)));
    close(app);
}

/// Review minor 2: rename, move and trash refuse with the no-folder message before any path
/// check, even when handed a real folder and file, and leave the file where it is.
#[test]
fn rename_move_and_trash_without_a_folder_refuse_with_the_no_folder_message() {
    use crate::ui::dialog::{DialogWidget, PromptDialog};
    let tmp = tempfile::tempdir().unwrap();
    let proj = folder(tmp.path(), "proj");
    let file = proj.join("a.txt");
    let widget = || DialogWidget::Prompt(PromptDialog::new("t", "t", ""));

    let mut app = empty_app();
    app.trash = Box::new(vr_fs::FakeTrash::new(tmp.path().join("trash")));
    let r = crate::commands::explorer::rename_in(&mut app, &proj, &file, "b.txt");
    assert_eq!(r, Err(NO_FOLDER.to_string()));
    assert!(file.exists() && !proj.join("b.txt").exists());

    crate::commands::explorer::answer_trash(&mut app, std::slice::from_ref(&file));
    assert!(file.exists());
    assert!(
        notices(&app).iter().any(|n| n.contains(NO_FOLDER)),
        "{:?}",
        notices(&app)
    );
    app.notices.clear();

    crate::commands::explorer::answer_move(&mut app, widget(), vec![file.clone()], "sub");
    assert!(file.exists());
    close(app);
}

/// Review re-check round 1: an empty window starts no index, but the first folder opened in
/// it is indexed as on a normal start (the status bar's file count, go to file).
#[test]
fn the_first_folder_in_an_empty_window_is_indexed() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = empty_app();
    app.start_index();
    assert!(app.index_rx.is_none(), "no index build without a folder");
    app.add_root_checked(&folder(tmp.path(), "proj"))
        .unwrap()
        .unwrap();
    assert!(
        app.index_rx.is_some(),
        "the first folder starts an index build"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.index_rx.is_some() {
        assert!(Instant::now() < deadline, "index never finished");
        std::thread::sleep(Duration::from_millis(5));
        app.drain_index();
    }
    assert!(app.file_index.is_some());
    assert!(notices(&app).iter().all(|n| !n.starts_with("go to file")));
    close(app);
}
