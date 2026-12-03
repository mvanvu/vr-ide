//! The AI panel's screens (ui-spec S1, S2; mockups ai-panel-A-120x40 / -80x24, ai-panel-40x12,
//! ai-picker-120x40, ai-empty-80x24, ai-exited-empty-80x24) on fake sessions.

use std::path::{Path, PathBuf};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use vr_config::AiTool;
use vr_term::{Cell, Cursor, CursorShape, Grid, TermStatus};

use super::*;
use crate::ai::AiSession;
use crate::ai::picker::Picker;
use crate::ai::spawn::StartMode;
use crate::app::Focus;
use crate::app_tests::test_app;
use crate::commands::terminal::TermTab;

const ROOT: &str = "/home/user/DEV/vr-ide";

fn grid(lines: &[&str], cols: usize, rows: usize) -> Grid {
    let mut cells = vec![
        Cell {
            ch: " ".into(),
            ..Cell::default()
        };
        cols * rows
    ];
    for (r, line) in lines.iter().enumerate().take(rows) {
        for (c, ch) in line.chars().enumerate().take(cols) {
            cells[r * cols + c].ch = ch.to_string();
        }
    }
    Grid {
        cols,
        rows,
        cells,
        cursor: Cursor {
            row: 0,
            col: 0,
            shape: CursorShape::Block,
            visible: false,
        },
        ..Grid::default()
    }
}

const CLAUDE: &[&str] = &[
    "> restore has to skip tabs whose",
    "  file is gone, with one notice",
    "",
    "● Read(src/session.rs)",
    "  └ 64 lines",
    "● Update(src/session.rs)",
    "  └ +12 -3",
];

fn session(tool: &str, account: Option<&str>, root: &str, status: TermStatus) -> AiSession {
    AiSession::new(
        TermTab::fake(grid(CLAUDE, 120, 40), tool, status),
        tool,
        account.map(str::to_string),
        PathBuf::from(root),
        StartMode::New,
    )
}

fn tools() -> Vec<AiTool> {
    let t = |name: &str, command: &str, resumes: bool| AiTool {
        name: name.into(),
        command: command.into(),
        args: vec![],
        continue_args: if resumes {
            vec!["--continue".into()]
        } else {
            vec![]
        },
        resume_args: if resumes {
            vec!["--resume".into()]
        } else {
            vec![]
        },
    };
    vec![
        t("claude", "/bin/sh", true),
        t("codex", "/bin/sh", true),
        t("gemini", "/bin/sh", false),
        t("aider", "/nonexistent/aider", false),
        t("cursor-agent", "/nonexistent/cursor-agent", false),
    ]
}

/// The mockup's three sessions: `1 claude`, `2 claude@work` (needs attention), `3 codex` in
/// another folder; the first one active and focused.
fn panel_app(n: usize) -> App {
    let (mut app, _) = test_app(Path::new(ROOT));
    app.settings.ai_tools = tools();
    let mut all = vec![
        session("claude", None, ROOT, TermStatus::Running),
        session("claude", Some("work"), ROOT, TermStatus::Running),
        session("codex", None, "/home/user/DEV/shop", TermStatus::Running),
        session("claude", None, ROOT, TermStatus::Running),
        session("claude", Some("work"), ROOT, TermStatus::Running),
        session("gemini", None, ROOT, TermStatus::Running),
    ];
    all[1].attention = Some(1);
    all.truncate(n);
    app.ai.sessions = all;
    app.ai.visible = true;
    app.focus = Focus::Ai;
    app
}

fn draw(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| render(f, app)).unwrap();
    t
}

fn snap(name: &str, app: &mut App, sizes: &[(u16, u16)]) {
    for &(w, h) in sizes {
        let t = draw(app, w, h);
        insta::assert_snapshot!(format!("{name}_{w}x{h}"), t.backend());
    }
}

fn row(t: &Terminal<TestBackend>, y: u16) -> String {
    let buf = t.backend().buffer();
    (0..buf.area.width)
        .map(|x| buf[(x, y)].symbol().to_string())
        .collect()
}

#[test]
fn ai_panel_sessions() {
    let mut app = panel_app(3);
    snap("ai_panel", &mut app, &[(120, 40), (80, 24), (40, 12)]);
    app.explorer.visible = true;
    let t = draw(&mut app, 120, 40);
    assert_eq!(
        (app.layout.ai_sep.x, app.layout.ai.width),
        (84, 35),
        "mockup widths"
    );
    let bar = row(&t, 0);
    let panel: String = bar.chars().skip(85).collect();
    assert_eq!(
        panel, " 1 claude  2 @work ◆  3 codex    + ",
        "mockup ai-panel-A-120x40"
    );
    // The separator shows the focus; the mark is the attention colour.
    let theme = Theme::from_name(&app.settings.theme);
    let buf = t.backend().buffer();
    assert_eq!(buf[(84, 5)].symbol(), "│");
    assert_eq!(buf[(84, 5)].fg, theme.focus.fg.unwrap());
    let mark = panel.find('◆').unwrap();
    let mx = 85 + panel[..mark].chars().count() as u16;
    assert_eq!(buf[(mx, 0)].fg, theme.attention.fg.unwrap());
    // Status: the AI badge, the session and its folder, which of how many and the hide key.
    let status = row(&t, 39);
    assert!(
        status.starts_with(" AI  claude · /home/user/DEV/vr-ide"),
        "{status}"
    );
    assert!(status.trim_end().ends_with("1/3 · f12 hide"), "{status}");
    assert_eq!(buf[(1, 39)].bg, theme.mode_ai.bg.unwrap());
}

/// Six sessions at 80x24: the fit rule takes labels down to numbers, keeps the active tab whole
/// and the marked tab, and puts the rest into `+N`.
#[test]
fn ai_panel_six_sessions_fit() {
    let mut app = panel_app(6);
    app.ai.active = 3;
    snap("ai_panel_six", &mut app, &[(80, 24)]);
    let t = draw(&mut app, 80, 24);
    let bar = row(&t, 0);
    assert!(bar.contains(" 4 claude·2 "), "{bar}");
    assert!(bar.contains(" 2 ◆ "), "{bar}");
    let bar = crate::ui::ai_view::tab_bar(&app, 20);
    assert!(bar.tabs.iter().any(|t| t.index == 3), "active kept");
    assert!(bar.tabs.iter().any(|t| t.index == 1), "marked kept");
    assert!(bar.more.is_some());
}

#[test]
fn ai_panel_short_labels() {
    let mut app = panel_app(5);
    app.ai.sessions[1].attention = None;
    // claude active: other claude sessions show what tells them apart.
    assert_eq!(app.ai.short_label(1), "@work");
    assert_eq!(app.ai.short_label(3), "·2");
    assert_eq!(app.ai.short_label(4), "@work·2");
    assert_eq!(app.ai.short_label(2), "codex");
    assert_eq!(app.ai.label(4), "claude@work·2");
    assert_eq!(app.ai.folder(2, false).as_deref(), Some("shop"));
    assert_eq!(app.ai.folder(1, false), None);
    app.ai.sessions[3].name = Some("review".into());
    assert_eq!(app.ai.label(3), "review");
    assert_eq!(app.ai.short_label(3), "review");
}

