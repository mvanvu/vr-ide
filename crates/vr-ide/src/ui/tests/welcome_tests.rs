//! The welcome screen: one centred pane at 80x24, 120x40 and 200x60 with a fixed monitor
//! reading, its monitor rows, its states (no folder, no Linux, missing fields) and when it is
//! hidden.

use std::path::{Path, PathBuf};

use super::*;
use crate::monitor::{DiskUsage, MemInfo, Monitor, Reading};

const ROOT: &str = "/home/user/DEV/shop";
const SIZES: [(u16, u16); 3] = [(80, 24), (120, 40), (200, 60)];

/// 15.5 GiB RAM with 9.4 used, 2.0 GiB swap with 0.3 used.
fn reading() -> Reading {
    Reading {
        cpu: Some(37.0),
        cores: vec![42.0, 18.0, 63.0, 9.0, 88.0, 31.0, 22.0, 37.0],
        mem: MemInfo {
            total: Some(16_252_928),
            available: Some(6_396_314),
            swap_total: Some(2_097_152),
            swap_free: Some(1_782_579),
        },
        load: Some([1.42, 1.18, 0.97]),
        uptime: Some(3 * 86_400 + 4 * 3600 + 120),
        own_cpu: Some(1.2),
        own_rss: Some(49_152),
        // 465.8 GiB disk, 120.0 used, 345.8 free (74 % free).
        disk: Some(disk(465.8, 345.8)),
    }
}

fn disk(total_gib: f64, free_gib: f64) -> DiskUsage {
    let gib = (1u64 << 30) as f64;
    DiskUsage {
        total: (total_gib * gib) as u64,
        used: ((total_gib - free_gib) * gib) as u64,
        free: (free_gib * gib) as u64,
    }
}

fn with_disk(app: &mut App, d: Option<DiskUsage>) {
    let mut r = reading();
    r.disk = d;
    app.monitor = Monitor::fixed(r, &history(0), &history(5));
}

fn history(offset: usize) -> Vec<f32> {
    (0..60)
        .map(|i| (((i + offset) * (i + offset) * 7 + (i + offset) * 13) % 60 + 10) as f32)
        .collect()
}

pub(super) fn welcome_app() -> App {
    let (mut app, _) = test_app(Path::new(ROOT));
    app.keyboard_enhanced = true;
    app.monitor = Monitor::fixed(
        reading(),
        &history(0),
        &history(5).iter().map(|v| v / 20.0).collect::<Vec<_>>(),
    );
    app.monitor.branch = Some("main".into());
    let files = (0..1284)
        .map(|i| PathBuf::from(format!("src/f{i}.rs")))
        .collect();
    app.file_index = Some(vr_fs::FileIndex::from_paths(ROOT, files));
    app.recent = [
        "src/main.rs",
        "src/app.rs",
        "Cargo.toml",
        "README.md",
        "src/ui/editor_view.rs",
    ]
    .iter()
    .map(|p| Path::new(ROOT).join(p))
    .collect();
    app
}

fn lines(app: &mut App, w: u16, h: u16) -> Vec<String> {
    let t = draw(app, w, h);
    let text = format!("{}", t.backend());
    text.lines()
        .map(|l| l.trim_matches('"').to_string())
        .collect()
}

/// `welcome_app` on a workspace without a folder (a `--session` start without a saved session).
pub(super) fn empty_welcome_app() -> App {
    let mut app = App::with_workspace(
        crate::workspace::Workspace::empty(),
        vr_config::Keymap::load(None).0,
        vr_config::Settings::default(),
        Box::new(crate::clipboard::MemoryClipboard::new()),
    );
    app.keyboard_enhanced = true;
    app.monitor = Monitor::fixed(
        reading(),
        &history(0),
        &history(5).iter().map(|v| v / 20.0).collect::<Vec<_>>(),
    );
    app
}

fn col_of(row: &str, needle: &str) -> usize {
    let i = row
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in {row:?}"));
    row[..i].chars().count()
}

#[test]
fn welcome_snapshots() {
    let mut app = welcome_app();
    for (w, h) in SIZES {
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("welcome_{w}x{h}"), t.backend());
    }
}

#[test]
fn welcome_without_a_folder_snapshots() {
    let mut app = empty_welcome_app();
    for (w, h) in SIZES {
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("welcome_no_folder_{w}x{h}"), t.backend());
    }
}

