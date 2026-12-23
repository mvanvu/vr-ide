//! Multi-root workspace UI (W-2): the explorer's root nodes, confinement of file operations
//! to their root, the root menu, status bar / welcome roots, the terminal root pick, the
//! recent workspaces on the welcome screen and the W-1 review follow-ups.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use vr_config::{Keymap, Settings};

use crate::app::{App, Focus};
use crate::clipboard::MemoryClipboard;
use crate::commands::CmdArgs;
use crate::workspace::Workspace;

/// Folders `names` (each holding `files`) under one temp dir.
fn folders(spec: &[(&str, &[(&str, &str)])]) -> (tempfile::TempDir, Vec<PathBuf>) {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let mut roots = Vec::new();
    for (name, files) in spec {
        let root = base.join(name);
        std::fs::create_dir_all(&root).unwrap();
        for (rel, body) in *files {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        roots.push(root);
    }
    (d, roots)
}

fn ws_app(roots: &[PathBuf]) -> App {
    let (ws, _refused) = Workspace::from_paths(roots).unwrap();
    let mut app = App::with_workspace(
        ws,
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.enter_settle = Duration::ZERO;
    app.enter_repeat_gap = Duration::ZERO;
    app
}

/// `ws_app` with the explorer shown, loaded and focused.
fn explorer_app(roots: &[PathBuf]) -> App {
    let mut app = ws_app(roots);
    app.run_command("explorer.focus", CmdArgs::None);
    app
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::render(f, app)).unwrap();
    t
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

/// Explorer rows as "  name" lines (two spaces per level).
fn tree(app: &App) -> Vec<String> {
    app.explorer
        .rows
        .iter()
        .map(|r| format!("{}{}", "  ".repeat(r.depth), r.name()))
        .collect()
}

fn notices(app: &App) -> String {
    app.notices
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Puts the explorer cursor on the row of `path`.
fn select(app: &mut App, path: &Path) {
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.path == path)
        .unwrap_or_else(|| panic!("no row {}: {:?}", path.display(), tree(app)));
    app.explorer.cursor = i;
    app.explorer.selected.clear();
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

/// Right click on the explorer row of `path` (drawn at 80x24 first).
fn right_click(app: &mut App, path: &Path) {
    draw(app, 80, 24);
    let i = app
        .explorer
        .rows
        .iter()
        .position(|r| r.path == path)
        .unwrap();
    let a = app.explorer.area;
    let y = a.y + (i - app.explorer.drawn_top) as u16;
    mouse(app, MouseEventKind::Down(MouseButton::Right), a.x + 2, y);
    mouse(app, MouseEventKind::Up(MouseButton::Right), a.x + 2, y);
}

fn menu_labels(app: &App) -> Vec<(String, bool)> {
    let m = app.explorer.menu.as_ref().expect("menu open");
    m.items
        .iter()
        .map(|i| (i.label.to_string(), i.enabled))
        .collect()
}

fn choose_menu(app: &mut App, label: &str) {
    let m = app.explorer.menu.as_ref().expect("menu open");
    let i = m.items.iter().position(|i| i.label == label).unwrap();
    let (x, y) = (m.area.x + 2, m.area.y + 1 + i as u16);
    mouse(app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(app, MouseEventKind::Up(MouseButton::Left), x, y);
}

// ---- explorer: one node per root ------------------------------------------------------------

#[test]
fn explorer_shows_one_expandable_node_per_root() {
    let (_d, roots) = folders(&[
        ("api", &[("src/main.rs", ""), ("Cargo.toml", "")]),
        ("web", &[("index.html", "")]),
    ]);
    let mut app = explorer_app(&roots);
    assert_eq!(
        tree(&app),
        ["api", "  src", "  Cargo.toml", "web", "  index.html"]
    );
    // A root collapses and expands like a folder (Left / Enter on its row).
    select(&mut app, &roots[1]);
    key(&mut app, KeyCode::Left);
    assert_eq!(tree(&app), ["api", "  src", "  Cargo.toml", "web"]);
    key(&mut app, KeyCode::Enter);
    assert_eq!(tree(&app).last().unwrap(), "  index.html");
    // Left on a child goes to its root row.
    let i = tree(&app).len() - 1;
    app.explorer.cursor = i;
    key(&mut app, KeyCode::Left);
    assert_eq!(app.explorer.current().unwrap().path, roots[1]);
    // One root collapses and expands the same way.
    let (_d1, one) = folders(&[("solo", &[("a.txt", "")])]);
    let mut app = explorer_app(&one);
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Left);
    assert_eq!(tree(&app), ["solo"]);
    key(&mut app, KeyCode::Right);
    assert_eq!(tree(&app), ["solo", "  a.txt"]);
}

// ---- explorer: operations stay in their root (AC-W5) ------------------------------------------

#[test]
fn move_between_roots_is_refused_and_copy_works() {
    let (_d, roots) = folders(&[
        ("api", &[("a.txt", "A\n"), ("src/b.rs", "")]),
        ("web", &[("www/index.html", "")]),
    ]);
    let (api, web) = (roots[0].clone(), roots[1].clone());
    let mut app = explorer_app(&roots);
    // Cut in api, paste on web's root row: refused, the file stays.
    select(&mut app, &api.join("a.txt"));
    app.run_command("explorer.cut", CmdArgs::None);
    select(&mut app, &web);
    app.run_command("explorer.paste", CmdArgs::None);
    assert!(api.join("a.txt").is_file());
    assert!(!web.join("a.txt").exists());
    let n = notices(&app);
    assert!(n.contains("between workspace folders"), "{n}");
    // The Move prompt with a folder of the other root (typed as shown: `web/www`): refused.
    select(&mut app, &api.join("a.txt"));
    app.run_command("explorer.move", CmdArgs::None);
    let d = app.dialog.as_mut().expect("move prompt");
    if let crate::ui::dialog::DialogWidget::Prompt(p) = &mut d.widget {
        p.input.set("web/www");
    }
    key(&mut app, KeyCode::Enter);
    assert!(api.join("a.txt").is_file());
    assert!(!web.join("www/a.txt").exists());
    let err = match app.dialog.as_ref().map(|d| &d.widget) {
        Some(crate::ui::dialog::DialogWidget::Prompt(p)) => p.error.clone().unwrap_or_default(),
        _ => notices(&app),
    };
    assert!(err.contains("between workspace folders"), "{err}");
    key(&mut app, KeyCode::Esc);
    // Inside its own root the Move prompt takes `api/src`.
    select(&mut app, &api.join("a.txt"));
    app.run_command("explorer.move", CmdArgs::None);
    let d = app.dialog.as_mut().expect("move prompt");
    if let crate::ui::dialog::DialogWidget::Prompt(p) = &mut d.widget {
        p.input.set("api/src");
    }
    key(&mut app, KeyCode::Enter);
    assert!(api.join("src/a.txt").is_file(), "{}", notices(&app));
    // Copy from api into web's folder works.
    select(&mut app, &api.join("src/b.rs"));
    app.run_command("explorer.copy", CmdArgs::None);
    select(&mut app, &web.join("www"));
    app.run_command("explorer.paste", CmdArgs::None);
    assert!(web.join("www/b.rs").is_file(), "{}", notices(&app));
    assert!(api.join("src/b.rs").is_file());
    // Rename and trash act inside the root of the row.
    select(&mut app, &web.join("www/b.rs"));
    app.run_command("explorer.rename", CmdArgs::None);
    let d = app.dialog.as_mut().expect("rename prompt");
    if let crate::ui::dialog::DialogWidget::Prompt(p) = &mut d.widget {
        p.input.set("c.rs");
    }
    key(&mut app, KeyCode::Enter);
    assert!(web.join("www/c.rs").is_file(), "{}", notices(&app));
    let held = tempfile::tempdir().unwrap();
    app.trash = Box::new(vr_fs::FakeTrash::new(held.path()));
    select(&mut app, &web.join("www/c.rs"));
    app.run_command("explorer.delete", CmdArgs::None);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Enter);
    assert!(!web.join("www/c.rs").exists(), "{}", notices(&app));
    // A root row is never renamed, moved or trashed.
    select(&mut app, &web);
    app.run_command("explorer.rename", CmdArgs::None);
    assert!(app.dialog.is_none());
    assert!(web.is_dir());
}

#[test]
fn each_root_hides_what_its_own_gitignore_lists() {
    let (_d, roots) = folders(&[
        (
            "api",
            &[
                (".gitignore", "secret.txt\n"),
                ("secret.txt", ""),
                ("x.rs", ""),
            ],
        ),
        ("web", &[("secret.txt", ""), (".env", "")]),
    ]);
    let mut app = explorer_app(&roots);
    // Hidden and ignored files are shown by default (ignored ones dimmed).
    let all = [
        "api",
        "  .gitignore",
        "  secret.txt",
        "  x.rs",
        "web",
        "  .env",
        "  secret.txt",
    ];
    assert_eq!(tree(&app), all);
    // The toggle applies to every root, each with its own rules.
    app.run_command("explorer.toggle_ignored", CmdArgs::None);
    assert_eq!(
        tree(&app),
        [
            "api",
            "  .gitignore",
            "  x.rs",
            "web",
            "  .env",
            "  secret.txt"
        ]
    );
    app.run_command("explorer.toggle_ignored", CmdArgs::None);
    assert_eq!(tree(&app), all);
    let ignored: Vec<String> = app
        .explorer
        .rows
        .iter()
        .filter(|r| r.ignored)
        .map(|r| app.display_path(&r.path))
        .collect();
    assert_eq!(ignored, ["api/secret.txt"]);
}

// ---- explorer: missing roots and Remove Folder ------------------------------------------------

#[test]
fn a_missing_root_is_listed_and_the_root_menu_removes_it_without_touching_files() {
    let (d, roots) = folders(&[("api", &[("a.txt", "A\n")]), ("web", &[("b.txt", "B\n")])]);
    let gone = d.path().canonicalize().unwrap().join("gone");
    let mut all = roots.clone();
    all.push(gone.clone());
    let mut app = explorer_app(&all);
    let last = app.explorer.rows.last().unwrap().clone();
    assert_eq!((last.path.clone(), last.missing), (gone.clone(), true));
    let t = draw(&mut app, 80, 24);
    let screen = format!("{}", t.backend());
    assert!(screen.contains("gone (missing)"), "{screen}");
    // The root row's menu: New and Paste as on any root, plus Remove Folder.
    right_click(&mut app, &gone);
    let items = menu_labels(&app);
    assert!(
        items.contains(&("Remove Folder from Workspace".to_string(), true)),
        "{items:?}"
    );
    assert!(items.contains(&("Delete".to_string(), false)), "{items:?}");
    choose_menu(&mut app, "Remove Folder from Workspace");
    assert_eq!(app.workspace.paths(), roots);
    assert_eq!(tree(&app), ["api", "  a.txt", "web", "  b.txt"]);
    // A root that exists: removed from the workspace, nothing on disk changes, an open tab
    // of it stays.
    app.open_path(&roots[1].join("b.txt")).unwrap();
    right_click(&mut app, &roots[1]);
    choose_menu(&mut app, "Remove Folder from Workspace");
    assert_eq!(app.workspace.paths(), [roots[0].clone()]);
    assert_eq!(
        std::fs::read_to_string(roots[1].join("b.txt")).unwrap(),
        "B\n"
    );
    assert_eq!(app.docs.len(), 1);
    assert_eq!(tree(&app), ["api", "  a.txt"]);
    // The last root has no Remove item (D241).
    right_click(&mut app, &roots[0]);
    assert!(
        !menu_labels(&app)
            .iter()
            .any(|(l, _)| l.starts_with("Remove Folder")),
        "{:?}",
        menu_labels(&app)
    );
}

// ---- recent workspaces on the welcome screen and the removed workspace commands ---------------

use crate::ui::welcome::WelcomeHit;
use vr_config::{RecentWorkspace, RecentWorkspaces};

fn screen(app: &mut App, w: u16, h: u16) -> String {
    let t = draw(app, w, h);
    let buf = t.backend().buffer();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A welcome app on `api` with a recent list of the open workspace and the folder `web`
/// (kept in `recent.toml`), the list brought in by a tick.
fn section_app() -> (tempfile::TempDir, Vec<PathBuf>, PathBuf, App) {
    let (d, roots) = folders(&[("api", &[("a.txt", "A\n")]), ("web", &[("b.txt", "B\n")])]);
    let mut app = ws_app(&roots[..1]);
    let file = d.path().join("recent.toml");
    let list = RecentWorkspaces {
        entries: vec![
            app.workspace.recent_entry(),
            RecentWorkspace {
                file: None,
                roots: vec![roots[1].clone()],
            },
        ],
    };
    list.save(&file).unwrap();
    app.recent_workspaces = list;
    app.recent_workspaces_file = Some(file.clone());
    app.tick(Instant::now());
    (d, roots, file, app)
}

fn wait_roots(app: &mut App, want: &[PathBuf]) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.workspace.paths() != want {
        app.drain_ws_job();
        assert!(Instant::now() < deadline, "{:?}", app.workspace.paths());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn picker_for_add(app: &App) -> bool {
    matches!(
        app.folder_picker,
        Some((_, crate::folder_picker::PickFor::AddWorkspace))
    )
}

/// Left click on the welcome hit for `entry`.
fn click_workspace_line(app: &mut App, entry: &RecentWorkspace) {
    draw(app, 100, 30);
    let (r, _) = app
        .welcome_hits
        .iter()
        .find(|(_, h)| *h == WelcomeHit::Workspace(entry.clone()))
        .cloned()
        .unwrap_or_else(|| panic!("no hit for {entry:?}: {:?}", app.welcome_hits));
    mouse(app, MouseEventKind::Down(MouseButton::Left), r.x, r.y);
    mouse(app, MouseEventKind::Up(MouseButton::Left), r.x, r.y);
}

/// The welcome lists the recent workspaces one per line, the open one marked and not clickable.
#[test]
fn the_welcome_lists_the_recent_workspaces_with_the_open_one_marked() {
    let (_d, roots, _f, mut app) = section_app();
    let s = screen(&mut app, 100, 30);
    assert!(s.contains("WORKSPACES"), "{s}");
    assert!(s.contains("● api"), "{s}");
    assert!(s.contains("  web"), "{s}");
    assert!(
        app.explorer.rows.iter().all(|r| r.ssh.is_none()),
        "the explorer has no workspace rows"
    );
    let entries: Vec<_> = app
        .welcome_hits
        .iter()
        .filter_map(|(_, h)| match h {
            WelcomeHit::Workspace(e) => Some(e.roots.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(entries, [vec![roots[1].clone()]], "only the other one");
}

/// A recent list longer than the room shows `+N more` on the label.
#[test]
fn a_long_recent_workspace_list_is_cut_with_a_count() {
    let (d, roots, _f, mut app) = section_app();
    for i in 0..8 {
        let extra = d.path().join(format!("extra{i}"));
        std::fs::create_dir_all(&extra).unwrap();
        app.recent_workspaces.entries.push(RecentWorkspace {
            file: None,
            roots: vec![extra],
        });
    }
    app.tick(Instant::now());
    let s = screen(&mut app, 100, 40);
    assert!(s.contains("+5 more"), "{s}");
    let _ = roots;
}

/// A missing folder is dim with `(missing)`, and a click on it opens nothing.
#[test]
fn a_missing_recent_workspace_is_marked_and_does_not_open() {
    let (d, roots, _f, mut app) = section_app();
    let gone = RecentWorkspace {
        file: None,
        roots: vec![d.path().join("gone")],
    };
    app.recent_workspaces.entries.push(gone.clone());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.tick(Instant::now());
        if app.ws_list.entries.iter().any(|e| e.missing) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let s = screen(&mut app, 100, 30);
    assert!(s.contains("gone (missing)"), "{s}");
    click_workspace_line(&mut app, &gone);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !notices(&app).contains("is missing") {
        app.tick(Instant::now());
        assert!(Instant::now() < deadline, "{}", notices(&app));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.workspace.paths(), roots[..1]);
}

/// A click on another workspace's line replaces the open workspace.
#[test]
fn a_click_on_a_recent_workspace_line_opens_it() {
    let (_d, roots, _f, mut app) = section_app();
    let other = app.recent_workspaces.entries[1].clone();
    click_workspace_line(&mut app, &other);
    wait_roots(&mut app, &roots[1..]);
}

/// The click carries the entry: a list that changed between the draw and the click opens
/// what was drawn, or nothing when it is gone.
#[test]
fn a_click_after_the_list_changed_opens_the_drawn_entry_or_nothing() {
    let (_d, roots, _f, mut app) = section_app();
    let other = app.recent_workspaces.entries[1].clone();
    draw(&mut app, 100, 30);
    let (r, hit) = app
        .welcome_hits
        .iter()
        .find(|(_, h)| matches!(h, WelcomeHit::Workspace(_)))
        .cloned()
        .unwrap();
    assert_eq!(hit, WelcomeHit::Workspace(other));
    app.recent_workspaces.entries.remove(1);
    app.tick(Instant::now());
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x, r.y);
    assert_eq!(app.workspace.paths(), roots[..1]);
    assert!(!app.ws_sync.rechecking());
}

/// Adding a folder that is already open says so in an info notice and changes nothing.
#[test]
fn adding_a_folder_that_is_already_open_only_shows_a_notice() {
    let (_d, roots, _f, mut app) = section_app();
    app.add_workspace_action();
    assert!(picker_for_add(&app));
    app.answer_folder_picker(crate::folder_picker::PickOutcome::Picked(roots[0].clone()));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !notices(&app).contains("already in the workspace") {
        app.drain_ws_job();
        assert!(Instant::now() < deadline, "{}", notices(&app));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        app.notices
            .iter()
            .all(|n| n.level == crate::app::NoticeLevel::Info)
    );
    assert_eq!(app.workspace.paths(), roots[..1]);
}

/// A root row's menu offers Add Folder to Workspace…; Remove only with several roots.
#[test]
fn the_root_menu_adds_a_folder_through_the_picker() {
    let (_d, roots, _f, mut app) = section_app();
    app.run_command("explorer.focus", CmdArgs::None);
    right_click(&mut app, &roots[0]);
    let labels = menu_labels(&app);
    assert!(
        labels
            .iter()
            .any(|(l, e)| l == "Add Folder to Workspace…" && *e),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|(l, _)| l.starts_with("Remove Folder")),
        "{labels:?}"
    );
    choose_menu(&mut app, "Add Folder to Workspace…");
    assert!(picker_for_add(&app));
}

/// AC-WS3: the workspace palette commands, the `/ws` commands and shift+f1 are gone.
#[test]
fn the_workspace_commands_are_gone() {
    let (_d, roots) = folders(&[("api", &[])]);
    let mut app = ws_app(&roots);
    assert!(
        crate::commands::registry::all_commands()
            .iter()
            .all(|c| !c.name.starts_with("workspace.")),
        "a workspace.* command is still registered"
    );
    key(&mut app, KeyCode::F(1));
    typ(&mut app, "Workspace");
    let p = app.palette.as_ref().expect("palette open");
    assert!(
        p.items.iter().all(|i| !i.title.starts_with("Workspace")),
        "{:?}",
        p.items.iter().map(|i| &i.title).collect::<Vec<_>>()
    );
    key(&mut app, KeyCode::Esc);
    for input in [
        "/ws",
        "/ws add x",
        "/ws open x",
        "/ws save",
        "/ws remove",
        "/ws recent",
    ] {
        assert!(
            crate::commands::slash::lookup(input).is_none(),
            "{input} is still a command"
        );
        assert!(crate::commands::slash::parse(crate::i18n::Lang::En, input).is_err());
    }
    let (keymap, _) = Keymap::load(None);
    assert!(
        keymap
            .bindings()
            .all(|(_, _, cmd)| !cmd.starts_with("workspace.")),
        "a key still runs a workspace.* command"
    );
    assert_eq!(app.display_key("workspace.add_workspace"), None);
}

// ---- terminal: the root a new terminal starts in (AC-W6) ----------------------------------------

fn use_sh(app: &mut App) {
    app.terminal.shell = Some(PathBuf::from("/bin/sh"));
    app.terminal.env = vec![
        ("PS1".into(), "$ ".into()),
        ("ENV".into(), "/dev/null".into()),
    ];
}

/// Waits until the active terminal's screen satisfies `ok`.
fn wait_screen(app: &App, ok: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let tab = &app.terminal.tabs[app.terminal.active];
        let s = tab.screen_text();
        if ok(&s) {
            return s;
        }
        assert!(Instant::now() < deadline, "screen:\n{s}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// D291: the palette lists no Terminal: New / Close; the tab bar's '+' starts the shell in the
/// active file's root (no pick list), ctrl+` the first terminal likewise.
#[test]
fn the_plus_button_starts_a_terminal_in_the_active_files_root() {
    let (_d, roots) = folders(&[
        ("rootA", &[("a.txt", "a\n")]),
        ("rootB", &[("f.txt", "x\n")]),
    ]);
    let mut app = ws_app(&roots);
    use_sh(&mut app);
    app.keyboard_enhanced = true;
    key(&mut app, KeyCode::F(1));
    typ(&mut app, "Terminal");
    let titles: Vec<String> = app
        .palette
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.title.clone())
        .collect();
    assert!(
        titles
            .iter()
            .all(|t| !t.contains("New Terminal") && !t.contains("Close Terminal")),
        "{titles:?}"
    );
    key(&mut app, KeyCode::Esc);
    let pwd_of_active = |app: &mut App| {
        draw(app, 120, 30);
        wait_screen(app, |s| s.contains('$'));
        typ(app, "pwd\n");
        wait_screen(app, |s| s.contains("/root"))
    };
    app.open_path(&roots[1].join("f.txt")).unwrap();
    draw(&mut app, 120, 30);
    crate::terminal_tests::ctrl_backtick(&mut app);
    assert_eq!(app.terminal.tabs.len(), 1);
    let s = pwd_of_active(&mut app);
    assert!(s.contains("rootB") && !s.contains("rootA"), "{s}");
    // The file of rootA active, then '+'.
    app.open_path(&roots[0].join("a.txt")).unwrap();
    draw(&mut app, 120, 30);
    let bar = crate::ui::terminal_view::tab_bar(&app, app.layout.terminal.width);
    let plus = app.layout.terminal.x + bar.plus.expect("the + is drawn");
    let y = app.layout.terminal.y;
    crate::terminal_tests::click(&mut app, plus + 1, y);
    assert_eq!(app.terminal.tabs.len(), 2);
    assert_eq!(app.terminal.active, 1);
    assert_eq!(app.focus, Focus::Terminal);
    let s = pwd_of_active(&mut app);
    assert!(s.contains("rootA") && !s.contains("rootB"), "{s}");
    crate::commands::terminal::shutdown(&mut app);
}

#[test]
fn terminal_and_relative_paths_skip_a_missing_first_root() {
    let (d, roots) = folders(&[("api", &[])]);
    let gone = d.path().canonicalize().unwrap().join("gone");
    let app = ws_app(&[gone.clone(), roots[0].clone()]);
    assert_eq!(app.workspace.paths(), [gone, roots[0].clone()]);
    assert_eq!(
        app.active_root().unwrap().local_path(),
        Some(roots[0].as_path())
    );
}

// ---- W-1 review follow-ups --------------------------------------------------------------------

fn wait_search(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        app.drain_search();
        if !app.search.running() && !app.search.busy() {
            return;
        }
        assert!(Instant::now() < deadline, "search did not finish");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Results shown for the old workspace whose query field was edited since (so they are not
/// searched again) are dropped when another workspace opens.
#[test]
fn open_workspace_drops_results_of_the_old_roots() {
    let (_d, roots) = folders(&[("a", &[("x.rs", "foo\n")]), ("b", &[("y.rs", "foo\n")])]);
    let mut app = ws_app(&roots[..1]);
    crate::app_tests::run(&mut app, "search.project");
    typ(&mut app, "foo");
    key(&mut app, KeyCode::Enter);
    wait_search(&mut app);
    assert_eq!(app.search.groups.len(), 1);
    // Edited, not searched: the field no longer holds the shown query.
    typ(&mut app, "x");
    let (ws, _) = Workspace::from_paths(&roots[1..]).unwrap();
    app.open_workspace(ws);
    assert_eq!(app.workspace.paths(), roots[1..]);
    assert!(app.search.groups.is_empty(), "stale results kept");
    assert!(!app.search.running());
    assert_eq!(app.search.query, None);
}

#[test]
fn a_root_with_a_non_utf8_name_is_refused_for_folders_and_lists() {
    use std::os::unix::ffi::OsStrExt;
    let (d, roots) = folders(&[("api", &[])]);
    let odd = d
        .path()
        .canonicalize()
        .unwrap()
        .join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    std::fs::create_dir(&odd).unwrap();
    // Add Folder refuses it.
    let mut app = ws_app(&roots);
    let e = app
        .add_root_checked(&odd)
        .expect("checked in time")
        .unwrap_err();
    assert!(e.to_string().contains("not UTF-8"), "{e}");
    assert_eq!(app.workspace.len(), 1);
    // A workspace that holds one (CLI): the recent list skips it.
    let mut app = ws_app(&[roots[0].clone(), odd.clone()]);
    app.recent_workspaces_file = Some(d.path().join("recent.toml"));
    app.remember_workspace();
    assert!(notices(&app).contains("not listed"), "{}", notices(&app));
    assert!(!notices(&app).contains("cannot write"), "{}", notices(&app));
    assert!(app.recent_workspaces.entries.is_empty());
}

/// A check that outlasts the wait: the window closes, the result comes in later.
#[test]
fn add_folder_checks_run_off_the_ui_thread() {
    let (d, roots) = folders(&[("api", &[]), ("web", &[])]);
    let mut app = ws_app(&roots[..1]);
    // The gate holds the worker until released, so the check outlasts the zero wait on every run.
    let (hold, first_gate) = std::sync::mpsc::channel();
    app.ws_check_gate = Some(first_gate);
    app.ws_job_wait = Duration::ZERO;
    assert!(app.add_root_checked(&roots[1]).is_none(), "answered later");
    hold.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.workspace.len() < 2 {
        assert!(Instant::now() < deadline, "{}", notices(&app));
        std::thread::sleep(Duration::from_millis(5));
        app.drain_ws_job();
    }
    assert!(notices(&app).contains("added web"), "{}", notices(&app));
    // A refusal that comes late is a notice. The gate holds the worker until released, so
    // the check is slower than the wait on every run.
    let (release, gate) = std::sync::mpsc::channel();
    app.ws_check_gate = Some(gate);
    assert!(app.add_root_checked(&d.path().join("none")).is_none());
    assert!(
        app.ws_job.is_some(),
        "the call returns while the check runs"
    );
    assert!(
        notices(&app).contains("waiting for the file system"),
        "{}",
        notices(&app)
    );
    assert!(
        !notices(&app).contains("does not exist"),
        "{}",
        notices(&app)
    );
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.ws_job.is_some() {
        assert!(Instant::now() < deadline, "{}", notices(&app));
        std::thread::sleep(Duration::from_millis(5));
        app.drain_ws_job();
    }
    assert!(
        notices(&app).contains("does not exist"),
        "{}",
        notices(&app)
    );
}

/// A FIFO named like a workspace file never blocks Open Workspace.
#[test]
fn opening_a_fifo_as_a_workspace_file_is_refused() {
    let (d, roots) = folders(&[("api", &[])]);
    let fifo = d.path().join("x.vr-workspace");
    let ok = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("mkfifo not available; skipped");
        return;
    }
    let mut app = ws_app(&roots);
    let t0 = Instant::now();
    let entry = vr_config::RecentWorkspace {
        file: Some(fifo.clone()),
        roots: Vec::new(),
    };
    let e = crate::commands::welcome_ws::open_entry(&mut app, &entry).unwrap_err();
    assert!(t0.elapsed() < crate::git_tests::NO_WAIT);
    assert!(e.contains("not a regular file"), "{e}");
    assert_eq!(app.workspace.paths(), roots);
}

// ---- snapshots: explorer with several roots and the status bar ---------------------------------

/// `api` (with src/ open), `web`, and `docs` gone from disk; web/src/app.ts open.
fn snapshot_app() -> (tempfile::TempDir, App) {
    let (d, roots) = folders(&[
        (
            "api",
            &[
                ("src/main.rs", "fn main() {}\n"),
                ("src/lib.rs", "\n"),
                ("Cargo.toml", "[package]\n"),
            ],
        ),
        (
            "web",
            &[
                ("src/app.ts", "export const app = 1;\n"),
                ("index.html", "\n"),
            ],
        ),
    ]);
    let gone = d.path().canonicalize().unwrap().join("docs");
    let mut all = roots.clone();
    all.push(gone);
    let mut app = explorer_app(&all);
    app.open_path(&roots[1].join("src/app.ts")).unwrap();
    app.run_command("explorer.reveal", CmdArgs::None);
    app.notices.clear();
    (d, app)
}

#[test]
fn status_bar_shows_the_root_name_with_several_roots() {
    let (_d, mut app) = snapshot_app();
    let t = draw(&mut app, 120, 40);
    let text = format!("{}", t.backend());
    let status = text.lines().last().unwrap();
    assert!(status.contains("web/src/app.ts"), "{status}");
}

#[test]
fn render_multi_root_explorer() {
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let (_d, mut app) = snapshot_app();
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("render_multi_root_explorer_{w}x{h}"), t.backend());
    }
}

// ---- W-2 review round 1: pending workspace jobs ------------------------------------------

/// A job that answers only when the returned sender is used (or dropped).
fn held_job(
    app: &mut App,
    what: &str,
    done: impl FnOnce() -> crate::app_workspace::JobDone + Send + 'static,
) -> std::sync::mpsc::Sender<()> {
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let r = app.run_ws_job(what.to_string(), move || {
        let _ = wait.recv();
        done()
    });
    assert!(r.is_none(), "the job must still be pending");
    go
}

/// A pending job replaced by a new one is named in a notice, never dropped in silence.
#[test]
fn a_replaced_workspace_job_is_named_in_a_notice() {
    let (_d, roots) = folders(&[("api", &[]), ("web", &[])]);
    let mut app = ws_app(&roots[..1]);
    app.ws_job_wait = Duration::ZERO;
    let web = roots[1].clone();
    let _first = held_job(
        &mut app,
        "Open Workspace /mnt/team.vr-workspace",
        move || crate::app_workspace::JobDone::Add(Ok(web)),
    );
    let _second = held_job(&mut app, "Add Folder /x", || {
        crate::app_workspace::JobDone::Add(Ok(PathBuf::from("/nonexistent")))
    });
    let n = notices(&app);
    assert!(
        n.contains("Open Workspace /mnt/team.vr-workspace cancelled by Add Folder /x"),
        "{n}"
    );
}

/// A late answer waits while a dialog (or the palette) is open and is applied after.
#[test]
fn a_late_workspace_answer_waits_for_the_open_dialog() {
    let (_d, roots) = folders(&[("api", &[("a.txt", "A\n")]), ("web", &[])]);
    let mut app = explorer_app(&roots[..1]);
    app.ws_job_wait = Duration::ZERO;
    let web = roots[1].clone();
    let go = held_job(&mut app, "Add Folder web", move || {
        crate::app_workspace::JobDone::Add(Ok(web))
    });
    // The user starts a Rename and types a name.
    select(&mut app, &roots[0].join("a.txt"));
    app.run_command("explorer.rename", CmdArgs::None);
    let d = app.dialog.as_mut().expect("rename prompt");
    if let crate::ui::dialog::DialogWidget::Prompt(p) = &mut d.widget {
        p.input.set("b.txt");
    }
    go.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    // The answer has come in, but the prompt stays as it was.
    while app.ws_job.as_ref().is_some_and(|j| !j.has_answer()) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        app.drain_ws_job();
    }
    for _ in 0..3 {
        app.drain_ws_job();
    }
    assert_eq!(app.workspace.len(), 1, "applied under the dialog");
    match app.dialog.as_ref().map(|d| &d.widget) {
        Some(crate::ui::dialog::DialogWidget::Prompt(p)) => assert_eq!(p.input.text(), "b.txt"),
        _ => panic!("the rename prompt was replaced"),
    }
    // The prompt is answered; the held result is applied on the next pass.
    key(&mut app, KeyCode::Enter);
    assert!(roots[0].join("b.txt").is_file(), "{}", notices(&app));
    app.drain_ws_job();
    assert_eq!(app.workspace.len(), 2, "{}", notices(&app));
    assert!(app.ws_job.is_none());
    // The same holds for the palette.
    let (_d2, more) = folders(&[("lib", &[])]);
    let lib = more[0].clone();
    let go = held_job(&mut app, "Add Folder lib", move || {
        crate::app_workspace::JobDone::Add(Ok(lib))
    });
    app.run_command("app.palette", CmdArgs::None);
    assert!(app.palette.is_some());
    go.send(()).unwrap();
    while app.ws_job.as_ref().is_some_and(|j| !j.has_answer()) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        app.drain_ws_job();
    }
    app.drain_ws_job();
    assert_eq!(app.workspace.len(), 2);
    assert!(app.palette.is_some());
    key(&mut app, KeyCode::Esc);
    app.drain_ws_job();
    assert_eq!(app.workspace.len(), 3, "{}", notices(&app));
}

/// A folder link into another root is that other root for moves (D292); a copy still works.
#[test]
fn moving_into_a_folder_link_to_another_root_is_refused() {
    let (_d, roots) = folders(&[
        ("api", &[("x.txt", "X\n"), ("y.txt", "Y\n")]),
        ("web", &[("sub/keep", "")]),
    ]);
    let (api, web) = (roots[0].clone(), roots[1].clone());
    std::os::unix::fs::symlink(web.join("sub"), api.join("link")).unwrap();
    let mut app = explorer_app(&roots);
    // Cut + paste on the link row: refused, the file stays.
    select(&mut app, &api.join("x.txt"));
    app.run_command("explorer.cut", CmdArgs::None);
    select(&mut app, &api.join("link"));
    app.run_command("explorer.paste", CmdArgs::None);
    assert!(api.join("x.txt").is_file());
    assert!(!web.join("sub/x.txt").exists());
    let n = notices(&app);
    assert!(n.contains("between workspace folders"), "{n}");
    // The Move prompt with `api/link`: refused the same way.
    select(&mut app, &api.join("x.txt"));
    app.run_command("explorer.move", CmdArgs::None);
    let d = app.dialog.as_mut().expect("move prompt");
    if let crate::ui::dialog::DialogWidget::Prompt(p) = &mut d.widget {
        p.input.set("api/link");
    }
    key(&mut app, KeyCode::Enter);
    assert!(api.join("x.txt").is_file());
    assert!(!web.join("sub/x.txt").exists());
    let err = match app.dialog.as_ref().map(|d| &d.widget) {
        Some(crate::ui::dialog::DialogWidget::Prompt(p)) => p.error.clone().unwrap_or_default(),
        _ => notices(&app),
    };
    assert!(err.contains("between workspace folders"), "{err}");
    key(&mut app, KeyCode::Esc);
    // Copy into the link still works.
    select(&mut app, &api.join("y.txt"));
    app.run_command("explorer.copy", CmdArgs::None);
    select(&mut app, &api.join("link"));
    app.run_command("explorer.paste", CmdArgs::None);
    assert!(web.join("sub/y.txt").is_file(), "{}", notices(&app));
    assert!(api.join("y.txt").is_file());
}

/// A root marked missing is not watched: one notice says it is missing, no watch error
/// stacks on it (D292).
#[test]
fn a_missing_root_is_not_watched() {
    let (d, roots) = folders(&[("api", &[("a.txt", "A\n")])]);
    let gone = d.path().canonicalize().unwrap().join("gone");
    let mut app = explorer_app(&[roots[0].clone(), gone.clone()]);
    app.start_watcher();
    app.watch_root();
    let n = notices(&app);
    assert_eq!(n.matches("gone").count(), 1, "{n}");
    assert!(n.contains("is missing"), "{n}");
    assert!(!app.explorer.watched.contains(&gone));
    assert!(app.explorer.watched.contains(&roots[0]));
}

/// Watches start before the explorer is shown (welcome screen): the missing root is still
/// named once, and showing the explorer later does not name it again (D292).
#[test]
fn a_missing_root_is_named_once_when_watches_start_before_the_explorer() {
    let (d, roots) = folders(&[("api", &[("a.txt", "A\n")])]);
    let gone = d.path().canonicalize().unwrap().join("gone");
    let mut app = ws_app(&[roots[0].clone(), gone.clone()]);
    app.start_watcher();
    app.watch_root();
    app.run_command("explorer.focus", CmdArgs::None);
    let n = notices(&app);
    assert_eq!(n.matches("gone").count(), 1, "{n}");
    assert!(n.contains("is missing"), "{n}");
    assert!(!app.explorer.watched.contains(&gone));
    let last = app.explorer.rows.last().unwrap();
    assert_eq!((last.path.clone(), last.missing), (gone, true));
}

// ---- tab bar: double click reveals the file in the explorer (T25) ---------------------------

/// Left press + release on the tab of document `i` at time `at` (drawn at 100x30 first).
fn tab_click(app: &mut App, i: usize, at: Instant) {
    draw(app, 100, 30);
    let t = app.layout.tabs;
    let (_, x, _) = crate::ui::tabs::positions(app, t.width)
        .into_iter()
        .find(|(j, ..)| *j == i)
        .unwrap();
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse_at(
            MouseEvent {
                kind,
                column: t.x + x + 1,
                row: t.y,
                modifiers: KeyModifiers::NONE,
            },
            at,
        );
    }
}

fn two_tabs() -> (tempfile::TempDir, Vec<PathBuf>, App) {
    let (d, roots) = folders(&[
        ("api", &[("src/a.rs", "a\n")]),
        ("web", &[("src/deep/b.ts", "b\n"), ("c.ts", "c\n")]),
    ]);
    let mut app = ws_app(&roots);
    app.open_path(&roots[0].join("src/a.rs")).unwrap();
    app.open_path(&roots[1].join("src/deep/b.ts")).unwrap();
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    (d, roots, app)
}

#[test]
fn double_click_on_a_tab_reveals_its_file_in_the_hidden_explorer() {
    let (_d, roots, mut app) = two_tabs();
    let t0 = Instant::now();
    tab_click(&mut app, 0, t0);
    assert!(!app.explorer.visible, "a single click leaves the explorer");
    assert_eq!(app.active, 0);
    tab_click(&mut app, 0, t0 + Duration::from_millis(300));
    assert!(app.explorer.visible);
    assert_eq!(app.focus, Focus::Explorer);
    let cur = &app.explorer.rows[app.explorer.cursor];
    assert_eq!(cur.path, roots[0].join("src/a.rs"));
}

#[test]
fn double_click_picks_the_root_of_the_tab_and_activates_it() {
    let (_d, roots, mut app) = two_tabs();
    app.run_command("explorer.focus", CmdArgs::None);
    let t0 = Instant::now();
    tab_click(&mut app, 0, t0);
    tab_click(&mut app, 1, t0 + Duration::from_millis(100));
    assert_eq!(
        app.focus,
        Focus::Editor,
        "different tabs are two single clicks"
    );
    tab_click(&mut app, 1, t0 + Duration::from_millis(200));
    assert_eq!(app.active, 1);
    assert_eq!(app.focus, Focus::Explorer);
    let cur = &app.explorer.rows[app.explorer.cursor];
    assert_eq!(cur.path, roots[1].join("src/deep/b.ts"));
    assert!(
        tree(&app).iter().any(|r| r.trim() == "deep"),
        "{:?}",
        tree(&app)
    );
}

#[test]
fn slow_second_click_is_a_single_click_and_a_triple_is_not_two_doubles() {
    let (_d, _r, mut app) = two_tabs();
    let t0 = Instant::now();
    tab_click(&mut app, 0, t0);
    tab_click(&mut app, 0, t0 + Duration::from_millis(401));
    assert!(!app.explorer.visible);
    // That second press started a new pair; the third completes it.
    tab_click(&mut app, 0, t0 + Duration::from_millis(500));
    assert!(app.explorer.visible);
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    tab_click(&mut app, 0, t0 + Duration::from_millis(600));
    assert!(!app.explorer.visible, "a double click consumes its presses");
}

#[test]
fn double_click_on_a_tab_without_a_file_does_nothing_extra() {
    let (_d, _r, mut app) = two_tabs();
    let (cmd, arg) = crate::commands::slash::parse(crate::i18n::Lang::En, "/keys").unwrap();
    (cmd.run)(&mut app, &arg).unwrap();
    let keys = app.docs.len() - 1;
    assert!(app.docs[keys].path.is_none());
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    let t0 = Instant::now();
    tab_click(&mut app, keys, t0);
    tab_click(&mut app, keys, t0 + Duration::from_millis(100));
    assert_eq!(app.active, keys);
    assert!(!app.explorer.visible);
    assert_eq!(app.focus, Focus::Editor);
}

#[test]
fn double_click_on_a_hidden_file_tab_keeps_the_reveal_rule() {
    let (d, roots) = folders(&[("p", &[(".github/ci.yml", "x\n"), ("a.txt", "a\n")])]);
    let _ = &d;
    let mut app = ws_app(&roots);
    app.open_path(&roots[0].join(".github/ci.yml")).unwrap();
    app.run_command("explorer.toggle_hidden", CmdArgs::None);
    assert!(!app.explorer.tree.show_hidden());
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    app.notices.clear();
    let t0 = Instant::now();
    tab_click(&mut app, 0, t0);
    tab_click(&mut app, 0, t0 + Duration::from_millis(50));
    assert!(app.explorer.visible);
    assert_eq!(app.focus, Focus::Explorer);
    assert!(!app.explorer.expanded.contains(&roots[0].join(".github")));
    assert!(notices(&app).contains("ctrl+h"), "{}", notices(&app));
}

/// One mouse event of `kind` at a cell, at time `at`.
fn mouse_at(app: &mut App, kind: MouseEventKind, column: u16, row: u16, at: Instant) {
    app.handle_mouse_at(
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        at,
    );
}

#[test]
fn a_drag_the_wheel_or_a_press_elsewhere_between_two_tab_presses_breaks_the_pair() {
    let (_d, _r, mut app) = two_tabs();
    let ms = |n: u64| Duration::from_millis(n);
    let t0 = Instant::now();
    let editor = |app: &App| (app.layout.editor.x + 8, app.layout.editor.y + 1);
    // A press on the tab that starts a drag, then a press on it again (review T25 C1).
    tab_click(&mut app, 0, t0);
    let (ex, ey) = editor(&app);
    mouse_at(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        ex,
        ey,
        t0 + ms(30),
    );
    tab_click(&mut app, 0, t0 + ms(60));
    assert!(!app.explorer.visible, "drag in between");
    // The wheel in the editor in between.
    tab_click(&mut app, 0, t0 + ms(1000));
    mouse_at(&mut app, MouseEventKind::ScrollDown, ex, ey, t0 + ms(1030));
    tab_click(&mut app, 0, t0 + ms(1060));
    assert!(!app.explorer.visible, "wheel in between");
    // A press in the editor in between.
    tab_click(&mut app, 0, t0 + ms(2000));
    mouse_at(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        ex,
        ey,
        t0 + ms(2030),
    );
    mouse_at(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        ex,
        ey,
        t0 + ms(2040),
    );
    tab_click(&mut app, 0, t0 + ms(2060));
    assert!(
        !app.explorer.visible,
        "press outside the tab bar in between"
    );
    // A pointer move in between is not a click: the pair stands.
    tab_click(&mut app, 0, t0 + ms(3000));
    mouse_at(&mut app, MouseEventKind::Moved, ex, ey, t0 + ms(3030));
    tab_click(&mut app, 0, t0 + ms(3060));
    assert!(app.explorer.visible, "a move does not break the pair");
}

#[test]
fn a_tab_scrolled_by_the_first_press_still_takes_the_second() {
    let names: Vec<String> = (0..12)
        .map(|i| format!("a_rather_long_file_name_{i:02}.txt"))
        .collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "x\n")).collect();
    let (_d, roots) = folders(&[("p", &files)]);
    let mut app = ws_app(&roots);
    for n in &names {
        app.open_path(&roots[0].join(n)).unwrap();
    }
    app.explorer.visible = false;
    app.focus = Focus::Editor;
    app.active = 0;
    draw(&mut app, 100, 30);
    let width = app.layout.tabs.width;
    // The last tab on screen is cut at the right edge.
    let before = crate::ui::tabs::positions(&app, width);
    let &(k, x, w) = before.last().unwrap();
    assert!(x + w == width && k + 1 < app.docs.len(), "{before:?}");
    let t0 = Instant::now();
    tab_click(&mut app, k, t0);
    assert_eq!(app.active, k);
    let after = crate::ui::tabs::positions(&app, width);
    let moved = after.iter().find(|(j, ..)| *j == k).unwrap().1;
    assert_ne!(moved, x, "the first press scrolled the bar");
    // The second press on that tab, where it is now, completes the double click.
    tab_click(&mut app, k, t0 + Duration::from_millis(200));
    assert_eq!(app.active, k);
    assert!(app.explorer.visible);
    assert_eq!(app.focus, Focus::Explorer);
    let cur = &app.explorer.rows[app.explorer.cursor];
    assert_eq!(cur.path, roots[0].join(&names[k]));
}