#[test]
fn ai_picker() {
    let mut app = panel_app(3);
    let state = tempfile::tempdir().unwrap();
    crate::ai::accounts::create(state.path(), "claude", "work").unwrap();
    app.ai.state_dir = Some(state.path().to_path_buf());
    let picker = Picker::build(
        &app,
        PathBuf::from(ROOT),
        Some(("claude", Some("work"))),
        Some(0),
    );
    app.ai.picker = Some(picker);
    app.ai.active = 3;
    snap("ai_picker", &mut app, &[(120, 40)]);
    let t = draw(&mut app, 120, 40);
    let text = format!("{:?}", t.backend());
    for want in [
        "New session in /home/user/DEV/vr-ide",
        "   work",
        "   + Add account…",
        "1 open",
        "gemini",
        "Not on PATH: aider, cursor-agent",
        "(ai_tools in settings)",
        "enter start  del remove  esc back",
        "new session · /home/user/DEV/vr-ide",
    ] {
        assert!(text.contains(want), "{want}:\n{text}");
    }
    // D63 (A1): no `default` row while claude has accounts.
    assert!(!text.contains("default"), "{text}");
    // The second step (D14) for claude.
    app.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
    ));
    snap("ai_picker_second", &mut app, &[(120, 40), (40, 12)]);
    let t = draw(&mut app, 120, 40);
    let text = format!("{:?}", t.backend());
    for want in ["Continue last", "--continue", "Choose earlier", "--resume"] {
        assert!(text.contains(want), "{want}:\n{text}");
    }
}

/// S2 accounts (mockups ai-account-add-120x40, ai-account-remove-80x24,
/// ai-account-busy-80x24): the name field with its rule and its error, the remove question
/// (Cancel selected), the busy notice.
#[test]
fn ai_account_screens() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let press = |app: &mut App, code: KeyCode| {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    };
    let mut app = panel_app(2);
    let state = tempfile::tempdir().unwrap();
    crate::ai::accounts::create(state.path(), "claude", "work").unwrap();
    crate::ai::accounts::create(state.path(), "claude", "old-team").unwrap();
    app.ai.state_dir = Some(state.path().to_path_buf());
    let mut picker = Picker::build(&app, PathBuf::from(ROOT), None, Some(0));
    picker.selected = picker
        .rows
        .iter()
        .position(|r| matches!(r, crate::ai::picker::Row::Add { tool } if tool == "claude"))
        .unwrap();
    app.ai.picker = Some(picker);
    app.ai.active = 2;
    press(&mut app, KeyCode::Enter);
    for c in "personal".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    snap("ai_account_add", &mut app, &[(120, 40)]);
    let text = format!("{:?}", draw(&mut app, 120, 40).backend());
    for want in [
        "   name personal▌",
        "   a-z 0-9 - _, for claude",
        "enter create + sign in  esc cancel",
        "new account · /home/user/DEV/vr-ide",
    ] {
        assert!(text.contains(want), "{want}:\n{text}");
    }
    // A refused name: the reason replaces the rule, the text stays.
    press(&mut app, KeyCode::Char('!'));
    press(&mut app, KeyCode::Enter);
    let text = format!("{:?}", draw(&mut app, 120, 40).backend());
    assert!(text.contains("   name personal!▌"), "{text}");
    assert!(text.contains("   use a-z 0-9 - _ only"), "{text}");
    press(&mut app, KeyCode::Esc);
    // Remove: the question, with a path that does not depend on the temp folder.
    app.ai.state_dir = Some(PathBuf::from("/home/user/.local/state/vr-ide"));
    let p = app.ai.picker.as_mut().unwrap();
    p.selected = p
        .rows
        .iter()
        .position(|r| matches!(r, crate::ai::picker::Row::Choice { account: Some(a), .. } if a == "old-team"))
        .unwrap();
    press(&mut app, KeyCode::Delete);
    assert!(app.dialog.is_some());
    snap("ai_account_remove", &mut app, &[(80, 24)]);
    let text = format!("{:?}", draw(&mut app, 80, 24).backend());
    for want in [
        "Remove account old-team?",
        "/home/user/.local/state/vr-ide/accounts/old-team/",
        "[Remove]",
    ] {
        assert!(text.contains(want), "{want}:\n{text}");
    }
    press(&mut app, KeyCode::Esc);
    // Busy: session 2 runs on work.
    let p = app.ai.picker.as_mut().unwrap();
    p.selected = p
        .rows
        .iter()
        .position(
            |r| matches!(r, crate::ai::picker::Row::Choice { account: Some(a), .. } if a == "work"),
        )
        .unwrap();
    press(&mut app, KeyCode::Delete);
    assert!(app.dialog.is_none());
    snap("ai_account_busy", &mut app, &[(80, 24)]);
    footer_has_whole_pairs(&draw(&mut app, 80, 24));
    let text = format!("{:?}", draw(&mut app, 80, 24).backend());
    assert!(
        text.contains("Not removed: close the session on work first, tab 2"),
        "{text}"
    );
    // Narrow: the pairs that do not fit go whole (no notice over the footer row).
    app.notices.clear();
    footer_has_whole_pairs(&draw(&mut app, 40, 12));
}

#[test]
fn ai_empty_state() {
    let (mut app, _) = test_app(Path::new(ROOT));
    app.settings.ai_tools = tools();
    let picker = Picker::build(&app, PathBuf::from(ROOT), None, None);
    app.ai.picker = Some(picker);
    app.ai.visible = true;
    app.focus = Focus::Ai;
    snap("ai_empty", &mut app, &[(80, 24)]);
    let t = draw(&mut app, 80, 24);
    let text = format!("{:?}", t.backend());
    for want in [
        " AI ",
        "Start in vr-ide",
        "enter start  esc hide",
        "no session",
    ] {
        assert!(text.contains(want), "{want}:\n{text}");
    }
    // No tool installed at all.
    for t in &mut app.settings.ai_tools {
        t.command = "/nonexistent/x".into();
    }
    app.ai.picker = Some(Picker::build(&app, PathBuf::from(ROOT), None, None));
    let t = draw(&mut app, 120, 40);
    let text = format!("{:?}", t.backend());
    assert!(text.contains("No AI tool found on PATH"), "{text}");
}

#[test]
fn ai_exited_session() {
    let mut app = panel_app(2);
    app.ai.sessions[0] = session("claude", None, ROOT, TermStatus::Exited(0));
    snap("ai_exited", &mut app, &[(80, 24)]);
    let t = draw(&mut app, 120, 40);
    let text = format!("{:?}", t.backend());
    assert!(
        text.contains("[exited 0] enter: start again") && text.contains("--continue)"),
        "{text}"
    );
    assert!(text.contains("claude [exited 0]"), "{text}");
    assert!(text.contains("1/2 · enter restart"), "{text}");
}

/// The new tokens exist in every theme and differ from the other badges.
#[test]
fn ai_tokens_in_every_theme() {
    for name in crate::commands::slash::THEMES {
        let t = Theme::from_name(name);
        assert_ne!(t.mode_ai, t.mode_term, "{name}");
        assert_ne!(t.mode_ai, t.mode_read, "{name}");
        assert_ne!(t.mode_ai, t.mode_edit, "{name}");
        assert!(t.attention.fg.is_some() && t.note.fg.is_some(), "{name}");
        assert_ne!(t.diff_added_bg, t.diff_removed_bg, "{name}");
    }
}