#[test]
fn legacy_keyboard_welcome_snapshot() {
    let mut app = welcome_app();
    app.keyboard_enhanced = false;
    let screen = lines(&mut app, 120, 40).join("\n");
    for gone in ["alt+", "ctrl+shift", "ctrl+alt"] {
        assert!(!screen.contains(gone), "{gone}:\n{screen}");
    }
    let t = draw(&mut app, 120, 40);
    insta::assert_snapshot!("welcome_legacy_keyboard_120x40", t.backend());
}

/// AC-W1: one pane, centred, at most 72 columns wide, with no divider and no second column of
/// sections.
#[test]
fn the_welcome_is_one_centred_pane_at_every_size() {
    let mut app = welcome_app();
    for (w, h) in SIZES {
        let rows = lines(&mut app, w, h);
        let width = (w - 2).min(72);
        let left = usize::from((w - width) / 2);
        let right = left + usize::from(width);
        // The tab bar (first row) and the status bar (last row) are not the pane.
        for (y, row) in rows.iter().enumerate().skip(1).take(usize::from(h) - 2) {
            let cells: Vec<char> = row.chars().collect();
            for (x, c) in cells.iter().enumerate() {
                assert!(
                    *c == ' ' || (x >= left && x < right),
                    "{w}x{h} row {y} col {x} outside the pane:\n{}",
                    rows.join("\n")
                );
                assert!(!matches!(c, '│' | '┃'), "{w}x{h}: divider at {y},{x}");
            }
        }
        let screen = rows.join("\n");
        for part in ["vr-ide", "START", "RECENT", "SYSTEM", "/home/user/DEV/shop"] {
            assert!(screen.contains(part), "{w}x{h}: {part}\n{screen}");
        }
        assert!(rows.iter().filter(|r| r.contains("START")).count() == 1);
    }
}

/// AC-W3: one row per metric, labels, bars and values in the same columns, a blank row above.
#[test]
fn monitor_rows_are_aligned_and_separated() {
    let mut app = welcome_app();
    for (w, h) in SIZES {
        let rows = lines(&mut app, w, h);
        let sys = rows.iter().position(|r| r.contains("SYSTEM")).unwrap();
        assert!(
            rows[sys - 1].trim().is_empty(),
            "{w}x{h}: no blank row above"
        );
        let block: Vec<&String> = rows[sys + 1..sys + 6].iter().collect();
        let labels = ["CPU", "RAM", "Swap", "Disk", "Up"];
        for (row, label) in block.iter().zip(labels) {
            assert_eq!(
                col_of(row, label),
                col_of(block[0], "CPU"),
                "{w}x{h} {label}"
            );
        }
        // Bars start in one column and are equally wide.
        let bar_start = |r: &str| r.chars().position(|c| c == '█' || c == '░').unwrap();
        let bar_end = |r: &str| {
            let v: Vec<char> = r.chars().collect();
            v.iter().rposition(|c| *c == '█' || *c == '░').unwrap()
        };
        for r in &block[..4] {
            assert_eq!(bar_start(r), bar_start(block[0]), "{w}x{h}: {r}");
            assert_eq!(bar_end(r), bar_end(block[0]), "{w}x{h}: {r}");
        }
        // Values end in one column, one space group after the bar, never touching it.
        let ends: Vec<usize> = block.iter().map(|r| r.trim_end().chars().count()).collect();
        assert!(ends.iter().all(|e| *e == ends[0]), "{w}x{h}: {ends:?}");
        for r in &block[..4] {
            let after: String = r.chars().skip(bar_end(r) + 1).collect();
            assert!(after.starts_with("  "), "{w}x{h}: bar touches value: {r}");
        }
        assert!(block[0].contains("37%"), "{}", block[0]);
        assert!(block[1].contains("9.4/15.5 GiB"), "{}", block[1]);
        assert!(block[3].contains("345.8 GiB free"), "{}", block[3]);
        assert!(block[4].contains("3d 4h"), "{}", block[4]);
    }
}

#[test]
fn no_swap_row_without_swap() {
    let mut app = welcome_app();
    let mut r = reading();
    r.mem.swap_total = Some(0);
    app.monitor = Monitor::fixed(r, &history(0), &history(5));
    let screen = lines(&mut app, 80, 24).join("\n");
    assert!(!screen.contains("Swap"), "{screen}");
    assert!(screen.contains("Disk") && screen.contains("Up"), "{screen}");
}

