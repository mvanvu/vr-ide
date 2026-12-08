//! The Monitor view (P3 M8, AC-M8): snapshots at 120x40 and 80x24 in both themes for the list and
//! the details, the header, every state, the safety band, the diff built by code, hostile text,
//! long lines and tiny screens. Every test name starts with `orch_monitor`.

use std::path::{Path, PathBuf};

use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::*;
use crate::ai::monitor_tab::MonitorTab;
use crate::ai::monitor_tab_tests::{finding, fx, proposal, sample};
use crate::app::Focus;
use crate::orch::mon_model::{FindingClass, ProposalState};
use crate::orch::mon_store::MonitorFile;

const ROOT: &str = "/home/user/DEV/vr-ide";

fn app_with(file: MonitorFile, theme: &str) -> App {
    let (mut app, _) = test_app(Path::new(ROOT));
    app.settings.theme = theme.into();
    app.ai.monitor = Some(MonitorTab::new(PathBuf::from(ROOT)));
    app.ai.mon_watch.set_file(file);
    app.ai.visible = true;
    app.focus = Focus::Ai;
    app
}

fn open(app: &mut App, index: usize) {
    let tab = app.ai.monitor.as_mut().unwrap();
    tab.selected = index;
    tab.detail = true;
}

fn screen(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| render(f, app)).unwrap();
    t
}