// ---- editor tabs: the x close button (FR-30) ------------------------------------------------

fn bar_text(app: &mut App, w: u16) -> String {
    let term = draw(app, w, 30);
    let t = app.layout.tabs;
    let buf = term.backend().buffer();
    (t.x..t.x + t.width)
        .map(|x| buf[(x, t.y)].symbol().to_string())
        .collect()
}

/// Left press + release at tab-bar offset `off`.
fn bar_click(app: &mut App, off: u16) {
    let t = app.layout.tabs;
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        app.handle_mouse_at(
            MouseEvent {
                kind,
                column: t.x + off,
                row: t.y,
                modifiers: KeyModifiers::NONE,
            },
            Instant::now(),
        );
    }
}

/// Offset of the x of the tab of document `i`, as the layout reports it.
fn close_x(app: &App, i: usize) -> u16 {
    crate::ui::tabs::close_offset(app, i, app.layout.tabs.width).expect("x is drawn")
}

#[test]
fn every_editor_tab_ends_with_an_x() {
    let (_d, _r, mut app) = two_tabs();
    let text = bar_text(&mut app, 100);
    assert!(text.matches('x').count() >= 2, "{text:?}");
    assert!(text.contains("a.rs x "), "{text:?}");
    assert!(text.contains("b.ts x "), "{text:?}");
}