#[test]
fn meter_colours_use_the_three_levels() {
    let mut app = welcome_app();
    let theme = Theme::default();
    let bar_colour = |app: &mut App, label: &str| {
        let t = draw(app, 120, 40);
        let buf = t.backend().buffer();
        for y in 0..buf.area.height {
            let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            if row.trim_start().starts_with(label) {
                let x = row.chars().position(|c| c == '█').unwrap() as u16;
                return buf[(x, y)].fg;
            }
        }
        panic!("no {label} row");
    };
    for (cpu, want) in [(37.0, theme.ok), (75.0, theme.warning), (95.0, theme.error)] {
        let mut r = reading();
        r.cpu = Some(cpu);
        app.monitor = Monitor::fixed(r, &history(0), &history(5));
        assert_eq!(bar_colour(&mut app, "CPU"), want.fg.unwrap(), "{cpu}");
    }
    with_disk(&mut app, Some(disk(100.0, 2.0)));
    assert_eq!(bar_colour(&mut app, "Disk"), theme.error.fg.unwrap());
}

#[test]
fn missing_fields_show_a_dash_and_never_panic() {
    let mut app = welcome_app();
    app.monitor = Monitor::fixed(Reading::default(), &[], &[]);
    with_disk(&mut app, None);
    for (w, h) in [(200, 60), (80, 24), (40, 12), (20, 5), (3, 2), (1, 1)] {
        let screen = lines(&mut app, w, h).join("\n");
        if w >= 80 {
            assert!(screen.contains('—'), "{w}x{h}\n{screen}");
        }
    }
}

#[test]
fn off_linux_the_monitor_says_so() {
    let mut app = welcome_app();
    app.monitor = Monitor::new(Box::new(crate::monitor::ProcFs), false);
    let screen = lines(&mut app, 80, 24).join("\n");
    assert!(screen.contains("monitor: Linux only"), "{screen}");
}

#[test]
fn file_count_says_indexing_until_the_index_is_ready() {
    let mut app = welcome_app();
    app.file_index = None;
    let (_tx, rx) = std::sync::mpsc::channel();
    app.index_rx = Some(rx);
    let screen = lines(&mut app, 80, 24).join("\n");
    assert!(screen.contains("main · indexing…"), "{screen}");
}

#[test]
fn a_command_without_a_key_has_no_hint() {
    let mut app = welcome_app();
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("ctrl+`"), "{screen}");
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("keymap.toml");
    std::fs::write(&user, "\"ctrl+`\" = \"\"\n[terminal]\n\"ctrl+`\" = \"\"\n").unwrap();
    app.keymap = vr_config::Keymap::load(Some(&user)).0;
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(
        !screen.contains("Terminal") && !screen.contains("run "),
        "{screen}"
    );
}

#[test]
fn recent_paths_are_relative_and_long_ones_are_cut_from_the_left() {
    let mut app = welcome_app();
    app.recent = vec![Path::new(ROOT).join("a/very/deeply/nested/directory/with/many/more/levels/than/the/pane/can/ever/hold/file_name.rs")];
    let screen = lines(&mut app, 80, 24).join("\n");
    let row = screen
        .lines()
        .find(|l| l.contains("file_name.rs"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(row.contains('…') && row.contains("/file_name.rs"), "{row}");
}

#[test]
fn a_click_on_a_recent_file_opens_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, "hi\n").unwrap();
    let mut app = welcome_app();
    app.recent = vec![file.clone()];
    draw(&mut app, 80, 24);
    let (r, hit) = app.welcome_hits[0];
    assert_eq!(hit, crate::ui::welcome::WelcomeHit::Recent(0));
    app.handle_mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: r.x,
        row: r.y,
        modifiers: crossterm::event::KeyModifiers::NONE,
    });
    assert_eq!(app.docs.len(), 1);
}