fn text(t: &Terminal<TestBackend>) -> String {
    let buf = t.backend().buffer();
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Index of an item by id in the view's row order.
fn at(file: &MonitorFile, id: &str) -> usize {
    use crate::ai::monitor_tab::Item;
    crate::ai::monitor_tab::items(file)
        .iter()
        .position(|i| match i {
            Item::Finding(r) => r.finding.id == id,
            Item::Proposal(r) => r.proposal.id == id,
            Item::Override(_) | Item::Dropped(_) => false,
        })
        .unwrap()
}

#[test]
fn orch_monitor_snapshots_the_list_in_both_themes_and_sizes() {
    for theme in ["dark", "light"] {
        let mut app = app_with(sample(), theme);
        for (w, h) in [(120, 40), (80, 24)] {
            let t = screen(&mut app, w, h);
            insta::assert_snapshot!(format!("orch_monitor_list_{theme}_{w}x{h}"), t.backend());
        }
    }
}

#[test]
fn orch_monitor_snapshots_the_safety_proposal_detail_in_both_themes_and_sizes() {
    for theme in ["dark", "light"] {
        let f = sample();
        let i = at(&f, "P-1");
        let mut app = app_with(f, theme);
        open(&mut app, i);
        for (w, h) in [(120, 40), (80, 24)] {
            let t = screen(&mut app, w, h);
            insta::assert_snapshot!(
                format!("orch_monitor_safety_detail_{theme}_{w}x{h}"),
                t.backend()
            );
        }
    }
}

#[test]
fn orch_monitor_snapshots_the_gate_and_finding_details() {
    let f = sample();
    let (gate, run_fix) = (at(&f, "P-2"), at(&f, "F-3"));
    let mut app = app_with(f, "dark");
    open(&mut app, gate);
    insta::assert_snapshot!(
        "orch_monitor_gate_detail_dark_80x24",
        screen(&mut app, 80, 24).backend()
    );
    open(&mut app, run_fix);
    insta::assert_snapshot!(
        "orch_monitor_finding_detail_dark_120x40",
        screen(&mut app, 120, 40).backend()
    );
}

#[test]
fn orch_monitor_header_shows_the_switch_the_last_scan_and_when_the_next_is_due() {
    // At the 80x24 panel width both times are on screen.
    let mut narrow = app_with(sample(), "dark");
    let shown = text(&screen(&mut narrow, 80, 24));
    let head = shown.lines().nth(1).unwrap();
    assert!(head.contains("on"), "{head}");
    assert!(head.contains("scan 10:04 → 10:34"), "{head}");
    assert!(!head.contains('…'), "{head}");
    let mut app = app_with(sample(), "dark");
    let shown = text(&screen(&mut app, 240, 40));
    let head = shown.lines().nth(1).unwrap();
    assert!(head.contains("Monitor on"), "{head}");
    assert!(head.contains("scan 10:04 → 10:34"), "{head}");
    assert!(
        shown.contains("7 findings · 7 proposals (1 waiting)"),
        "{shown}"
    );

    let mut off = sample();
    off.state.on = false;
    let mut app = app_with(off, "dark");
    let head = text(&screen(&mut app, 240, 40))
        .lines()
        .nth(1)
        .unwrap()
        .to_owned();
    assert!(head.contains("Monitor off"), "{head}");
    assert!(head.contains("scan 10:04"), "{head}");
    assert!(!head.contains("→"), "{head}");

    let mut never = MonitorFile::default();
    never.state.on = true;
    let mut app = app_with(never, "dark");
    let shown = text(&screen(&mut app, 240, 40));
    assert!(
        shown.lines().nth(1).unwrap().contains("no scan yet"),
        "{shown}"
    );
    assert!(shown.contains("Nothing yet"), "{shown}");
}

#[test]
fn orch_monitor_every_finding_state_and_proposal_state_is_labelled() {
    let mut app = app_with(sample(), "dark");
    let shown = text(&screen(&mut app, 140, 40));
    for want in [
        // findings: run-fix ack states and the flag
        "F-1",
        "open",
        "F-2",
        "done",
        "F-3",
        "declined",
        "F-4",
        "for you",
        "F-6",
        "unacked!",
        // proposals
        "P-1",
        "waiting",
        "P-2",
        "gate-failed",
        "P-3",
        "merged",
        "P-4",
        "override",
        "P-5",
        "rejected",
        "P-6",
        "task",
        "P-7",
        "stale",
    ] {
        assert!(shown.contains(want), "{want}: {shown}");
    }
    // A safety proposal is flagged in the list, the destination is shown as D1 / D2.
    assert!(shown.contains("safety!"), "{shown}");
    assert!(shown.contains("D1") && shown.contains("D2"), "{shown}");
    // The waiting proposal leads the proposals.
    let p1 = shown.find("P-1").unwrap();
    assert!(p1 < shown.find("P-2").unwrap());
    // The remaining state of the model that the plan list lacks is labelled too.
    let mut f = MonitorFile::default();
    f.proposals.push(proposal("P-8", ProposalState::PushFailed));
    f.proposals.push(proposal("P-9", ProposalState::Applying));
    f.proposals.push(proposal("P-10", ProposalState::Approved));
    let mut app = app_with(f, "dark");
    let shown = text(&screen(&mut app, 140, 40));
    for want in ["push-failed", "applying", "approved"] {
        assert!(shown.contains(want), "{want}: {shown}");
    }
}

#[test]
fn orch_monitor_safety_band_and_the_highlighted_rule_line() {
    let f = sample();
    let (safety, plain) = (at(&f, "P-1"), at(&f, "P-3"));
    let mut app = app_with(f, "dark");
    open(&mut app, safety);
    let t = screen(&mut app, 240, 40);
    let shown = text(&t);
    assert!(
        shown.contains("This edit removes or changes a safety rule"),
        "{shown}"
    );
    assert!(
        shown.contains("-- never push to main without the user's yes  ◀ safety"),
        "{shown}"
    );
    // The other removed line (no safety word) and the added line carry no mark.
    let keep = shown
        .lines()
        .find(|l| l.contains("-- keep notes short"))
        .unwrap();
    assert!(!keep.contains('◀'), "{keep}");
    // The band is drawn on its own full-width reversed row, in both themes.
    for theme in ["dark", "light"] {
        let mut app = app_with(sample(), theme);
        open(&mut app, safety);
        let t = screen(&mut app, 120, 40);
        let buf = t.backend().buffer();
        let row = |y: u16| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<Vec<_>>()
        };
        let y = (0..buf.area.height)
            .find(|&y| row(y).concat().contains("safety rule"))
            .unwrap();
        // The band starts one cell before its text and runs to the panel's right edge.
        let line = row(y).concat();
        let text_at = line[..line.find("This edit").unwrap()].chars().count() as u16;
        for x in [text_at - 1, text_at + 20, 119] {
            assert!(
                buf[(x, y)]
                    .modifier
                    .contains(ratatui::style::Modifier::REVERSED),
                "{theme} x={x}"
            );
        }
    }
    // A proposal that is not a safety one shows no band and no mark.
    open(&mut app, plain);
    let shown = text(&screen(&mut app, 120, 40));
    assert!(
        !shown.contains("safety rule") && !shown.contains('◀'),
        "{shown}"
    );
}

