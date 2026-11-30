//! The welcome screen (option B of T17) at 120x40, 80x24 and 40x12 with a fixed monitor
//! reading, its states (no Linux, missing fields, no files yet) and its colours.

use std::path::{Path, PathBuf};

use ratatui::style::Color;

use super::*;
use crate::monitor::{DiskUsage, MemInfo, Monitor, Reading};
use crate::theme::{ColorDepth, contrast, to_rgb};

const ROOT: &str = "/home/user/DEV/shop";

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

#[test]
fn disk_row_shows_used_total_and_free_at_every_size() {
    let mut app = welcome_app();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(screen.contains("DSK "), "{w}x{h}:\n{screen}");
        assert!(screen.contains("345.8 GiB free"), "{w}x{h}:\n{screen}");
        assert!(screen.contains("26%"), "{w}x{h}:\n{screen}");
    }
    let wide = lines(&mut app, 80, 24).join("\n");
    assert!(wide.contains("120.0/465.8 GiB"), "{wide}");
    // The rows that were there before are still on screen.
    for kept in ["CPU ", "RAM ", "SWP ", "LOAD", "VR-IDE", "RSS"] {
        assert!(wide.contains(kept), "{kept:?} pushed off:\n{wide}");
    }
    let tiny = lines(&mut app, 40, 12).join("\n");
    for kept in ["CPU ", "RAM ", "Go to file", "Quit"] {
        assert!(tiny.contains(kept), "{kept:?} pushed off:\n{tiny}");
    }
}

#[test]
fn disk_row_colours_follow_the_free_space() {
    let mut app = welcome_app();
    let theme = Theme::from_name(&app.settings.theme);
    let colour = |app: &mut App| {
        let t = draw(app, 120, 40);
        let buf = t.backend().buffer();
        for y in 0..buf.area.height {
            let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            if row.contains("DSK ") {
                let i = row.rfind('%').unwrap();
                let x = row[..i].chars().count() as u16 - 1;
                return buf[(x, y)].fg;
            }
        }
        panic!("no DSK row");
    };
    with_disk(&mut app, Some(disk(100.0, 50.0)));
    assert_eq!(colour(&mut app), theme.ok.fg.unwrap());
    with_disk(&mut app, Some(disk(100.0, 10.0)));
    assert_eq!(colour(&mut app), theme.warning.fg.unwrap());
    with_disk(&mut app, Some(disk(100.0, 2.0)));
    assert_eq!(colour(&mut app), theme.error.fg.unwrap());
}

#[test]
fn disk_in_tib_and_unreadable_disk() {
    let mut app = welcome_app();
    with_disk(&mut app, Some(disk(2048.0, 1024.0)));
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("1.0/2.0 TiB"), "{screen}");
    assert!(screen.contains("1.0 TiB free"), "{screen}");
    with_disk(&mut app, None);
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let screen = lines(&mut app, w, h).join("\n");
        let row = screen.lines().find(|l| l.contains("DSK ")).unwrap();
        assert!(row.contains('—'), "{w}x{h}: {row}");
    }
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

#[test]
fn welcome_snapshots() {
    let mut app = welcome_app();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("welcome_{w}x{h}"), t.backend());
    }
}

#[test]
fn welcome_shows_the_dashboard_parts_at_120x40() {
    let mut app = welcome_app();
    let screen = lines(&mut app, 120, 40).join("\n");
    for needle in [
        "SYSTEM",
        "START",
        "RECENT",
        "VR-IDE",
        "CPU 37%",
        "58 s",
        "C0 ",
        "C7 ",
        "RAM ",
        "9.4/15.5 GiB",
        " 61%",
        "SWP ",
        "0.3/2.0 GiB",
        " 15%",
        "LOAD 1.42 1.18 0.97",
        "UP 3d 4h",
        "1.2%",
        "48 MiB",
        "0.3% of RAM",
        "main · 1,284 files",
        "src/main.rs",
        "ctrl+p",
        "Go to file",
        "f1",
        "Command palette",
        "ctrl+e",
        "Explorer",
        "Open file",
        "ctrl+q",
        "Quit",
    ] {
        assert!(screen.contains(needle), "{needle:?} missing:\n{screen}");
    }
    assert!(screen.contains("ctrl+o"), "ctrl+o missing:\n{screen}");
}

#[test]
fn welcome_has_no_welcome_key_and_no_tabs_row_content() {
    let mut app = welcome_app();
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(!screen.to_lowercase().contains("welcome"), "{screen}");
}

#[test]
fn compact_drops_everything_but_cpu_ram_and_four_keys() {
    let mut app = welcome_app();
    let screen = lines(&mut app, 40, 12).join("\n");
    for gone in ["SYSTEM", "SWP", "LOAD", "UP ", "VR-IDE", "RECENT", "│"] {
        assert!(
            !screen.contains(gone),
            "{gone:?} should be dropped:\n{screen}"
        );
    }
    for kept in [
        "CPU ",
        "RAM ",
        "Go to file",
        "Command palette",
        "Explorer",
        "Quit",
    ] {
        assert!(screen.contains(kept), "{kept:?} missing:\n{screen}");
    }
    // The row the project root used to take holds the AI button (D77).
    assert!(screen.contains("+ AI session"), "{screen}");
}

#[test]
fn every_row_stays_inside_the_screen_at_odd_sizes() {
    let mut app = welcome_app();
    for (w, h) in [
        (1, 1),
        (10, 3),
        (30, 8),
        (63, 15),
        (64, 16),
        (100, 20),
        (110, 26),
        (200, 60),
    ] {
        let t = draw(&mut app, w, h);
        assert_eq!(t.backend().buffer().area.width, w);
    }
}

#[test]
fn meters_use_the_three_thresholds() {
    let mut app = welcome_app();
    let theme = Theme::from_name(&app.settings.theme);
    let t = draw(&mut app, 120, 40);
    let buf = t.backend().buffer();
    let colour_of = |text: &str| {
        for y in 0..buf.area.height {
            let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            if let Some(i) = row.find(text) {
                let x = row[..i].chars().count() as u16;
                return buf[(x, y)].fg;
            }
        }
        panic!("{text} not drawn");
    };
    // 61 % RAM is orange (60..84), 15 % swap green, core 4 at 88 % red.
    assert_eq!(colour_of("61%"), theme.warning.fg.unwrap());
    assert_eq!(colour_of("15%"), theme.ok.fg.unwrap());
    assert_eq!(colour_of("88%"), theme.error.fg.unwrap());
    assert_eq!(colour_of("42%"), theme.ok.fg.unwrap());
}

#[test]
fn bars_show_the_true_share() {
    let mut app = welcome_app();
    let l = lines(&mut app, 80, 24);
    let ram = l.iter().find(|l| l.contains("RAM ")).unwrap();
    let filled = ram.matches('█').count();
    let track = ram.matches('░').count();
    // 14 cells at 60.6 % (rounded to 8).
    assert_eq!((filled, track), (8, 6), "{ram}");
}

#[test]
fn missing_fields_show_a_dash_and_never_panic() {
    let mut app = welcome_app();
    app.monitor = Monitor::fixed(Reading::default(), &[], &[]);
    app.monitor.branch = None;
    app.file_index = None;
    app.recent.clear();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(screen.contains('—'), "{w}x{h}:\n{screen}");
    }
    let screen = lines(&mut app, 80, 24).join("\n");
    assert!(
        !screen.contains("RECENT"),
        "no recent block without files:\n{screen}"
    );
}