/// AC-W2: an editor-strip terminal tab (a saved SSH connection's) hides the welcome.
#[test]
fn the_welcome_is_hidden_by_an_editor_strip_terminal_tab() {
    let mut app = welcome_app();
    assert!(crate::ui::welcome::visible(&app));
    let conn = crate::ssh_conn::model::ConnId([7; 16]);
    let tab = crate::commands::terminal::TermTab::fake_editor(
        conn,
        "web-prod",
        crate::places::PlaceId::LOCAL,
    );
    app.terminal.editor.push(tab);
    assert!(app.terminal.tabs.is_empty() && app.docs.is_empty());
    assert!(!crate::ui::welcome::visible(&app));
    for (w, h) in SIZES {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(
            !screen.contains("START") && !screen.contains("SYSTEM"),
            "{w}x{h}:\n{screen}"
        );
        assert!(app.welcome_hits.is_empty());
    }
}

/// AC-W2 (D-UI3-15): a terminal tab in the right panel does not hide the welcome.
#[test]
fn the_welcome_stays_with_a_terminal_tab_in_the_right_panel() {
    use vr_config::TerminalPosition;
    let (_dir, mut app, _) = crate::terminal_tests::term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 200, 60);
    crate::commands::terminal::set_position(&mut app, TerminalPosition::Right);
    app.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('`'),
        crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(!app.terminal.tabs.is_empty());
    let screen = lines(&mut app, 200, 60).join("\n");
    assert!(screen.contains("START"), "{screen}");
}

/// A section whose rows do not fit is skipped whole: a START or SYSTEM header always has a row
/// under it.
#[test]
fn a_section_that_does_not_fit_has_no_empty_header() {
    let mut app = welcome_app();
    for w in [40, 80] {
        for h in 4..=30 {
            let rows = lines(&mut app, w, h);
            for header in ["START", "SYSTEM", "RECENT"] {
                if let Some(i) = rows.iter().position(|r| r.trim() == header) {
                    assert!(
                        rows.get(i + 1).is_some_and(|r| !r.trim().is_empty()),
                        "{w}x{h}: {header} without rows\n{}",
                        rows.join("\n")
                    );
                }
            }
        }
    }
}

/// The monitor block is as wide as the project line: both end at the pane's right edge, and the
/// Up row's value is in the same column as the others.
#[test]
fn the_monitor_block_ends_where_the_project_line_ends() {
    let mut app = welcome_app();
    for (w, h) in SIZES {
        let rows = lines(&mut app, w, h);
        let end = |needle: &str| {
            let r = rows
                .iter()
                .find(|r| r.contains(needle))
                .unwrap_or_else(|| panic!("{needle}"));
            r.trim_end().chars().count()
        };
        let edge = end("1,284 files");
        for label in ["CPU", "RAM", "Swap", "Disk", "Up"] {
            assert_eq!(end(label), edge, "{w}x{h} {label}\n{}", rows.join("\n"));
        }
        let up = rows.iter().find(|r| r.contains(" Up ")).unwrap();
        assert!(!up.contains('█') && !up.contains('░'), "{up}");
    }
}

/// A disk of one TiB or more is shown in TiB.
#[test]
fn a_terabyte_disk_is_shown_in_tib() {
    let mut app = welcome_app();
    with_disk(&mut app, Some(disk(2048.0, 1536.0)));
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("1.5 TiB free"), "{screen}");
}

/// One indexed file reads "1 file", not "1 files".
#[test]
fn one_indexed_file_is_singular() {
    let mut app = welcome_app();
    app.file_index = Some(vr_fs::FileIndex::from_paths(
        ROOT,
        vec![PathBuf::from("a.rs")],
    ));
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("main · 1 file"), "{screen}");
    assert!(!screen.contains("1 files"), "{screen}");
}

/// Several roots show their count in place of a path.
#[test]
fn several_roots_show_the_folder_count() {
    let mut app = welcome_app();
    let second = tempfile::tempdir().unwrap();
    app.workspace.add(second.path()).unwrap();
    assert!(app.workspace.is_multi());
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("2 folders"), "{screen}");
    assert!(!screen.contains(ROOT), "{screen}");
}

/// AC-W2 (D-UI3-15): a file tab hides the welcome; a terminal tab in the panel does not.
#[test]
fn the_welcome_is_hidden_by_a_file_tab_not_by_a_panel_tab() {
    let mut app = welcome_app();
    assert!(lines(&mut app, 120, 40).join("\n").contains("START"));

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "x\n").unwrap();
    app.open_path(&file).unwrap();
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(
        !screen.contains("START") && !screen.contains("SYSTEM"),
        "{screen}"
    );
    assert!(app.welcome_hits.is_empty());

    let (_dir, mut app, _) = crate::terminal_tests::term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 120, 40);
    app.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('`'),
        crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(!app.terminal.tabs.is_empty());
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("START"), "{screen}");
}