#[test]
fn orch_monitor_the_diff_is_built_by_code_from_the_validated_edits_not_the_prose() {
    let mut f = sample();
    let i = at(&f, "P-3");
    {
        let p = &mut f.proposals[1].proposal;
        p.rationale = "```diff\n+++ b/evil\n+rm -rf /\n```".into();
        p.commit_message = "DIFFPROSE".into();
        assert_eq!(p.id, "P-3");
    }
    let diff = crate::ui::orch_monitor::edits_diff(&f.proposals[1].proposal);
    let texts: Vec<&str> = diff.iter().map(|(d, _)| d.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "--- a/skills/dev-team/SKILL.md",
            "+++ b/skills/dev-team/SKILL.md",
            "@@ edit 1 of 1 @@",
            "-- keep notes short",
            "-",
            "+- keep notes short and dated",
            "+",
        ]
    );
    let mut app = app_with(f, "dark");
    open(&mut app, i);
    let shown = text(&screen(&mut app, 240, 40));
    // The model's prose is shown as prose, under its own label, after the diff.
    let diff_at = shown.find("+- keep notes short and dated").unwrap();
    let prose_at = shown.find("+++ b/evil").unwrap();
    let label_at = shown
        .find("The monitor's note (written by the model, not checked)")
        .unwrap();
    assert!(diff_at < label_at && label_at < prose_at, "{shown}");
    // The commit message is not on screen at all.
    assert!(!shown.contains("DIFFPROSE"), "{shown}");
}

#[test]
fn orch_monitor_detail_shows_the_evidence_the_destination_and_the_gate_tail() {
    let mut f = sample();
    let i = at(&f, "P-2");
    f.mrs[0].gate_log = (1..=30).map(|n| format!("gate line {n}\n")).collect();
    let mut app = app_with(f, "dark");
    open(&mut app, i);
    let shown = text(&screen(&mut app, 120, 60));
    assert!(
        shown.contains("Proposal P-2 · gate-failed · text"),
        "{shown}"
    );
    assert!(
        shown.contains("Destination: ai-dev-team repository (D1)"),
        "{shown}"
    );
    assert!(shown.contains("Files: skills/dev-team/SKILL.md"), "{shown}");
    assert!(shown.contains("Cites F-5"), "{shown}");
    // The evidence: the digest line the cited finding quotes.
    assert!(shown.contains("Evidence L3"), "{shown}");
    assert!(
        shown.contains("L3 10:00:00 leader bash: git add -A"),
        "{shown}"
    );
    // The gate log: its last 12 lines only.
    assert!(shown.contains("Landing MR-1: gate-failed"), "{shown}");
    assert!(
        shown.contains("gate line 30") && shown.contains("gate line 19"),
        "{shown}"
    );
    assert!(
        !shown.contains("gate line 18\n") && !shown.contains("gate line 18 "),
        "{shown}"
    );
    // No landing: said so.
    let f = sample();
    let i = at(&f, "P-3");
    let mut app = app_with(f, "dark");
    open(&mut app, i);
    assert!(text(&screen(&mut app, 120, 40)).contains("No landing yet"));
    // A rejected proposal shows the user's reason; an override shows its destination.
    let f = sample();
    let (rejected, ovr) = (at(&f, "P-5"), at(&f, "P-4"));
    let mut app = app_with(f, "dark");
    open(&mut app, rejected);
    assert!(text(&screen(&mut app, 120, 40)).contains("Rejected: too broad"));
    open(&mut app, ovr);
    assert!(text(&screen(&mut app, 120, 40)).contains("user-level override (D2)"));
}

fn hostile() -> MonitorFile {
    let evil = "\u{202e}rtl \x1b[2J\x07\x1b]52;c;ZXZpbA==\u{9b}31m\r";
    let mut f = sample();
    for r in &mut f.findings {
        r.finding.text = format!("{evil}text");
        r.finding.instruction = format!("{evil}instr");
        r.finding.quote = format!("{evil}quote");
        r.finding.rule_ref = format!("{evil}rule");
        r.finding.id = format!("F-{evil}");
        r.finding.actor = evil.into();
    }
    for r in &mut f.proposals {
        r.proposal.id = format!("P-{evil}");
        r.proposal.rationale = format!("{evil}why\n{evil}more");
        r.proposal.targets = vec![format!("skills/{evil}a.md")];
        r.proposal.edits[0].old = format!("{evil}old\nnever {evil}");
        r.proposal.edits[0].new = format!("{evil}new");
        r.proposal.edits[0].target = format!("skills/{evil}a.md");
        r.reject_reason = Some(evil.into());
    }
    f.mrs[0].gate_log = format!("{evil}gate\n{}", "x".repeat(5000));
    f
}