#[test]
fn x_on_an_inactive_clean_tab_closes_only_it_without_switching() {
    let (_d, _r, mut app) = two_tabs();
    assert_eq!(app.active, 1);
    draw(&mut app, 100, 30);
    let x = close_x(&app, 0);
    bar_click(&mut app, x);
    assert_eq!(app.docs.len(), 1);
    assert!(app.docs[0].path.as_ref().unwrap().ends_with("b.ts"));
    assert_eq!(app.active, 0);
    assert!(app.dialog.is_none());
}

#[test]
fn x_on_the_active_tab_closes_it_like_ctrl_w() {
    let (_d, _r, mut app) = two_tabs();
    draw(&mut app, 100, 30);
    let x = close_x(&app, 1);
    bar_click(&mut app, x);
    assert_eq!(app.docs.len(), 1);
    assert!(app.docs[0].path.as_ref().unwrap().ends_with("a.rs"));
}

#[test]
fn x_on_a_dirty_tab_opens_the_unsaved_dialog_and_cancel_keeps_it() {
    let (_d, _r, mut app) = two_tabs();
    app.set_active(0);
    app.docs[0].buffer.insert_text("z");
    assert!(app.docs[0].is_modified());
    app.set_active(1);
    draw(&mut app, 100, 30);
    let x = close_x(&app, 0);
    bar_click(&mut app, x);
    assert!(app.dialog.is_some(), "the unsaved dialog opens");
    assert_eq!(app.docs.len(), 2);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.dialog.is_none());
    assert_eq!(app.docs.len(), 2);
}

