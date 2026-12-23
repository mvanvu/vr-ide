//! The welcome screen: one centred pane at 80x24, 120x40 and 200x60 with a fixed monitor
//! reading, its monitor rows, its states (no folder, no Linux, missing fields) and when it is
//! hidden.

use std::path::{Path, PathBuf};

use ratatui::style::Color;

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

/// The five monitor rows under SYSTEM; the row above SYSTEM is blank.
fn monitor_block(rows: &[String]) -> Vec<&String> {
    let sys = rows.iter().position(|r| r.contains("SYSTEM")).unwrap();
    assert!(rows[sys - 1].trim().is_empty(), "no blank row above");
    rows[sys + 1..sys + 6].iter().collect()
}

fn is_meter_glyph(c: char) -> bool {
    matches!(c, '━' | '╸' | '─')
}

/// AC-W3 (option 2): one aligned row per metric, fixed label column, value right-aligned, then a
/// 12-cell thin meter; no block bars; a blank row above.
#[test]
fn monitor_rows_are_aligned_and_separated() {
    let mut app = welcome_app();
    for (w, h) in SIZES {
        let rows = lines(&mut app, w, h);
        let block = monitor_block(&rows);
        for (row, label) in block.iter().zip(["CPU", "RAM", "Swap", "Disk", "Up"]) {
            assert_eq!(
                col_of(row, label),
                col_of(block[0], "CPU"),
                "{w}x{h} {label}"
            );
        }
        let screen = rows.join("\n");
        assert!(!screen.contains('█') && !screen.contains('░'), "{screen}");
        // Values end in one column; a meter of exactly 12 cells follows after two spaces.
        let mut ends = Vec::new();
        for r in &block {
            let cells: Vec<char> = r.chars().collect();
            match cells.iter().position(|c| is_meter_glyph(*c)) {
                Some(m) => {
                    assert_eq!(&cells[m - 2..m], &[' ', ' '], "{w}x{h}: {r}");
                    assert!(cells[m..m + 12].iter().all(|c| is_meter_glyph(*c)), "{r}");
                    assert!(cells[m + 12..].iter().all(|c| *c == ' '), "{r}");
                    ends.push(m - 2);
                }
                None => ends.push(r.trim_end().chars().count()),
            }
        }
        assert!(ends.iter().all(|e| *e == ends[0]), "{w}x{h}: {ends:?}");
        assert!(!block[4].contains(is_meter_glyph), "{}", block[4]);
        assert!(block[0].contains("37%  ━━━━╸───────"), "{}", block[0]);
        assert!(
            block[1].contains("9.4 / 15.5 GiB  ━━━━━━━╸────"),
            "{}",
            block[1]
        );
        assert!(
            block[2].contains("0.3 /  2.0 GiB  ━━──────────"),
            "{}",
            block[2]
        );
        assert!(
            block[3].contains("free 345.8 GiB  ━━━─────────"),
            "{}",
            block[3]
        );
        assert!(block[4].trim_end().ends_with("3d 4h"), "{}", block[4]);
    }
}

/// The block is 34 cells wide (label, value, meter) at the pane's left edge, not stretched to the
/// project line's right edge.
#[test]
fn the_monitor_block_is_compact_and_left_aligned() {
    let mut app = welcome_app();
    for (w, h) in SIZES {
        let rows = lines(&mut app, w, h);
        let sys = rows.iter().position(|r| r.contains("SYSTEM")).unwrap();
        let left = col_of(&rows[sys], "SYSTEM");
        for r in monitor_block(&rows) {
            assert!(r.trim_end().chars().count() <= left + 34, "{w}x{h}: {r}");
        }
    }
}

/// Colour of the first cell of the row starting with `label` that shows one of `glyphs`.
fn glyph_colour(app: &mut App, (w, h): (u16, u16), label: &str, glyphs: &str) -> Color {
    let t = draw(app, w, h);
    let buf = t.backend().buffer();
    for y in 0..buf.area.height {
        let row: Vec<&str> = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
        if row.concat().trim_start().starts_with(label) {
            let x = row
                .iter()
                .position(|s| s.chars().next().is_some_and(|c| glyphs.contains(c)))
                .unwrap();
            return buf[(x as u16, y)].fg;
        }
    }
    panic!("no {label} row");
}