#[test]
fn off_linux_the_panel_says_so() {
    let mut app = welcome_app();
    app.monitor = Monitor::new(Box::new(crate::monitor::ProcFs), false);
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(screen.contains("monitor: Linux only"), "{w}x{h}:\n{screen}");
        assert!(!screen.contains("RAM "), "{w}x{h}:\n{screen}");
        assert!(screen.contains("disk: n/a"), "{w}x{h}:\n{screen}");
        assert!(!screen.contains("DSK "), "{w}x{h}:\n{screen}");
    }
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
    // With `terminal.toggle` bound (M5) its row shows the key; with ctrl+` removed by the user
    // there is no "Terminal" row rather than "run terminal.toggle".
    let screen = lines(&mut app, 120, 40).join("\n");
    let row = screen
        .lines()
        .find(|l| l.contains("Terminal"))
        .expect("Terminal row");
    assert!(row.contains("ctrl+`"), "{screen}");
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("keymap.toml");
    std::fs::write(
        &user,
        "\"ctrl+`\" = \"\"\n[terminal]\n\"ctrl+`\" = \"\"\n[ai]\n\"ctrl+`\" = \"\"\n",
    )
    .unwrap();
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
    app.recent = vec![Path::new(ROOT).join("a/very/deeply/nested/directory/with/a/file_name.rs")];
    let screen = lines(&mut app, 80, 24).join("\n");
    let row = screen
        .lines()
        .find(|l| l.contains("file_name.rs"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(
        row.contains("  …") && row.contains("/file_name.rs"),
        "{row}"
    );
}

/// Every drawn glyph that carries information reads on the theme background: 4.5:1 for text,
/// 3:1 for the separator tone. Tracks, rules and the divider are decorative and skipped.
#[test]
fn welcome_colours_meet_contrast_in_every_painted_theme() {
    for depth in [ColorDepth::TrueColor, ColorDepth::Indexed256] {
        for theme in [Theme::synthwave_with(depth), Theme::dracula_with(depth)] {
            let mut app = welcome_app();
            let bg = to_rgb(theme.text.bg.unwrap()).unwrap();
            for (w, h) in [(120, 40), (80, 24), (40, 12)] {
                let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
                t.draw(|f| render_with(f, &mut app, &theme)).unwrap();
                let buf = t.backend().buffer();
                for y in 1..h - 1 {
                    for x in 0..w {
                        let c = &buf[(x, y)];
                        let s = c.symbol();
                        if s.trim().is_empty() || matches!(s, "░" | "│" | "─") {
                            continue;
                        }
                        let (Color::Rgb(..) | Color::Indexed(_)) = c.fg else {
                            panic!("{s:?} at {x},{y} has no explicit colour");
                        };
                        let floor = if Some(c.fg) == theme.gutter.fg {
                            3.0
                        } else {
                            4.5
                        };
                        // A button (AI, D77) is read against its own background.
                        let under = to_rgb(c.bg).unwrap_or(bg);
                        let ratio = contrast(to_rgb(c.fg).unwrap(), under);
                        assert!(
                            ratio >= floor,
                            "{depth:?} {w}x{h} {s:?} at {x},{y}: {:?} on bg is {ratio:.2}",
                            c.fg
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn unpainted_themes_render_without_panicking() {
    for name in ["dark", "light"] {
        let mut app = welcome_app();
        app.settings.theme = name.into();
        for (w, h) in [(120, 40), (80, 24), (40, 12)] {
            let screen = lines(&mut app, w, h).join("\n");
            assert!(screen.contains("RAM "), "{name} {w}x{h}");
        }
    }
}

#[test]
fn compact_shows_every_hint_when_rows_allow() {
    let mut app = welcome_app();
    for (w, h) in [(50, 24), (60, 14)] {
        let screen = lines(&mut app, w, h).join("\n");
        for title in [
            "Go to file",
            "Command palette",
            "Explorer",
            "Open file",
            "Quit",
        ] {
            assert!(screen.contains(title), "{w}x{h} lacks {title:?}:\n{screen}");
        }
    }
}

#[test]
fn cut_cores_are_counted() {
    let mut app = welcome_app();
    let mut r = reading();
    r.cores = (0..24).map(|i| i as f32 * 4.0).collect();
    app.monitor = Monitor::fixed(r, &history(0), &history(5));
    // 120x40 shows 12 core bars, 80x24 as many glyphs as fit before the marker.
    let full = lines(&mut app, 120, 40).join("\n");
    assert!(full.contains("C11 ") && !full.contains("C12 "), "{full}");
    assert!(full.contains("+12"), "{full}");
    let medium = lines(&mut app, 80, 24);
    let row = medium.iter().find(|l| l.contains("CORE")).unwrap();
    let shown = row.matches(|c: char| "▁▂▃▄▅▆▇█".contains(c)).count();
    assert!(
        shown < 24 && row.contains(&format!("+{}", 24 - shown)),
        "{row}"
    );
    // All cores fit: no marker.
    app.monitor = Monitor::fixed(reading(), &history(0), &history(5));
    let medium = lines(&mut app, 80, 24);
    assert!(!medium.iter().any(|l| l.contains("CORE") && l.contains('+')));
}

#[test]
fn history_label_matches_the_graph_width() {
    let mut app = welcome_app();
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(
        screen.contains("58 s") && !screen.contains("60 s"),
        "{screen}"
    );
    // Wider than the ring: the label is the ring length.
    let screen = lines(&mut app, 160, 40).join("\n");
    assert!(screen.contains("60 s"), "{screen}");
}

#[test]
fn legacy_keyboard_welcome_shows_the_same_reachable_keys() {
    let mut app = welcome_app();
    app.keyboard_enhanced = false;
    let screen = lines(&mut app, 120, 40).join("\n");
    // Every default key is deliverable by a legacy terminal (USER-5): nothing is left out.
    let open = screen
        .lines()
        .find(|l| l.contains("Open file"))
        .expect("Open file hint");
    assert!(open.contains("ctrl+o"), "{open}");
    for kept in ["ctrl+p", "f1", "ctrl+e", "ctrl+q", "ctrl+`"] {
        assert!(screen.contains(kept), "{kept}:\n{screen}");
    }
    for gone in ["alt+", "ctrl+shift", "ctrl+alt"] {
        assert!(!screen.contains(gone), "{gone}:\n{screen}");
    }
    let t = draw(&mut app, 120, 40);
    insta::assert_snapshot!("welcome_legacy_keyboard_120x40", t.backend());
}

/// The compact welcome leaves the project root to the status bar and gives its row to a hint.
#[test]
fn compact_welcome_does_not_repeat_the_root_and_shows_one_more_hint() {
    let mut app = welcome_app();
    let l = lines(&mut app, 40, 10);
    // Row 0 is the tab row.
    let body = l[1..l.len() - 1].join("\n");
    assert!(!body.contains("/home/user"), "{body}");
    assert!(l.last().unwrap().contains("/home/user"), "{l:?}");
    let shown = [
        "Go to file",
        "Command palette",
        "Explorer",
        "Quit",
        "Open file",
        "Terminal",
    ]
    .iter()
    .filter(|t| body.contains(*t))
    .count();
    // The AI button (D77) takes the row of the extra hint.
    assert_eq!(shown, 2, "{body}");
}

// ---- several roots (W-2) ----------------------------------------------------------------------

const WEB: &str = "/home/user/DEV/web";
const DOCS: &str = "/home/user/DEV/docs";

/// `welcome_app` with three roots (`docs` gone from disk), their branches, an index over
/// them and two recent workspaces.
fn multi_root_app() -> App {
    use crate::app::RootInfo;
    let mut app = welcome_app();
    let roots = [PathBuf::from(ROOT), PathBuf::from(WEB), PathBuf::from(DOCS)];
    let (ws, _) = crate::workspace::Workspace::from_paths(&roots).unwrap();
    app.workspace = ws;
    app.root_info = vec![
        RootInfo {
            path: PathBuf::from(ROOT),
            branch: Some("main".into()),
            missing: false,
        },
        RootInfo {
            path: PathBuf::from(WEB),
            branch: Some("feature/login".into()),
            missing: false,
        },
        RootInfo {
            path: PathBuf::from(DOCS),
            branch: None,
            missing: true,
        },
    ];
    let mut files: Vec<PathBuf> = (0..1284)
        .map(|i| PathBuf::from(format!("shop/src/f{i}.rs")))
        .collect();
    files.extend((0..312).map(|i| PathBuf::from(format!("web/src/c{i}.ts"))));
    app.file_index = Some(vr_fs::FileIndex::from_paths(ROOT, files));
    app.count_root_files();
    app.recent_workspaces.entries = vec![
        vr_config::RecentWorkspace {
            file: None,
            roots: roots.to_vec(),
        },
        vr_config::RecentWorkspace {
            file: Some(PathBuf::from("/home/user/DEV/team.vr-workspace")),
            roots: vec![PathBuf::from(ROOT), PathBuf::from("/home/user/DEV/api")],
        },
        vr_config::RecentWorkspace {
            file: None,
            roots: vec![PathBuf::from("/home/user/old/blog")],
        },
    ];
    app
}

#[test]
fn welcome_multi_root_snapshots() {
    let mut app = multi_root_app();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("welcome_multi_root_{w}x{h}"), t.backend());
    }
}

#[test]
fn welcome_lists_each_root_and_the_recent_workspaces() {
    let mut app = multi_root_app();
    let screen = lines(&mut app, 120, 40).join("\n");
    for needle in [
        "PROJECT",
        "shop",
        "main · 1,284 files",
        "web",
        "feature/login · 312 files",
        "docs",
        "missing",
        "WORKSPACES",
        "team",
        "blog",
    ] {
        assert!(screen.contains(needle), "{needle:?} missing:\n{screen}");
    }
    // Numbered as `/ws recent` takes them; the workspace now open (1) is not offered again.
    assert!(
        screen.contains("2  team") && screen.contains("3  blog"),
        "{screen}"
    );
    assert!(!screen.contains("1  shop"), "{screen}");
    // One root: no PROJECT list, the dashboard as before (snapshots above).
    let mut one = welcome_app();
    let screen = lines(&mut one, 120, 40).join("\n");
    assert!(!screen.contains("PROJECT"), "{screen}");
}

/// W-2 QC: one file is "1 file", in the PROJECT block and on the one-root project line.
#[test]
fn one_file_is_singular() {
    let mut app = multi_root_app();
    let files = vec![
        PathBuf::from("shop/src/main.rs"),
        PathBuf::from("web/a.ts"),
        PathBuf::from("web/b.ts"),
    ];
    app.file_index = Some(vr_fs::FileIndex::from_paths(ROOT, files));
    app.count_root_files();
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("main · 1 file "), "{screen}");
    assert!(screen.contains("feature/login · 2 files"), "{screen}");
    assert!(!screen.contains("1 files"), "{screen}");
    let mut one = welcome_app();
    one.file_index = Some(vr_fs::FileIndex::from_paths(
        ROOT,
        vec![PathBuf::from("src/main.rs")],
    ));
    let screen = lines(&mut one, 120, 40).join("\n");
    assert!(screen.contains("main · 1 file"), "{screen}");
    assert!(!screen.contains("1 files"), "{screen}");
}

#[test]
fn a_click_on_a_recent_workspace_opens_it() {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    for f in ["a", "b", "c"] {
        std::fs::create_dir(base.join(f)).unwrap();
    }
    let (mut app, _) = test_app(&base.join("a"));
    app.recent_workspaces.entries = vec![
        vr_config::RecentWorkspace {
            file: None,
            roots: vec![base.join("a")],
        },
        vr_config::RecentWorkspace {
            file: None,
            roots: vec![base.join("b"), base.join("c")],
        },
    ];
    let t = draw(&mut app, 120, 40);
    let text = format!("{}", t.backend());
    let (y, line) = text
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("b, c"))
        .unwrap_or_else(|| panic!("no recent workspace row:\n{text}"));
    let shown = line.trim_matches('"');
    let x = shown[..shown.find("b, c").unwrap()].chars().count() as u16;
    app.handle_mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: x,
        row: y as u16,
        modifiers: crossterm::event::KeyModifiers::NONE,
    });
    assert_eq!(app.workspace.paths(), [base.join("b"), base.join("c")]);
}

// ---- no folder (run 7 T1: AC-1, AC-2) ----------------------------------------------------------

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

#[test]
fn welcome_without_a_folder_snapshots() {
    let mut app = empty_welcome_app();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("welcome_no_folder_{w}x{h}"), t.backend());
    }
}