/// The picker's footer keeps whole key pairs: one that does not fit is left out, never cut.
fn footer_has_whole_pairs(t: &Terminal<TestBackend>) {
    let height = t.backend().buffer().area.height;
    let line = (0..height)
        .map(|y| row(t, y))
        .find(|l| l.contains("enter start"))
        .unwrap_or_else(|| panic!("footer row: {:?}", t.backend()));
    let footer = &line[line.find("enter start").unwrap()..];
    let footer = footer.trim_end();
    assert!(
        [
            "enter start",
            "enter start  del remove",
            "enter start  del remove  esc back"
        ]
        .contains(&footer),
        "cut footer: {footer:?}"
    );
}

/// S4 with the panel hidden: the notice row and the status bar's badge (mockups
/// ai-hidden-notify-120x40 / 80x24).
#[test]
fn ai_hidden_notify() {
    let mut app = panel_app(3);
    app.ai.visible = false;
    app.focus = Focus::Editor;
    for (w, h) in [(120u16, 40u16), (80, 24)] {
        app.notices.clear();
        app.layout.status.width = w;
        app.ai.sessions[1].notify = Default::default();
        app.ai.sessions[1].attention = None;
        let msg = Some("Allow Bash(cargo test -p vr-ide)?");
        crate::ai::attention::mark(&mut app, 1, msg, std::time::Instant::now());
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("ai_hidden_notify_{w}x{h}"), t.backend());
        let status = row(&t, h - 1);
        assert!(
            status.trim_end().ends_with("◆ claude@work  f12"),
            "{status}"
        );
        let notice = row(&t, h - 2);
        assert!(notice.starts_with("◆ claude@work"), "{notice}");
        assert!(
            notice.contains("Allow Bash(cargo test -p vr-ide)?"),
            "{notice}"
        );
        let theme = Theme::from_name(&app.settings.theme);
        let at = status.find('◆').unwrap();
        let x = status[..at].chars().count() as u16;
        assert_eq!(
            t.backend().buffer()[(x, h - 1)].bg,
            theme.attention.fg.unwrap()
        );
    }
    // Viewing clears the badge and the notice.
    app.ai.visible = true;
    app.ai.active = 1;
    let t = draw(&mut app, 120, 40);
    assert_eq!(app.ai.sessions[1].attention, None);
    assert!(app.notices.is_empty());
    assert!(!row(&t, 39).contains("◆"), "{}", row(&t, 39));
}

/// The status text reflows into what the badge leaves: no token is cut by the badge at 80
/// columns with a long path.
#[test]
fn badge_reflows_the_status_text() {
    let dir = tempfile::tempdir().unwrap();
    let deep = dir
        .path()
        .join("a_rather_long_directory/another_long_directory/third_directory");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("a_long_file_name_for_the_status_bar.rs"), "x\n").unwrap();
    let (mut app, _) = test_app(dir.path());
    app.settings.ai_tools = tools();
    app.run_command(
        "file.open",
        crate::commands::CmdArgs::Path(
            "a_rather_long_directory/another_long_directory/third_directory/a_long_file_name_for_the_status_bar.rs".into(),
        ),
    );
    app.ai.sessions = vec![session("claude", Some("work"), ROOT, TermStatus::Running)];
    app.ai.visible = false;
    app.layout.status.width = 80;
    crate::ai::attention::mark(&mut app, 0, None, std::time::Instant::now());
    let t = draw(&mut app, 80, 24);
    let status = row(&t, 23);
    assert!(
        status.trim_end().ends_with("◆ claude@work  f12"),
        "{status}"
    );
    let before: String = status.chars().take_while(|c| *c != '◆').collect();
    let before = before.trim_end();
    // Whole position text, and the file name is kept (the directory goes first).
    assert!(
        before.contains("Ln 1, Col 1") || before.contains("Ln 1:1"),
        "{status}"
    );
    assert!(before.contains("status_bar.rs"), "{status}");
    assert!(
        !before.ends_with("Co") && !before.ends_with("Ln"),
        "{status}"
    );
}

/// AC-5 (T2): the folder step after the tool — the tool and account head it, each workspace
/// folder by name with its path (left-shortened) on the right, then `+ Add folder…`; the
/// status bar names the selected folder. With no folder only `+ Add folder…`.
#[test]
fn ai_picker_folder_step() {
    use crate::ai::picker::FolderStep;
    let mut app = panel_app(3);
    let mut picker = Picker::build(&app, PathBuf::from(ROOT), Some(("claude", None)), Some(0));
    picker.folders = Some(FolderStep {
        tool: "claude".into(),
        account: Some("work".into()),
        roots: vec![
            ("vr-ide".into(), PathBuf::from(ROOT)),
            ("shop".into(), PathBuf::from("/home/user/DEV/shop")),
            (
                "billing-service".into(),
                PathBuf::from("/srv/projects/acme/backend/services/billing-service"),
            ),
        ],
        selected: 1,
        new_only: false,
    });
    app.ai.picker = Some(picker);
    app.ai.active = 3;
    snap(
        "ai_picker_folder_step",
        &mut app,
        &[(120, 40), (80, 24), (40, 12)],
    );
    let t = draw(&mut app, 120, 40);
    let text = format!("{:?}", t.backend());
    for want in [
        "Choose a folder",
        "claude@work",
        "   vr-ide",
        "   shop",
        "/home/user/DEV/shop",
        "   + Add folder…",
        "enter start  esc back",
        "new session · /home/user/DEV/shop",
    ] {
        assert!(text.contains(want), "{want}:\n{text}");
    }
    assert!(
        !text.contains("del remove"),
        "no account removal in this step"
    );
    // A long path is shortened from the left inside the panel at 80 columns: its tail stays.
    let t = draw(&mut app, 80, 24);
    let line = (0..24)
        .map(|y| row(&t, y))
        .find(|l| l.contains("billing-service "))
        .expect("billing row");
    let tail = line.trim_end();
    assert!(tail.ends_with("-service") && tail.contains('…'), "{line:?}");
    // No workspace folder: only `+ Add folder…`, selected.
    if let Some(f) = app.ai.picker.as_mut().and_then(|p| p.folders.as_mut()) {
        f.roots.clear();
        f.selected = 0;
    }
    snap("ai_picker_folder_step_none", &mut app, &[(80, 24)]);
}

/// The picker title is width-aware: the folder is left-shortened with an ellipsis so its
/// name (the tail) stays; it is never cut at the right edge.
#[test]
fn ai_picker_title_keeps_the_folder_name() {
    let mut app = panel_app(3);
    let picker = Picker::build(&app, PathBuf::from(ROOT), Some(("claude", None)), Some(0));
    app.ai.picker = Some(picker);
    app.ai.active = 3;
    let title = |w: u16, h: u16, app: &mut App| {
        let t = draw(app, w, h);
        let text = (0..h)
            .map(|y| row(&t, y))
            .find(|l| l.contains("New session in"))
            .expect("title row");
        text[text.find("New session in").unwrap()..]
            .trim_end()
            .to_string()
    };
    assert_eq!(
        title(120, 40, &mut app),
        "New session in /home/user/DEV/vr-ide"
    );
    assert_eq!(
        title(40, 12, &mut app),
        "New session in /home/user/DEV/vr-ide"
    );
    let narrow = title(80, 24, &mut app);
    assert!(narrow.ends_with("DEV/vr-ide"), "{narrow:?}");
    assert!(narrow.starts_with("New session in …"), "{narrow:?}");
}