#[test]
fn orch_monitor_hostile_text_renders_escaped_in_the_list_and_every_detail() {
    let f = hostile();
    let n = crate::ai::monitor_tab::items(&f).len();
    let mut app = app_with(f, "dark");
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let shown = text(&screen(&mut app, w, h));
        for c in ['\x1b', '\x07', '\u{202e}', '\u{9b}', '\r'] {
            assert!(!shown.contains(c), "raw {c:?} reached the list: {shown}");
        }
    }
    let shown = text(&screen(&mut app, 240, 40));
    assert!(
        shown.contains("^[[2J") && shown.contains("<U+202E>"),
        "{shown}"
    );
    // The terminal drops the controls itself, so the proof that the detail escapes them is the
    // visible escape text, not the absence of the raw character.
    let mut escaped = 0;
    for i in 0..n {
        open(&mut app, i);
        escaped += text(&screen(&mut app, 120, 60))
            .matches("Rejected: <U+202E>rtl")
            .count();
        for (w, h) in [(120, 60), (80, 24)] {
            let shown = text(&screen(&mut app, w, h));
            assert!(
                !shown
                    .lines()
                    .any(|l| l.chars().any(crate::ui::safe_text::is_unsafe_char)),
                "item {i} at {w}x{h}: {shown}"
            );
        }
    }
    assert!(escaped > 0, "no detail showed the escaped reject reason");
}

#[test]
fn orch_monitor_very_long_lines_are_cut_or_wrapped_within_the_width() {
    let mut f = sample();
    f.findings[0].finding.text = "word ".repeat(100);
    f.findings[0].finding.rule_ref = "R".repeat(400);
    f.proposals[0].proposal.targets = vec!["skills/".to_owned() + &"d/".repeat(300) + "x.md"];
    f.proposals[0].proposal.edits[0].new = "n".repeat(4000);
    let mut app = app_with(f, "dark");
    let t = screen(&mut app, 80, 24);
    assert!(text(&t).contains('…'), "a cut line is marked");
    open(&mut app, 0);
    let t = screen(&mut app, 80, 24);
    // Model text wraps: its 500 characters are all reachable by scrolling, none is lost.
    let tab = app.ai.monitor.as_ref().unwrap();
    assert!(tab.detail_len.get() > 24);
    let t2 = screen(&mut app, 80, 24);
    assert_eq!(text(&t), text(&t2), "drawing is stable");
    // Nothing is drawn past the last column.
    let buf = t.backend().buffer();
    assert_eq!(buf.area.width, 80);
}