/// AC-2: the button and its key at every size, a click area exactly on the button, and no
/// project line (no root, no branch, no file count).
#[test]
fn welcome_without_a_folder_shows_the_add_workspace_button_and_its_key() {
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let mut app = empty_welcome_app();
        let screen = lines(&mut app, w, h).join("\n");
        assert!(
            screen.contains("+ Add workspace") && screen.contains("shift+f1"),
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
        // The buttons line up: each is padded to the widest face (the SSH entry).
        let widest = crate::ui::welcome::add_workspace_face(&app)
            .chars()
            .count()
            .max(" SSH: Connect to Host… ".chars().count());
        assert_eq!(usize::from(r.width), widest);
        let t = draw(&mut app, w, h);
        let row: String = (r.x..r.x + r.width)
            .map(|x| t.backend().buffer()[(x, r.y)].symbol().to_string())
            .collect();
        assert_eq!(
            row.trim_end(),
            crate::ui::welcome::add_workspace_face(&app).trim_end(),
            "{w}x{h}"
        );
        // The button wears the theme's button colours.
        let cell = &t.backend().buffer()[(r.x + 1, r.y)];
        assert_eq!(
            cell.bg,
            Theme::from_name(&app.settings.theme)
                .button_selected
                .bg
                .unwrap(),
            "{w}x{h}"
        );
    }
    // With a folder the dashboard is as before: no button.
    let mut app = welcome_app();
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(!screen.contains("Add workspace"), "{screen}");
    assert!(
        app.welcome_hits
            .iter()
            .all(|(_, h)| *h != crate::ui::welcome::WelcomeHit::AddWorkspace)
    );
}

fn click_at(app: &mut App, column: u16, row: u16) {
    app.handle_mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    });
}

/// AC-R1: the SSH entry sits in the action list with its key, at every size, and a click on
/// it runs `remote.connect` (the host list of `/remote`).
#[test]
fn welcome_remote_connect_entry_shows_its_key_and_a_click_opens_the_host_list() {
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let mut app = empty_welcome_app();
        let screen = lines(&mut app, w, h).join("\n");
        assert!(
            screen.contains("SSH: Connect to Host…   ctrl+f1"),
            "{w}x{h}:\n{screen}"
        );
        let hit = app
            .welcome_hits
            .iter()
            .find(|(_, h)| *h == crate::ui::welcome::WelcomeHit::RemoteConnect)
            .unwrap_or_else(|| panic!("no SSH entry at {w}x{h}"))
            .0;
        click_at(&mut app, hit.x + 2, hit.y);
        assert_eq!(
            app.palette.as_ref().map(|p| p.input.text().to_string()),
            Some("/remote ".to_string()),
            "{w}x{h}"
        );
    }
    // Vietnamese text, same entry.
    let mut app = empty_welcome_app();
    app.settings.language = vr_config::UiLanguage::Vi;
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("SSH: Kết nối tới máy chủ…"), "{screen}");
}

/// Plan ssh-ws §3 (S9): the welcome screen is the window's own (LOCAL) screen. With an SSH
/// place open, and active, it keeps both entries (Add workspace and SSH) at every size, and
/// its disk figure stays on this machine's folder.
#[test]
fn welcome_keeps_both_entries_and_a_local_disk_with_an_ssh_place_active() {
    let mut app = empty_welcome_app();
    let ssh = app.places.test_add("bob@devbox");
    app.places.last = ssh;
    assert_eq!(app.active_place(), ssh);
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(screen.contains("Add workspace"), "{w}x{h}:\n{screen}");
        assert!(screen.contains("SSH: Connect"), "{w}x{h}:\n{screen}");
        for hit in [
            crate::ui::welcome::WelcomeHit::AddWorkspace,
            crate::ui::welcome::WelcomeHit::RemoteConnect,
        ] {
            assert!(
                app.welcome_hits.iter().any(|(_, h)| *h == hit),
                "{w}x{h}: {hit:?}"
            );
        }
    }
    app.tick(std::time::Instant::now());
    let home = crate::session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    assert_eq!(app.monitor.disk_path(), home.as_path());
}