// ---- usage in the tab label (AC-4) ------------------------------------------------------------

fn usage(five: f64, weekly: Option<f64>) -> Option<crate::ai::usage::Usage> {
    let w = |p: f64| crate::ai::usage::Window {
        used_percentage: p,
        resets_at: None,
    };
    Some(crate::ai::usage::Usage {
        five_hour: Some(w(five)),
        seven_day: weekly.map(w),
        ..Default::default()
    })
}

/// `1 claude 63%`, `2 claude@work 95%`: the second one active.
fn usage_app() -> App {
    let mut app = panel_app(2);
    app.ai.sessions[1].attention = None;
    app.ai.sessions[0].usage = usage(63.0, Some(20.0));
    app.ai.sessions[1].usage = usage(95.0, None);
    app.ai.active = 1;
    app
}

/// Every drawn tab ends inside the bar, and the usage suffixes hide no tab and no `+` the plain
/// labels keep.
fn bar_fits(app: &mut App, width: u16) {
    let bar = crate::ui::ai_view::tab_bar(app, width);
    let saved: Vec<_> = app.ai.sessions.iter_mut().map(|s| s.usage.take()).collect();
    let plain = crate::ui::ai_view::tab_bar(app, width);
    for (s, u) in app.ai.sessions.iter_mut().zip(saved) {
        s.usage = u;
    }
    let labels =
        |b: &crate::ui::ai_view::TabBar| b.tabs.iter().map(|t| t.label.clone()).collect::<Vec<_>>();
    let end = bar.tabs.iter().map(|t| t.x + t.width).max().unwrap();
    assert!(end <= width, "{width}: tabs end at {end}");
    assert!(
        bar.tabs.iter().any(|t| t.index == app.ai.active),
        "{width}: active kept"
    );
    // The percents hide nothing; only a `!` mark (one column per tab at 90 % or more, D39)
    // may cost a tab or the `+`.
    let marks = labels(&bar).iter().filter(|l| l.contains('!')).count();
    assert!(
        bar.tabs.len() + marks >= plain.tabs.len(),
        "{width}: {:?} vs {:?}",
        labels(&bar),
        labels(&plain)
    );
    if marks == 0 {
        assert_eq!(
            bar.plus.is_some(),
            plain.plus.is_some(),
            "{width}: {:?}",
            labels(&bar)
        );
    }
    assert!(
        bar.plus.is_none_or(|p| p >= end),
        "{width}: + over the tabs"
    );
}

/// D97: the active tab keeps its close `x` while any usage shows; the usage gives way in one
/// order (labelled → compact pair → the window nearer its limit → hidden) at every width, so a wider bar never
/// shows less of it than a narrower one.
#[test]
fn the_usage_gives_way_before_the_close_x_in_one_order() {
    let mut app = panel_app(3);
    for s in &mut app.ai.sessions {
        s.attention = None;
    }
    app.ai.sessions[0].usage = usage(63.0, Some(20.0));
    app.ai.sessions[1].usage = usage(63.0, Some(41.0));
    app.ai.sessions[2].usage = usage(12.0, Some(30.0));
    app.ai.active = 1;
    let rank = |label: &str| {
        if label.contains("5h 63% wk 41%") {
            3
        } else if label.contains("63/41%") {
            2
        } else if label.contains(" 63% ") {
            1
        } else {
            0
        }
    };
    let mut last = 0;
    let mut seen = Vec::new();
    for w in 12..=140u16 {
        let bar = crate::ui::ai_view::tab_bar(&app, w);
        let tab = bar.tabs.iter().find(|t| t.index == 1).unwrap();
        let r = rank(&tab.label);
        assert!(
            r >= last,
            "{w}: {:?} shows less than a narrower bar",
            tab.label
        );
        if r > 0 {
            assert!(tab.close.is_some(), "{w}: {:?} lost its x first", tab.label);
        }
        if !seen.contains(&r) {
            seen.push(r);
        }
        last = r;
    }
    assert_eq!(seen, [0, 1, 2, 3], "every form is used at some width");
}

#[test]
fn label_shows_usage_suffix() {
    let mut app = usage_app();
    app.ai.sessions[1].usage = usage(63.0, Some(41.0));
    let bar = crate::ui::ai_view::tab_bar(&app, 120);
    let tab = |i: usize| {
        bar.tabs
            .iter()
            .find(|t| t.index == i)
            .unwrap()
            .label
            .clone()
    };
    assert_eq!(tab(1), " 2 claude@work 5h 63% wk 41% x ");
    assert_eq!(tab(0), " 1 claude 5h 63% wk 20% ");
    // The label itself (notices, the status bar, diff tab names) keeps its plain form.
    assert_eq!(app.ai.label(1), "claude@work");
    app.ai.sessions[0].usage = None;
    let bar = crate::ui::ai_view::tab_bar(&app, 120);
    assert_eq!(bar.tabs[0].label, " 1 claude ", "no report: no suffix");
    for w in [120, 80, 40, 30, 25, 20, 16] {
        bar_fits(&mut app, w);
    }
}

/// Both windows on the tab; the weekly one at 91 % in the warning colour of every theme (only
/// that window; the rest of the tab keeps its own style).
#[test]
fn label_weekly_when_higher() {
    let mut app = usage_app();
    app.ai.sessions[1].usage = usage(40.0, Some(91.0));
    for name in crate::commands::slash::THEMES {
        app.settings.theme = (*name).to_string();
        let theme = Theme::from_name(name);
        let warning = theme.warning.fg.expect("warning colour");
        // Wide enough for the full form on both tabs.
        let t = draw(&mut app, 240, 40);
        let bar = row(&t, 0);
        let at = bar
            .find("wk 91%")
            .unwrap_or_else(|| panic!("{name}: {bar}"));
        let x0 = bar[..at].chars().count() as u16;
        let buf = t.backend().buffer();
        for x in x0..x0 + 6 {
            assert_eq!(buf[(x, 0)].fg, warning, "{name}: percent cell {x}");
            assert_eq!(
                buf[(x, 0)].bg,
                theme.tab_active.bg.unwrap_or(buf[(x, 0)].bg)
            );
        }
        assert_ne!(
            Some(warning),
            theme.tab_active.bg,
            "{name}: readable on the tab"
        );
        let label = bar.find("claude@work").unwrap();
        let lx = bar[..label].chars().count() as u16;
        assert_ne!(
            buf[(lx, 0)].fg,
            warning,
            "{name}: the name keeps its colour"
        );
        // The 5-hour window at 40 % on the same tab: no warning.
        let other = bar.find("5h 40%").unwrap();
        let ox = bar[..other].chars().count() as u16;
        for x in ox..ox + 6 {
            assert_ne!(buf[(x, 0)].fg, warning, "{name}: 40% is not a warning");
        }
    }
}