#[test]
fn click_on_the_label_switches_and_never_closes() {
    let (_d, _r, mut app) = two_tabs();
    draw(&mut app, 100, 30);
    let (_, x, _) = crate::ui::tabs::positions(&app, app.layout.tabs.width)[0];
    bar_click(&mut app, x + 1);
    assert_eq!((app.docs.len(), app.active), (2, 0));
    // The cell after the x is the label's padding: it switches too.
    let x1 = close_x(&app, 1);
    bar_click(&mut app, x1 + 1);
    assert_eq!((app.docs.len(), app.active), (2, 1));
}

#[test]
fn the_active_tab_x_stays_reachable_when_the_bar_overflows() {
    let names: Vec<String> = (0..12)
        .map(|i| format!("a_rather_long_file_name_{i:02}.txt"))
        .collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "x\n")).collect();
    let (_d, roots) = folders(&[("p", &files)]);
    for width in [40u16, 80, 120] {
        let mut app = ws_app(&roots);
        for n in &names {
            app.open_path(&roots[0].join(n)).unwrap();
        }
        app.explorer.visible = false;
        app.set_active(5);
        draw(&mut app, width, 30);
        let bar = app.layout.tabs.width;
        let x = crate::ui::tabs::close_offset(&app, 5, bar).expect("active x reachable");
        assert!(x < bar, "{width}");
        let n = app.docs.len();
        bar_click(&mut app, x);
        assert_eq!(app.docs.len(), n - 1, "{width}");
    }
}