/// SEC-R8: a remote window has no Add workspace button (it would raise the local picker) and
/// no SSH entry; a click where the button was opens nothing.
#[test]
fn welcome_in_a_remote_window_draws_no_local_picker_button() {
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs: std::sync::Arc<dyn vr_fs::WorkspaceFs> =
        std::sync::Arc::new(crate::place_tests::ServerFs(vr_fs::LocalFs::new()));
    let mut app = empty_welcome_app();
    app.become_remote(crate::place::RemotePlace::new(remote, fs))
        .expect("a local window turns remote");
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(!screen.contains("Add workspace"), "{w}x{h}:\n{screen}");
        assert!(!screen.contains("SSH: Connect"), "{w}x{h}:\n{screen}");
        assert!(
            app.welcome_hits.iter().all(|(_, h)| !matches!(
                h,
                crate::ui::welcome::WelcomeHit::AddWorkspace
                    | crate::ui::welcome::WelcomeHit::RemoteConnect
            )),
            "{w}x{h}"
        );
        click_at(&mut app, 2, 2);
        assert!(app.folder_picker.is_none(), "{w}x{h}");
    }
}

/// SEC-R8: a remote window never opens the local folder picker, by the key (shift+f1), the
/// palette command or the welcome click arm; each shows the one refusal notice.
#[test]
fn remote_window_add_workspace_never_opens_the_local_picker() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs: std::sync::Arc<dyn vr_fs::WorkspaceFs> =
        std::sync::Arc::new(crate::place_tests::ServerFs(vr_fs::LocalFs::new()));
    let mut app = empty_welcome_app();
    app.become_remote(crate::place::RemotePlace::new(remote, fs))
        .expect("a local window turns remote");
    let want = crate::place::not_available(crate::i18n::Lang::En, "Opening a local folder");
    assert!(want.contains("SSH workspace"), "{want}");
    let seen = |app: &App| app.notices.iter().any(|n| n.text == want);

    app.handle_key(KeyEvent::new(KeyCode::F(1), KeyModifiers::SHIFT));
    assert!(app.folder_picker.is_none(), "key");
    assert!(seen(&app), "key: no notice");

    app.notices.clear();
    app.run_command("workspace.add_workspace", crate::commands::CmdArgs::None);
    assert!(app.folder_picker.is_none(), "palette");
    assert!(seen(&app), "palette: no notice");

    app.notices.clear();
    app.add_workspace_action();
    assert!(app.folder_picker.is_none(), "click arm");
    assert!(seen(&app), "click arm: no notice");
}

#[test]
fn welcome_has_no_recent_rule_without_a_recent_row() {
    let mut app = multi_root_app();
    let rows = lines(&mut app, 80, 24);
    for (i, line) in rows.iter().enumerate() {
        if line.contains("RECENT") {
            let next = rows.get(i + 1).map_or("", String::as_str);
            let left: String = next.chars().take(40).collect();
            assert!(
                !left.trim().is_empty(),
                "RECENT rule with nothing under it:\n{}",
                rows.join("\n")
            );
        }
    }
}

// ---- calendar block (AC-18, D53/D54, D62) ----

use crate::ui::welcome::{TEST_TODAY, local_date, set_today};

/// Seconds since the epoch of a UTC wall time.
fn utc(y: i64, mo: i64, d: i64, h: i64) -> i64 {
    crate::ai::usage::days_from_civil(y, mo, d) * 86_400 + h * 3600
}

#[test]
fn local_date_follows_the_zone() {
    use crate::ai::limits::Zone;
    let at = utc(2025, 1, 1, 20);
    assert_eq!(local_date(at, &Zone::fixed("UTC", 0)), (2025, 1, 1));
    assert_eq!(
        local_date(at, &Zone::fixed("Asia/Ho_Chi_Minh", 7 * 3600)),
        (2025, 1, 2)
    );
    let early = utc(2025, 1, 1, 2);
    assert_eq!(
        local_date(early, &Zone::fixed("America/New_York", -5 * 3600)),
        (2024, 12, 31)
    );
}

/// What the almanac says about `TEST_TODAY` (2025-01-01), as the block must show it.
fn test_day() -> vr_almanac::Day {
    let (y, m, d) = TEST_TODAY;
    vr_almanac::Almanac::try_for_date(y, m, d).unwrap()
}

#[test]
fn the_calendar_block_shows_the_whole_day_at_120x40() {
    set_today(TEST_TODAY);
    for (i, mut app) in [welcome_app(), empty_welcome_app(), multi_root_app()]
        .into_iter()
        .enumerate()
    {
        let screen = lines(&mut app, 120, 40).join("\n");
        let day = test_day();
        let mut want = vec![
            "CALENDAR".to_string(),
            "Thứ Tư".to_string(),
            "Âm lịch 2/12".to_string(),
            "Ngày Canh Ngọ".to_string(),
            "Tháng Đinh Sửu".to_string(),
            "Năm Giáp Thìn".to_string(),
            "Tiết Đông chí".to_string(),
            "Thiên Lao Hắc Đạo".to_string(),
            "Trực Phá".to_string(),
            "Sâm".to_string(),
            "Xung tuổi Tý".to_string(),
            "Hỷ thần Tây Bắc".to_string(),
            "Tài thần Tây Nam".to_string(),
            "Nên".to_string(),
            "Kiêng".to_string(),
        ];
        // Several roots leave the page the fewest rows: the late lines (trực/sao, xung, saying,
        // travel) are the first to go.
        let late = ["thần", "Trực", "Sâm"];
        if i == 2 {
            want.retain(|w| !late.iter().any(|l| w.contains(l)));
        }
        want.extend(
            day.auspicious_hours()
                .map(|h| h.can_chi.branch.name().to_string()),
        );
        want.push(day.good_for()[0].to_string());
        want.push(day.avoid()[0].to_string());
        // The saying may wrap: its first word is enough to find it.
        if i != 2 {
            want.push(day.saying.split_whitespace().next().unwrap().to_string());
        }
        for w in &want {
            assert!(screen.contains(w.as_str()), "{w:?} missing:\n{screen}");
        }
        // The monitor above it is untouched.
        for kept in ["SYSTEM", "DSK ", "VR-IDE", "RSS"] {
            assert!(screen.contains(kept), "{kept:?} pushed off:\n{screen}");
        }
    }
}

/// The text of columns `from..` of each row.
fn right_part(rows: &[String], from: usize) -> Vec<String> {
    rows.iter()
        .map(|r| r.chars().skip(from).collect::<String>())
        .collect()
}

#[test]
fn the_calendar_block_has_a_compact_form_at_80x24() {
    set_today(TEST_TODAY);
    for mut app in [welcome_app(), empty_welcome_app(), multi_root_app()] {
        let rows = lines(&mut app, 80, 24);
        let right = right_part(&rows, 41).join("\n");
        for w in [
            "CALENDAR",
            "Thứ Tư 01/01/2025",
            "2/12",
            "Ngày Canh Ngọ",
            "Tiết Đông chí",
            "Thiên Lao Hắc Đạo",
            "Giờ tốt",
            "Xung tuổi Tý",
        ] {
            assert!(right.contains(w), "{w:?} missing:\n{right}");
        }
        for kept in ["SYSTEM", "DSK ", "LOAD", "VR-IDE", "RSS"] {
            assert!(right.contains(kept), "{kept:?} pushed off:\n{right}");
        }
        // The block sits under the monitor and leaves the status bar alone.
        let rss = rows.iter().position(|r| r.contains("RSS")).unwrap();
        let rule = rows.iter().position(|r| r.contains("CALENDAR")).unwrap();
        assert!(rule > rss + 1, "{}", rows.join("\n"));
        assert!(!rows[23].contains('│'), "{}", rows.join("\n"));
    }
}

#[test]
fn the_compact_welcome_shows_one_date_line_and_keeps_the_rest() {
    set_today(TEST_TODAY);
    for mut app in [welcome_app(), empty_welcome_app(), multi_root_app()] {
        let before = lines(&mut app, 40, 12);
        let date = &before[2];
        assert!(date.contains("01/01/2025"), "{}", before.join("\n"));
        assert!(date.contains("ÂL 2/12/2024"), "{}", before.join("\n"));
        let screen = before.join("\n");
        for kept in ["AI session", "CPU ", "RAM ", "DSK ", "Go to file"] {
            assert!(screen.contains(kept), "{kept:?} pushed off:\n{screen}");
        }
        // Only that line: no other almanac row at 40x12.
        assert!(!screen.contains("CALENDAR"), "{screen}");
        assert!(!screen.contains("Giờ tốt"), "{screen}");
    }
}