#[test]
fn without_a_folder_the_button_is_shown_with_a_click_area() {
    for (w, h) in SIZES {
        let mut app = empty_welcome_app();
        let screen = lines(&mut app, w, h).join("\n");
        assert!(
            screen.contains("+ Add workspace") && !screen.contains("shift+f1"),
            "{w}x{h}:\n{screen}"
        );
        assert!(!screen.contains("files"), "{w}x{h}:\n{screen}");
        let buttons: Vec<_> = app
            .welcome_hits
            .iter()
            .filter(|(_, h)| *h == crate::ui::welcome::WelcomeHit::AddWorkspace)
            .collect();
        assert_eq!(buttons.len(), 1, "{w}x{h}");
        let r = buttons[0].0;
        assert_eq!(
            usize::from(r.width),
            crate::ui::welcome::add_workspace_face(&app).chars().count()
        );
    }
}

#[test]
fn welcome_keeps_a_local_disk_with_an_ssh_place_active() {
    let mut app = empty_welcome_app();
    let ssh = app.places.test_add("bob@devbox");
    app.places.last = ssh;
    for (w, h) in SIZES {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(screen.contains("Add workspace"), "{w}x{h}:\n{screen}");
    }
    app.tick(std::time::Instant::now());
    let home = crate::session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    assert_eq!(app.monitor.disk_path(), home.as_path());
}

/// Renders the welcome at the three sizes and 40x12 to `$WELCOME_RENDER_DIR` as ANSI truecolor text
/// (`cat` shows it); run by hand with `--ignored`.
#[test]
#[ignore]
fn render_ans_files() {
    let dir = std::env::var("WELCOME_RENDER_DIR").expect("WELCOME_RENDER_DIR");
    let mut app = welcome_app();
    for (w, h) in SIZES.into_iter().chain([(40, 12)]) {
        let t = draw(&mut app, w, h);
        let buf = t.backend().buffer();
        let mut out = String::new();
        for y in 0..h {
            for x in 0..w {
                let c = &buf[(x, y)];
                let rgb = |c: ratatui::style::Color| match c {
                    ratatui::style::Color::Rgb(r, g, b) => Some((r, g, b)),
                    _ => None,
                };
                if let Some((r, g, b)) = rgb(c.bg) {
                    out.push_str(&format!("\x1b[48;2;{r};{g};{b}m"));
                }
                if let Some((r, g, b)) = rgb(c.fg) {
                    out.push_str(&format!("\x1b[38;2;{r};{g};{b}m"));
                }
                if c.modifier.contains(ratatui::style::Modifier::BOLD) {
                    out.push_str("\x1b[1m");
                }
                out.push_str(c.symbol());
                out.push_str("\x1b[0m");
            }
            out.push('\n');
        }
        std::fs::write(format!("{dir}/welcome_{w}x{h}.ans"), out).unwrap();
    }
}

/// BUG-WEL: a terminal tab whose panel is hidden (restored from a session with the panel closed,
/// or toggled away) shows nothing, so the welcome is drawn instead of a blank page.
#[test]
fn the_welcome_is_drawn_while_the_panel_with_its_terminal_tab_is_hidden() {
    let (_dir, mut app, _) = crate::terminal_tests::term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 120, 40);
    let toggle = || {
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('`'),
            crossterm::event::KeyModifiers::CONTROL,
        )
    };
    app.handle_key(toggle());
    assert!(!app.terminal.tabs.is_empty() && app.terminal.visible);
    app.handle_key(toggle());
    assert!(!app.terminal.tabs.is_empty() && !app.terminal.visible);
    assert!(crate::ui::welcome::visible(&app));
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("START"), "{screen}");
}

/// AC-W4: a fresh launch opens no terminal panel tab by itself and shows the welcome.
#[test]
fn a_fresh_launch_opens_no_terminal_tab_and_shows_the_welcome() {
    let mut app = welcome_app();
    assert!(app.terminal.tabs.is_empty() && app.terminal.editor.is_empty());
    assert!(!app.terminal.visible);
    for (w, h) in SIZES {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(screen.contains("START"), "{w}x{h}:\n{screen}");
    }
    assert!(app.terminal.tabs.is_empty());
}