#[test]
fn the_double_click_still_reveals_with_the_x_in_place() {
    let (_d, roots, mut app) = two_tabs();
    let t0 = Instant::now();
    tab_click(&mut app, 0, t0);
    assert!(!app.explorer.visible, "hidden before the second press");
    tab_click(&mut app, 0, t0 + Duration::from_millis(200));
    assert!(app.explorer.visible);
    assert_eq!(app.focus, Focus::Explorer);
    assert_eq!(app.docs.len(), 2, "the double click closes nothing");
    let cur = &app.explorer.rows[app.explorer.cursor];
    assert_eq!(cur.path, roots[0].join("src/a.rs"));
}

/// Dirties tab 0 of `two_tabs`, makes tab 1 active and clicks tab 0's x.
fn click_x_of_dirty_inactive_tab(app: &mut App) {
    app.set_active(0);
    app.docs[0].buffer.insert_text("z");
    assert!(app.docs[0].is_modified());
    app.set_active(1);
    draw(app, 100, 30);
    let x = close_x(app, 0);
    bar_click(app, x);
    assert!(app.dialog.is_some(), "the unsaved dialog opens");
    assert_eq!((app.docs.len(), app.active), (2, 1), "nothing changes yet");
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn x_on_a_dirty_inactive_tab_with_discard_closes_only_it_and_keeps_a_copy() {
    let (_d, roots, mut app) = two_tabs();
    let state = tempfile::tempdir().unwrap();
    let recovery = state.path().join("recovery");
    app.recovery_dir = Some(recovery.clone());
    let a = roots[0].join("src/a.rs");
    let b_before = app.docs[1].buffer.text().to_string();
    click_x_of_dirty_inactive_tab(&mut app);
    // Buttons: Save, Discard, Cancel.
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    assert_eq!(app.docs.len(), 1);
    assert!(app.docs[0].path.as_ref().unwrap().ends_with("b.ts"));
    assert_eq!(app.active, 0);
    assert_eq!(app.docs[0].buffer.text().to_string(), b_before);
    assert!(!app.docs[0].is_modified());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n", "not saved");
    let copies: usize = walk_files(&recovery);
    assert_eq!(copies, 1, "one recovery copy");
}

fn walk_files(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| {
                    if e.path().is_dir() {
                        walk_files(&e.path())
                    } else {
                        1
                    }
                })
                .sum()
        })
        .unwrap_or(0)
}