#[test]
fn the_compact_date_line_shortens_the_weekday_before_it_clips() {
    set_today(TEST_TODAY);
    let mut app = welcome_app();
    let narrow = lines(&mut app, 30, 12);
    assert!(narrow[2].contains("T4 01/01/2025"), "{}", narrow.join("\n"));
    let tiny = lines(&mut app, 16, 12);
    assert!(tiny[2].contains("01/01/2025"), "{}", tiny.join("\n"));
    assert!(!tiny[2].contains('…'), "{}", tiny.join("\n"));
}

#[test]
fn a_leap_month_is_marked() {
    // The first day of 2023's leap month (Vietnam: tháng 2 nhuận Quý Mão).
    let leap = (1..=120)
        .map(|n| {
            let (y, m, d) = crate::ai::usage::civil_from_days(
                crate::ai::usage::days_from_civil(2023, 1, 1) + n,
            );
            (y as i32, m as u32, d as u32)
        })
        .find(|&(y, m, d)| {
            vr_almanac::Almanac::try_for_date(y, m, d)
                .unwrap()
                .lunar
                .leap
        })
        .unwrap();
    set_today(leap);
    let mut app = welcome_app();
    let wide = lines(&mut app, 120, 40).join("\n");
    assert!(wide.contains("nhuận"), "{wide}");
    let tiny = lines(&mut app, 40, 12);
    assert!(tiny[2].contains("nhuận"), "{}", tiny.join("\n"));
    set_today(TEST_TODAY);
}

#[test]
fn the_block_follows_the_date_when_the_day_changes() {
    let mut app = welcome_app();
    set_today((2025, 1, 1));
    let first = lines(&mut app, 120, 40).join("\n");
    set_today((2025, 1, 2));
    let second = lines(&mut app, 120, 40).join("\n");
    set_today(TEST_TODAY);
    assert!(
        first.contains("Thứ Tư") && !first.contains("Thứ Năm"),
        "{first}"
    );
    assert!(second.contains("Thứ Năm"), "{second}");
    assert!(second.contains("Âm lịch 3/12"), "{second}");
}

#[test]
fn a_date_outside_the_almanac_shows_the_date_and_says_so() {
    // D62: the clock is input; a date the almanac cannot read never panics.
    set_today((2250, 3, 4));
    let mut app = welcome_app();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let screen = lines(&mut app, w, h).join("\n");
        assert!(screen.contains("04/03/2250"), "{w}x{h}:\n{screen}");
        assert!(!screen.contains("Giờ tốt"), "{w}x{h}:\n{screen}");
        if w > 40 {
            assert!(screen.contains("không có lịch âm"), "{w}x{h}:\n{screen}");
        }
    }
    set_today((2025, 2, 30));
    for (w, h) in [(120, 40), (40, 12), (1, 1), (30, 8)] {
        let _ = lines(&mut app, w, h);
    }
    set_today(TEST_TODAY);
}

#[test]
fn the_calendar_block_never_runs_past_the_screen_with_many_cores() {
    set_today(TEST_TODAY);
    let mut app = welcome_app();
    let mut r = reading();
    r.cores = vec![50.0; 16];
    app.monitor = Monitor::fixed(r, &history(0), &history(5));
    for (w, h) in [
        (120, 40),
        (110, 26),
        (200, 60),
        (80, 24),
        (64, 16),
        (100, 20),
    ] {
        let rows = lines(&mut app, w, h);
        assert_eq!(rows.len(), usize::from(h));
        // The status bar (last row) is not overdrawn.
        assert_eq!(
            rows[usize::from(h) - 1].trim(),
            ROOT,
            "{w}x{h}:\n{}",
            rows.join("\n")
        );
        let screen = rows.join("\n");
        if screen.contains("CALENDAR") {
            assert!(
                screen.contains("Thứ Tư"),
                "{w}x{h}: rule without the day\n{screen}"
            );
        }
    }
}

// ---- calendar redraw C3: month grid + the day's page (left-bottom), week strip (narrow) ----

use crate::i18n::Lang;

/// 28 Nov 2026: a Saturday, and a six-week month with Monday first.
const NOV_2026: (i32, u32, u32) = (2026, 11, 28);
/// 10 Feb 2027: four weeks (Monday 1 to Sunday 28).
const FEB_2027: (i32, u32, u32) = (2027, 2, 10);

fn on(mut app: App, date: (i32, u32, u32), lang: Lang) -> App {
    set_today(date);
    app.settings.language = lang;
    app
}

fn lang_name(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::Vi => "vi",
    }
}

#[test]
fn calendar_snapshots_six_week_month() {
    for lang in [Lang::En, Lang::Vi] {
        let mut app = on(welcome_app(), NOV_2026, lang);
        for (w, h) in [(120, 36), (120, 40), (80, 24), (40, 12)] {
            let t = draw(&mut app, w, h);
            insta::assert_snapshot!(
                format!("welcome_cal_nov2026_{}_{w}x{h}", lang_name(lang)),
                t.backend()
            );
        }
    }
    set_today(TEST_TODAY);
}

#[test]
fn calendar_snapshots_four_week_month() {
    for lang in [Lang::En, Lang::Vi] {
        let mut app = on(welcome_app(), FEB_2027, lang);
        for (w, h) in [(120, 36), (80, 24)] {
            let t = draw(&mut app, w, h);
            insta::assert_snapshot!(
                format!("welcome_cal_feb2027_{}_{w}x{h}", lang_name(lang)),
                t.backend()
            );
        }
    }
    set_today(TEST_TODAY);
}

#[test]
fn calendar_snapshots_multi_root_narrow_form() {
    for lang in [Lang::En, Lang::Vi] {
        let mut app = on(multi_root_app(), NOV_2026, lang);
        for (w, h) in [(120, 36), (120, 40)] {
            let t = draw(&mut app, w, h);
            insta::assert_snapshot!(
                format!("welcome_cal_multi_root_{}_{w}x{h}", lang_name(lang)),
                t.backend()
            );
        }
    }
    set_today(TEST_TODAY);
}

#[test]
fn the_grid_starts_on_monday_ends_on_sunday_and_has_no_inner_divider() {
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let rows = lines(&mut app, 120, 36);
    let head = rows
        .iter()
        .find(|r| r.contains("T2") && r.contains("CN"))
        .unwrap_or_else(|| panic!("no weekday heading:\n{}", rows.join("\n")));
    assert!(
        head.find("T2").unwrap() < head.find("CN").unwrap(),
        "{head}"
    );
    // The page sits beside the grid with air between them, not a rule: no `│` inside the block
    // left of the screen's own column divider.
    let head_row = rows.iter().position(|r| r == head).unwrap();
    for r in &rows[head_row..head_row + 7] {
        let left: String = r.chars().take(58).collect();
        assert!(!left.contains('│'), "{}", rows.join("\n"));
    }
    assert!(rows[head_row + 6].contains("30"), "{}", rows.join("\n"));
    // 1 Nov 2026 is a Sunday: the last column of the first week.
    assert!(
        rows[head_row + 1].trim_start().starts_with('1'),
        "{}",
        rows.join("\n")
    );
    set_today(TEST_TODAY);
}

#[test]
fn a_six_week_month_never_clips_and_shortens_the_hours_instead() {
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let rows = lines(&mut app, 120, 36);
    let screen = rows.join("\n");
    for need in [
        "Tiết",
        "Giờ tốt",
        "Nên",
        "Kiêng",
        "Ngày",
        "Năm",
        "Âm lịch 20/10",
    ] {
        assert!(screen.contains(need), "{need:?} missing:\n{screen}");
    }
    // The hours collapsed to their names (no spans), the grid is whole.
    assert!(!screen.contains("23–1"), "{screen}");
    // Status bar (last row) untouched, rows inside the screen.
    assert_eq!(rows.len(), 36);
    assert_eq!(rows[35].trim(), ROOT, "{screen}");
    // With the two extra rows of 120x40 the hours get their spans back.
    let tall = lines(&mut app, 120, 40).join("\n");
    assert!(tall.contains("23–1"), "{tall}");
    set_today(TEST_TODAY);
}