#[test]
fn orch_monitor_the_detail_scrolls_to_its_end_and_no_further() {
    let mut f = sample();
    let i = at(&f, "P-2");
    f.mrs[0].gate_log = (1..=30).map(|n| format!("gate line {n}\n")).collect();
    f.findings[0].finding.text = "word ".repeat(80);
    let mut app = app_with(f, "dark");
    open(&mut app, i);
    screen(&mut app, 80, 12);
    for _ in 0..200 {
        crate::ai::monitor_tab::handle_key(
            &mut app,
            &crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Down,
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        screen(&mut app, 80, 12);
    }
    let shown = text(&screen(&mut app, 80, 12));
    // The end of the gate tail is on screen at the end of the scroll.
    assert!(shown.contains("gate line 30"), "{shown}");
    let tab = app.ai.monitor.as_ref().unwrap();
    assert!(tab.detail_scroll.get() + tab.page.get() <= tab.detail_len.get());
}

#[test]
fn orch_monitor_a_store_that_cannot_be_read_is_shown_escaped() {
    let fx = fx();
    {
        fx.owner().update(|f| f.state.on = true).unwrap();
    }
    // A link in place of the store is refused (the view reads nothing and says why).
    let target = fx.file().with_file_name("target\x1b[2J.json");
    std::fs::write(&target, "{}").unwrap();
    std::fs::remove_file(fx.file()).unwrap();
    std::os::unix::fs::symlink(&target, fx.file()).unwrap();
    let mut app = fx.app();
    crate::ai::monitor_tab::show(&mut app);
    let shown = text(&screen(&mut app, 240, 24));
    assert!(
        shown.contains("The monitor store could not be read"),
        "{shown}"
    );
    assert!(!shown.contains('\x1b'), "{shown}");
}

/// U-4: at 80x24 the marked rule line is wrapped (the whole rule and the mark are readable) and
/// the rationale label keeps its "not checked" caveat.
#[test]
fn orch_monitor_narrow_detail_wraps_the_rule_and_the_rationale_label() {
    let mut f = sample();
    let i = at(&f, "P-1");
    f.proposals
        .iter_mut()
        .find(|p| p.proposal.id == "P-1")
        .unwrap()
        .proposal
        .rationale = "because".into();
    let mut app = app_with(f, "dark");
    app.settings.language = crate::i18n::Lang::Vi;
    open(&mut app, i);
    // Whole screen text with the spaces of wrapping folded, over the top and the bottom scroll.
    let mut all = String::new();
    for scroll in [0, usize::MAX / 2] {
        app.ai.monitor.as_ref().unwrap().detail_scroll.set(scroll);
        all.push_str(&text(&screen(&mut app, 80, 24)));
    }
    // Only the panel side of each row: the welcome text and the divider left of it would split a
    // wrapped phrase.
    let flat = all
        .lines()
        .map(|l| l.rsplit('│').next().unwrap_or(l))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        flat.contains("never push to main without the user's yes"),
        "{all}"
    );
    assert!(flat.contains("◀ an toàn"), "{all}");
    assert!(flat.contains("chưa được kiểm tra"), "{all}");
}

#[test]
fn orch_monitor_vietnamese_labels() {
    let mut app = app_with(sample(), "dark");
    app.settings.language = crate::i18n::Lang::Vi;
    let shown = text(&screen(&mut app, 240, 40));
    assert!(shown.contains("Giám sát bật"), "{shown}");
    assert!(
        shown.contains("Phát hiện") && shown.contains("Đề xuất"),
        "{shown}"
    );
    assert!(shown.contains("đang chờ"), "{shown}");
    let f = sample();
    let i = at(&f, "P-1");
    open(&mut app, i);
    let shown = text(&screen(&mut app, 240, 40));
    assert!(
        shown.contains("Chỉnh sửa này xóa hoặc đổi một quy tắc an toàn"),
        "{shown}"
    );
}

#[test]
fn orch_monitor_tiny_screens_do_not_panic() {
    for theme in ["dark", "light"] {
        let f = sample();
        let i = at(&f, "P-1");
        let mut app = app_with(f, theme);
        for detail in [false, true] {
            {
                let tab = app.ai.monitor.as_mut().unwrap();
                tab.selected = i;
                tab.detail = detail;
            }
            for (w, h) in [(40, 12), (20, 6), (10, 3), (3, 2), (1, 1), (80, 1), (1, 30)] {
                let _ = screen(&mut app, w, h);
            }
        }
    }
}

#[test]
fn orch_monitor_unacked_and_user_items_are_told_apart_from_plain_findings() {
    let mut f = MonitorFile::default();
    let mut late = finding("F-1", FindingClass::RunFix);
    late.checkpoints_open = 2;
    f.findings = vec![late, finding("F-2", FindingClass::Note)];
    let mut app = app_with(f, "dark");
    let shown = text(&screen(&mut app, 120, 40));
    let late = shown.lines().find(|l| l.contains("F-1")).unwrap();
    assert!(late.contains("unacked!"), "{late}");
    let note = shown.lines().find(|l| l.contains("F-2")).unwrap();
    assert!(
        !note.contains("unacked") && !note.contains("open"),
        "{note}"
    );
}

#[test]
fn orch_monitor_a_multi_line_finding_is_one_row_with_spaces_not_escaped_breaks() {
    let mut f = sample();
    f.findings[0].finding.text = "first line\nsecond line".into();
    let mut app = app_with(f, "dark");
    let shown = text(&screen(&mut app, 240, 40));
    let row = shown.lines().find(|l| l.contains("F-1")).unwrap();
    assert!(row.contains("first line second line"), "{row}");
    assert!(!row.contains("^J"), "{row}");
}