#[test]
fn x_on_a_dirty_inactive_tab_with_save_writes_that_file_and_leaves_the_other_tab() {
    let (_d, roots, mut app) = two_tabs();
    let a = roots[0].join("src/a.rs");
    let b = roots[1].join("src/deep/b.ts");
    click_x_of_dirty_inactive_tab(&mut app);
    press(&mut app, KeyCode::Enter);
    assert!(app.dialog.is_none());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "za\n");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "b\n");
    assert_eq!(app.docs.len(), 1);
    assert!(app.docs[0].path.as_ref().unwrap().ends_with("b.ts"));
    assert_eq!(app.active, 0);
    assert!(!app.docs[0].is_modified());
}

/// An explorer without a folder shows the short hint alone: no workspace list lives there.
#[test]
fn an_empty_explorer_shows_only_the_no_folder_hint() {
    let mut app = App::with_workspace(
        Workspace::empty(),
        Keymap::load(None).0,
        Settings::default(),
        Box::new(MemoryClipboard::new()),
    );
    app.run_command("explorer.focus", CmdArgs::None);
    app.recent_workspaces = RecentWorkspaces::default();
    app.tick(Instant::now());
    let s = screen(&mut app, 80, 24);
    assert!(s.contains("No folder open"), "{s}");
    assert!(!s.contains("WORKSPACES"), "{s}");
    assert!(!s.contains("shift+f1"), "{s}");
}