#[test]
fn a_four_week_month_leaves_no_dead_row_under_the_page() {
    let mut app = on(welcome_app(), FEB_2027, Lang::Vi);
    let rows = lines(&mut app, 120, 36);
    let rule = rows.iter().position(|r| r.contains("LỊCH")).unwrap();
    let left = |r: &String| r.chars().take(57).collect::<String>();
    // Rule, heading, four weeks, then the page (numeral, can chi) runs on to the sixth block
    // row; the almanac lines follow with no blank row between.
    for r in &rows[rule..rule + 8] {
        assert!(
            !left(r).trim().is_empty(),
            "blank row inside the block:\n{}",
            rows.join("\n")
        );
    }
    assert!(
        left(&rows[rule + 7]).contains("Tiết"),
        "{}",
        rows.join("\n")
    );
    set_today(TEST_TODAY);
}

#[test]
fn the_page_and_the_strip_carry_the_whole_date() {
    // Page (left-bottom): numeral, month and year, weekday, lunar day, can chi.
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let page = lines(&mut app, 120, 36).join("\n");
    for need in [
        "Thứ Bảy",
        "Tháng 11 · 2026",
        "Âm lịch 20/10",
        "Ngày Bính Ngọ",
        "Tháng Kỷ Hợi",
        "Năm Bính Ngọ",
        "●",
        "○",
    ] {
        assert!(
            page.to_lowercase().contains(&need.to_lowercase()),
            "{need:?} missing:\n{page}"
        );
    }
    // Strip (80x24): the solar date and weekday are in the rule, the lunar month on a row.
    let rows = lines(&mut app, 80, 24);
    let right = right_part(&rows, 41).join("\n");
    assert!(right.contains("28/11/2026"), "{right}");
    assert!(right.to_lowercase().contains("thứ bảy"), "{right}");
    assert!(right.contains("Âm lịch 20/10"), "{right}");
    set_today(TEST_TODAY);
}

#[test]
fn at_80x24_recent_keeps_three_files_and_the_account_rows_stay_free() {
    let mut app = on(welcome_app(), NOV_2026, Lang::En);
    let rows = lines(&mut app, 80, 24);
    let recent = rows.iter().position(|r| r.contains("RECENT")).unwrap();
    for (i, f) in ["src/main.rs", "src/app.rs", "Cargo.toml"]
        .iter()
        .enumerate()
    {
        assert!(rows[recent + 1 + i].contains(f), "{}", rows.join("\n"));
    }
    assert!(!rows[recent + 4].contains("README"), "{}", rows.join("\n"));
    // Two rows and a rule's worth under RECENT (the reserved accounts rows) hold nothing.
    for r in &rows[recent + 4..recent + 7] {
        let left: String = r.chars().take(40).collect();
        assert!(
            left.trim().is_empty() || left.trim() == "│",
            "{}",
            rows.join("\n")
        );
    }
    set_today(TEST_TODAY);
}

#[test]
fn several_roots_fill_the_left_so_the_strip_goes_right() {
    let mut app = on(multi_root_app(), NOV_2026, Lang::En);
    let rows = lines(&mut app, 120, 36);
    let rule = rows.iter().position(|r| r.contains("CALENDAR")).unwrap();
    let col = rows[rule].find("CALENDAR").unwrap();
    assert!(
        col >= 58,
        "the calendar is not in the right column:\n{}",
        rows.join("\n")
    );
    set_today(TEST_TODAY);
}

#[test]
fn the_today_chip_and_the_light_dim_follow_the_theme() {
    for (name, dim_floor) in [("light", true), ("dark", false)] {
        let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
        app.settings.theme = name.into();
        let theme = Theme::from_name(name);
        let mut t = Terminal::new(TestBackend::new(120, 36)).unwrap();
        t.draw(|f| render_with(f, &mut app, &theme)).unwrap();
        let buf = t.backend().buffer();
        let row_of = |needle: &str| -> u16 {
            (0..buf.area.height)
                .find(|&y| {
                    (0..58)
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                        .contains(needle)
                })
                .unwrap()
        };
        // Today (28) in the grid wears the button chip.
        let y = row_of("27  28");
        let x = (0..58u16)
            .find(|&x| buf[(x, y)].symbol() == "2" && buf[(x + 1, y)].symbol() == "8")
            .unwrap();
        assert_eq!(
            buf[(x, y)].bg,
            theme.button_selected.bg.unwrap(),
            "{name} chip"
        );
        // The dim label is readable on a white terminal (light) and unchanged (dark).
        let y = row_of("Giờ tốt");
        let fg = buf[(2, y)].fg;
        if dim_floor {
            assert_eq!(fg, Color::Indexed(243));
            assert!(contrast(to_rgb(fg).unwrap(), (255, 255, 255)) >= 4.5);
        } else {
            assert_eq!(Some(fg), theme.dim.fg);
        }
    }
    set_today(TEST_TODAY);
}

// ---- the page form wins over long lists (fix round 1) ----

/// `welcome_app` with five other recent workspaces, as a user who has used the editor a while.
fn five_workspaces_app() -> App {
    let mut app = welcome_app();
    app.recent_workspaces.entries = (1..=5)
        .map(|i| vr_config::RecentWorkspace {
            file: None,
            roots: vec![PathBuf::from(format!("/home/user/old/proj{i}"))],
        })
        .collect();
    app
}

/// Whether the month grid sits in the left column (the strip puts it in the right one).
fn page_in_left(rows: &[String]) -> bool {
    rows.iter().any(|r| {
        let l = r.chars().take(58).collect::<String>();
        l.contains("CALENDAR") || l.contains("LỊCH")
    })
}

#[test]
fn five_workspaces_at_120x36_still_get_the_month_page() {
    for lang in [Lang::En, Lang::Vi] {
        let mut app = on(five_workspaces_app(), NOV_2026, lang);
        let t = draw(&mut app, 120, 36);
        insta::assert_snapshot!(
            format!("welcome_cal_five_workspaces_{}_120x36", lang_name(lang)),
            t.backend()
        );
        let rows = lines(&mut app, 120, 36);
        let head = if lang == Lang::Vi { " T2 " } else { " Mo " };
        // Four workspaces and three recent files are left out: each rule says so.
        let (more_w, more_r) = if lang == Lang::Vi {
            ("KHÔNG GIAN LÀM VIỆC · +4 mục khác", "GẦN ĐÂY · +3 mục khác")
        } else {
            ("WORKSPACES · +4 more", "RECENT · +3 more")
        };
        let screen = rows.join("\n");
        assert!(
            screen.contains(more_w) && screen.contains(more_r),
            "{screen}"
        );
        assert!(page_in_left(&rows), "{}", rows.join("\n"));
        let left_has_grid = rows
            .iter()
            .any(|r| r.chars().take(58).collect::<String>().contains(head));
        assert!(left_has_grid, "{}", rows.join("\n"));
        // The workspaces list shrank but is still there, with its numbers (`/ws recent N`).
        assert!(
            rows.iter().any(|r| r.trim_start().starts_with("2  ")),
            "{}",
            rows.join("\n")
        );
    }
    set_today(TEST_TODAY);
}

#[test]
fn the_page_shows_whenever_the_shortest_lists_fit() {
    let mut app = on(five_workspaces_app(), NOV_2026, Lang::En);
    let mut first_page = None;
    for h in 20..=50u16 {
        let rows = lines(&mut app, 120, h);
        let page = page_in_left(&rows);
        match (first_page, page) {
            (None, true) => first_page = Some(h),
            (Some(from), false) => panic!("page gone at {h} rows (shown from {from})"),
            _ => {}
        }
    }
    // Shortest lists: 3 recent files and 2 workspaces plus the 12 calendar rows fit in 36 rows,
    // and a taller screen never loses the page.
    let from = first_page.expect("the page never shows");
    assert!(from <= 36, "the page needs {from} rows");
    set_today(TEST_TODAY);
}