/// The profile sizes with a 63 % and a 95 % session; at 40 columns the inactive tab shows its
/// number only, in the warning colour when its account is at 90 % or more.
#[test]
fn ai_usage_label_sizes() {
    let mut app = usage_app();
    snap("ai_usage", &mut app, &[(120, 40), (80, 24), (40, 12)]);
    for w in [120, 80, 40] {
        bar_fits(&mut app, w);
    }
    // The 95 % tab inactive at a narrow width: its number gets a `!` in the warning colour
    // (D39: not colour alone).
    app.ai.active = 0;
    let theme = Theme::from_name(&app.settings.theme);
    app.ai
        .sessions
        .push(session("codex", None, ROOT, TermStatus::Running));
    app.ai
        .sessions
        .push(session("claude", None, ROOT, TermStatus::Running));
    let term = draw(&mut app, 80, 24);
    let area = app.layout.ai;
    let bar = crate::ui::ai_view::tab_bar(&app, area.width);
    let t = bar.tabs.iter().find(|t| t.index == 1).expect("kept");
    assert_eq!(t.label, " 2! ", "{}", row(&term, area.y));
    let buf = term.backend().buffer();
    let x = area.x + t.x + 2;
    assert_eq!(buf[(x, area.y)].symbol(), "!");
    assert_eq!(buf[(x, area.y)].fg, theme.warning.fg.unwrap());
    let calm = bar.tabs.iter().find(|t| t.index == 2).expect("kept");
    assert_eq!(calm.label, " 3 ", "no report: no mark");
    // 63 %: a number-only tab without the mark.
    app.ai.active = 1;
    let bar = crate::ui::ai_view::tab_bar(&app, area.width);
    assert_eq!(bar.tabs.iter().find(|t| t.index == 0).unwrap().label, " 1 ");
}

/// AC-7: a session with auto-switch off carries the mark after its label, before the usage; a
/// tool that never switches carries none; the plain label stays plain.
#[test]
fn label_marks_auto_switch_off() {
    let mut app = panel_app(3);
    app.ai.sessions[1].attention = None;
    app.ai.active = 1;
    app.ai.sessions[1].usage = usage(63.0, None);
    app.ai.sessions[1].auto_switch = false;
    app.ai.sessions[2].auto_switch = false;
    let bar = crate::ui::ai_view::tab_bar(&app, 120);
    let tab = |i: usize| {
        bar.tabs
            .iter()
            .find(|t| t.index == i)
            .unwrap()
            .label
            .clone()
    };
    assert_eq!(tab(1), " 2 claude@work ⊘ 5h 63% x ");
    assert!(!tab(0).contains('⊘'), "on: no mark");
    // codex switches too (AC-8, T7).
    assert!(tab(2).contains('⊘'), "{}", tab(2));
    assert_eq!(app.ai.label(1), "claude@work");
    app.ai.sessions[2].tool = "gemini".into();
    let bar = crate::ui::ai_view::tab_bar(&app, 120);
    let gemini = &bar.tabs.iter().find(|t| t.index == 2).unwrap().label;
    assert!(!gemini.contains('⊘'), "gemini does not switch: no mark");
    for w in [120, 80, 40, 30, 25, 20, 16] {
        bar_fits(&mut app, w);
    }
}

/// AC-10: the AI panel paints the theme's panel surface, like the terminal panel; the accent
/// shows on its left border and active tab, and switching theme repaints it.
#[test]
fn ai_panel_follows_the_theme_and_wears_the_accent() {
    let mut app = panel_app(1);
    // The border shows the accent while the keys are elsewhere (focus has its own colour).
    app.focus = Focus::Editor;
    for name in crate::commands::slash::THEMES {
        app.settings.theme = name.to_string();
        let t = draw(&mut app, 120, 40);
        let theme = Theme::from_name(name);
        let buf = t.backend().buffer();
        let l = app.layout;
        let (x, y) = (l.ai.x + l.ai.width - 1, l.ai.y + l.ai.height - 1);
        assert_eq!(buf[(x, y)].bg, theme.terminal_bg, "{name}: panel surface");
        if let Some(editor_bg) = theme.text.bg {
            assert_eq!(
                buf[(x, y)].bg,
                editor_bg,
                "{name}: same surface as the editor"
            );
        }
        assert_eq!(buf[(x, y)].fg, theme.terminal_fg, "{name}: panel text");
        assert_eq!(l.ai_sep.width, 1, "{name}");
        let sep = &buf[(l.ai_sep.x, l.ai_sep.y)];
        assert_eq!(sep.fg, theme.ai_accent(), "{name}: border");
        let tab = &buf[(l.ai.x + 1, l.ai.y)];
        assert_eq!(tab.fg, theme.ai_accent(), "{name}: active tab");
    }
}

// ---- tab menu (AC-12, AC-13) ------------------------------------------------------------------

/// Right-clicks tab `i` of the bar as last drawn.
fn right_click_tab(app: &mut App, i: usize) {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let bar = crate::ui::ai_view::tab_bar(app, app.layout.ai.width);
    let t = bar.tabs.iter().find(|t| t.index == i).expect("tab drawn");
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: app.layout.ai.x + t.x + 1,
        row: app.layout.ai.y,
        modifiers: KeyModifiers::NONE,
    });
}

/// The rows of the drawn menu box (its inner text, trimmed).
fn menu_rows(app: &App, t: &Terminal<TestBackend>) -> Vec<String> {
    let a = app.ai.menu.as_ref().expect("menu open").area;
    let buf = t.backend().buffer();
    (a.y + 1..a.y + a.height - 1)
        .map(|y| {
            (a.x + 1..a.x + a.width - 1)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim()
                .to_string()
        })
        .collect()
}

/// Rows with their runs of spaces squeezed to one.
fn squeezed(rows: &[String]) -> Vec<String> {
    rows.iter()
        .map(|r| r.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

/// `1 claude`, `2 claude@work` (63 % / 41 %), `3 codex`; claude has the accounts `work` and
/// `personal`, the default account's last report said 20 %, `personal` is limited.
fn menu_app(state: &Path) -> App {
    let mut app = panel_app(3);
    app.ai.sessions[1].attention = None;
    for (tool, name) in [
        ("claude", "work"),
        ("claude", "personal"),
        ("codex", "team"),
    ] {
        if crate::ai::accounts::path_of(state, name)
            .unwrap()
            .symlink_metadata()
            .is_err()
        {
            crate::ai::accounts::create(state, tool, name).unwrap();
        }
    }
    app.ai.state_dir = Some(state.to_path_buf());
    app.ai.sessions[1].usage = usage(63.0, Some(41.0));
    app.ai
        .account_usage
        .insert("claude/default".into(), usage(20.0, Some(5.0)).unwrap());
    let mut known = std::collections::BTreeMap::new();
    known.insert(
        "claude/personal".to_string(),
        crate::ai::limits::AccountState {
            works: true,
            limited_until: Some(crate::ai::usage::now_secs() + 3600),
            sticky: false,
            guessed: true,
            ..Default::default()
        },
    );
    crate::ai::limits::save_state(state, &known).unwrap();
    app
}

/// AC-12, AC-13: right-click on `2 claude@work` opens the menu under the pointer: the tab's
/// usage at the top, the claude accounts with the current one marked and each one's last known
/// usage, then Rename / Close. The tab becomes the active one; no session is touched.
#[test]
fn ai_tab_menu_lists_usage_and_accounts() {
    let state = tempfile::tempdir().unwrap();
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let mut app = menu_app(state.path());
        app.ai.active = 0;
        draw(&mut app, w, h);
        right_click_tab(&mut app, 1);
        assert!(app.ai.menu.is_some(), "{w}x{h}: menu open");
        assert_eq!(app.ai.active, 1, "the clicked tab is the active one");
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("ai_tab_menu_{w}x{h}"), t.backend());
        let m = app.ai.menu.as_ref().unwrap().area;
        assert!(m.x + m.width <= w && m.y + m.height <= h, "{w}x{h}: {m:?}");
        assert_eq!(m.y, app.layout.ai.y + 1, "{w}x{h}: under the tab bar");
        if w < 80 {
            continue;
        }
        let rows = squeezed(&menu_rows(&app, &t));
        for want in [
            "5-hour 63%",
            "weekly 41%",
            "● work 5h 63% · wk 41%",
            "personal limited",
            "Remove account…",
            "Rename…",
            "Close",
        ] {
            assert!(rows.iter().any(|r| r == want), "{want}: {rows:?}");
        }
        // The named accounts in the picker's order, never `default` (D63, A1).
        let at = |name: &str| rows.iter().position(|r| r.contains(name)).unwrap();
        assert!(at("personal") < at("work") && at("work") < at("Remove account"));
        assert!(at("weekly") < at("personal"), "usage on top");
        assert!(!rows.iter().any(|r| r.contains("default")), "{rows:?}");
        assert_eq!(app.ai.sessions.len(), 3);
    }
}