// ---- the tidy recent-workspaces list ----------------------------------------------

/// The welcome with the folders `names` under one temp dir, the first `open` of them open and
/// the recent list holding `sets` (indexes into `names`; `names.len()` stands for their parent).
fn recent_app(
    names: &[&str],
    open: usize,
    sets: &[&[usize]],
) -> (tempfile::TempDir, Vec<PathBuf>, PathBuf, App) {
    let spec: Vec<(&str, &[(&str, &str)])> = names.iter().map(|n| (*n, &[][..])).collect();
    let (d, mut roots) = folders(&spec);
    let mut app = ws_app(&roots[..open]);
    roots.push(d.path().canonicalize().unwrap());
    let file = d.path().join("state/recent.toml");
    let list = RecentWorkspaces {
        entries: sets
            .iter()
            .map(|s| RecentWorkspace {
                file: None,
                roots: s.iter().map(|&i| roots[i].clone()).collect(),
            })
            .collect(),
    };
    list.save(&file).unwrap();
    app.recent_workspaces = list;
    app.recent_workspaces_file = Some(file.clone());
    app.tick(Instant::now());
    (d, roots, file, app)
}

fn settle_list(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.tick(Instant::now());
        if !app.ws_sync.checking() {
            return;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn shown(app: &App) -> Vec<(String, String)> {
    app.ws_list
        .entries
        .iter()
        .map(|e| (e.name.clone(), e.detail.clone()))
        .collect()
}

fn stored(file: &Path) -> Vec<Vec<PathBuf>> {
    RecentWorkspaces::load(file)
        .0
        .entries
        .into_iter()
        .map(|e| e.roots)
        .collect()
}

const HISTORY: [&[usize]; 8] = [
    &[0, 1, 2, 3, 4],
    &[0, 1, 2, 3],
    &[0, 1],
    &[1],
    &[0],
    &[5],
    &[7],
    &[6],
];
const NAMES: [&str; 7] = [
    "alpha-web",
    "bravo-api",
    "charlie-admin",
    "delta-mobile",
    "echo-worker",
    "foxtrot",
    "golf",
];

/// Entries whose folders all sit in another shown entry are left out, the open one is named
/// by its first folder and the count of the others, and the label counts what is shown.
#[test]
fn the_list_shows_one_short_line_per_workspace_and_hides_its_smaller_versions() {
    let (d, _roots, file, mut app) = recent_app(&NAMES, 5, &HISTORY);
    let gone = d.path().join("tmp-one");
    app.recent_workspaces.entries.push(RecentWorkspace {
        file: None,
        roots: vec![gone],
    });
    settle_list(&mut app);
    let names: Vec<String> = shown(&app).into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        names,
        [
            "alpha-web +4",
            "foxtrot",
            d.path()
                .canonicalize()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            "golf",
            "tmp-one"
        ]
    );
    for (w, h) in [(120, 40), (80, 24), (40, 30)] {
        let s = screen(&mut app, w, h);
        let lines: Vec<&str> = s.lines().collect();
        let at = lines.iter().position(|l| l.contains("WORKSPACES")).unwrap();
        assert!(lines[at + 1].contains("● alpha-web +4"), "{s}");
        assert!(lines[at + 2].contains("foxtrot"), "{s}");
        assert!(!lines[at..].iter().take(6).any(|l| l.contains(", ")), "{s}");
    }
    let s = screen(&mut app, 100, 40);
    assert!(!s.contains("more"), "{s}");
    assert_eq!(stored(&file).len(), HISTORY.len(), "nothing is erased");
}

/// The open workspace is shown even when a larger entry holds all of its folders.
#[test]
fn the_open_workspace_is_listed_even_when_a_larger_entry_holds_it() {
    let (_d, _r, _f, mut app) = recent_app(&["a", "b"], 1, &[&[0, 1], &[0]]);
    settle_list(&mut app);
    let names: Vec<_> = app
        .ws_list
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.current))
        .collect();
    assert_eq!(names, [("a +1", false), ("a", true)]);
}

/// Lines that would read the same name the folder that tells them apart.
#[test]
fn workspaces_with_the_same_first_folder_and_count_are_told_apart() {
    let (_d, _r, _f, mut app) = recent_app(&["z", "a", "b", "c"], 1, &[&[1, 2], &[1, 3]]);
    settle_list(&mut app);
    let v = shown(&app);
    assert_eq!(v[0].0, "a +1");
    assert_eq!(v[1].0, "a +1");
    assert!(v[0].1.ends_with("/b") && v[1].1.ends_with("/c"), "{v:?}");
    assert!(v[0].1.starts_with("2 folders"), "{v:?}");
}