#[test]
fn a_section_rule_shows_a_count_only_when_entries_are_hidden() {
    // Nothing hidden: five recent files fit their cap of five, no other workspaces.
    let mut app = on(welcome_app(), NOV_2026, Lang::En);
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(screen.contains("RECENT ─"), "{screen}");
    assert!(!screen.contains(" · +"), "{screen}");
    set_today(TEST_TODAY);
}

/// The x (counted from `from`) where the value of each of Giờ tốt / Nên / Kiêng starts.
fn list_value_columns(rows: &[String], from: usize) -> Vec<(&'static str, usize)> {
    let mut found = Vec::new();
    for row in rows {
        let part: Vec<char> = row.chars().skip(from).collect();
        let text: String = part.iter().collect();
        for label in ["Giờ tốt", "Nên", "Kiêng"] {
            let Some(rest) = text.trim_start().strip_prefix(label) else {
                continue;
            };
            // Skip rows of the block that merely start with the word (a wrapped hours line has
            // no label).
            if !rest.starts_with("  ") {
                continue;
            }
            let lead = text.chars().count() - text.trim_start().chars().count();
            let value = rest.chars().take_while(|c| *c == ' ').count();
            found.push((label, lead + label.chars().count() + value));
        }
    }
    found
}

#[test]
fn gio_tot_nen_and_kieng_start_their_values_at_one_column() {
    // Page form (left-bottom, 120 columns): all three rows, one value column.
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let page = list_value_columns(&lines(&mut app, 120, 36)[..], 0)
        .into_iter()
        .collect::<Vec<_>>();
    let labels: Vec<_> = page.iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["Giờ tốt", "Nên", "Kiêng"], "{page:?}");
    assert!(page.iter().all(|(_, x)| *x == page[0].1), "{page:?}");
    // Strip form (80x24 shows Giờ tốt; a taller screen adds Nên and Kiêng): the same column.
    for (w, h) in [(80, 24), (80, 40)] {
        let rows = lines(&mut app, w, h);
        let strip = list_value_columns(&rows, 41);
        assert!(
            strip.iter().any(|(l, _)| *l == "Giờ tốt"),
            "{w}x{h}: {strip:?}\n{}",
            rows.join("\n")
        );
        assert!(
            strip.iter().all(|(_, x)| *x == strip[0].1),
            "{w}x{h}: {strip:?}"
        );
    }
    set_today(TEST_TODAY);
}

#[test]
fn a_five_week_month_keeps_the_six_row_page_and_the_recent_files() {
    // Jan 2025 (the test day) has five weeks: the spirit sits on the tiết row, the page is six
    // rows, so the lines under it do not move and RECENT keeps what it showed before.
    set_today(TEST_TODAY);
    let mut app = multi_root_app();
    let rows = lines(&mut app, 120, 40);
    let screen = rows.join("\n");
    let rule = rows.iter().position(|r| r.contains("CALENDAR")).unwrap();
    let left = |r: &String| r.chars().take(57).collect::<String>();
    let tiet = left(&rows[rule + 7]);
    assert!(
        tiet.contains("Tiết Đông chí") && tiet.contains("Hắc Đạo"),
        "{screen}"
    );
    assert!(screen.contains("RECENT · +2 more"), "{screen}");
    // A six-week month keeps the spirit on the page, one row below the can chi.
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let rows = lines(&mut app, 120, 36);
    let rule = rows.iter().position(|r| r.contains("LỊCH")).unwrap();
    assert!(
        left(&rows[rule + 7]).contains("Hoàng Đạo"),
        "{}",
        rows.join("\n")
    );
    assert!(
        left(&rows[rule + 8]).contains("Tiết"),
        "{}",
        rows.join("\n")
    );
    set_today(TEST_TODAY);
}

// ---- ACCOUNTS block (C3b, A4b) ----

mod accounts_block {
    use super::*;
    use crate::ai::limits::{AccountState, LastUsage, Login};
    use crate::ai::usage::{self, Window};
    use crate::ui::welcome::accounts::{Row, TEST_ROWS};

    /// 28 Nov 2026 14:10 UTC.
    fn now() -> i64 {
        usage::days_from_civil(2026, 11, 28) * 86_400 + 14 * 3600 + 10 * 60
    }

    fn window(pct: f64, resets_in: Option<i64>) -> Window {
        Window {
            used_percentage: pct,
            resets_at: resets_in.map(|s| now() + s),
        }
    }

    fn row(name: &str, active: bool) -> Row {
        Row {
            name: name.into(),
            active,
            reports_usage: name.starts_with("claude"),
            login: Login::Working,
            limit: None,
            usage: None,
        }
    }

    /// The four states of the mockup: active with usage, limited, signed in without usage
    /// numbers (codex), login needed.
    fn four() -> Vec<Row> {
        let mut active = row("claude", true);
        active.usage = Some(LastUsage {
            five_hour: Some(window(63.4, Some(50 * 60))),
            seven_day: Some(window(41.0, Some(4 * 86_400 + 3600))),
            as_of: now() - 60,
        });
        let mut limited = row("claude@work", false);
        limited.limit = Some(Some(now() + 3 * 3600 + 10 * 60));
        let codex = row("codex", false);
        let mut login = row("codex@team", false);
        login.login = Login::Needed;
        vec![active, login, limited, codex]
    }

    fn with_rows(rows: Vec<Row>) {
        TEST_ROWS.with(|t| *t.borrow_mut() = Some((rows, now())));
    }

    fn done() {
        TEST_ROWS.with(|t| *t.borrow_mut() = None);
        set_today(TEST_TODAY);
    }

    #[test]
    fn accounts_snapshots() {
        for lang in [Lang::En, Lang::Vi] {
            with_rows(four());
            let mut app = on(welcome_app(), NOV_2026, lang);
            for (w, h) in [(120, 36), (80, 24)] {
                let t = draw(&mut app, w, h);
                insta::assert_snapshot!(
                    format!("welcome_accounts_{}_{w}x{h}", lang_name(lang)),
                    t.backend()
                );
            }
            // Several roots fill the left column: the week strip and the accounts share the
            // narrow forms.
            let mut multi = on(multi_root_app(), NOV_2026, lang);
            let t = draw(&mut multi, 120, 36);
            insta::assert_snapshot!(
                format!("welcome_accounts_multi_root_{}_120x36", lang_name(lang)),
                t.backend()
            );
        }
        done();
    }

    #[test]
    fn rows_say_state_usage_and_reset_in_words() {
        with_rows(four());
        let mut app = on(welcome_app(), NOV_2026, Lang::En);
        let screen = lines(&mut app, 120, 36).join("\n");
        done();
        for want in [
            "ACCOUNTS",
            "▶ claude",
            "5h 63% →15:00",
            "wk 41% →Dec 2 15:10",
            "limited until 17:20",
            "login needed",
            "signed in · usage not reported",
        ] {
            assert!(screen.contains(want), "{want:?} missing:\n{screen}");
        }
        // Active first, then limited / login needed, then the rest.
        let at = |s: &str| screen.find(s).unwrap();
        assert!(at("▶ claude") < at("login needed"));
        assert!(at("login needed") < at("limited until"));
        assert!(at("login needed") < at("signed in"));
        // 4 accounts, none hidden: no problem count.
        assert!(!screen.contains("! 2"), "{screen}");
    }

    #[test]
    fn a_reset_that_passed_reads_as_reset_not_as_the_old_percent() {
        let mut r = row("claude", true);
        r.usage = Some(LastUsage {
            five_hour: Some(window(100.0, Some(-60))),
            seven_day: Some(window(88.0, Some(86_400))),
            as_of: now() - 7200,
        });
        with_rows(vec![r]);
        let mut app = on(welcome_app(), NOV_2026, Lang::En);
        let screen = lines(&mut app, 120, 36).join("\n");
        done();
        assert!(screen.contains("5h reset"), "{screen}");
        assert!(!screen.contains("100%"), "{screen}");
        // The weekly window has not reset; the report is two hours old.
        assert!(screen.contains("wk 88% →"), "{screen}");
        assert!(screen.contains("as of 12:10"), "{screen}");
    }