/// A4a review: the account rows name the windows as the tab does, in the language in use.
#[test]
fn ai_tab_menu_account_usage_reads_the_language_in_use() {
    let state = tempfile::tempdir().unwrap();
    let mut app = menu_app(state.path());
    app.settings.language = crate::i18n::Lang::Vi;
    app.ai.active = 0;
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 1);
    let t = draw(&mut app, 120, 40);
    let rows = squeezed(&menu_rows(&app, &t));
    assert!(
        rows.iter().any(|r| r == "● work 5h 63% · tuần 41%"),
        "{rows:?}"
    );
}

/// AC-13: the reset times are those `/ai usage` shows.
#[test]
fn ai_tab_menu_usage_has_reset_times() {
    let state = tempfile::tempdir().unwrap();
    let mut app = menu_app(state.path());
    let now = crate::ai::usage::now_secs();
    let (five, week) = (now + 2 * 3600, now + 3 * 86_400);
    let u = app.ai.sessions[1].usage.as_mut().unwrap();
    u.five_hour.as_mut().unwrap().resets_at = Some(five);
    u.seven_day.as_mut().unwrap().resets_at = Some(week);
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 1);
    let t = draw(&mut app, 120, 40);
    let rows = menu_rows(&app, &t);
    let zone = crate::ai::limits::Zone::local();
    let clock = |at| crate::ai::usage::reset_clock(at, now, zone);
    assert_eq!(rows[0], format!("5-hour 63% (resets {})", clock(five)));
    assert_eq!(rows[1], format!("weekly 41% (resets {})", clock(week)));
    let full = crate::ai::usage::usage_text(
        "claude@work",
        app.ai.sessions[1].usage.as_ref().unwrap(),
        now,
        zone,
    );
    assert_eq!(full, format!("claude@work: {} · {}", rows[0], rows[1]));
}

/// AC-13: codex reports no usage: one row says so, its account rows carry no usage; AC-12: a
/// tool without accounts (gemini) has no account rows; a claude tab with no report yet says so.
#[test]
fn ai_tab_menu_tools_without_usage_or_accounts() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let state = tempfile::tempdir().unwrap();
    let mut app = menu_app(state.path());
    app.ai
        .sessions
        .push(session("gemini", None, ROOT, TermStatus::Running));
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 2);
    let t = draw(&mut app, 120, 40);
    let rows = squeezed(&menu_rows(&app, &t));
    assert_eq!(rows[0], "codex does not report usage");
    assert!(!rows.iter().any(|r| r.contains("default")), "{rows:?}");
    assert!(rows.iter().any(|r| r == "team"), "{rows:?}");
    assert_eq!(rows.iter().filter(|r| r.contains('%')).count(), 0);
    assert!(
        rows.iter().all(|r| !r.contains("work")),
        "only codex accounts"
    );

    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.ai.menu.is_none(), "esc closes the menu");
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 3);
    let t = draw(&mut app, 120, 40);
    let rows = squeezed(&menu_rows(&app, &t));
    let rows: Vec<&str> = rows
        .iter()
        .map(String::as_str)
        .filter(|r| !r.is_empty() && !r.starts_with('─'))
        .collect();
    assert_eq!(rows, ["gemini does not report usage", "Rename…", "Close"]);

    app.ai.menu = None;
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 0);
    let t = draw(&mut app, 120, 40);
    let rows = squeezed(&menu_rows(&app, &t));
    assert_eq!(rows[0], "no usage reported yet");
    assert!(!rows.iter().any(|r| r.contains("default")), "{rows:?}");
    assert!(rows.iter().any(|r| r == "personal limited"), "{rows:?}");
}

/// Keys inside the menu only: arrows skip the usage lines and the current account, Enter on
/// Close asks as the tab's 'x' does, a key the menu does not use closes it and goes on.
#[test]
fn ai_tab_menu_keys_and_mouse() {
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    let press = |app: &mut App, code: KeyCode| {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    };
    let state = tempfile::tempdir().unwrap();
    let mut app = menu_app(state.path());
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 1);
    let selected = |app: &App| {
        let m = app.ai.menu.as_ref().unwrap();
        format!("{:?}", m.rows[m.selected])
    };
    assert!(selected(&app).contains("personal"), "{}", selected(&app));
    press(&mut app, KeyCode::Down);
    assert_eq!(selected(&app), "Remove", "the current account is skipped");
    press(&mut app, KeyCode::Down);
    assert_eq!(selected(&app), "Rename");
    press(&mut app, KeyCode::End);
    assert_eq!(selected(&app), "Close");
    press(&mut app, KeyCode::Down);
    assert_eq!(selected(&app), "Close");
    press(&mut app, KeyCode::Enter);
    assert!(app.ai.menu.is_none());
    assert!(
        app.dialog.is_some(),
        "a running session asks before closing"
    );
    assert_eq!(app.ai.sessions.len(), 3);
    app.dialog = None;

    // Rename: the palette with `/ai rename ` for the clicked tab.
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 2);
    let m = app.ai.menu.as_ref().unwrap();
    let rename = m
        .rows
        .iter()
        .position(|r| format!("{r:?}") == "Rename")
        .unwrap();
    let a = m.area;
    let at = (a.x + 2, a.y + 1 + rename as u16);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: at.0,
        row: at.1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(selected(&app), "Rename", "the pointer highlights");
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: at.0,
        row: at.1,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.ai.menu.is_none());
    assert_eq!(app.ai.active, 2);
    assert_eq!(app.focus, Focus::Palette);

    // A press outside closes it and does nothing else.
    app.focus = Focus::Ai;
    app.palette = None;
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 1);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 0,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.ai.menu.is_none());
    assert_eq!(app.ai.active, 1);
    // Another key closes it and reaches the session as usual.
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 1);
    press(&mut app, KeyCode::Char('x'));
    assert!(app.ai.menu.is_none());
}