/// A name wider than the pane ends in `…` on its one line.
#[test]
fn a_long_workspace_name_is_cut_with_an_ellipsis() {
    let long = "a-rather-long-folder-name-that-does-not-fit-the-pane";
    let (_d, _r, _f, mut app) = recent_app(&["z", long, "b"], 1, &[&[1, 2]]);
    settle_list(&mut app);
    let s = screen(&mut app, 40, 30);
    let line = s.lines().find(|l| l.contains("a-rather")).unwrap();
    assert!(line.contains('…'), "{s}");
    assert!(!s.contains("fit-the-pane"), "{s}");
}

/// Adding and removing folders keeps the open workspace at one entry, keeps what another
/// window wrote and leaves other entries alone.
#[test]
fn adding_or_removing_a_folder_updates_the_open_entry_in_place() {
    let (_d, r, file, mut app) = recent_app(&["a", "b", "c", "other"], 1, &[&[0], &[1, 2]]);
    // Another window records its workspace meanwhile.
    let mut theirs = RecentWorkspaces::load(&file).0;
    theirs.push(RecentWorkspace {
        file: None,
        roots: vec![r[3].clone()],
    });
    theirs.save(&file).unwrap();
    app.add_root(&r[1]).unwrap();
    assert_eq!(
        stored(&file),
        [
            vec![r[0].clone(), r[1].clone()],
            vec![r[3].clone()],
            vec![r[1].clone(), r[2].clone()]
        ]
    );
    let id = app.add_root_checked(&r[2]).unwrap().unwrap();
    assert_eq!(
        stored(&file),
        [
            vec![r[0].clone(), r[1].clone(), r[2].clone()],
            vec![r[3].clone()],
            vec![r[1].clone(), r[2].clone()]
        ]
    );
    app.remove_root(id).unwrap();
    assert_eq!(
        stored(&file),
        [
            vec![r[0].clone(), r[1].clone()],
            vec![r[3].clone()],
            vec![r[1].clone(), r[2].clone()]
        ]
    );
}

/// Folders added from a recent entry update the one entry too.
#[test]
fn folders_added_from_a_recent_entry_update_the_open_entry() {
    let (_d, r, file, mut app) = recent_app(&["a", "b"], 1, &[&[0]]);
    app.add_recent_workspace(&RecentWorkspace {
        file: None,
        roots: vec![r[1].clone()],
    })
    .unwrap();
    wait_roots(&mut app, &r[..2]);
    assert_eq!(stored(&file), [vec![r[0].clone(), r[1].clone()]]);
}

/// Opening another workspace adds its own entry.
#[test]
fn opening_another_workspace_adds_an_entry() {
    let (_d, r, file, mut app) = recent_app(&["a", "b"], 1, &[&[0]]);
    crate::commands::welcome_ws::open_entry(
        &mut app,
        &RecentWorkspace {
            file: None,
            roots: vec![r[1].clone()],
        },
    )
    .unwrap();
    wait_roots(&mut app, &r[1..2]);
    assert_eq!(stored(&file), [vec![r[1].clone()], vec![r[0].clone()]]);
}

/// A workspace with a file keeps its entry as it was when folders change.
#[test]
fn a_workspace_with_a_file_keeps_its_entry_when_folders_change() {
    let (d, r, file, mut app) = recent_app(&["a", "b"], 1, &[&[1]]);
    let ws_file = d.path().join("team.vr-workspace");
    std::fs::write(&ws_file, app.workspace.to_toml(&ws_file)).unwrap();
    crate::commands::welcome_ws::open_entry(
        &mut app,
        &RecentWorkspace {
            file: Some(ws_file.clone()),
            roots: r[..1].to_vec(),
        },
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.workspace.file().is_none() {
        app.drain_ws_job();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let before = stored(&file);
    app.add_root(&r[1]).unwrap();
    assert_eq!(stored(&file), before);
}

/// The keyboard walks exactly the lines shown, and Enter opens the selected one.
#[test]
fn enter_opens_the_shown_line_past_the_hidden_entries() {
    let (_d, r, _f, mut app) = recent_app(&["a", "b", "c"], 2, &[&[0, 1], &[1], &[2]]);
    settle_list(&mut app);
    draw(&mut app, 100, 30);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    assert_eq!(app.welcome_sel, Some(1));
    key(&mut app, KeyCode::Enter);
    wait_roots(&mut app, &r[2..3]);
}

// ---- the short workspace name on the status line and in notices --------------------

#[test]
fn the_status_line_names_several_folders_by_the_first_and_a_count() {
    let (_d, _r, _f, mut app) = recent_app(&["a", "b", "c"], 3, &[&[0, 1, 2]]);
    let s = screen(&mut app, 80, 24);
    let status = s.lines().last().unwrap();
    assert!(status.starts_with(" a +2"), "{s}");
    assert!(!status.contains(", "), "{s}");
}

#[test]
fn a_notice_naming_several_folders_uses_the_short_name() {
    let (_d, r, _f, mut app) = recent_app(&["a", "b"], 2, &[&[0, 1]]);
    let entry = app.ws_list.entries[0].entry.clone();
    crate::commands::welcome_ws::open(&mut app, &entry);
    assert!(notices(&app).contains("a +1"), "{}", notices(&app));
    app.notices.clear();
    crate::commands::welcome_ws::open_entry(
        &mut app,
        &RecentWorkspace {
            file: None,
            roots: r[..2].to_vec(),
        },
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while notices(&app).is_empty() {
        app.drain_ws_job();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(notices(&app).contains("a +1"), "{}", notices(&app));
}

// ---- which entries hold which --------------------------------------------------------------

fn entry_of(roots: &[&PathBuf]) -> RecentWorkspace {
    RecentWorkspace {
        file: None,
        roots: roots.iter().map(|&r| r.clone()).collect(),
    }
}

fn shown_names(app: &App) -> Vec<String> {
    shown(app).into_iter().map(|(n, _)| n).collect()
}

/// A smaller workspace used more recently than a larger one keeps its line.
#[test]
fn a_newer_smaller_workspace_stays_listed_above_a_larger_one() {
    let (_d, _r, _f, mut app) = recent_app(&["x", "a", "b", "c"], 1, &[&[0], &[1], &[1, 2, 3]]);
    settle_list(&mut app);
    assert_eq!(shown_names(&app), ["x", "a", "a +2"]);
}

/// An entry with a gone folder hides nothing; the line that comes back when the check answers
/// does not move the keyboard selection to another entry.
#[test]
fn an_entry_with_a_missing_folder_does_not_hide_a_usable_one() {
    let (d, r, _f, mut app) = recent_app(&["x", "a", "b", "c"], 1, &[&[0]]);
    settle_list(&mut app);
    let gone = d.path().join("gone");
    app.recent_workspaces.entries = vec![
        entry_of(&[&r[0]]),
        entry_of(&[&r[1], &r[2], &gone]),
        entry_of(&[&r[1], &r[2]]),
        entry_of(&[&r[3]]),
    ];
    app.tick(Instant::now());
    assert_eq!(shown_names(&app), ["x", "a +2", "c"]);
    draw(&mut app, 100, 30);
    for _ in 0..3 {
        key(&mut app, KeyCode::Down);
    }
    assert_eq!(app.welcome_sel, Some(2));
    settle_list(&mut app);
    assert_eq!(shown_names(&app), ["x", "a +2", "a +1", "c"]);
    assert_eq!(app.welcome_sel, Some(3));
    draw(&mut app, 100, 30);
    key(&mut app, KeyCode::Enter);
    wait_roots(&mut app, &r[3..4]);
}

/// A folder written twice in the list file never makes both entries disappear.
#[test]
fn entries_of_the_same_folders_never_hide_each_other() {
    let (_d, r, _f, mut app) = recent_app(&["x", "a", "b"], 1, &[&[0]]);
    for pair in [
        [vec![&r[1], &r[1], &r[2]], vec![&r[1], &r[2]]],
        [vec![&r[1]], vec![&r[1], &r[1]]],
    ] {
        app.recent_workspaces.entries =
            vec![entry_of(&[&r[0]]), entry_of(&pair[0]), entry_of(&pair[1])];
        app.tick(Instant::now());
        settle_list(&mut app);
        assert_eq!(app.ws_list.entries.len(), 2, "{:?}", shown(&app));
    }
}