/// The meter fill is grey below 70 %, amber from 70 %, red from 90 %; the number follows the same
/// levels (text colour below 70 %); the track has its own token.
#[test]
fn meter_colours_use_the_three_levels() {
    let mut app = welcome_app();
    let theme = Theme::default();
    for (cpu, fill, num) in [
        (37.0, theme.dim, theme.text),
        (69.0, theme.dim, theme.text),
        (70.0, theme.warning, theme.warning),
        (89.0, theme.warning, theme.warning),
        (90.0, theme.error, theme.error),
    ] {
        let mut r = reading();
        r.cpu = Some(cpu);
        app.monitor = Monitor::fixed(r, &history(0), &history(5));
        let got = glyph_colour(&mut app, (120, 40), "CPU", "━╸");
        assert_eq!(got, fill.fg.unwrap(), "{cpu} fill");
        let got = glyph_colour(&mut app, (120, 40), "CPU", "0123456789");
        assert_eq!(got, num.fg.unwrap(), "{cpu} number");
    }
    assert_ne!(theme.meter_track.fg, theme.dim.fg);
    let track = glyph_colour(&mut app, (120, 40), "CPU", "─");
    assert_eq!(track, theme.meter_track.fg.unwrap());
    // The disk number warns on low free space, not on high use.
    with_disk(&mut app, Some(disk(100.0, 2.0)));
    let got = glyph_colour(&mut app, (120, 40), "Disk", "2");
    assert_eq!(got, theme.error.fg.unwrap());
    // The disk meter fill follows the same level as the number: 80 % used is still healthy,
    // 90 % used (10 % free) warns, 98 % used errors; the length shows the used share.
    for (free, want) in [(20.0, theme.dim), (10.0, theme.warning), (2.0, theme.error)] {
        with_disk(&mut app, Some(disk(100.0, free)));
        let got = glyph_colour(&mut app, (120, 40), "Disk", "━╸");
        assert_eq!(got, want.fg.unwrap(), "free {free}");
    }
}