    #[test]
    fn as_of_is_only_for_old_usage() {
        let mut r = row("claude", true);
        r.usage = Some(LastUsage {
            five_hour: Some(window(10.0, Some(3600))),
            seven_day: None,
            as_of: now() - 30,
        });
        with_rows(vec![r]);
        let mut app = on(welcome_app(), NOV_2026, Lang::En);
        let screen = lines(&mut app, 120, 36).join("\n");
        done();
        assert!(screen.contains("5h 10% →15:10"), "{screen}");
        assert!(!screen.contains("as of"), "{screen}");
    }

    #[test]
    fn a_limit_with_an_unknown_end_says_limited_without_a_time() {
        let mut r = row("claude@work", false);
        r.limit = Some(None);
        with_rows(vec![row("claude", true), r]);
        let mut app = on(welcome_app(), NOV_2026, Lang::En);
        let screen = lines(&mut app, 120, 36).join("\n");
        done();
        let line = screen.lines().find(|l| l.contains("claude@work")).unwrap();
        assert!(line.contains("limited"), "{line}");
        assert!(!line.contains("until"), "{line}");
    }

    #[test]
    fn the_narrow_form_draws_the_active_account_and_counts_the_problems_left_out() {
        with_rows(four());
        let mut app = on(welcome_app(), NOV_2026, Lang::En);
        let screen = lines(&mut app, 80, 24);
        done();
        let rule = screen.iter().find(|l| l.contains("ACCOUNTS")).unwrap();
        assert!(rule.contains("4 · ! 2"), "{rule}");
        let text = screen.join("\n");
        assert!(text.contains("▶ claude"), "{text}");
        assert!(!text.contains("login needed"), "{text}");
    }

    #[test]
    fn none_at_40x12_nor_without_accounts() {
        with_rows(four());
        let mut app = on(welcome_app(), NOV_2026, Lang::En);
        let tiny = lines(&mut app, 40, 12).join("\n");
        assert!(!tiny.contains("ACCOUNTS"), "{tiny}");
        with_rows(Vec::new());
        for (w, h) in [(120, 36), (80, 24)] {
            let screen = lines(&mut app, w, h).join("\n");
            assert!(!screen.contains("ACCOUNTS"), "{w}x{h}:\n{screen}");
        }
        done();
    }

    #[test]
    fn every_size_keeps_the_rows_inside_the_screen() {
        with_rows(four());
        let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
        for (w, h) in [
            (64, 16),
            (80, 20),
            (100, 24),
            (110, 26),
            (120, 30),
            (200, 60),
        ] {
            let rows = lines(&mut app, w, h);
            assert_eq!(rows.len(), usize::from(h));
        }
        done();
    }

    #[test]
    fn the_block_reads_the_shared_state_and_the_account_folders() {
        let state = tempfile::tempdir().unwrap();
        crate::ai::accounts::create(state.path(), "claude", "work").unwrap();
        crate::ai::accounts::create(state.path(), "codex", "team").unwrap();
        let t = usage::now_secs();
        let mut map = std::collections::BTreeMap::new();
        map.insert(
            "claude/work".to_string(),
            AccountState {
                works: true,
                limited_until: Some(t + 3 * 3600),
                ..AccountState::default()
            },
        );
        map.insert(
            "codex/team".to_string(),
            AccountState {
                login_needed: true,
                ..AccountState::default()
            },
        );
        crate::ai::limits::save_state(state.path(), &map).unwrap();
        let mut app = on(welcome_app(), NOV_2026, Lang::En);
        app.ai.state_dir = Some(state.path().to_path_buf());
        let screen = lines(&mut app, 120, 36).join("\n");
        set_today(TEST_TODAY);
        let until = usage::reset_clock(t + 3 * 3600, t, crate::ai::limits::Zone::local());
        assert!(screen.contains("ACCOUNTS"), "{screen}");
        assert!(
            screen.contains(&format!("claude@work  limited until {until}")),
            "{screen}"
        );
        assert!(screen.contains("codex@team"), "{screen}");
        assert!(screen.contains("login needed"), "{screen}");
        // The tool's own config is not listed once it has named accounts (D63).
        assert!(
            !screen
                .lines()
                .any(|l| l.contains("· claude  ") || l.contains("· codex  ")),
            "{screen}"
        );
    }

    fn screen_of(rows: Vec<Row>, lang: Lang, w: u16, h: u16) -> String {
        with_rows(rows);
        let mut app = on(welcome_app(), NOV_2026, lang);
        let screen = lines(&mut app, w, h).join("\n");
        done();
        screen
    }

    #[test]
    fn names_sharing_a_long_prefix_are_told_apart() {
        let mk = || {
            vec![
                row("claude@work-2025-q1", true),
                row("claude@work-2025-q2", false),
            ]
        };
        // 58 wide: both names whole.
        let wide = screen_of(mk(), Lang::En, 120, 36);
        assert!(wide.contains("claude@work-2025-q1"), "{wide}");
        assert!(wide.contains("claude@work-2025-q2"), "{wide}");
        // 36 wide: cut in the middle, the end that differs stays.
        let narrow = screen_of(
            vec![
                row("claude@work-2025-q1", false),
                row("claude@work-2025-q2", false),
            ],
            Lang::En,
            80,
            30,
        );
        let cut: Vec<&str> = narrow
            .lines()
            .filter(|l| l.contains("claude@") && l.contains('…'))
            .collect();
        assert_eq!(cut.len(), 2, "{narrow}");
        assert!(cut[0].contains("q1") && cut[1].contains("q2"), "{narrow}");
    }

    #[test]
    fn a_signed_in_codex_never_reads_not_used_yet() {
        let long = "codex@a-very-long-team-name";
        let mut r = row(long, false);
        r.reports_usage = false;
        let screen = screen_of(vec![r], Lang::En, 80, 24);
        assert!(screen.contains("signed in"), "{screen}");
        assert!(!screen.contains("not used yet"), "{screen}");
        assert!(!screen.contains("usage not reported"), "{screen}");
    }

    #[test]
    fn a_reset_window_says_reset_beside_a_stale_as_of() {
        let mut r = row("claude", true);
        r.usage = Some(LastUsage {
            five_hour: Some(window(100.0, Some(-60))),
            seven_day: Some(window(30.0, Some(86_400))),
            as_of: now() - 3 * 3600,
        });
        let screen = screen_of(vec![r], Lang::En, 120, 36);
        assert!(screen.contains("5h reset"), "{screen}");
        assert!(screen.contains("as of"), "{screen}");
    }

    #[test]
    fn login_needed_sorts_before_limited_and_the_active_stays_first() {
        let entries = [
            ("claude", None),
            ("claude", Some("lim".to_string())),
            ("codex", Some("login".to_string())),
            ("codex", Some("plain".to_string())),
        ];
        let mut known = std::collections::BTreeMap::new();
        known.insert(
            "claude/lim".to_string(),
            AccountState {
                works: true,
                limited_until: Some(now() + 3600),
                ..AccountState::default()
            },
        );
        known.insert(
            "codex/login".to_string(),
            AccountState {
                login_needed: true,
                ..AccountState::default()
            },
        );
        known.insert("claude/default".to_string(), AccountState::default());
        let rows = crate::ui::welcome::accounts::rows_from(
            &entries,
            &known,
            Some(("codex", Some("plain"))),
            now(),
        );
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            ["codex@plain", "codex@login", "claude@lim", "claude"]
        );
    }

    #[test]
    fn the_vietnamese_limit_keeps_its_time_at_80x24() {
        let mut r = row("claude@alpha", false);
        r.limit = Some(Some(now() + 3 * 3600 + 10 * 60));
        let screen = screen_of(vec![row("claude", true), r], Lang::Vi, 120, 40);
        assert!(screen.contains("17:20"), "{screen}");
        let mut r = row("claude@alpha", false);
        r.limit = Some(Some(now() + 3 * 3600 + 10 * 60));
        r.login = Login::Working;
        // The single narrow row: the limited account is first once nothing is active.
        let narrow = screen_of(vec![r], Lang::Vi, 80, 24);
        assert!(narrow.contains("17:20"), "{narrow}");
    }
}