/// D58: on a short screen the box scrolls so the selected row is always drawn; no row can be
/// selected while hidden, by keys or by the pointer. 40x12 with five claude accounts.
#[test]
fn ai_tab_menu_scrolls_to_the_selected_row_on_a_short_screen() {
    use crate::ai::tab_menu::Row;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
    let state = tempfile::tempdir().unwrap();
    let mut app = menu_app(state.path());
    for name in ["alpha", "beta"] {
        crate::ai::accounts::create(state.path(), "claude", name).unwrap();
    }
    let (w, h) = (40, 12);
    draw(&mut app, w, h);
    right_click_tab(&mut app, 1);
    let shown = |r: &Row| match r {
        Row::Account { name, .. } => name.clone(),
        Row::Remove => crate::ai::tab_menu::REMOVE.to_string(),
        Row::Rename => crate::ai::tab_menu::RENAME.to_string(),
        Row::Close => crate::ai::tab_menu::CLOSE.to_string(),
        other => panic!("not selectable: {other:?}"),
    };
    let theme = Theme::from_name(&app.settings.theme);
    let mut seen: Vec<String> = Vec::new();
    for step in 0..12 {
        let t = draw(&mut app, w, h);
        let m = app.ai.menu.as_ref().unwrap();
        assert!(
            m.area.y + m.area.height <= h,
            "inside the screen: {:?}",
            m.area
        );
        let rows = menu_rows(&app, &t);
        let want = shown(&m.rows[m.selected]);
        let at = rows
            .iter()
            .position(|r| r.contains(&want))
            .unwrap_or_else(|| panic!("step {step}: {want} not drawn: {rows:?}"));
        let y = m.area.y + 1 + at as u16;
        assert_eq!(
            t.backend().buffer()[(m.area.x + 2, y)].bg,
            theme.list_selected.bg.unwrap(),
            "step {step}: the drawn {want} is the highlighted one"
        );
        if !seen.contains(&want) {
            seen.push(want);
        }
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    for want in [
        "alpha",
        "beta",
        "personal",
        "Remove account…",
        "Rename…",
        "Close",
    ] {
        assert!(seen.iter().any(|s| s == want), "{want} reached: {seen:?}");
    }

    // The pointer picks the row drawn under it, never a hidden one.
    let t = draw(&mut app, w, h);
    let rows = menu_rows(&app, &t);
    let area = app.ai.menu.as_ref().unwrap().area;
    for (k, text) in rows.iter().enumerate() {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: area.x + 2,
            row: area.y + 1 + k as u16,
            modifiers: KeyModifiers::NONE,
        });
        // Usage lines, rules and the current account cannot be chosen: the selection stays.
        let fixed = ["5-hour", "weekly", "─", "● "];
        if text.is_empty() || fixed.iter().any(|f| text.starts_with(f)) {
            continue;
        }
        let m = app.ai.menu.as_ref().unwrap();
        let row = &m.rows[m.selected];
        assert!(
            text.contains(&shown(row)),
            "hover on {text:?} chose {row:?}"
        );
    }
}

/// D63 (A1): the menu's "Remove account…" lists the tool's named accounts; choosing one asks
/// the remove question (SEC-17, Cancel selected), Remove deletes only that account. D-WS2-11
/// (AC-U4, AC-U5): an account a session uses is not listed, a direct remove of it is refused
/// with the tabs to close first and deletes nothing, and with every account in use one notice
/// says so instead of the list.
#[test]
fn ai_tab_menu_removes_an_account() {
    use crate::ai::tab_menu::Row;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let press = |app: &mut App, code: KeyCode| {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    };
    let state = tempfile::tempdir().unwrap();
    let mut app = menu_app(state.path());
    let choose = |app: &mut App, row: &dyn Fn(&Row) -> bool| {
        let m = app.ai.menu.as_mut().expect("menu open");
        m.selected = m.rows.iter().position(row).expect("row");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    };
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        draw(&mut app, w, h);
        right_click_tab(&mut app, 1);
        choose(&mut app, &|r| *r == Row::Remove);
        let m = app.ai.menu.as_ref().expect("the menu lists the accounts");
        assert_eq!(m.title, "Remove account");
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("ai_tab_menu_remove_{w}x{h}"), t.backend());
        let rows = squeezed(&menu_rows(&app, &t));
        // `work` is tab 2's account: not offered (AC-U4).
        assert_eq!(rows, ["personal"], "{w}x{h}");
        press(&mut app, KeyCode::Esc);
        assert!(app.ai.menu.is_none());
    }
    // In use by tab 2, asked for directly: refused, nothing asked, nothing deleted (AC-U5).
    draw(&mut app, 120, 40);
    crate::ai::ask_remove_account(&mut app, "claude", "work");
    assert!(app.dialog.is_none());
    assert!(state.path().join("accounts/work").is_dir());
    assert!(
        app.notices
            .iter()
            .any(|n| n.text == "Not removed: close the session on work first, tab 2"),
        "{:?}",
        app.notices
    );
    // Not in use: asked (Cancel first), then removed.
    right_click_tab(&mut app, 1);
    choose(&mut app, &|r| *r == Row::Remove);
    choose(
        &mut app,
        &|r| matches!(r, Row::RemoveAccount(n) if n == "personal"),
    );
    let text = format!("{:?}", app.dialog.as_ref().expect("asks").widget);
    assert!(text.contains("Remove account personal?"), "{text}");
    press(&mut app, KeyCode::Enter);
    assert!(
        state.path().join("accounts/personal").is_dir(),
        "Cancel keeps it"
    );
    right_click_tab(&mut app, 1);
    choose(&mut app, &|r| *r == Row::Remove);
    choose(
        &mut app,
        &|r| matches!(r, Row::RemoveAccount(n) if n == "personal"),
    );
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    assert!(!state.path().join("accounts/personal").exists());
    assert!(state.path().join("accounts/work").is_dir());
    assert!(
        app.notices
            .iter()
            .any(|n| n.text == "Account personal removed"),
        "{:?}",
        app.notices
    );
    // The row stays while the tool has an account.
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 1);
    assert!(app.ai.menu.as_ref().unwrap().rows.contains(&Row::Remove));
    // Its only account is in use: one notice, no list (AC-U4).
    choose(&mut app, &|r| *r == Row::Remove);
    assert!(app.ai.menu.is_none());
    assert!(
        app.notices.iter().any(|n| n.text
            == "every claude account is in use by an open session; close it to remove the account"),
        "{:?}",
        app.notices
    );
    assert!(state.path().join("accounts/work").is_dir());
}