/// A pane too narrow for label, value and a 12-cell meter keeps the rows and drops the meters;
/// 50x20 keeps them and nothing runs past the pane.
#[test]
fn a_narrow_pane_drops_the_meters_and_keeps_the_rows() {
    let mut app = welcome_app();
    let narrow = lines(&mut app, 34, 30);
    let want = [
        "37%",
        "9.4 / 15.5 GiB",
        "0.3 /  2.0 GiB",
        "free 345.8 GiB",
        "3d 4h",
    ];
    for (row, want) in monitor_block(&narrow).iter().zip(want) {
        assert!(row.contains(want), "34x30: {row}");
        assert!(!row.contains(is_meter_glyph), "34x30: {row}");
    }
    let rows = lines(&mut app, 50, 20);
    for r in &monitor_block(&rows)[..4] {
        assert!(r.contains('━') || r.contains('─'), "50x20: {r}");
    }
    for r in &rows[1..19] {
        assert!(
            r.chars().count() <= 50 && r.chars().skip(49).all(|c| c == ' '),
            "{r}"
        );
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
    let (r, hit) = app.welcome_hits[0].clone();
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

/// A disk of one TiB or more is shown in TiB.
#[test]
fn a_terabyte_disk_is_shown_in_tib() {
    let mut app = welcome_app();
    with_disk(&mut app, Some(disk(2048.0, 1536.0)));
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("free 1.5 TiB"), "{screen}");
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
/// (`cat` shows it); run by hand with `--ignored`; `WELCOME_RENDER_LANG=vi` renders Vietnamese.
#[test]
#[ignore]
fn render_ans_files() {
    let dir = std::env::var("WELCOME_RENDER_DIR").expect("WELCOME_RENDER_DIR");
    let mut app = welcome_app();
    if std::env::var("WELCOME_RENDER_LANG").as_deref() == Ok("vi") {
        app.settings.language = vr_config::UiLanguage::Vi;
    }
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

// ---- saved SSH hosts, the Connect SSH button, the tip and the keyboard list ----

use crate::commands::explorer_ssh::{SshConn, SshRequest, SshView};
use crate::ssh_conn::model::{ConnId, ConnState, SshAction};
use crate::ui::welcome::WelcomeHit;

fn conn(n: u8, name: &str, user: Option<&str>, host: &str) -> SshConn {
    SshConn {
        id: ConnId([n; 16]),
        name: name.into(),
        user: user.map(String::from),
        host: host.into(),
        state: ConnState::Idle,
        place: None,
    }
}

fn with_hosts(app: &mut App, conns: Vec<SshConn>) {
    app.explorer.set_ssh(Some(SshView {
        store_refused: None,
        conns,
    }));
}

fn hosts() -> Vec<SshConn> {
    vec![
        conn(1, "build", Some("ci"), "build.example.test"),
        conn(2, "edge", None, "edge.example.test"),
    ]
}

fn key_press(app: &mut App, code: crossterm::event::KeyCode) {
    app.handle_key(crossterm::event::KeyEvent::new(
        code,
        crossterm::event::KeyModifiers::NONE,
    ));
}

#[test]
fn the_welcome_lists_saved_ssh_hosts_one_per_line() {
    let mut app = welcome_app();
    with_hosts(&mut app, hosts());
    let s = lines(&mut app, 80, 24).join("\n");
    assert!(s.lines().any(|l| l.trim() == "SSH"), "{s}");
    assert!(s.contains("build  ci@build.example.test"), "{s}");
    assert!(s.contains("edge  edge.example.test"), "{s}");
    let clicks = app
        .welcome_hits
        .iter()
        .filter(|(_, h)| matches!(h, WelcomeHit::Ssh(_)))
        .count();
    assert_eq!(clicks, 2);
}

#[test]
fn no_saved_hosts_means_no_ssh_section() {
    let mut app = welcome_app();
    with_hosts(&mut app, Vec::new());
    let s = lines(&mut app, 80, 24).join("\n");
    assert!(!s.lines().any(|l| l.trim() == "SSH"), "{s}");
    let mut app = welcome_app();
    let s = lines(&mut app, 80, 24).join("\n");
    assert!(!s.lines().any(|l| l.trim() == "SSH"), "{s}");
}

#[test]
fn a_host_line_shows_user_and_a_non_default_port() {
    use crate::commands::welcome_ws::host_text;
    assert_eq!(host_text(Some("ci"), "h.test", 22), "ci@h.test");
    assert_eq!(host_text(Some("ci"), "h.test", 2222), "ci@h.test:2222");
    assert_eq!(host_text(None, "h.test", 2222), "h.test:2222");
}

#[test]
fn a_long_host_is_cut_from_the_left_at_every_size() {
    let mut app = welcome_app();
    let long = "x".repeat(60);
    with_hosts(
        &mut app,
        vec![conn(1, "n", Some("user"), &format!("{long}.example.test"))],
    );
    for (w, h) in [(80, 24), (120, 40)] {
        let s = lines(&mut app, w, h).join("\n");
        assert!(
            s.contains("…") && s.contains(".example.test") && !s.contains("user@"),
            "{w}x{h}\n{s}"
        );
    }
}

#[test]
fn a_click_on_a_host_asks_to_connect_and_a_gone_host_does_nothing() {
    let mut app = welcome_app();
    with_hosts(&mut app, hosts());
    lines(&mut app, 80, 24);
    let id = ConnId([2; 16]);
    crate::commands::welcome_ws::open_ssh(&mut app, id);
    assert_eq!(
        app.explorer.take_ssh_requests(),
        vec![SshRequest::Do(SshAction::Connect, id)]
    );
    with_hosts(&mut app, vec![conn(1, "build", None, "b.test")]);
    crate::commands::welcome_ws::open_ssh(&mut app, id);
    assert!(app.explorer.take_ssh_requests().is_empty());
}

#[test]
fn connect_ssh_sits_beside_add_workspace_and_opens_the_form_request() {
    let mut app = empty_welcome_app();
    with_hosts(&mut app, Vec::new());
    for (w, h) in [(80, 24), (40, 12)] {
        let rows = lines(&mut app, w, h);
        let row = rows.iter().find(|r| r.contains("Add workspace")).unwrap();
        assert!(row.contains("Connect SSH…"), "{w}x{h}\n{}", rows.join("\n"));
    }
    let (r, _) = app
        .welcome_hits
        .iter()
        .find(|(_, h)| *h == WelcomeHit::ConnectSsh)
        .cloned()
        .unwrap();
    crate::commands::welcome_ws::connect_ssh(&mut app);
    assert_eq!(app.explorer.take_ssh_requests(), vec![SshRequest::Add]);
    assert!(r.width > 0);
}

#[test]
fn connect_ssh_wraps_under_add_workspace_in_a_narrow_pane() {
    let mut app = empty_welcome_app();
    with_hosts(&mut app, Vec::new());
    app.settings.language = vr_config::UiLanguage::Vi;
    let rows = lines(&mut app, 40, 12);
    let add = rows.iter().position(|r| r.contains("Không gian")).unwrap();
    assert!(
        rows[add + 1].contains("Kết nối SSH…"),
        "{}",
        rows.join("\n")
    );
}

#[test]
fn the_tip_reads_its_key_from_the_keymap() {
    let mut app = welcome_app();
    let key = app.display_key("find.open").unwrap();
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(
        s.contains(&format!("Tip  {key}  Find in file or project")),
        "{s}"
    );
    // A rebound key shows as rebound.
    app.tip_seed = 1;
    let key = app.display_key("nav.goto_line").unwrap();
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(s.contains(&format!("{key}  Go to line")), "{s}");
}

#[test]
fn up_down_and_enter_walk_workspaces_then_hosts_and_scroll_past_the_window() {
    let mut app = welcome_app();
    let many: Vec<SshConn> = (1..=8)
        .map(|i| conn(i, &format!("host{i}"), None, &format!("h{i}.test")))
        .collect();
    with_hosts(&mut app, many);
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(s.contains("+3 more") && !s.contains("host8"), "{s}");
    for _ in 0..8 {
        key_press(&mut app, crossterm::event::KeyCode::Down);
    }
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(s.contains("host8") && !s.contains("host1 "), "{s}");
    key_press(&mut app, crossterm::event::KeyCode::Enter);
    assert_eq!(
        app.explorer.take_ssh_requests(),
        vec![SshRequest::Do(SshAction::Connect, ConnId([8; 16]))]
    );
    // Down at the end stays; Up walks back.
    key_press(&mut app, crossterm::event::KeyCode::Down);
    assert_eq!(app.welcome_sel, Some(7));
    key_press(&mut app, crossterm::event::KeyCode::Up);
    assert_eq!(app.welcome_sel, Some(6));
}

#[test]
fn enter_without_a_selection_and_the_keys_with_nothing_listed_are_left_alone() {
    let mut app = welcome_app();
    assert!(!crate::commands::welcome_ws::handle_key(
        &mut app,
        &crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Down,
            crossterm::event::KeyModifiers::NONE
        )
    ));
    with_hosts(&mut app, hosts());
    key_press(&mut app, crossterm::event::KeyCode::Enter);
    assert!(app.explorer.take_ssh_requests().is_empty());
}

#[test]
fn welcome_with_hosts_snapshots() {
    for (w, h) in [(80, 24), (120, 40), (40, 12)] {
        let mut app = empty_welcome_app();
        with_hosts(&mut app, hosts());
        app.welcome_sel = Some(1);
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("welcome_hosts_{w}x{h}"), t.backend());
    }
}

#[test]
fn welcome_with_hosts_vi_snapshots() {
    for (w, h) in [(80, 24), (40, 12)] {
        let mut app = empty_welcome_app();
        app.settings.language = vr_config::UiLanguage::Vi;
        with_hosts(&mut app, hosts());
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("welcome_hosts_vi_{w}x{h}"), t.backend());
    }
}

