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
fn the_version_sits_beside_the_name_and_is_dropped_whole_without_room() {
    let mut app = welcome_app();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let rows = lines(&mut app, w, h);
        let head = rows.iter().find(|l| l.contains("vr-ide")).expect("header");
        assert!(head.contains("vr-ide v0.0.0-test"), "{w}x{h}: {head}");
    }
    let rows = lines(&mut app, 12, 8).join("\n");
    assert!(rows.contains("vr-ide"), "{rows}");
    assert!(
        !rows.contains("v0."),
        "version cut instead of dropped:\n{rows}"
    );
}

#[test]
fn welcome_shows_the_dashboard_parts_at_120x40() {
    let mut app = welcome_app();
    let screen = lines(&mut app, 120, 40).join("\n");
    for needle in [
        "SYSTEM",
        "START",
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
    // The calendar page has priority over the recent files (D177): they show when the whole page
    // still fits under the START block, so on a tall screen.
    let tall = lines(&mut app, 120, 80).join("\n");
    for needle in ["RECENT", "src/main.rs"] {
        assert!(tall.contains(needle), "{needle:?} missing:\n{tall}");
    }
    assert!(!screen.contains("RECENT"), "{screen}");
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
    // Tall enough for every list and the whole card under them.
    let mut app = multi_root_app();
    let screen = lines(&mut app, 120, 100).join("\n");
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
    // The row adds its folders to this window; the cue says so, in both languages.
    assert!(screen.contains("2  team  + add"), "{screen}");
    let mut vi = multi_root_app();
    vi.settings.language = vr_config::UiLanguage::Vi;
    let screen = lines(&mut vi, 120, 100).join("\n");
    assert!(screen.contains("2  team  + thêm"), "{screen}");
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
fn a_click_on_a_recent_workspace_adds_its_folders() {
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
    // D-WS2-1a: the row adds its folders to the open root.
    assert_eq!(
        app.workspace.paths(),
        [base.join("a"), base.join("b"), base.join("c")]
    );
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

/// SEC-R8: with an SSH place active the local folder picker never opens, by the key
/// (shift+f1), the palette command or the welcome click arm; each shows the one refusal notice.
#[test]
fn ssh_place_active_add_workspace_never_opens_the_local_picker() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let install = tempfile::tempdir().unwrap();
    let (remote, _handle) = vr_remote::testkit::remote(install.path());
    let fs = vr_remote::fs::RemoteFs::new(remote.clone());
    let mut app = empty_welcome_app();
    let place = app
        .add_server_place("devbox", remote, fs, Vec::new())
        .expect("an SSH place");
    app.focus = crate::app::Focus::Editor;
    assert_eq!(app.active_place(), place);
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
fn the_calendar_block_shows_the_day_by_priority_at_120x40() {
    set_today(TEST_TODAY);
    for mut app in [welcome_app(), empty_welcome_app(), multi_root_app()] {
        let rows = lines(&mut app, 120, 40);
        let screen = rows.join("\n");
        let day = test_day();
        // The hero and the grid are kept longest; the good hours only in the strip form (the page
        // drops parts from the bottom, 02_ui-spec-w1.md, D177).
        let mut want = vec![
            "CALENDAR".to_string(),
            "Tháng 1 · 2025".to_string(),
            "Thứ Tư".to_string(),
            "Dương lịch 01/01/2025".to_string(),
            "Âm lịch 2/12".to_string(),
            "Ngày   Canh Ngọ".to_string(),
            "Tháng  Đinh Sửu".to_string(),
            "Năm    Giáp Thìn".to_string(),
        ];
        if !page_in_left(&rows) {
            want.push("Giờ tốt".to_string());
            want.extend(
                day.auspicious_hours()
                    .map(|h| h.can_chi.branch.name().to_string()),
            );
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
            "Âm lịch 2/12",
            "Tháng Đinh Sửu",
            "Tiết Đông chí",
        ] {
            assert!(right.contains(w), "{w:?} missing:\n{right}");
        }
        // The strip drops from the bottom in the page's order (D183): the day's spirit and the
        // good hours come after Tiết, so they leave first.
        assert!(
            !right.contains("Giờ tốt") && !right.contains("Hắc Đạo"),
            "{right}"
        );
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
fn calendar_snapshots_multi_root_page_form() {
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
    // D-WS2-20: the grid is bordered whenever its rows fit the card, the facts leaving from the
    // bottom (a six-week month at 120x40 keeps title, hero, grid and legend); one row short of
    // the bordered grid (120x38) the plain grid shows. A tall screen holds the bordered page whole.
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    for (h, bordered) in [(38, false), (40, true), (74, true)] {
        let rows = lines(&mut app, 120, h);
        let screen = rows.join("\n");
        let head = rows
            .iter()
            .find(|r| r.contains("T2") && r.contains("CN"))
            .unwrap_or_else(|| panic!("no weekday heading:\n{screen}"));
        assert!(
            head.find("T2").unwrap() < head.find("CN").unwrap(),
            "{head}"
        );
        if h == 74 {
            assert!(
                screen.contains("Tiết"),
                "the facts left the page:\n{screen}"
            );
        }
        // No divider stands beside the grid: every `│` left of the screen's own column divider
        // sits on a border column of the bordered grid (a step of 7 from its first corner).
        let head_row = rows.iter().position(|r| r == head).unwrap();
        let bars: Vec<usize> = rows[head_row..head_row + 20]
            .iter()
            .flat_map(|r| {
                r.chars()
                    .take(58)
                    .enumerate()
                    .filter(|&(_, c)| c == '│')
                    .map(|(x, _)| x)
                    .collect::<Vec<_>>()
            })
            .collect();
        if bordered {
            let first = *bars
                .iter()
                .min()
                .unwrap_or_else(|| panic!("the bordered grid has vertical lines:\n{screen}"));
            for &x in &bars {
                assert!((x - first).is_multiple_of(7) && x - first <= 49, "{screen}");
            }
        } else {
            assert!(bars.is_empty(), "the plain grid has no lines:\n{screen}");
        }
        // Six weeks of two rows each, the last one holding the 30th (the blank and rule rows
        // between weeks, with or without the today block's edge, are skipped).
        let weeks: Vec<String> = rows[head_row + 1..]
            .iter()
            .map(|r| box_free(&r.chars().take(57).collect::<String>()))
            .filter(|r| !w1_blank(r))
            .take(12)
            .collect();
        assert!(
            weeks[8].chars().take(57).collect::<String>().contains("29")
                && weeks[10].chars().take(57).collect::<String>().trim() == "30",
            "{screen}"
        );
        // 1 Nov 2026 is a Sunday: the last column of the first week.
        assert!(
            weeks[0].chars().take(57).collect::<String>().trim() == "1",
            "{screen}"
        );
    }
    set_today(TEST_TODAY);
}

/// D-WS2-20 over every month shape and the window sizes from 100x30 to 160x50: when the card
/// shows in the left column, its grid is bordered iff the column fits the bordered grid
/// (`BOX_WIDTH`) and the card's rows (from its title to the status bar) hold the bordered grid
/// down to its legend (three rows per week and seven); a column under the page's width shows
/// no card, and the strip on the right has no box lines.
#[test]
fn the_grid_is_bordered_whenever_the_column_and_the_rows_fit_it() {
    let box_width = 50;
    for (date, weeks) in [(FEB_2027, 4u16), (DEC_2026, 5), (NOV_2026, 6)] {
        let mut app = on(welcome_app(), date, Lang::Vi);
        for w in [100u16, 104, 108, 109, 110, 120, 140, 160] {
            let divider = if w >= 110 { 58 } else { w / 2 };
            let column = divider - 4;
            for h in 30..=50u16 {
                let rows = lines(&mut app, w, h);
                let left: Vec<String> = rows
                    .iter()
                    .map(|r| r.chars().take(usize::from(divider)).collect())
                    .collect();
                let boxed = left.iter().any(|r| r.contains('╭') || r.contains('┼'));
                let Some(title) = left.iter().position(|r| r.contains("CALENDAR")) else {
                    assert!(!boxed, "{date:?} {w}x{h}:\n{}", rows.join("\n"));
                    continue;
                };
                let card = h - 1 - title as u16;
                let want = column >= box_width && card >= 3 * weeks + 7;
                assert_eq!(boxed, want, "{date:?} {w}x{h}:\n{}", rows.join("\n"));
            }
        }
        // The smallest windows with borders: the card starts on row 13 (START hints paired, no
        // recent files), so a 4-, 5- and 6-week month need 19, 22 and 25 rows of it.
        let boxed = |app: &mut App, w, h| {
            lines(app, w, h)
                .iter()
                .any(|r| r.chars().take(58).any(|c| c == '╭' || c == '┼'))
        };
        let least = 14 + 3 * weeks + 7;
        assert!(boxed(&mut app, 110, least), "{date:?} 110x{least}");
        assert!(
            !boxed(&mut app, 110, least - 1),
            "{date:?} 110x{}",
            least - 1
        );
        assert!(!boxed(&mut app, 109, 50), "{date:?} 109x50");
    }
    set_today(TEST_TODAY);
}

#[test]
fn a_six_week_month_never_clips_and_drops_parts_from_the_bottom() {
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let rows = lines(&mut app, 120, 40);
    let screen = rows.join("\n");
    for need in ["Ngày", "Năm", "Âm lịch 20/10", "30"] {
        assert!(screen.contains(need), "{need:?} missing:\n{screen}");
    }
    // Status bar (last row) untouched, rows inside the screen.
    assert_eq!(rows.len(), 40);
    assert_eq!(rows[39].trim(), ROOT, "{screen}");
    // A tall screen brings the next parts back, from the top down.
    let tall = lines(&mut app, 120, 74).join("\n");
    for need in ["Tiết", "Giờ tốt", "Nên", "Kiêng"] {
        assert!(tall.contains(need), "{need:?} missing:\n{tall}");
    }
    set_today(TEST_TODAY);
}

#[test]
fn a_four_week_month_leaves_no_dead_row_under_the_page() {
    let mut app = on(welcome_app(), FEB_2027, Lang::Vi);
    let rows = lines(&mut app, 120, 36);
    let rule = rows.iter().position(|r| r.contains("CALENDAR")).unwrap();
    let left = |r: &String| r.chars().take(57).collect::<String>();
    // Blank rows are the image's rhythm, one at a time: never two in a row, and the block runs
    // down to the status bar's row less one.
    for pair in rows[rule..rows.len() - 1].windows(2) {
        assert!(
            !(left(&pair[0]).trim().is_empty() && left(&pair[1]).trim().is_empty()),
            "two blank rows in the block:\n{}",
            rows.join("\n")
        );
    }
    assert!(
        rows[rule..]
            .iter()
            .any(|r| left(r).trim_start().starts_with("T2")),
        "{}",
        rows.join("\n")
    );
    assert!(
        !left(&rows[rows.len() - 2]).trim().is_empty(),
        "dead row under the page:\n{}",
        rows.join("\n")
    );
    set_today(TEST_TODAY);
}

#[test]
fn the_page_and_the_strip_carry_the_whole_date() {
    // Page (left-bottom): numeral, month and year, weekday, lunar day, can chi.
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let page = lines(&mut app, 120, 40).join("\n");
    for need in [
        "Thứ Bảy",
        "Tháng 11 · 2026",
        "Dương lịch 28/11/2026",
        "Âm lịch 20/10",
        "Ngày   Bính Ngọ",
        "Tháng  Kỷ Hợi",
        "Năm    Bính Ngọ",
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
        let mut t = Terminal::new(TestBackend::new(120, 80)).unwrap();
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
        // Today (28, lunar 20) in the grid is a block of the card's pink over two rows: the
        // solar number, then the lunar one under it.
        let chip = w1_pink(&theme).unwrap();
        let (x, y) = (0..buf.area.height)
            .flat_map(|y| (0..58u16).map(move |x| (x, y)))
            .find(|&(x, y)| {
                buf[(x, y)].symbol() == "2"
                    && buf[(x + 1, y)].symbol() == "8"
                    && buf[(x, y)].bg == chip
            })
            .unwrap_or_else(|| panic!("{name}: no chip"));
        for row in [y, y + 1] {
            assert_eq!(
                buf[(x, row)].bg,
                w1_pink(&theme).unwrap(),
                "{name} chip row {row}"
            );
        }
        assert_eq!(
            (buf[(x, y + 1)].symbol(), buf[(x + 1, y + 1)].symbol()),
            ("2", "0")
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
fn five_workspaces_at_120x40_still_get_the_month_page() {
    for lang in [Lang::En, Lang::Vi] {
        let mut app = on(five_workspaces_app(), NOV_2026, lang);
        let t = draw(&mut app, 120, 40);
        insta::assert_snapshot!(
            format!("welcome_cal_five_workspaces_{}_120x40", lang_name(lang)),
            t.backend()
        );
        let rows = lines(&mut app, 120, 40);
        let head = "T2 ";
        // The page has priority over the recent files (D177): they leave first, four workspaces
        // are left out and the rule says so.
        let more_w = if lang == Lang::Vi {
            "KHÔNG GIAN LÀM VIỆC · +4 mục khác"
        } else {
            "WORKSPACES · +4 more"
        };
        let screen = rows.join("\n");
        assert!(screen.contains(more_w), "{screen}");
        assert!(
            !screen.contains("RECENT") && !screen.contains("GẦN ĐÂY"),
            "{screen}"
        );
        assert!(page_in_left(&rows), "{}", rows.join("\n"));
        let left_has_grid = rows.iter().any(|r| {
            r.chars()
                .take(58)
                .collect::<String>()
                .trim_start()
                .starts_with(head)
        });
        assert!(left_has_grid, "{}", rows.join("\n"));
        // The workspaces list shrank but is still there, with its numbers (`/ws recent N`). The
        // needle names the entry: a bare "2  " also matched the old grid's week row.
        assert!(
            rows.iter().any(|r| r.trim_start().starts_with("1  proj1")),
            "{}",
            rows.join("\n")
        );
    }
    set_today(TEST_TODAY);
}

/// D183 F2 (P5-W U-2): a multi-root window with other workspaces, a six-week month at 120x40:
/// the card is on the left under the START block and nothing of it lands in the right column.
#[test]
fn multi_root_with_other_workspaces_keeps_the_card_on_the_left_at_120x40() {
    for lang in [Lang::En, Lang::Vi] {
        let mut app = on(multi_root_app(), NOV_2026, lang);
        app.recent_workspaces.entries = five_workspaces_app().recent_workspaces.entries;
        let rows = lines(&mut app, 120, 40);
        let screen = rows.join("\n");
        assert!(page_in_left(&rows), "{screen}");
        let right = right_part(&rows, 59).join("\n");
        assert!(
            !right.contains("CALENDAR") && !right.contains("LỊCH"),
            "card squeezed into the right column:\n{screen}"
        );
        assert!(
            !screen.contains("RECENT") && !screen.contains("GẦN ĐÂY"),
            "{screen}"
        );
    }
    set_today(TEST_TODAY);
}

/// P5-W U-6: on a Thanh Long day the second label of Trực, Xung tuổi and Tài thần share a column.
#[test]
fn a_thanh_long_day_keeps_the_second_labels_in_one_column() {
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let t = draw(&mut app, 120, 40);
    insta::assert_snapshot!("welcome_cal_thanh_long_vi_120x40", t.backend());
    // The gods are an extra row the 40-row snapshot drops; a taller screen draws them, folded
    // onto the Sao row of the bordered page (D-WS2-15), so Tài thần runs after its value there.
    let rows = lines(&mut app, 120, 60);
    let screen = rows.join("\n");
    assert!(screen.contains("Thanh Long Hoàng Đạo"), "{screen}");
    assert!(
        rows.iter().any(|r| r.trim_start().starts_with("Sao ")
            && r.contains(" · Hỷ thần ")
            && r.contains(" · Tài thần ")),
        "{screen}"
    );
    let col = |label: &str| {
        let r = rows
            .iter()
            .find(|r| r.chars().take(58).collect::<String>().contains(label))
            .unwrap_or_else(|| panic!("no {label} row:\n{screen}"));
        let left: String = r.chars().take(58).collect();
        left.find(label).map(|b| left[..b].chars().count())
    };
    assert_eq!(col("Trực"), col("Xung tuổi"), "{screen}");
    set_today(TEST_TODAY);
}

/// P5-W U-9: the compact welcome draws the Disk Cleanup button under DSK (LOCAL, a row free).
#[test]
fn compact_welcome_has_the_disk_cleanup_button_when_rows_allow() {
    let mut app = cleanup_safe_welcome_app();
    let t = draw(&mut app, 50, 24);
    insta::assert_snapshot!("welcome_compact_disk_cleanup_50x24", t.backend());
    let screen = lines(&mut app, 50, 24);
    let dsk = screen.iter().position(|l| l.contains("DSK")).unwrap();
    assert!(
        screen[dsk + 1].contains(" Disk Cleanup "),
        "{}",
        screen.join("\n")
    );
    let hit = app
        .welcome_hits
        .iter()
        .find(|(_, h)| *h == crate::ui::welcome::WelcomeHit::DiskCleanup)
        .expect("no Disk Cleanup hit")
        .0;
    assert_eq!(hit.y as usize, dsk + 1);
    for title in [
        "Go to file",
        "Command palette",
        "Explorer",
        "Open file",
        "Quit",
    ] {
        assert!(screen.join("\n").contains(title), "{title}");
    }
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
    // The page has priority (D177): the recent files give way and one workspace stays, so the
    // 23 rows of a six-week month (the blank rows between weeks included) fit under the
    // START block from 39 rows, and a taller screen never loses the page.
    let from = first_page.expect("the page never shows");
    // P5-W U-2: a block that is never drawn no longer reserves its rule and blank row, so the
    // page fits 2 rows earlier (37).
    assert_eq!(from, 37, "the page needs {from} rows");
    set_today(TEST_TODAY);
}

#[test]
fn a_section_rule_shows_a_count_only_when_entries_are_hidden() {
    // Nothing hidden: five recent files fit their cap of five, no other workspaces.
    let mut app = on(welcome_app(), NOV_2026, Lang::En);
    let screen = lines(&mut app, 120, 100).join("\n");
    assert!(screen.contains("RECENT ─"), "{screen}");
    assert!(!screen.contains(" · +"), "{screen}");
    set_today(TEST_TODAY);
}

/// The rows cut to the left column (the page), without the monitor beside it.
fn page_rows(rows: &[String]) -> Vec<String> {
    rows.iter().map(|r| r.chars().take(57).collect()).collect()
}

/// Cells from the left margin to the value column of the page's label rows (D177 image: 9.8 cells).
const PAGE_VALUE_X: usize = 10;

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
            // no label), and a label alone on its row (the hour boxes sit under it).
            if !rest.starts_with("  ") || rest.trim().is_empty() {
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
    // Page form (left-bottom, the whole page): Nên and Kiêng share one value column, the one of
    // the facts above them (Giờ tốt has its boxes under the label).
    let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
    let page = list_value_columns(&page_rows(&lines(&mut app, 120, 90)), 0)
        .into_iter()
        .collect::<Vec<_>>();
    let labels: Vec<_> = page.iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["Nên", "Kiêng"], "{page:?}");
    assert_eq!(page[0].1, 2 + PAGE_VALUE_X, "{page:?}");
    assert!(page.iter().all(|(_, x)| *x == page[0].1), "{page:?}");
    // Strip form (a tall right column: Giờ tốt with its boxes under a label of its own, then
    // Nên and Kiêng): every inline value starts at the same column.
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    for (w, h, inline_hours) in [(80, 50, false), (80, 60, false)] {
        let rows = lines(&mut app, w, h);
        let strip = list_value_columns(&rows, 41);
        assert_eq!(
            strip.iter().any(|(l, _)| *l == "Giờ tốt"),
            inline_hours,
            "{w}x{h}: {strip:?}\n{}",
            rows.join("\n")
        );
        assert!(
            right_part(&rows, 41).iter().any(|r| r.contains("Giờ tốt")),
            "{w}x{h}\n{}",
            rows.join("\n")
        );
        assert!(!strip.is_empty(), "{w}x{h}\n{}", rows.join("\n"));
        assert!(
            strip.iter().all(|(_, x)| *x == strip[0].1),
            "{w}x{h}: {strip:?}"
        );
    }
    set_today(TEST_TODAY);
}

#[test]
fn the_page_has_priority_over_the_recent_files() {
    // D177: at 120x40 the recent files leave, so the card shows in full form: the hero, the
    // heading and the weeks come in that order right under the title.
    set_today(TEST_TODAY);
    let mut app = multi_root_app();
    let rows = lines(&mut app, 120, 40);
    let screen = rows.join("\n");
    let rule = rows.iter().position(|r| r.contains("CALENDAR")).unwrap();
    let left = |r: &String| r.chars().take(57).collect::<String>();
    assert!(page_in_left(&rows), "{screen}");
    let hero = rows
        .iter()
        .position(|r| left(r).contains("Thứ Tư"))
        .unwrap();
    assert!((rule + 1..=rule + 2).contains(&hero), "{screen}");
    let head = rows
        .iter()
        .position(|r| left(r).trim_start().starts_with("T2"))
        .unwrap();
    assert!((hero + 3..=hero + 4).contains(&head), "{screen}");
    assert!(!screen.contains("RECENT"), "{screen}");
    // A six-week month: twelve week rows under the heading, the last one holding the 30th.
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let rows = lines(&mut app, 120, 40);
    let head = rows
        .iter()
        .position(|r| left(r).trim_start().starts_with("T2"))
        .unwrap();
    let weeks: Vec<String> = rows[head + 1..]
        .iter()
        .map(|r| box_free(&left(r)))
        .filter(|r| !w1_blank(r))
        .take(12)
        .collect();
    assert_eq!(weeks.len(), 12, "{}", rows.join("\n"));
    assert_eq!(weeks[10].trim(), "30", "{}", rows.join("\n"));
    set_today(TEST_TODAY);
}

// ---- W1: the calendar card of the design image (02_ui-spec-w1.md) ----

/// 1 Dec 2026, the date of the design image: a Tuesday, lunar 23/10, a five-week month.
const DEC_2026: (i32, u32, u32) = (2026, 12, 1);

/// The default dark theme (the image's palette) in a fixed depth, or a theme by name.
fn w1_theme(name: &str) -> Theme {
    match name {
        "synthwave" => Theme::synthwave_with(ColorDepth::TrueColor),
        other => Theme::from_name(other),
    }
}

fn w1_draw(app: &mut App, theme: &Theme, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| render_with(f, app, theme)).unwrap();
    t
}

/// The symbols of row `y`, one per cell.
fn w1_row(buf: &ratatui::buffer::Buffer, y: u16) -> Vec<String> {
    (0..buf.area.width)
        .map(|x| buf[(x, y)].symbol().to_string())
        .collect()
}

/// The calendar's region: (first row, first column, width) — from its rule down to the status
/// bar, in whichever column the rule is.
fn w1_region(buf: &ratatui::buffer::Buffer) -> (u16, u16, u16) {
    for y in 0..buf.area.height {
        let cells = w1_row(buf, y);
        let text: String = cells.concat();
        if let Some(i) = text.find("CALENDAR") {
            let x = text[..i].chars().count() as u16;
            // The page fills the 54-cell left column of a wide screen; the strip runs to the
            // right column's padding.
            let page = buf.area.width >= 110 && x < 58;
            let width = if page { 54 } else { buf.area.width - x - 2 };
            return (y, x, width);
        }
    }
    panic!("no calendar rule");
}

/// The calendar region as text (one line per row) and, per cell, a letter naming its style
/// with the legend of those letters: the colours of the card in a reviewable form.
fn w1_styles(buf: &ratatui::buffer::Buffer) -> String {
    let (top, left, width) = w1_region(buf);
    // The screen's own background (the column's right padding): blank cells on it are blank.
    let base = buf[(left + width, top)].bg;
    let mut styles: Vec<(Color, Color, ratatui::style::Modifier)> = Vec::new();
    let mut out = String::new();
    for y in top..buf.area.height - 1 {
        let mut text = String::new();
        let mut map = String::new();
        for x in left..left + width {
            let c = &buf[(x, y)];
            text.push_str(c.symbol());
            let key = (c.fg, c.bg, c.modifier);
            if c.symbol().trim().is_empty() && c.bg == base {
                map.push(' ');
                continue;
            }
            let i = styles.iter().position(|s| *s == key).unwrap_or_else(|| {
                styles.push(key);
                styles.len() - 1
            });
            map.push((b'a' + i as u8) as char);
        }
        out.push_str(&format!("{text}\n{map}\n"));
    }
    for (i, (fg, bg, m)) in styles.iter().enumerate() {
        out.push_str(&format!(
            "{} = fg {fg:?} bg {bg:?} {m:?}\n",
            (b'a' + i as u8) as char
        ));
    }
    out
}

/// The card in the buffer (page or strip): (x, y) of the first cell of `needle` at or below the
/// card's title row, inside the card's columns.
fn w1_find(buf: &ratatui::buffer::Buffer, needle: &str) -> (u16, u16) {
    let (top, left, width) = w1_region(buf);
    for y in top..buf.area.height {
        let cells = w1_row(buf, y);
        let text: String = cells[left as usize..(left + width) as usize].concat();
        if let Some(i) = text.find(needle) {
            return (left + text[..i].chars().count() as u16, y);
        }
    }
    panic!("{needle:?} not on the card");
}

/// The theme's dim as the welcome draws it (the light theme's grey is lifted for contrast).
fn w1_dim(theme: &Theme) -> Option<Color> {
    match theme.dim.fg {
        Some(Color::Gray) => Some(Color::Indexed(243)),
        other => other,
    }
}

#[test]
fn w1_card_snapshots_at_120x56_120x40_and_80x24() {
    for lang in [Lang::Vi, Lang::En] {
        let mut app = on(welcome_app(), DEC_2026, lang);
        for (w, h) in [(120, 56), (120, 40), (80, 24)] {
            let t = w1_draw(&mut app, &w1_theme("synthwave"), w, h);
            insta::assert_snapshot!(
                format!("welcome_w1_{}_{w}x{h}", lang_name(lang)),
                t.backend()
            );
        }
    }
    // Colours per theme: the dark default (the image's palette), the plain dark and the light.
    for name in ["synthwave", "dark", "light"] {
        let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
        for (w, h) in [(120, 56), (120, 40), (80, 24)] {
            let t = w1_draw(&mut app, &w1_theme(name), w, h);
            insta::assert_snapshot!(
                format!("welcome_w1_styles_{name}_vi_{w}x{h}"),
                w1_styles(t.backend().buffer())
            );
        }
    }
    set_today(TEST_TODAY);
}

/// Rows of a 120-column screen from which the card of a five-week month shows whole, every row of
/// the image's rhythm included (measured by `w1_the_whole_card_shows_from_120x71`): the START
/// block with its hints two to a row takes the rows above it.
const W1_WHOLE_HEIGHT: u16 = 71;

/// The card's rows, top to bottom, at the least height that shows all of the image.
fn w1_whole_card(lang: Lang) -> Vec<String> {
    let mut app = on(welcome_app(), DEC_2026, lang);
    qc_card(&mut app, 120, W1_WHOLE_HEIGHT)
}

/// A row of the card with no text: blank, or only the today block's half-block edge.
fn w1_blank(row: &str) -> bool {
    row.chars().all(|c| " ▄▀".contains(c) || BOX.contains(c))
}

/// The line glyphs of the bordered month grid.
const BOX: &str = "│─╭╮╰╯├┤┬┴┼";

/// `row` with the bordered grid's line glyphs as spaces: the text of its cells.
fn box_free(row: &str) -> String {
    row.chars()
        .map(|c| if BOX.contains(c) { ' ' } else { c })
        .collect()
}

/// Rows of the card down to its last non-blank row.
fn w1_used(rows: &[String]) -> usize {
    rows.iter()
        .rposition(|r| !r.trim().is_empty())
        .map_or(0, |i| i + 1)
}

#[test]
fn w1_the_whole_card_shows_from_120x71() {
    // The whole image is 57 rows; at 70 rows the last of its blank rows leaves, at 71 all show.
    let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
    let first = (40..=100u16)
        .find(|&h| {
            let rows = qc_card(&mut app, 120, h);
            w1_used(&rows) == 57 && rows[56].starts_with('“')
        })
        .expect("the whole card never shows");
    assert_eq!(first, W1_WHOLE_HEIGHT);
    let short = qc_card(&mut app, 120, W1_WHOLE_HEIGHT - 1);
    assert_eq!(w1_used(&short), 56, "{}", short.join("\n"));
    assert!(short[55].starts_with('“'), "{}", short.join("\n"));
    // The START block above it keeps every key, two to a row.
    let screen = lines(&mut app, 120, W1_WHOLE_HEIGHT).join("\n");
    assert!(
        screen.contains("ctrl+p  Đi tới tệp    f1      Bảng lệnh"),
        "{screen}"
    );
    assert!(screen.contains("+ Phiên AI"), "{screen}");
    set_today(TEST_TODAY);
}

#[test]
fn w1_the_whole_card_follows_the_image_row_by_row() {
    let rows = w1_whole_card(Lang::Vi);
    let screen = rows.join("\n");
    insta::assert_snapshot!(format!("welcome_w1_whole_vi_120x{W1_WHOLE_HEIGHT}"), screen);
    let day = vr_almanac::Almanac::for_date(2026, 12, 1);
    assert_eq!(w1_used(&rows), 57, "{screen}");
    let blank = |i: usize| rows[i].trim().is_empty();
    // The cell column of `needle` in row `i`.
    let col = |i: usize, needle: &str| {
        let r = &rows[i];
        r[..r
            .find(needle)
            .unwrap_or_else(|| panic!("{needle:?} not in row {i}:\n{screen}"))]
            .chars()
            .count()
    };
    // Row by row, as measured on the image (one row is 29.5 px from the header's centre).
    // 0: header; 1-2: blank.
    assert!(rows[0].starts_with("CALENDAR") && rows[0].trim_end().ends_with("‹ Tháng 12 · 2026 ›"));
    assert!(blank(1) && blank(2), "{screen}");
    // 3-6: the hero, the numeral four rows high, the weekday on its top row, the dates on its
    // two lowest; the bar along all four rows with the can chi beside the text.
    assert!(
        rows[3].starts_with("▄██") && rows[3].contains("Thứ Ba"),
        "{screen}"
    );
    assert!(
        rows[4].starts_with(" ██") && rows[4].trim_end().ends_with('│'),
        "{screen}"
    );
    assert!(rows[5].contains("Dương lịch 01/12/2026"), "{screen}");
    assert!(
        rows[6].starts_with("▄██▄") && rows[6].contains("Âm lịch 23/10"),
        "{screen}"
    );
    for (r, (label, value)) in [
        (3, ("Ngày", day.day_can_chi.to_string())),
        (5, ("Tháng", day.month_can_chi.to_string())),
        (6, ("Năm", day.year_can_chi.to_string())),
    ] {
        let side = rows[r].split('│').nth(1).expect("the bar");
        assert!(side.trim_start().starts_with(label), "{screen}");
        assert!(side.trim_end().ends_with(value.as_str()), "{screen}");
    }
    // 7-8: blank; 9: the weekday heading; 10: blank; 11-26: the bordered grid (D-WS2-13), a rule
    // over each week and one under the last, so a week costs three rows.
    assert!(blank(7) && blank(8), "{screen}");
    assert!(rows[9].trim_start().starts_with("T2") && rows[9].trim_end().ends_with("CN"));
    assert!(blank(10), "{screen}");
    assert!(rows[11].trim_start().starts_with('╭'), "{screen}");
    // Five weeks of (solar, lunar) with a rule row after each.
    for (week, first) in [(0, "1"), (1, "7"), (2, "14"), (3, "21"), (4, "28")] {
        let solar = 12 + week * 3;
        assert!(
            box_free(&rows[solar]).split_whitespace().next() == Some(first),
            "week {week}:\n{screen}"
        );
        assert!(!blank(solar + 1), "week {week}:\n{screen}");
        assert!(w1_blank(&rows[solar + 2]), "week {week}:\n{screen}");
    }
    assert!(rows[26].trim_start().starts_with('╰'), "{screen}");
    // 27: blank; 28: the legend at the right edge; 29: blank; 30: the rule; 31: blank.
    assert!(
        blank(27) && rows[28].trim_end().ends_with("trăng tròn"),
        "{screen}"
    );
    assert!(blank(29) && rows[30].chars().all(|c| c == '─') && blank(31));
    // 32-39: the facts, a blank row between two, `Xung tuổi` on two rows (34-35).
    assert!(rows[32].starts_with("Tiết") && blank(33), "{screen}");
    assert!(rows[34].starts_with("Ngày") && rows[34].contains("Chu Tước Hắc Đạo"));
    assert_eq!((col(34, "Xung"), col(34, "Mão")), (29, 39), "{screen}");
    assert!(!rows[34].contains("tuổi"), "{screen}");
    assert_eq!((rows[35].trim(), col(35, "tuổi")), ("tuổi", 29), "{screen}");
    // 37: the gods folded onto the Sao row (D-WS2-15), so the bordered grid costs no fact.
    assert!(blank(36) && blank(38), "{screen}");
    assert_eq!(
        rows[37].trim_end(),
        "Sao Chủy (xấu) · Hỷ thần Đông Bắc · Tài thần Chính Nam",
        "{screen}"
    );
    // 39-45: Giờ tốt and two rows of boxes, each `▗▄…▖` / text / `▝▀…▘`.
    assert_eq!(rows[39].trim(), "Giờ tốt", "{screen}");
    for (top, name) in [(40, "Tý"), (43, "Ngọ")] {
        assert!(rows[top].starts_with('▗'), "{screen}");
        assert!(rows[top + 1].trim_start().starts_with(name), "{screen}");
        assert!(rows[top + 2].starts_with('▝'), "{screen}");
    }
    // 46: blank; 47-48: Nên (wrapped); 49: blank; 50: Kiêng; 51-53: the image's three blank
    // rows; 54: the rule; 55: blank; 56: the proverb.
    assert!(blank(46) && rows[47].starts_with("Nên"), "{screen}");
    assert!(rows[48].trim_start().starts_with("cưới hỏi"), "{screen}");
    assert!(blank(49) && rows[50].starts_with("Kiêng"), "{screen}");
    assert!(blank(51) && blank(52) && blank(53), "{screen}");
    assert!(rows[54].chars().all(|c| c == '─') && blank(55), "{screen}");
    assert!(rows[56].starts_with('“'), "{screen}");
    // The values of the facts, Nên and Kiêng start at the image's value column (the folded Sao
    // row runs its values after their labels); the second column of the facts: label at 29,
    // value at 39.
    for (i, needle) in [
        (32, "Tiểu tuyết"),
        (34, "Chu Tước"),
        (47, "khai trương"),
        (50, "an táng"),
    ] {
        assert_eq!(col(i, needle), PAGE_VALUE_X, "{needle}:\n{screen}");
    }
    assert_eq!((col(32, "Trực"), col(32, "Khai")), (29, 39));
    set_today(TEST_TODAY);
}

/// The card's pink in `theme` (the welcome palette's rule): the selected button's fill unless
/// it is the header's colour, then the error colour.
fn w1_pink(theme: &Theme) -> Option<Color> {
    let pink = theme
        .button_selected
        .bg
        .filter(|c| Some(*c) != theme.info.fg)
        .or(theme.error.fg);
    // P5-W U-7: the dark ANSI theme (dim DarkGray) draws its pink as index 205, not red.
    match pink {
        Some(Color::Red) if theme.dim.fg == Some(Color::DarkGray) => Some(Color::Indexed(205)),
        other => other,
    }
}

/// The card's orange in `theme`: the warning colour, index 208 on the dark ANSI theme (U-7).
fn w1_orange(theme: &Theme) -> Option<Color> {
    match theme.warning.fg {
        Some(Color::Yellow) if theme.dim.fg == Some(Color::DarkGray) => Some(Color::Indexed(208)),
        other => other,
    }
}

/// The good-hours range colour (U-7): 248 on the dark ANSI theme, 240 on the light one.
fn w1_hour_span(theme: &Theme) -> Option<Color> {
    match theme.dim.fg {
        Some(Color::DarkGray) => Some(Color::Indexed(248)),
        Some(Color::Gray) => Some(Color::Indexed(240)),
        _ => w1_dim(theme),
    }
}

#[test]
fn w1_every_element_wears_the_style_of_the_image_in_every_theme() {
    use ratatui::style::Modifier;
    use vr_syntax::Capture;
    for name in ["synthwave", "dark", "light"] {
        let theme = w1_theme(name);
        let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
        let t = w1_draw(&mut app, &theme, 120, W1_WHOLE_HEIGHT);
        let buf = t.backend().buffer();
        let cell = |needle: &str| {
            let (x, y) = w1_find(buf, needle);
            buf[(x, y)].clone()
        };
        let dim = w1_dim(&theme);
        let pink = w1_pink(&theme);
        let accent = theme.syntax(Capture::VariableBuiltin).fg;
        let text = theme.text.fg.or(Some(Color::Reset));
        let bold = |c: &ratatui::buffer::Cell| c.modifier.contains(Modifier::BOLD);
        let tag = |s: &str| format!("{name}: {s}");

        // Header: CALENDAR in the info colour, bold.
        let c = cell("CALENDAR");
        assert_eq!(
            (Some(c.fg), bold(&c)),
            (theme.info.fg, true),
            "{}",
            tag("title")
        );
        let head = c.fg;
        // The month opens the month picker: drawn as a control, in the heading's style.
        let c = cell("Tháng 12 · 2026");
        assert_eq!((c.fg, bold(&c)), (head, true), "{}", tag("month"));
        // Hero: the numeral in pink, bold; the weekday bright and bold; both dates muted, the
        // lunar value bright; the bar in the rule colour; the can chi labels muted, values bright.
        let (x, y) = w1_find(buf, "Thứ Ba");
        let numeral = (0..x).find(|&i| buf[(i, y)].symbol() != " ").unwrap();
        let c = &buf[(numeral, y)];
        assert_eq!((Some(c.fg), bold(c)), (pink, true), "{}", tag("numeral"));
        let c = cell("Thứ Ba");
        assert_eq!((Some(c.fg), bold(&c)), (text, true), "{}", tag("weekday"));
        assert_eq!(
            cell("Dương lịch").fg,
            dim.unwrap(),
            "{}",
            tag("solar label")
        );
        assert_eq!(
            cell("01/12/2026").fg,
            dim.unwrap(),
            "{}",
            tag("solar value")
        );
        assert_eq!(cell("Âm lịch").fg, dim.unwrap(), "{}", tag("lunar label"));
        assert_eq!(cell("23/10").fg, text.unwrap(), "{}", tag("lunar value"));
        assert_eq!(Some(cell("│").fg), theme.selection.bg, "{}", tag("bar"));
        assert_eq!(cell("Tháng  ").fg, dim.unwrap(), "{}", tag("can chi label"));
        assert_eq!(cell("Kỷ Dậu").fg, text.unwrap(), "{}", tag("can chi value"));
        // Grid: weekday heading muted, CN pink; solar bright over lunar muted; Sunday pink.
        assert_eq!(cell("T2").fg, dim.unwrap(), "{}", tag("T2"));
        let cn = cell("CN").fg;
        assert_eq!(Some(cn), pink, "{}", tag("CN"));
        let (x, y) = w1_find(buf, "T7");
        let (cn_x, _) = w1_find(buf, "CN");
        // Wednesday 2 Dec: bright over muted 24; Sunday 6 Dec: pink; 28 muted under it. The
        // bordered grid puts a blank row and a rule between the heading and the first week.
        let sep = if theme.gutter.fg == Some(Color::Gray) {
            w1_dim(&theme)
        } else {
            theme.gutter.fg
        };
        assert_eq!(Some(cell("╭").fg), sep, "{}", tag("border"));
        let two = (x - 30..x)
            .find(|&i| buf[(i, y + 3)].symbol() == "2")
            .unwrap();
        assert_eq!(Some(buf[(two, y + 3)].fg), text, "{}", tag("solar 2"));
        // A one-digit day sits on the right cell of a two-digit lunar day centred in one column.
        assert_eq!(
            (buf[(two - 1, y + 4)].symbol(), buf[(two, y + 4)].symbol()),
            ("2", "4")
        );
        assert_eq!(Some(buf[(two, y + 4)].fg), dim, "{}", tag("lunar 24"));
        let six = (cn_x - 2..cn_x + 4)
            .find(|&i| buf[(i, y + 3)].symbol() == "6")
            .unwrap();
        assert_eq!(Some(buf[(six, y + 3)].fg), pink, "{}", tag("Sunday 6"));
        assert_eq!(Some(buf[(six, y + 4)].fg), dim, "{}", tag("lunar 28"));
        // Today: a pink block six cells wide over both rows, the button's bold text on it, the
        // rules above and under it in the separator tone.
        let (tx, ty) = (0..buf.area.height)
            .flat_map(|y| (0..58u16).map(move |x| (x, y)))
            .find(|&(x, y)| {
                buf[(x, y)].symbol() == "1"
                    && buf[(x, y)].bg == pink.unwrap()
                    && y > w1_region(buf).0 + 8
            })
            .unwrap_or_else(|| panic!("{}", tag("no today block")));
        let today_bg = buf[(tx, ty)].bg;
        for row in [ty, ty + 1] {
            for dx in 0..6u16 {
                assert_eq!(Some(buf[(tx - 3 + dx, row)].bg), pink, "{}", tag("block"));
            }
            assert_ne!(Some(buf[(tx + 3, row)].bg), pink, "{}", tag("block width"));
            assert!(bold(&buf[(tx, row)]), "{}", tag("today bold"));
        }
        for dx in 0..6u16 {
            let (up, down) = (&buf[(tx - 3 + dx, ty - 1)], &buf[(tx - 3 + dx, ty + 2)]);
            assert_eq!(
                (up.symbol(), Some(up.fg)),
                ("─", sep),
                "{}",
                tag("top edge")
            );
            assert_eq!(
                (down.symbol(), Some(down.fg)),
                ("─", sep),
                "{}",
                tag("bottom edge")
            );
        }
        assert_eq!(
            (buf[(tx - 1, ty + 1)].symbol(), buf[(tx, ty + 1)].symbol()),
            ("2", "3"),
            "{}",
            tag("lunar 23")
        );
        assert_ne!(buf[(tx, ty)].fg, pink.unwrap(), "{}", tag("today text"));
        // Moon marks: purple accent marks, bold muted numbers.
        for (mark, num) in [("●", "1/11"), ("○", "15")] {
            let (mx, my) = w1_find(buf, mark);
            assert_eq!(Some(buf[(mx, my)].fg), accent, "{}", tag(mark));
            let n = &buf[(mx + 1, my)];
            assert_eq!(n.symbol(), &num[..1], "{}", tag(num));
            assert_eq!((Some(n.fg), bold(n)), (dim, true), "{}", tag(num));
        }
        // The legend: purple marks, muted words.
        let (lx, ly) = w1_find(buf, "trăng non");
        assert_eq!(Some(buf[(lx - 2, ly)].fg), accent, "{}", tag("legend ●"));
        assert_eq!(Some(buf[(lx, ly)].fg), dim, "{}", tag("legend text"));
        let (rx, ry) = w1_find(buf, &"─".repeat(20));
        assert_eq!(
            Some(buf[(rx, ry)].fg),
            theme.selection.bg,
            "{}",
            tag("rule")
        );
        // Facts: labels muted, values bright, the bad day and star in the warning colour.
        assert_eq!(Some(cell("Tiết").fg), dim, "{}", tag("Tiết"));
        assert_eq!(Some(cell("Tiểu tuyết").fg), text, "{}", tag("Tiểu tuyết"));
        let warn = cell("Chu Tước Hắc Đạo").fg;
        assert_eq!(Some(warn), w1_orange(&theme), "{}", tag("spirit"));
        assert_eq!(Some(cell("(xấu)").fg), w1_orange(&theme), "{}", tag("star"));
        assert_eq!(Some(cell("tuổi").fg), dim, "{}", tag("tuổi"));
        assert_eq!(cell("Chính Nam").fg, text.unwrap(), "{}", tag("Chính Nam"));
        // Good hours: a box of its own fill, the name bright, the hours muted; the half-block
        // rows above and under the text in the fill's colour.
        let box_bg = theme.popup.bg.unwrap();
        let (bx, by) = w1_find(buf, "Tý");
        assert_eq!(buf[(bx - 1, by)].bg, box_bg, "{}", tag("box fill"));
        assert_eq!(buf[(bx, by)].fg, text.unwrap(), "{}", tag("hour name"));
        assert_eq!(
            (buf[(bx, by - 1)].symbol(), buf[(bx, by - 1)].fg),
            ("▄", box_bg),
            "{}",
            tag("box top")
        );
        assert_eq!(
            (buf[(bx, by + 1)].symbol(), buf[(bx, by + 1)].fg),
            ("▀", box_bg),
            "{}",
            tag("box bottom")
        );
        let (hx, hy) = w1_find(buf, "23-1");
        assert_eq!(
            (buf[(hx, hy)].fg, buf[(hx, hy)].bg),
            (w1_hour_span(&theme).unwrap(), box_bg),
            "{}",
            tag("hours")
        );
        assert_ne!(
            theme.popup.bg,
            theme.text.bg,
            "{}",
            tag("box differs from the page")
        );
        // Nên in the info colour, Kiêng in pink, both not bold; the lists in the text colour.
        let nen = cell("Nên");
        assert_eq!(
            (Some(nen.fg), bold(&nen)),
            (theme.info.fg, false),
            "{}",
            tag("Nên")
        );
        let kieng = cell("Kiêng");
        assert_eq!(
            (Some(kieng.fg), bold(&kieng)),
            (pink, false),
            "{}",
            tag("Kiêng")
        );
        assert_eq!(Some(cell("khai trương").fg), text, "{}", tag("Nên list"));
        // The proverb: the purple accent, italic.
        let c = cell("Ăn cây");
        assert_eq!(Some(c.fg), accent, "{}", tag("proverb"));
        assert!(c.modifier.contains(Modifier::ITALIC), "{}", tag("italic"));
        // Where the image's colours differ, the theme's differ too: Kiêng (pink) against Nên
        // (cyan), CN, today and the numeral (pink) against the header (cyan); the pink against
        // the purple marks and the orange bad values. Where the image's are one, so are these.
        assert_ne!(kieng.fg, nen.fg, "{}", tag("Kiêng vs Nên"));
        assert_ne!(cn, head, "{}", tag("CN vs header"));
        assert_ne!(today_bg, head, "{}", tag("today vs header"));
        assert_ne!(buf[(numeral, y)].fg, head, "{}", tag("numeral vs header"));
        assert_ne!(pink, accent, "{}", tag("pink vs purple"));
        assert_ne!(Some(cn), Some(warn), "{}", tag("pink vs orange"));
        assert_eq!(
            (kieng.fg, cn, today_bg),
            (cn, today_bg, cn),
            "{}",
            tag("one pink")
        );
        assert_eq!(nen.fg, head, "{}", tag("Nên is the header's cyan"));
    }
    set_today(TEST_TODAY);
}

#[test]
fn w1_the_card_at_120x40_keeps_the_week_gaps_and_drops_from_the_bottom() {
    use ratatui::style::Modifier;
    let theme = w1_theme("synthwave");
    let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
    let t = w1_draw(&mut app, &theme, 120, 40);
    let buf = t.backend().buffer();
    let rows = qc_card(&mut app, 120, 40);
    let screen = rows.join("\n");
    // START compacts (hints two to a row) so the card shows down to the facts: 26 rows from
    // the title to the status bar.
    let all = lines(&mut app, 120, 40).join("\n");
    assert!(
        all.contains("ctrl+p  Đi tới tệp    f1      Bảng lệnh"),
        "{all}"
    );
    assert_eq!(rows.len(), 26, "{screen}");
    // The bordered grid (D-WS2-13) fits at 120x40: every part down to Sao, in the image's order,
    // the rule rows between weeks kept; the optional blank rows of the rhythm (under the title,
    // under the heading, over the legend) leave first and Hỷ thần and below from the bottom.
    assert!(rows[0].starts_with("CALENDAR") && rows[0].trim_end().ends_with("‹ Tháng 12 · 2026 ›"));
    assert!(rows[1].contains("Thứ Ba"), "{screen}");
    assert!(rows[2].contains("Dương lịch 01/12/2026") && rows[3].contains("Âm lịch 23/10"));
    assert!(rows[4].trim_start().starts_with("T2"), "{screen}");
    // A rule over each week and one under the last: rows 5, 8, 11, 14, 17 and 20.
    for week in 0..5 {
        let solar = 6 + week * 3;
        assert!(
            !w1_blank(&rows[solar]) && !w1_blank(&rows[solar + 1]),
            "{screen}"
        );
        assert!(w1_blank(&rows[solar + 2]), "week {week}:\n{screen}");
        assert!(rows[solar + 2].contains('─'), "week {week}:\n{screen}");
    }
    assert!(rows[5].contains('╭') && rows[20].contains('╰'), "{screen}");
    // The cells carry the lines, not the today block's half-block edges.
    let grid = rows[4..21].join("\n");
    assert!(!grid.contains('▀') && !grid.contains('▄'), "{screen}");
    assert!(rows[21].trim_end().ends_with("trăng tròn"), "{screen}");
    assert!(rows[22].starts_with('─'), "{screen}");
    let facts: Vec<&str> = rows[23..26]
        .iter()
        .map(|r| r.split_whitespace().next().unwrap_or(""))
        .collect();
    assert_eq!(facts, ["Tiết", "Ngày", "Sao"], "{screen}");
    assert!(
        !screen.contains("Giờ tốt") && !screen.contains("Nên"),
        "{screen}"
    );
    let (x, y) = w1_find(buf, "CALENDAR");
    assert_eq!(
        (
            buf[(x, y)].fg,
            buf[(x, y)].modifier.contains(Modifier::BOLD)
        ),
        (theme.info.fg.unwrap(), true)
    );
    let (x, y) = w1_find(buf, "CN");
    assert_eq!(Some(buf[(x, y)].fg), w1_pink(&theme));
    let (x, y) = w1_find(buf, "Thứ Ba");
    assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));
    set_today(TEST_TODAY);
}

#[test]
fn w1_the_strip_at_80x24_follows_the_page_order_and_styles() {
    use ratatui::style::Modifier;
    let theme = w1_theme("synthwave");
    for lang in [Lang::Vi, Lang::En] {
        let mut app = on(welcome_app(), DEC_2026, lang);
        let t = w1_draw(&mut app, &theme, 80, 24);
        let buf = t.backend().buffer();
        let rows = lines(&mut app, 80, 24);
        let right = right_part(&rows, 41);
        let top = right.iter().position(|r| r.contains("CALENDAR")).unwrap();
        let lunar = "Âm lịch";
        let month = "Tháng 12 · 2026";
        // Title and month, the one-row head, the month and year, the week (heading, solar,
        // lunar), Tiết: the page's order down to where the rows end; the rest leaves.
        let want = [
            vec!["CALENDAR".to_string(), month.to_string()],
            vec![format!("Thứ Ba 01/12/2026 · {lunar} 23/10")],
            vec!["Ngày Kỷ Dậu · Tháng Kỷ Hợi".to_string()],
            vec!["T2".to_string()],
            vec!["1    2    3".to_string()],
            vec!["23   24   25".to_string()],
            vec!["Tiết Tiểu tuyết · Trực Khai".to_string()],
        ];
        for (i, needles) in want.iter().enumerate() {
            for n in needles {
                assert!(
                    right[top + i].contains(n.as_str()),
                    "{n:?} not on row {i}:\n{}",
                    right.join("\n")
                );
            }
        }
        let rest = right[top..].join("\n");
        // The can chi row cuts from the bottom of the hero's order: Ngày, Tháng, then Năm.
        assert!(!rest.contains("Năm Bính Ngọ"), "{rest}");
        assert_eq!(rest.matches("Kỷ Dậu").count(), 1, "{rest}");
        assert!(
            !rest.contains("Giờ tốt") && !rest.contains("Hắc Đạo"),
            "{rest}"
        );
        assert!(!rows[23].contains('│'), "{}", rows.join("\n"));
        let (x, y) = w1_find(buf, "CALENDAR");
        let c = &buf[(x, y)];
        assert_eq!(
            (Some(c.fg), c.modifier.contains(Modifier::BOLD)),
            (theme.info.fg, true)
        );
        // At 80x24 the month picker fits under the strip, so the label is a control in the
        // heading style (D-WS2-24); it is dim text only where no picker fits.
        let (mx, my) = w1_find(buf, month);
        assert_eq!(Some(buf[(mx, my)].fg), theme.info.fg);
        let (x, y) = w1_find(buf, "Thứ Ba");
        assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));
        let pink = w1_pink(&theme).unwrap();
        let top = w1_region(buf).0;
        assert!(
            (top..buf.area.height).any(|y| (41..80).any(|x| buf[(x, y)].bg == pink)),
            "no today block"
        );
    }
    set_today(TEST_TODAY);
}

#[test]
fn w1_the_strip_puts_the_moon_mark_before_the_lunar_day() {
    // 28 Nov 2026: its week starts on 23 Nov, the full moon (15/10).
    let mut app = on(welcome_app(), NOV_2026, Lang::Vi);
    let rows = lines(&mut app, 120, 36);
    let right = right_part(&rows, 59);
    let head = right
        .iter()
        .position(|r| r.trim_start().starts_with("T2"))
        .unwrap_or_else(|| panic!("no strip week:\n{}", right.join("\n")));
    let (solar, lunar): (Vec<char>, Vec<char>) = (
        right[head + 1].chars().collect(),
        right[head + 2].chars().collect(),
    );
    let screen = right.join("\n");
    assert!(!solar.contains(&'○') && !solar.contains(&'●'), "{screen}");
    let words = |r: &[char]| {
        r.iter()
            .collect::<String>()
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(words(&solar), ["23", "24", "25", "26", "27", "28", "29"]);
    assert_eq!(words(&lunar), ["○15", "16", "17", "18", "19", "20", "21"]);
    // The mark sits right before the lunar number, both under the solar day's column.
    let x23 = solar.iter().position(|&c| c == '2').unwrap();
    let x15 = lunar.iter().position(|&c| c == '○').unwrap();
    assert_eq!(x15, x23 - 1, "{screen}");
    set_today(TEST_TODAY);
}

#[test]
fn w1_the_strip_drops_from_the_bottom_in_page_order_and_keeps_the_ngay_label() {
    let day = vr_almanac::Almanac::for_date(2026, 12, 1);
    let spirit = day.spirit.label();
    let order = [
        "Tháng Kỷ Hợi",
        "T2",
        "Tiết",
        "Xung tuổi",
        "Sao ",
        "Hỷ thần",
        "Giờ tốt",
        "Nên",
        "Kiêng",
        "“",
    ];
    let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
    let mut widest = 0;
    for h in 24..=70u16 {
        let rows = lines(&mut app, 80, h);
        let right = right_part(&rows, 41);
        let top = right.iter().position(|r| r.contains("CALENDAR")).unwrap();
        let strip = &right[top..];
        let shown: Vec<bool> = order
            .iter()
            .map(|n| strip.iter().any(|r| r.contains(n)))
            .collect();
        let k = shown.iter().take_while(|s| **s).count();
        assert!(
            shown[k..].iter().all(|s| !s),
            "80x{h}: {shown:?}\n{}",
            strip.join("\n")
        );
        assert!(k >= 3, "80x{h}\n{}", strip.join("\n"));
        widest = widest.max(k);
        // The day's spirit always under its `Ngày` label.
        if let Some(r) = strip.iter().find(|r| r.contains(&spirit)) {
            assert!(
                r.trim_start().starts_with("Ngày"),
                "80x{h}\n{}",
                strip.join("\n")
            );
        }
        // No day of another month in the week (30 Nov is the Monday).
        let week = strip.iter().position(|r| r.contains("T2")).unwrap();
        assert!(
            !strip[week + 1].contains("30"),
            "80x{h}\n{}",
            strip.join("\n")
        );
    }
    assert_eq!(widest, order.len(), "a tall strip shows every part");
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

// ---- W1 QC: independent checks of the calendar card. ----

/// 1 Mar 2026: a Sunday, a 31-day month, so Monday-first it needs six week rows.
const MAR_2026: (i32, u32, u32) = (2026, 3, 1);
/// 6 Feb 2027: lunar 1/1 (Tết), a Saturday in a four-week month.
const TET_2027: (i32, u32, u32) = (2027, 2, 6);
/// 22 Mar 2023: the first day of the leap lunar month 2.
const LEAP_2023: (i32, u32, u32) = (2023, 3, 22);

fn qc_days_in(y: i32, m: u32) -> u32 {
    let a = crate::ai::usage::days_from_civil(y as i64, m as i64, 1);
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (crate::ai::usage::days_from_civil(ny as i64, nm as i64, 1) - a) as u32
}

/// The card's region of a synthwave screen as one string per row, cut to the card width.
fn qc_card(app: &mut App, w: u16, h: u16) -> Vec<String> {
    let t = w1_draw(app, &w1_theme("synthwave"), w, h);
    let buf = t.backend().buffer();
    let (top, left, width) = w1_region(buf);
    (top..buf.area.height - 1)
        .map(|y| w1_row(buf, y)[left as usize..(left + width) as usize].concat())
        .collect()
}

/// Numbers of a grid row: the moon glyphs and the `/month` of a lunar day 1 are dropped.
fn qc_numbers(row: &str, screen: &str) -> Vec<u32> {
    row.replace(
        [
            '●', '○', '│', '─', '╭', '╮', '╰', '╯', '├', '┤', '┬', '┴', '┼',
        ],
        " ",
    )
    .split_whitespace()
    .map(|t| {
        t.split('/')
            .next()
            .unwrap()
            .parse::<u32>()
            .unwrap_or_else(|_| panic!("{t:?} in {row:?} is not a number:\n{screen}"))
    })
    .collect()
}

/// (solar days, lunar days) read back from the card's grid.
fn qc_grid(rows: &[String], days: u32, _two_row: bool) -> (Vec<u32>, Vec<u32>) {
    let screen = rows.join("\n");
    let head = rows
        .iter()
        .position(|r| r.trim_start().starts_with("T2 ") || r.trim_start().starts_with("Mo "))
        .unwrap_or_else(|| panic!("no grid heading:\n{screen}"));
    let (mut sol, mut lun) = (Vec::new(), Vec::new());
    let mut i = head + 1;
    while (sol.len() as u32) < days {
        // A blank row, or a rule of the bordered grid, separates two weeks.
        if rows[i].chars().all(|c| " ▄▀│─╭╮╰╯├┤┬┴┼".contains(c)) {
            i += 1;
            continue;
        }
        sol.extend(qc_numbers(&rows[i], &screen));
        lun.extend(qc_numbers(&rows[i + 1], &screen));
        i += 2;
    }
    (sol, lun)
}

fn qc_expect(date: (i32, u32, u32), two_row: bool, w: u16, h: u16) {
    let (y, m, _) = date;
    let days = qc_days_in(y, m);
    let want_lunar: Vec<u32> = (1..=days)
        .map(|d| vr_almanac::Almanac::for_date(y, m, d).lunar.day as u32)
        .collect();
    for lang in [Lang::Vi, Lang::En] {
        let mut app = on(welcome_app(), date, lang);
        let rows = qc_card(&mut app, w, h);
        let screen = rows.join("\n");
        let (sol, lun) = qc_grid(&rows, days, two_row);
        assert_eq!(sol, (1..=days).collect::<Vec<_>>(), "{date:?} {screen}");
        assert_eq!(lun, want_lunar, "{date:?} {lang:?}\n{screen}");
        // Weeks: Monday first.
        let first = (crate::ai::usage::days_from_civil(y as i64, m as i64, 1) + 3).rem_euclid(7);
        let weeks = (first as u32 + days).div_ceil(7) as usize;
        let head = rows
            .iter()
            .position(|r| r.trim_start().starts_with("T2 ") || r.trim_start().starts_with("Mo "))
            .unwrap();
        // The status bar still holds the root: nothing ran over it (checked by the caller via
        // the whole screen) and the rows after the grid are not numbers of a seventh week.
        let used = head + 1 + weeks * if two_row { 2 } else { 1 };
        assert!(rows.len() >= used, "{screen}");
    }
    set_today(TEST_TODAY);
}

#[test]
fn lunar_month_boundary_in_the_two_row_grid_en_and_vi() {
    // Dec 2026: 8 Dec is lunar 30/10, 9 Dec is lunar 1/11 (the image's boundary).
    assert_eq!(vr_almanac::Almanac::for_date(2026, 12, 8).lunar.day, 30);
    let nine = vr_almanac::Almanac::for_date(2026, 12, 9).lunar;
    assert_eq!((nine.day, nine.month), (1, 11));
    qc_expect(DEC_2026, true, 120, 56);
    for lang in [Lang::Vi, Lang::En] {
        let mut app = on(welcome_app(), DEC_2026, lang);
        let rows = qc_card(&mut app, 120, 56);
        let screen = rows.join("\n");
        assert!(screen.contains("●1/11"), "{screen}");
        assert!(screen.contains("○15"), "{screen}");
        let legend = "trăng non";
        assert!(screen.contains(legend), "{screen}");
    }
    set_today(TEST_TODAY);
}

#[test]
fn lunar_month_boundary_in_the_one_row_grid_en_and_vi() {
    qc_expect(DEC_2026, false, 120, 40);
    qc_expect(NOV_2026, false, 120, 40);
}

#[test]
fn leap_lunar_month_start_and_its_neighbours() {
    let l = vr_almanac::Almanac::for_date(2023, 3, 22).lunar;
    assert!(l.leap && l.day == 1 && l.month == 2, "{l:?}");
    assert!(!vr_almanac::Almanac::for_date(2023, 3, 21).lunar.leap);
    for lang in [Lang::Vi, Lang::En] {
        for (w, h, two) in [(120, 56, true), (120, 40, false)] {
            let mut app = on(welcome_app(), LEAP_2023, lang);
            let rows = qc_card(&mut app, w, h);
            let screen = rows.join("\n");
            // The hero names the leap month.
            assert!(screen.contains("1/2 nhuận"), "{lang:?} {w}x{h}\n{screen}");
            let (_, lun) = qc_grid(&rows, 31, two);
            let want: Vec<u32> = (1..=31)
                .map(|d| vr_almanac::Almanac::for_date(2023, 3, d).lunar.day as u32)
                .collect();
            assert_eq!(lun, want, "{screen}");
        }
        // April 2023 holds the whole leap month's end and the next month's 1.
        qc_expect((2023, 4, 20), true, 120, 56);
    }
    set_today(TEST_TODAY);
}

#[test]
fn tet_week_shows_1_1_and_the_lunar_days_around_it() {
    let tet = vr_almanac::Almanac::for_date(2027, 2, 6).lunar;
    assert_eq!((tet.day, tet.month, tet.leap), (1, 1, false));
    qc_expect(TET_2027, true, 120, 56);
    qc_expect(TET_2027, false, 120, 40);
    for lang in [Lang::Vi, Lang::En] {
        let mut app = on(welcome_app(), TET_2027, lang);
        let screen = qc_card(&mut app, 120, 56).join("\n");
        assert!(
            screen.contains("●1/1") && !screen.contains("●1/11"),
            "{screen}"
        );
        // Hero: the lunar date of the day, 1/1; Saturday.
        let lunar = "Âm lịch 1/1";
        assert!(screen.contains(lunar), "{screen}");
        assert!(screen.contains("Thứ Bảy"), "{screen}");
    }
    set_today(TEST_TODAY);
}

#[test]
fn a_31_day_month_starting_on_sunday_has_six_weeks_and_fits() {
    // 1 Mar 2026 is a Sunday: the 1st alone in the last column, then five full weeks.
    assert_eq!(
        (crate::ai::usage::days_from_civil(2026, 3, 1) + 3).rem_euclid(7),
        6
    );
    qc_expect(MAR_2026, false, 120, 40);
    for lang in [Lang::Vi, Lang::En] {
        for (w, h) in [(120, 36), (120, 40), (120, 56), (110, 30), (80, 24)] {
            let mut app = on(welcome_app(), MAR_2026, lang);
            let rows = lines(&mut app, w, h);
            assert_eq!(rows.len(), h as usize);
            let all = rows.join("\n");
            assert_eq!(rows[h as usize - 1].trim(), ROOT, "{w}x{h}\n{all}");
            for r in &rows {
                assert!(r.chars().count() <= w as usize, "{w}x{h}\n{all}");
            }
        }
    }
    set_today(TEST_TODAY);
}

#[test]
fn the_narrow_sizes_keep_the_date_and_never_overflow() {
    for date in [DEC_2026, MAR_2026, TET_2027, LEAP_2023, NOV_2026] {
        for lang in [Lang::Vi, Lang::En] {
            for (w, h) in [
                (40, 12),
                (52, 16),
                (60, 20),
                (70, 22),
                (80, 24),
                (80, 30),
                (100, 30),
                (109, 36),
                (110, 24),
                (120, 40),
            ] {
                let mut app = on(welcome_app(), date, lang);
                let rows = lines(&mut app, w, h);
                let all = rows.join("\n");
                assert_eq!(rows.len(), h as usize, "{all}");
                for r in &rows {
                    assert!(r.chars().count() <= w as usize, "{date:?} {w}x{h}\n{all}");
                }
                let day = format!("{:02}/{:02}/{}", date.2, date.1, date.0);
                assert!(
                    all.contains(&day) || all.contains(&format!("{:02}/{:02}", date.2, date.1)),
                    "{date:?} {lang:?} {w}x{h} lacks the date\n{all}"
                );
            }
        }
    }
    set_today(TEST_TODAY);
}

#[test]
fn the_narrowest_strip_is_28_wide_and_keeps_the_label_and_the_week() {
    // Right column of 28: the strip's own minimum. Drawn at the narrowest screen that gives it.
    for lang in [Lang::Vi, Lang::En] {
        let mut app = on(welcome_app(), DEC_2026, lang);
        let rows = lines(&mut app, 80, 24);
        let right = right_part(&rows, 41).join("\n");
        assert!(right.contains("CALENDAR"), "{right}");
        for d in ["T2", "T7", "CN"] {
            assert!(right.contains(d), "{right}");
        }
    }
    set_today(TEST_TODAY);
}

/// A welcome app whose Disk Cleanup scan has no category and no state folder, so a click on
/// the button opens the view and starts nothing on this machine.
fn cleanup_safe_welcome_app() -> App {
    let mut app = welcome_app();
    app.cleanup_ui.seams = Some(crate::commands::cleanup::Seams {
        cats: Vec::new(),
        env: crate::cleanup::cat::ToolEnv::from_vars([("PATH", "/nonexistent")]),
        clock: std::sync::Arc::clone(&app.cleanup.clock),
        probes: std::sync::Arc::clone(&app.cleanup.probes),
        state: None,
    });
    app
}

/// BASE-23 (02_plan-cleanup.md §3): with LOCAL active, the two-column welcome shows the Disk
/// Cleanup button on the row under the disk meter, and a click on it runs `cleanup.open` (the
/// same command as the palette entry); the compact layout has no button.
#[test]
fn welcome_disk_cleanup_button_shows_beside_the_disk_and_a_click_opens_the_view() {
    for (w, h) in [(120, 40), (80, 24)] {
        let mut app = cleanup_safe_welcome_app();
        let screen = lines(&mut app, w, h);
        let dsk = screen
            .iter()
            .position(|l| l.contains("DSK"))
            .unwrap_or_else(|| panic!("{w}x{h}: no DSK row"));
        assert!(
            screen[dsk + 1].contains(" Disk Cleanup "),
            "{w}x{h}:\n{}",
            screen.join("\n")
        );
        let hit = app
            .welcome_hits
            .iter()
            .find(|(_, h)| *h == crate::ui::welcome::WelcomeHit::DiskCleanup)
            .unwrap_or_else(|| panic!("no Disk Cleanup hit at {w}x{h}"))
            .0;
        assert_eq!(hit.y as usize, dsk + 1, "{w}x{h}");
        click_at(&mut app, hit.x + 2, hit.y);
        assert!(
            app.cleanup_ui.view.is_some(),
            "{w}x{h}: the click opened no view"
        );
        assert!(crate::commands::cleanup::shown(&app), "{w}x{h}");
        assert!(
            matches!(
                app.cleanup_ui.view.as_ref().map(|v| &v.phase),
                Some(crate::commands::cleanup::Phase::Failed(_))
            ),
            "{w}x{h}: without a state folder nothing runs"
        );
    }
    let mut app = cleanup_safe_welcome_app();
    let screen = lines(&mut app, 40, 12).join("\n");
    assert!(!screen.contains("Disk Cleanup"), "40x12:\n{screen}");
    assert!(
        app.welcome_hits
            .iter()
            .all(|(_, h)| *h != crate::ui::welcome::WelcomeHit::DiskCleanup)
    );
    // Vietnamese face, same place.
    let mut app = cleanup_safe_welcome_app();
    app.settings.language = vr_config::UiLanguage::Vi;
    let screen = lines(&mut app, 120, 40).join("\n");
    assert!(
        screen.contains(&format!(
            " {} ",
            crate::i18n::t(Lang::Vi, "cleanup.welcome_button")
        )),
        "{screen}"
    );
}

/// LocalOnly (place_table.rs): with an SSH place active the welcome screen shows no Disk
/// Cleanup button and has no hit for it, at every size.
#[test]
fn welcome_ssh_active_has_no_disk_cleanup_button() {
    let mut app = cleanup_safe_welcome_app();
    let ssh = app.places.test_add("bob@devbox");
    app.places.last = ssh;
    assert!(!app.active_place().is_local());
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let t = draw(&mut app, w, h);
        let screen = format!("{}", t.backend());
        assert!(!screen.contains("Disk Cleanup"), "{w}x{h}:\n{screen}");
        assert!(
            app.welcome_hits
                .iter()
                .all(|(_, h)| *h != crate::ui::welcome::WelcomeHit::DiskCleanup),
            "{w}x{h}"
        );
        if (w, h) != (40, 12) {
            insta::assert_snapshot!(format!("welcome_ssh_active_{w}x{h}"), t.backend());
        }
    }
    assert!(app.cleanup_ui.view.is_none());
}

// ---- D-WS2-24: choosing the month and the day on the calendar card ----------------------------

mod calendar_nav {
    use ratatui::layout::Rect;

    use super::*;
    use crate::commands::CmdArgs;
    use crate::ui::welcome::{CalHit, CalView, WelcomeHit};

    fn target(app: &App, hit: CalHit) -> Option<Rect> {
        app.welcome_hits
            .iter()
            .find(|(_, h)| *h == WelcomeHit::Cal(hit))
            .map(|(r, _)| *r)
    }

    fn targets(app: &App, hit: CalHit) -> Vec<Rect> {
        app.welcome_hits
            .iter()
            .filter(|(_, h)| *h == WelcomeHit::Cal(hit))
            .map(|(r, _)| *r)
            .collect()
    }

    fn press(app: &mut App, x: u16, y: u16) {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            app.handle_mouse(MouseEvent {
                kind,
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE,
            });
        }
    }

    fn click(app: &mut App, hit: CalHit) {
        let r = target(app, hit).unwrap_or_else(|| panic!("{hit:?} has no target"));
        press(app, r.x, r.y);
    }

    fn today_word(lang: Lang) -> &'static str {
        match lang {
            Lang::Vi => "Hôm nay",
            Lang::En => "Today",
        }
    }

    fn boxed(rows: &[String]) -> bool {
        rows.iter()
            .any(|r| r.chars().take(58).any(|c| c == '╭' || c == '┼'))
    }

    /// The title row's arrows, label and today control at 120x40 and at the smallest windows of
    /// a five-week month: bordered (110x36) and plain (110x35).
    #[test]
    fn the_title_row_steps_the_month_and_returns_to_today_by_mouse() {
        for (w, h) in [(120u16, 40u16), (110, 36), (110, 35)] {
            for lang in [Lang::Vi, Lang::En] {
                let mut app = on(welcome_app(), DEC_2026, lang);
                let rows = lines(&mut app, w, h);
                assert_eq!(boxed(&rows), h >= 36, "{w}x{h}:\n{}", rows.join("\n"));
                let y = rows.iter().position(|r| r.contains("CALENDAR")).unwrap();
                assert!(
                    rows[y].contains("CALENDAR") && rows[y].contains("‹ Tháng 12 · 2026 ›"),
                    "{w}x{h} {}",
                    rows[y]
                );
                assert!(!rows[y].contains(today_word(lang)));
                assert!(target(&app, CalHit::Today).is_none());
                let row: Vec<char> = rows[y].chars().collect();
                for (hit, glyph) in [(CalHit::PrevMonth, '‹'), (CalHit::NextMonth, '›')] {
                    let r = target(&app, hit).unwrap();
                    assert_eq!(usize::from(r.y), y);
                    assert_eq!(r.width, 2);
                    assert!(row[usize::from(r.x)..usize::from(r.x + 2)].contains(&glyph));
                }
                let label = target(&app, CalHit::Label).unwrap();
                let shown: String = row[usize::from(label.x)..usize::from(label.x + label.width)]
                    .iter()
                    .collect();
                assert_eq!(shown, "Tháng 12 · 2026");

                click(&mut app, CalHit::NextMonth);
                assert_eq!(app.cal_view.day(DEC_2026), (2027, 1, 1));
                let rows = lines(&mut app, w, h);
                let screen = rows.join("\n");
                let want = format!("{}  ‹ Tháng 1 · 2027 ›", today_word(lang));
                assert!(screen.contains(&want), "{w}x{h}:\n{screen}");
                assert!(screen.contains("Dương lịch 01/01/2027"), "{screen}");
                click(&mut app, CalHit::Today);
                assert_eq!(app.cal_view, CalView::default());
                lines(&mut app, w, h);
                click(&mut app, CalHit::PrevMonth);
                assert_eq!(app.cal_view.day(DEC_2026), (2026, 11, 1));
            }
        }
        set_today(TEST_TODAY);
    }

    #[test]
    fn a_click_on_a_day_shows_its_almanac_and_marks_it_while_today_keeps_its_block() {
        for (w, h) in [(120u16, 40u16), (110, 35)] {
            let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
            lines(&mut app, w, h);
            // Both rows of the day's cell reach it.
            let cell = targets(&app, CalHit::Day((2026, 12, 15)));
            assert_eq!(cell.len(), 2, "{w}x{h}");
            assert_eq!(cell[1].y, cell[0].y + 1);
            press(&mut app, cell[1].x + 2, cell[1].y);
            assert_eq!(app.cal_view.day(DEC_2026), (2026, 12, 15));
            let t = draw(&mut app, w, h);
            let buf = t.backend().buffer();
            let screen = format!("{}", t.backend());
            assert!(screen.contains("Dương lịch 15/12/2026"), "{screen}");
            assert!(
                !screen.contains("Hôm nay"),
                "today's month: no today control"
            );
            // The picked square is filled on both rows, in a tone other than today's and the
            // page's; nothing else on the card has that fill.
            let picked = targets(&app, CalHit::Day((2026, 12, 15)));
            let fill = buf[(picked[0].x, picked[0].y)].bg;
            for r in &picked {
                for dx in 0..r.width {
                    assert_eq!(buf[(r.x + dx, r.y)].bg, fill, "{w}x{h}");
                }
            }
            let filled = (0..buf.area.height)
                .flat_map(|y| (0..58).map(move |x| (x, y)))
                .filter(|&(x, y)| buf[(x, y)].bg == fill)
                .count();
            assert_eq!(filled, 12, "{w}x{h}: six cells on two rows");
            // Today (1 December) keeps its block: its cell is filled, another day's is not.
            let today = targets(&app, CalHit::Day(DEC_2026));
            let other = targets(&app, CalHit::Day((2026, 12, 2)))[0];
            for r in &today {
                for dx in 0..r.width {
                    let c = buf[(r.x + dx, r.y)].bg;
                    assert_ne!(c, buf[(other.x + dx, other.y)].bg, "{w}x{h}: today's block");
                    assert_ne!(c, fill, "{w}x{h}: today looks picked");
                }
            }
        }
        set_today(TEST_TODAY);
    }

    /// RGB of a colour as the window draws it: the 256-colour table, and for the 16 ANSI
    /// colours the xterm values; `Reset` is the page (`page`).
    fn rgb(c: Color, page: (u8, u8, u8)) -> (u8, u8, u8) {
        match c {
            Color::Reset => page,
            Color::Black => (0, 0, 0),
            Color::Red => (205, 0, 0),
            Color::Green => (0, 205, 0),
            Color::Yellow => (205, 205, 0),
            Color::Blue => (0, 0, 238),
            Color::Magenta => (205, 0, 205),
            Color::Cyan => (0, 205, 205),
            Color::Gray => (229, 229, 229),
            Color::DarkGray => (127, 127, 127),
            Color::LightRed => (255, 0, 0),
            Color::LightGreen => (0, 255, 0),
            Color::LightYellow => (255, 255, 0),
            Color::LightBlue => (92, 92, 255),
            Color::LightMagenta => (255, 0, 255),
            Color::LightCyan => (0, 255, 255),
            Color::White => (255, 255, 255),
            other => to_rgb(other).unwrap_or(page),
        }
    }

    /// The picked square in each of the four themes: its text reads on its fill and the fill
    /// stands out from the page (3:1 at least, like the grid's lines), and today's block is
    /// another colour.
    #[test]
    fn the_picked_square_meets_contrast_in_all_four_themes() {
        let themes = [
            ("dark", Theme::dark(), (0, 0, 0)),
            ("light", Theme::light(), (255, 255, 255)),
            (
                "synthwave",
                Theme::synthwave_with(ColorDepth::TrueColor),
                (0, 0, 0),
            ),
            (
                "dracula",
                Theme::dracula_with(ColorDepth::TrueColor),
                (0, 0, 0),
            ),
        ];
        for (name, theme, page) in themes {
            let page = theme.text.bg.map_or(page, |c| rgb(c, page));
            let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
            lines(&mut app, 120, 40);
            assert!(app.cal_view.select((2026, 12, 15), DEC_2026));
            let t = w1_draw(&mut app, &theme, 120, 40);
            let buf = t.backend().buffer();
            let picked = targets(&app, CalHit::Day((2026, 12, 15)));
            assert_eq!(picked.len(), 2, "{name}");
            let today = targets(&app, CalHit::Day(DEC_2026))[0];
            for r in &picked {
                for dx in 0..r.width {
                    let c = &buf[(r.x + dx, r.y)];
                    let fill = rgb(c.bg, page);
                    assert!(contrast(fill, page) >= 3.0, "{name}: fill on page");
                    if !c.symbol().trim().is_empty() {
                        let ratio = contrast(rgb(c.fg, page), fill);
                        assert!(ratio >= 3.0, "{name}: text {ratio:.2}");
                    }
                    assert_ne!(c.bg, buf[(today.x + dx, today.y)].bg, "{name}: like today");
                }
            }
        }
        set_today(TEST_TODAY);
    }

    #[test]
    fn the_label_opens_the_month_picker_in_place_of_the_grid() {
        for (w, h) in [(120u16, 40u16), (110, 35)] {
            let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
            let before = lines(&mut app, w, h);
            click(&mut app, CalHit::Label);
            assert_eq!(app.cal_view.shown(DEC_2026).picker, Some(2026));
            let rows = lines(&mut app, w, h);
            let screen = rows.join("\n");
            assert!(rows.iter().any(|r| r.contains("‹  2026  ›")), "{screen}");
            assert!(screen.contains("T1") && screen.contains("T12"), "{screen}");
            assert!(!boxed(&rows), "{screen}");
            // Nothing under the picker moved.
            let last = rows.len() - 2;
            assert_eq!(rows[last], before[last], "{w}x{h}");
            // The year's arrows step the year; a blank cell of the picker keeps it open.
            click(&mut app, CalHit::NextYear);
            lines(&mut app, w, h);
            assert_eq!(app.cal_view.shown(DEC_2026).picker, Some(2027));
            let r = target(&app, CalHit::Picker).unwrap();
            press(&mut app, r.x, r.y);
            assert!(app.cal_view.picker_open());
            lines(&mut app, w, h);
            click(&mut app, CalHit::Month(3));
            assert!(!app.cal_view.picker_open());
            assert_eq!(app.cal_view.day(DEC_2026), (2027, 3, 1));
            let screen = lines(&mut app, w, h).join("\n");
            assert!(screen.contains("‹ Tháng 3 · 2027 ›"), "{screen}");
            // The label again closes an open picker.
            click(&mut app, CalHit::Label);
            lines(&mut app, w, h);
            click(&mut app, CalHit::Label);
            assert!(!app.cal_view.picker_open());
        }
        set_today(TEST_TODAY);
    }

    #[test]
    fn esc_or_a_click_off_the_card_closes_the_picker_and_does_nothing_else() {
        let mut app = on(welcome_app(), DEC_2026, Lang::Vi);
        lines(&mut app, 120, 40);
        app.run_command("calendar.choose_month", CmdArgs::None);
        lines(&mut app, 120, 40);
        assert!(app.cal_view.picker_open());
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(!app.cal_view.picker_open());
        app.run_command("calendar.choose_month", CmdArgs::None);
        lines(&mut app, 120, 40);
        // The AI button is off the card: the click only closes the picker.
        let ai = app
            .welcome_hits
            .iter()
            .find(|(_, h)| *h == WelcomeHit::AiSession)
            .map(|(r, _)| *r)
            .unwrap();
        let ran = app.ran.len();
        press(&mut app, ai.x, ai.y);
        assert!(!app.cal_view.picker_open());
        assert_eq!(app.ran.len(), ran, "{:?}", app.ran);
        // Nothing under the pointer: closes too.
        app.run_command("calendar.choose_month", CmdArgs::None);
        lines(&mut app, 120, 40);
        press(&mut app, 100, 30);
        assert!(!app.cal_view.picker_open());
        set_today(TEST_TODAY);
    }

    #[test]
    fn the_calendar_commands_step_choose_and_return_and_stop_at_the_range() {
        let mut app = on(welcome_app(), DEC_2026, Lang::En);
        lines(&mut app, 120, 40);
        app.run_command("calendar.next_month", CmdArgs::None);
        assert_eq!(app.cal_view.day(DEC_2026), (2027, 1, 1));
        app.run_command("calendar.prev_month", CmdArgs::None);
        app.run_command("calendar.prev_month", CmdArgs::None);
        assert_eq!(app.cal_view.day(DEC_2026), (2026, 11, 1));
        app.run_command("calendar.choose_month", CmdArgs::None);
        assert_eq!(app.cal_view.shown(DEC_2026).picker, Some(2026));
        app.run_command("calendar.today", CmdArgs::None);
        assert_eq!(app.cal_view, CalView::default());
        assert!(app.cal_view.select((2199, 12, 1), DEC_2026));
        app.run_command("calendar.next_month", CmdArgs::None);
        assert_eq!(app.cal_view.day(DEC_2026), (2199, 12, 1));
        assert!(
            app.notices
                .iter()
                .any(|n| n.text == "The calendar covers 1/1800 to 12/2199"),
            "{:?}",
            app.notices.iter().map(|n| &n.text).collect::<Vec<_>>()
        );
        // No default key: the keymap leaves them to keymap.toml.
        for name in [
            "calendar.prev_month",
            "calendar.next_month",
            "calendar.choose_month",
            "calendar.today",
        ] {
            assert_eq!(app.display_key(name), None, "{name}");
        }
        set_today(TEST_TODAY);
    }

    /// The narrow week strip (80x24): the same title row, ‹ › change the month and the strip
    /// shows the picked day's week; a click on a day of the week picks it.
    #[test]
    fn the_week_strip_steps_the_month_and_picks_a_day() {
        for lang in [Lang::Vi, Lang::En] {
            let mut app = on(welcome_app(), DEC_2026, lang);
            let rows = right_part(&lines(&mut app, 80, 24), 41);
            assert!(
                rows.iter()
                    .any(|r| r.contains("CALENDAR") && r.contains("‹ Tháng 12 · 2026 ›")),
                "{}",
                rows.join("\n")
            );
            click(&mut app, CalHit::Day((2026, 12, 3)));
            assert_eq!(app.cal_view.day(DEC_2026), (2026, 12, 3));
            lines(&mut app, 80, 24);
            click(&mut app, CalHit::NextMonth);
            assert_eq!(app.cal_view.day(DEC_2026), (2027, 1, 3));
            let rows = right_part(&lines(&mut app, 80, 24), 41);
            let screen = rows.join("\n");
            assert!(screen.contains("03/01/2027"), "{screen}");
            assert!(target(&app, CalHit::Day((2027, 1, 3))).is_some());
            // English has room for the today control at 80 columns; Vietnamese drops it first.
            assert_eq!(
                screen.contains("Today  ‹ Tháng 1 · 2027 ›"),
                lang == Lang::En,
                "{screen}"
            );
        }
        set_today(TEST_TODAY);
    }

    fn esc(app: &mut App) {
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ));
    }

    const HIDDEN: &str = "The calendar is on the welcome screen";

    fn hidden_notices(app: &App) -> usize {
        app.notices.iter().filter(|n| n.text == HIDDEN).count()
    }

    /// Review FT-CALNAV #1: with no card on screen (40x12) the commands say where the
    /// calendar is and change nothing; a picker open but not drawn never takes the next click
    /// or Esc: Add workspace still opens its folder picker, Esc still dismisses the notice.
    #[test]
    fn a_picker_not_on_screen_never_takes_a_click_or_esc() {
        let mut app = on(empty_welcome_app(), DEC_2026, Lang::En);
        lines(&mut app, 40, 12);
        assert!(
            !app.welcome_hits
                .iter()
                .any(|(_, h)| matches!(h, WelcomeHit::Cal(_))),
            "no calendar card at 40x12"
        );
        for name in [
            "calendar.prev_month",
            "calendar.next_month",
            "calendar.choose_month",
            "calendar.today",
        ] {
            let before = hidden_notices(&app);
            app.run_command(name, CmdArgs::None);
            assert_eq!(app.cal_view, CalView::default(), "{name}");
            assert_eq!(hidden_notices(&app), before + 1, "{name}: one notice");
        }
        // A picker open in the session's state though the frame has no room for it (the screen
        // shrank since it opened): the click on Add workspace runs its command.
        app.cal_view.open_picker(DEC_2026);
        let add = app
            .welcome_hits
            .iter()
            .find(|(_, h)| *h == WelcomeHit::AddWorkspace)
            .map(|(r, _)| *r)
            .expect("Add workspace at 40x12");
        click_at(&mut app, add.x + 1, add.y);
        assert!(app.folder_picker.is_some(), "Add workspace ran");
        assert!(!app.cal_view.picker_open());
        app.folder_picker = None;
        lines(&mut app, 40, 12);
        // The same for Esc: it dismisses the notice in front.
        app.cal_view.open_picker(DEC_2026);
        let notices = app.notices.len();
        assert!(notices > 0);
        esc(&mut app);
        assert!(!app.cal_view.picker_open());
        assert_eq!(app.notices.len(), notices - 1, "Esc dismissed a notice");
        // The next frame closes a picker it could not draw.
        app.cal_view.open_picker(DEC_2026);
        lines(&mut app, 40, 12);
        assert!(!app.cal_view.picker_open());
        set_today(TEST_TODAY);
    }

    /// Review FT-CALNAV #1: leaving the welcome screen closes the picker, and while a file
    /// is open the commands only say where the calendar is.
    #[test]
    fn a_file_open_closes_the_picker_and_the_commands_leave_the_hidden_calendar_alone() {
        let mut app = on(welcome_app(), DEC_2026, Lang::En);
        lines(&mut app, 120, 40);
        app.run_command("calendar.choose_month", CmdArgs::None);
        lines(&mut app, 120, 40);
        assert!(
            target(&app, CalHit::Picker).is_some(),
            "the picker is drawn"
        );
        crate::commands::file::new_untitled(&mut app).expect("an untitled tab");
        lines(&mut app, 120, 40);
        assert!(!app.cal_view.picker_open(), "the file closed the picker");
        for name in [
            "calendar.prev_month",
            "calendar.next_month",
            "calendar.choose_month",
            "calendar.today",
        ] {
            let before = hidden_notices(&app);
            app.run_command(name, CmdArgs::None);
            assert_eq!(app.cal_view, CalView::default(), "{name}");
            assert_eq!(hidden_notices(&app), before + 1, "{name}: one notice");
        }
        set_today(TEST_TODAY);
    }

    /// The Vietnamese notice, from the same literal key.
    #[test]
    fn the_hidden_calendar_notice_is_translated() {
        let mut app = on(empty_welcome_app(), DEC_2026, Lang::Vi);
        lines(&mut app, 40, 12);
        app.run_command("calendar.today", CmdArgs::None);
        assert!(
            app.notices
                .iter()
                .any(|n| n.text == "Lịch nằm ở màn hình chào mừng"),
            "{:?}",
            app.notices.iter().map(|n| &n.text).collect::<Vec<_>>()
        );
        set_today(TEST_TODAY);
    }

    /// Review FT-CALNAV re-check #1: in the 80-column week strip at every height, the month
    /// label is a control only where a click on it shows a drawn picker; where it is plain
    /// text, "Choose Month…" says where the calendar is and changes nothing.
    #[test]
    fn the_strip_label_opens_a_drawn_picker_or_is_no_control() {
        let mut controls = 0;
        for h in 12..=24u16 {
            let mut app = on(welcome_app(), DEC_2026, Lang::En);
            lines(&mut app, 80, h);
            if target(&app, CalHit::PrevMonth).is_none() {
                continue;
            }
            if target(&app, CalHit::Label).is_some() {
                controls += 1;
                click(&mut app, CalHit::Label);
                lines(&mut app, 80, h);
                assert!(app.cal_view.picker_open(), "80x{h}: kept open");
                assert!(target(&app, CalHit::Month(1)).is_some(), "80x{h}: drawn");
            } else {
                assert!(
                    targets(&app, CalHit::Day(DEC_2026)).is_empty(),
                    "80x{h}: the week shows, so the picker would fit"
                );
                let before = hidden_notices(&app);
                app.run_command("calendar.choose_month", CmdArgs::None);
                assert!(!app.cal_view.picker_open(), "80x{h}");
                assert_eq!(hidden_notices(&app), before + 1, "80x{h}");
            }
        }
        assert!(controls > 0, "80x24 at least has the control");
        set_today(TEST_TODAY);
    }

    /// Review FT-CALNAV re-check #2: the full-screen terminal draws no welcome screen, so no
    /// welcome target is left from an earlier frame: the commands only give the notice, and an
    /// open picker closes.
    #[test]
    fn the_full_screen_terminal_leaves_the_calendar_commands_a_notice_only() {
        let mut app = on(welcome_app(), DEC_2026, Lang::En);
        lines(&mut app, 120, 40);
        app.run_command("calendar.choose_month", CmdArgs::None);
        lines(&mut app, 120, 40);
        assert!(app.cal_view.picker_open());
        app.terminal
            .tabs
            .push(crate::commands::terminal::TermTab::fake(
                vr_term::Grid::default(),
                "sh",
                vr_term::TermStatus::Running,
            ));
        app.terminal.visible = true;
        app.focus = crate::app::Focus::Terminal;
        app.terminal.full = true;
        lines(&mut app, 120, 40);
        assert!(crate::commands::terminal::full_screen(&app));
        assert!(app.welcome_hits.is_empty(), "{:?}", app.welcome_hits);
        assert!(!app.cal_view.picker_open(), "the picker is not drawn");
        for name in [
            "calendar.prev_month",
            "calendar.next_month",
            "calendar.choose_month",
            "calendar.today",
        ] {
            let before = hidden_notices(&app);
            app.run_command(name, CmdArgs::None);
            assert_eq!(app.cal_view, CalView::default(), "{name}");
            assert_eq!(hidden_notices(&app), before + 1, "{name}: one notice");
        }
        set_today(TEST_TODAY);
    }
}