/// A6 (user, 13:50): a window whose reset has passed never shows its stale percent, the 5-hour
/// and the weekly one alike: on the tab and in its menu (the tab's own report), for another
/// account this run saw, and for one an earlier run kept in the shared state (D92) whose reset
/// passed while vr-ide was closed. The loop's pass reads them again without a new report.
#[test]
fn a_reset_window_never_shows_its_stale_percent() {
    use crate::ai::usage::{Usage, Window};
    let state = tempfile::tempdir().unwrap();
    let mut app = menu_app(state.path());
    let now = crate::ai::usage::now_secs();
    let used_up = |five: i64, week: i64| Usage {
        five_hour: Some(Window {
            used_percentage: 100.0,
            resets_at: Some(five),
        }),
        seven_day: Some(Window {
            used_percentage: 100.0,
            resets_at: Some(week),
        }),
        ..Default::default()
    };
    // `work` (the tab's own account): its 5-hour window reset a minute ago, the weekly one is
    // still used up.
    app.ai.sessions[1].usage = Some(used_up(now - 60, now + 86_400));
    // `personal`: an earlier run kept its usage and its weekly limit; both reset since.
    let text = serde_json::json!({
        "claude/personal": {
            "works": true,
            "limited_until": now - 60,
            "sticky": true,
            "usage": {
                "five_hour": {"used_percentage": 100, "resets_at": now - 3 * 3600},
                "seven_day": {"used_percentage": 100, "resets_at": now - 60},
                "as_of": now - 4 * 3600,
            },
        },
    });
    std::fs::write(
        state.path().join(crate::ai::limits::STATE_FILE),
        text.to_string(),
    )
    .unwrap();
    crate::event_loop::background_pass(&mut app, std::time::Instant::now());
    let bar = crate::ui::ai_view::tab_bar(&app, 120);
    let label = &bar.tabs.iter().find(|t| t.index == 1).unwrap().label;
    assert!(label.contains(" claude@work 5h 0% wk 100% "), "{label}");
    draw(&mut app, 120, 40);
    right_click_tab(&mut app, 1);
    let t = draw(&mut app, 120, 40);
    let rows = squeezed(&menu_rows(&app, &t));
    assert_eq!(rows[0], "5-hour 0%", "{rows:?}");
    assert!(rows[1].starts_with("weekly 100% (resets "), "{rows:?}");
    for want in ["● work 5h 0% · wk 100%", "personal 5h 0% · wk 0%"] {
        assert!(rows.iter().any(|r| r == want), "{want}: {rows:?}");
    }
    crate::ai::tab_menu::close(&mut app);
    // This run's last report on `personal`, both windows reset since: read again by the pass.
    app.ai
        .account_usage
        .insert("claude/personal".into(), used_up(now - 1, now - 1));
    crate::event_loop::background_pass(&mut app, std::time::Instant::now());
    right_click_tab(&mut app, 1);
    let t = draw(&mut app, 120, 40);
    let rows = squeezed(&menu_rows(&app, &t));
    assert!(
        rows.iter().any(|r| r == "personal 5h 0% · wk 0%"),
        "{rows:?}"
    );
    assert!(
        !rows
            .iter()
            .any(|r| r.contains("100%") && r.contains("personal"))
    );
}

/// Item 3 (user): at 80 columns the AI panel is about 31 cells wide; the active tab still shows
/// both windows, in the compact form, where the full one does not fit; wide enough, the full
/// form comes back.
#[test]
fn a_narrow_tab_bar_keeps_both_windows_compact() {
    let mut app = usage_app();
    app.ai.sessions[1].usage = usage(63.0, Some(41.0));
    let active = |app: &App, w: u16| {
        let bar = crate::ui::ai_view::tab_bar(app, w);
        bar.tabs
            .iter()
            .find(|t| t.index == 1)
            .unwrap()
            .label
            .clone()
    };
    assert!(
        active(&app, 31).contains("claude@work 63/41%"),
        "{}",
        active(&app, 31)
    );
    assert!(active(&app, 120).contains("claude@work 5h 63% wk 41%"));
    for w in [80, 40, 31, 25, 20, 16] {
        bar_fits(&mut app, w);
    }
}

/// B1: a session with more output than its view shows a scroll bar in the grid's last column,
/// the thumb at the bottom while following; with no history there is none.
fn scrolled_app(history: usize, scroll: usize) -> App {
    let mut app = panel_app(1);
    let tab = &mut app.ai.sessions[0].tab;
    tab.grid.scrollback_len = history;
    tab.scroll = scroll;
    app
}

#[test]
fn ai_scroll_bar_snapshots() {
    snap(
        "ai_scroll_bar",
        &mut scrolled_app(200, 0),
        &[(120, 40), (80, 24)],
    );
    snap(
        "ai_scroll_bar_back",
        &mut scrolled_app(200, 100),
        &[(120, 40), (80, 24)],
    );
}

#[test]
fn ai_scroll_bar_hides_without_history_and_follows_the_scroll() {
    let mut app = scrolled_app(0, 0);
    let t = draw(&mut app, 120, 40);
    let last = app.layout.ai.x + app.layout.ai.width - 1;
    assert!(!(1..40).any(|y| t.backend().buffer()[(last, y)].symbol() == "█"));
    let mut app = scrolled_app(200, 0);
    let t = draw(&mut app, 120, 40);
    let buf = t.backend().buffer();
    assert_eq!(buf[(last, 39 - 1)].symbol(), "█", "thumb at the bottom");
    assert_eq!(buf[(last, 2)].symbol(), "│", "track above it");
}

#[test]
fn ai_scroll_bar_click_and_drag_scroll_the_session() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let mut app = scrolled_app(200, 0);
    draw(&mut app, 120, 40);
    let x = app.layout.ai.x + app.layout.ai.width - 1;
    let mouse = |app: &mut App, kind, row| {
        app.handle_mouse(MouseEvent {
            kind,
            column: x,
            row,
            modifiers: KeyModifiers::NONE,
        });
        draw(app, 120, 40);
    };
    // Top of the bar: the oldest lines.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 1);
    assert_eq!(app.ai.sessions[0].tab.scroll, 200);
    // Dragging down moves back toward the live bottom; the release ends the drag.
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 38);
    assert_eq!(app.ai.sessions[0].tab.scroll, 0);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 38);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 1);
    assert_eq!(app.ai.sessions[0].tab.scroll, 0, "no drag after release");
}

fn bar_mouse(app: &mut App, kind: crossterm::event::MouseEventKind, column: u16, row: u16) {
    app.handle_mouse(crossterm::event::MouseEvent {
        kind,
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    });
}

#[test]
fn ai_scroll_bar_stays_once_shown_when_the_scrollback_is_cleared() {
    let mut app = scrolled_app(200, 0);
    draw(&mut app, 120, 40);
    app.ai.sessions[0].tab.grid.scrollback_len = 0;
    let t = draw(&mut app, 120, 40);
    let last = app.layout.ai.x + app.layout.ai.width - 1;
    // With no history the thumb fills the whole track.
    assert_eq!(t.backend().buffer()[(last, 2)].symbol(), "█", "bar stays");
}

#[test]
fn ai_selection_drag_never_reports_the_bar_column() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let mut app = scrolled_app(200, 0);
    draw(&mut app, 120, 40);
    let x = app.layout.ai.x + app.layout.ai.width - 1;
    app.ai.selection = Some(crate::commands::terminal::Selection {
        anchor: (0, 0),
        head: (0, 0),
    });
    app.ai.selecting = true;
    bar_mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 5, 5);
    let head = app.ai.selection.as_ref().unwrap().head;
    assert_eq!(
        head.1,
        usize::from(x - app.layout.ai.x) - 1,
        "last grid column"
    );
}

#[test]
fn ai_scroll_bar_ignores_other_buttons_and_never_sticks_on_a_missed_up() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let mut app = scrolled_app(200, 0);
    draw(&mut app, 120, 40);
    let x = app.layout.ai.x + app.layout.ai.width - 1;
    app.ai.selection = Some(crate::commands::terminal::Selection {
        anchor: (0, 0),
        head: (0, 3),
    });
    bar_mouse(&mut app, MouseEventKind::Down(MouseButton::Right), x, 5);
    assert!(
        app.ai.selection.is_some(),
        "right click keeps the selection"
    );
    bar_mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, 5);
    assert!(app.ai.bar_drag);
    bar_mouse(&mut app, MouseEventKind::Moved, x, 5);
    assert!(
        !app.ai.bar_drag,
        "an event without the button ends the drag"
    );
}