#[test]
fn keys_never_reach_lines_a_short_pane_did_not_draw() {
    let mut app = empty_welcome_app();
    with_hosts(&mut app, hosts());
    let s = lines(&mut app, 40, 12).join("\n");
    assert!(!s.contains("build") && !s.contains("edge"), "{s}");
    key_press(&mut app, crossterm::event::KeyCode::Down);
    key_press(&mut app, crossterm::event::KeyCode::Enter);
    assert!(app.explorer.take_ssh_requests().is_empty());
    assert_eq!(app.welcome_sel, None);
    // Tall enough to draw the hosts: the same keys walk and open them.
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(s.contains("build"), "{s}");
    key_press(&mut app, crossterm::event::KeyCode::Down);
    key_press(&mut app, crossterm::event::KeyCode::Enter);
    assert_eq!(
        app.explorer.take_ssh_requests(),
        vec![SshRequest::Do(SshAction::Connect, ConnId([1; 16]))]
    );
}

#[test]
fn a_key_the_user_bound_is_not_taken_by_the_welcome_list() {
    let mut app = empty_welcome_app();
    with_hosts(&mut app, hosts());
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("keymap.toml");
    std::fs::write(&user, "[editor]\n\"down\" = \"explorer.toggle_focus\"\n").unwrap();
    app.keymap = vr_config::Keymap::load(Some(&user)).0;
    let _ = lines(&mut app, 120, 40);
    key_press(&mut app, crossterm::event::KeyCode::Down);
    assert_eq!(app.welcome_sel, None);
    assert_eq!(app.focus, crate::app::Focus::Explorer);
    app.focus = crate::app::Focus::Editor;
    app.explorer.visible = false;
    let _ = lines(&mut app, 120, 40);
    key_press(&mut app, crossterm::event::KeyCode::Up);
    assert_eq!(app.welcome_sel, Some(1));
}