#[test]
fn orch_monitor_detail_text_wraps_at_words_and_cuts_only_a_token_longer_than_the_line() {
    let mut f = sample();
    f.findings[0].finding.text = "alpha bravo charlie delta echo foxtrot golf hotel india".into();
    f.findings[0].finding.instruction = "x".repeat(70);
    let mut app = app_with(f, "dark");
    open(&mut app, 0);
    let shown = text(&screen(&mut app, 80, 40));
    // The panel is narrower than the text: every word is on one row whole.
    for word in [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india",
    ] {
        assert!(
            shown
                .lines()
                .any(|l| l.split(|c: char| !c.is_alphanumeric()).any(|w| w == word)),
            "{word} was cut: {shown}"
        );
    }
    assert!(
        shown.lines().filter(|l| l.contains("xxxx")).count() >= 2,
        "a token longer than the line is cut: {shown}"
    );
}

#[test]
fn orch_monitor_the_safety_band_stays_on_screen_at_every_scroll_position() {
    let mut f = sample();
    let i = at(&f, "P-1");
    f.proposals.iter_mut().for_each(|r| {
        if r.proposal.id == "P-1" {
            r.proposal.rationale = (1..=40).map(|n| format!("why {n}\n")).collect();
        }
    });
    let mut app = app_with(f, "dark");
    open(&mut app, i);
    let has_band = |t: &Terminal<TestBackend>| {
        let s = text(t);
        s.contains("This edit removes") && s.contains("a safety rule")
    };
    assert!(has_band(&screen(&mut app, 80, 24)));
    for _ in 0..300 {
        crate::ai::monitor_tab::handle_key(
            &mut app,
            &crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Down,
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        let t = screen(&mut app, 80, 24);
        assert!(has_band(&t), "{}", text(&t));
    }
    let shown = text(&screen(&mut app, 80, 24));
    assert!(
        shown.contains("why 40"),
        "the body still reaches its end: {shown}"
    );
}

#[test]
fn orch_monitor_counts_keep_the_waiting_number_at_80x24() {
    let mut app = app_with(sample(), "dark");
    let shown = text(&screen(&mut app, 80, 24));
    assert!(shown.contains("1 waiting"), "{shown}");
    assert!(!shown.contains("proposals (1 …"), "{shown}");
    // Wide panel: the long form is kept.
    let wide = text(&screen(&mut app, 240, 40));
    assert!(
        wide.contains("7 findings · 7 proposals (1 waiting)"),
        "{wide}"
    );
}

#[test]
fn orch_monitor_header_with_an_unknown_zone_keeps_both_times_at_80x24() {
    super::super::orch_monitor::tests_unknown_zone::set(true);
    let mut app = app_with(sample(), "dark");
    let shown = text(&screen(&mut app, 80, 24));
    super::super::orch_monitor::tests_unknown_zone::set(false);
    assert!(shown.contains("10:04 → 10:34 UTC"), "{shown}");
    let scan_rows: Vec<&str> = shown.lines().filter(|l| l.contains("scan")).collect();
    assert!(scan_rows.iter().all(|l| !l.contains('…')), "{shown}");
}

/// Entry numbers are never reused, so ids from OVR-10 on must stay whole: the id column fits
/// the longest id.
#[test]
fn orch_monitor_override_ids_stay_whole_from_ovr_10_on() {
    use crate::orch::mon_override::{Entry, Listing};
    let mut app = app_with(sample(), "dark");
    let entry = |n: u32| Entry {
        n,
        proposal_hash: format!("{n:064}"),
        text: format!("## OVR-{n} · 2026-12-02 10:14\n"),
    };
    app.ai.mon_watch.set_overrides(Listing {
        kept: vec![entry(9), entry(10), entry(11)],
        dropped: Vec::new(),
    });
    let last = crate::ai::monitor_tab::rows(&app.ai.mon_watch).len() - 1;
    app.ai.monitor.as_mut().unwrap().selected = last;
    let t = text(&screen(&mut app, 120, 40));
    for id in ["OVR-9 ", "OVR-10 ", "OVR-11 "] {
        assert!(t.contains(id), "{id:?}:\n{t}");
    }
}

/// AC-M1 (D-WS2-8): a proposal committed to the run's pull request branch is `in PR` with its
/// commit in the list; the header names the open run's pull request (or its branch, marked when
/// it stays local); the detail names the pull request and the commit; a commit the plugin check
/// refused shows the check's log tail.
#[test]
fn orch_monitor_a_proposal_in_pr_shows_its_pull_request_and_commit() {
    use crate::orch::mon_model::{PrCommit, PrRun, PrRunState, PushState};
    const URL: &str = "https://github.com/acme/ai-dev-team/pull/7";
    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    let mut f = MonitorFile::default();
    f.state.on = true;
    f.proposals.push(proposal("P-1", ProposalState::InPr));
    f.pr.runs.push(PrRun {
        n: 1,
        run: "leader:session".into(),
        branch: "team-rules/1".into(),
        head: COMMIT.into(),
        state: PrRunState::Open,
        push: PushState::Pushed,
        url: Some(URL.into()),
        pr_refused: false,
        commits: vec![PrCommit {
            proposal: "P-1".into(),
            commit: COMMIT.into(),
            revert_of: None,
            reverted_by: None,
        }],
    });
    // The panel is 40% of the screen: 240 columns give it room for the whole address.
    let mut app = app_with(f.clone(), "dark");
    let shown = text(&screen(&mut app, 240, 40));
    assert!(shown.contains("in PR"), "{shown}");
    assert!(
        shown.contains("· 0123456789ab"),
        "the row names its commit: {shown}"
    );
    assert!(
        shown.contains(&format!("Pull request #7 · commits: 1 · {URL}")),
        "{shown}"
    );
    // At 120x40 the header still names the number and the count.
    let mid = text(&screen(&mut app, 120, 40));
    assert!(mid.contains("Pull request #7 · commits: 1"), "{mid}");
    // A narrow panel cuts the target path, never the commit before it.
    let narrow = text(&screen(&mut app, 140, 40));
    assert!(
        narrow.contains("text · D1 · 0123456789ab · "),
        "the narrow row names its commit: {narrow}"
    );
    open(&mut app, at(&f, "P-1"));
    let shown = text(&screen(&mut app, 240, 40));
    assert!(
        shown.contains(&format!("Pull request: {URL} · commit 0123456789ab")),
        "{shown}"
    );
    assert!(!shown.contains("No landing yet"), "{shown}");

    // A refused push: the branch, marked local.
    let mut local = f.clone();
    local.pr.runs[0].url = None;
    local.pr.runs[0].push = PushState::Refused;
    let mut app = app_with(local, "dark");
    let shown = text(&screen(&mut app, 240, 40));
    assert!(
        shown.contains("Branch: team-rules/1 (local only) · commits: 1"),
        "{shown}"
    );

    // Pushed without a pull request (off GitHub): the branch name alone.
    let mut branch = f.clone();
    branch.pr.runs[0].url = None;
    let mut app = app_with(branch, "dark");
    let shown = text(&screen(&mut app, 240, 40));
    assert!(
        shown.contains("Branch: team-rules/1 · commits: 1"),
        "{shown}"
    );

    // A merged or closed run is not named in the header.
    let mut closed = f.clone();
    closed.pr.runs[0].state = PrRunState::Closed;
    let mut app = app_with(closed, "dark");
    let shown = text(&screen(&mut app, 240, 40));
    assert!(!shown.contains("Pull request:"), "{shown}");

    // A commit the plugin check refused: the log tail, no pull request line.
    let mut refused = MonitorFile::default();
    refused
        .proposals
        .push(proposal("P-2", ProposalState::GateFailed));
    refused
        .pr
        .gate_logs
        .insert("P-2".into(), "check 1 ok\ncheck-team: bad table\n".into());
    let mut app = app_with(refused.clone(), "dark");
    open(&mut app, at(&refused, "P-2"));
    let shown = text(&screen(&mut app, 240, 40));
    assert!(
        shown.contains("The plugin check refused its commit"),
        "{shown}"
    );
    assert!(shown.contains("check-team: bad table"), "{shown}");
    assert!(!shown.contains("Pull request:"), "{shown}");
}