#[test]
fn the_tip_gives_way_before_the_start_block() {
    for folder in [true, false] {
        for h in 4..=16 {
            let mut app = if folder {
                welcome_app()
            } else {
                empty_welcome_app()
            };
            let s = lines(&mut app, 40, h).join("\n");
            assert!(!s.contains("Tip") || s.contains("START"), "{h}\n{s}");
        }
    }
    let mut app = welcome_app();
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(s.contains("START") && s.contains("Tip"), "{s}");
}

fn current_workspace_only(app: &mut App) {
    app.ws_list.entries = vec![crate::commands::welcome_ws::WsEntry {
        entry: vr_config::RecentWorkspace {
            file: None,
            roots: vec![PathBuf::from(ROOT)],
        },
        name: "shop".into(),
        detail: ROOT.into(),
        current: true,
        missing: false,
    }];
}

#[test]
fn the_keyboard_reaches_drawn_lines_that_have_no_click_target() {
    // The open workspace is drawn without a hit; the host after it is still reachable.
    let mut app = welcome_app();
    current_workspace_only(&mut app);
    with_hosts(&mut app, vec![conn(1, "build", None, "build.example.test")]);
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(s.contains("build"), "{s}");
    for _ in 0..2 {
        key_press(&mut app, crossterm::event::KeyCode::Down);
    }
    assert_eq!(app.welcome_sel, Some(1));
    key_press(&mut app, crossterm::event::KeyCode::Enter);
    assert_eq!(
        app.explorer.take_ssh_requests(),
        vec![SshRequest::Do(SshAction::Connect, ConnId([1; 16]))]
    );
}

#[test]
fn the_keyboard_walks_hosts_that_are_all_connected() {
    let mut app = welcome_app();
    current_workspace_only(&mut app);
    let mut up = vec![
        conn(1, "build", None, "build.example.test"),
        conn(2, "edge", None, "edge.example.test"),
    ];
    for c in &mut up {
        c.state = ConnState::Connected {
            place: vr_core::place::PlaceId(u32::from(c.id.0[0])),
        };
    }
    with_hosts(&mut app, up);
    let s = lines(&mut app, 120, 40).join("\n");
    assert!(s.contains("edge"), "{s}");
    for _ in 0..5 {
        key_press(&mut app, crossterm::event::KeyCode::Down);
    }
    assert_eq!(app.welcome_sel, Some(2));
    key_press(&mut app, crossterm::event::KeyCode::Enter);
    assert!(app.explorer.take_ssh_requests().is_empty());
}

/// A narrow pane shows each value whole with its unit, or without its less important part,
/// and cuts a text only with `…`.
#[test]
fn narrow_rows_keep_their_units_or_end_in_an_ellipsis() {
    let mut app = welcome_app();
    app.settings.language = crate::i18n::Lang::Vi;
    let rows = lines(&mut app, 26, 40);
    let screen = rows.join("\n");
    for whole in [
        "37%",
        "9.4 / 15.5 GiB",
        "0.3 /  2.0 GiB",
        "345.8 GiB",
        "3d 4h",
    ] {
        assert!(screen.contains(whole), "{whole}:\n{screen}");
    }
    assert!(!screen.contains("còn trống"), "{screen}");
    let tip = rows.iter().find(|r| r.contains("Mẹo")).expect("tip row");
    let tips = [
        app.t("welcome.tip_find"),
        app.t("welcome.tip_line"),
        app.t("welcome.tip_reveal"),
        app.t("welcome.tip_full_screen"),
        app.t("welcome.tip_comment"),
        app.t("welcome.tip_blame"),
    ];
    let whole = tips.iter().any(|t| tip.contains(t));
    assert!(whole || tip.trim_end().ends_with('…'), "{tip:?}");

    // Narrower still: the memory rows keep the used size.
    let screen = lines(&mut app, 20, 40).join("\n");
    for whole in ["37%", "9.4 GiB", "0.3 GiB", "345.8 GiB", "3d 4h"] {
        assert!(screen.contains(whole), "{whole}:\n{screen}");
    }
    // No room for any form: the value ends in `…`.
    let rows = lines(&mut app, 13, 40);
    let disk = rows.iter().find(|r| r.contains("Disk")).expect("disk row");
    assert!(disk.trim_end().ends_with('…'), "{disk:?}");
}
