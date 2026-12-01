//! R1, AC-T15: the run report is built by code from the board and vr-ide's own run log, written
//! when the board becomes all done, and rebuilt on demand.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::*;
use crate::ai::run_log::{self, Event, Reason};
use crate::commands::CmdArgs;
use crate::orch::board_md;

/// 2027-01-15 08:00 UTC.
const T0: i64 = 1_800_000_000;

fn utc() -> Zone {
    Zone::fixed("UTC", 0)
}

fn board_md(rows: &[(&str, &str, &str)]) -> String {
    let mut s = String::from(
        "# Task board\n\n| ID | Title | Owner | Status | Rounds |\n|---|---|---|---|---|\n",
    );
    for (id, title, status) in rows {
        s.push_str(&format!("| {id} | {title} | be | {status} | 1 |\n"));
    }
    s
}

fn switch(at: i64, from: &str, to: &str, reason: Reason, until: Option<i64>) -> Event {
    Event::Switch {
        at,
        tool: "claude".into(),
        from: Some(from.into()),
        to: Some(to.into()),
        reason,
        team: false,
        away: false,
        limited_until: until,
        from_five_hour: Some(100.0),
        from_seven_day: Some(41.0),
    }
}

fn sample(at: i64, account: &str, five: f64, week: f64) -> Event {
    Event::Usage {
        at,
        tool: "claude".into(),
        account: Some(account.into()),
        five_hour: Some(five),
        seven_day: Some(week),
    }
}

/// A fake run: `work` read twice and limited, a switch to `home` at the limit, a reading on
/// `home`, then the user's own switch back to `work`.
fn fake_log() -> Log {
    Log {
        events: vec![
            sample(T0, "work", 40.0, 20.0),
            sample(T0 + 600, "work", 100.0, 41.0),
            switch(T0 + 660, "work", "home", Reason::Limit, Some(T0 + 4 * 3600)),
            sample(T0 + 1200, "home", 12.0, 5.0),
            switch(T0 + 1800, "home", "work", Reason::User, None),
        ],
        skipped: 0,
    }
}

#[test]
fn run_report_lists_every_row_the_usage_and_both_switches_with_times_and_reasons() {
    let board = board_md::parse(&board_md(&[
        ("T1", "Build the log", "done"),
        ("T2", "Write the report", "in progress"),
        ("T3", "Old idea", "dropped"),
    ]))
    .unwrap();
    let text = build(Lang::En, Ok(&board), Ok(&fake_log()), T0 + 3600, &utc());
    for want in [
        "# Run report",
        "Built by vr-ide at 2027-01-15 09:00",
        "3 tasks: 1 done, 1 left.",
        "| T1 | Build the log | done | 1 |",
        "| T2 | Write the report | in progress | 1 |",
        "| T3 | Old idea | dropped | 1 |",
        "## Left to do",
        "- T2 — Write the report — in progress",
        // Per account: readings, last and peak of each window, first and last reading.
        "| claude@home | 1 | 12% | 12% | 5% | 5% | 2027-01-15 08:20 | 2027-01-15 08:20 |",
        "| claude@work | 2 | 100% | 100% | 41% | 41% | 2027-01-15 08:00 | 2027-01-15 08:10 |",
        // Every switch with its time, from, to and reason.
        "| 2027-01-15 08:11 | claude@work | claude@home | usage limit (until 2027-01-15 12:00) | 5-hour 100% · weekly 41% |",
        "| 2027-01-15 08:30 | claude@home | claude@work | chosen by the user | 5-hour 100% · weekly 41% |",
    ] {
        assert!(text.contains(want), "missing {want:?} in\n{text}");
    }
    assert!(
        text.find("08:11").unwrap() < text.find("08:30").unwrap(),
        "in time order"
    );

    // In Vietnamese, the same facts.
    let vi = build(Lang::Vi, Ok(&board), Ok(&fake_log()), T0 + 3600, &utc());
    for want in [
        "# Báo cáo tổng kết",
        "## Việc còn lại",
        "hết hạn mức (tới 2027-01-15 12:00)",
        "người dùng tự chọn",
        "## Các lần chuyển tài khoản",
    ] {
        assert!(vi.contains(want), "missing {want:?} in\n{vi}");
    }
}

#[test]
fn run_report_says_what_is_missing_and_escapes_board_text() {
    let board = board_md::parse(&board_md(&[("T1", "a \\| b", "done")])).unwrap();
    let text = build(
        Lang::En,
        Ok(&board),
        Ok(&Log {
            events: Vec::new(),
            skipped: 2,
        }),
        T0,
        &utc(),
    );
    assert!(text.contains("Nothing: every task is finished."), "{text}");
    assert!(text.contains("No usage was recorded."), "{text}");
    assert!(text.contains("No account switch was recorded."), "{text}");
    assert!(
        text.contains("2 lines of the log were unreadable"),
        "{text}"
    );
    assert!(
        text.contains("| T1 | a \\| b | done |"),
        "the cell stays one cell: {text}"
    );

    let text = build(
        Lang::En,
        Err("gone".into()),
        Err("bad log".into()),
        T0,
        &utc(),
    );
    assert!(
        text.contains("No task board could be read (gone)."),
        "{text}"
    );
    assert!(text.contains("could not be read (bad log)."), "{text}");
}

#[test]
fn run_report_all_done_needs_every_row_finished_and_one_done() {
    let b = |rows: &[(&str, &str, &str)]| board_md::parse(&board_md(rows)).unwrap();
    assert!(all_done(&b(&[
        ("T1", "a", "done"),
        ("T2", "b", "done (merged)")
    ])));
    assert!(all_done(&b(&[
        ("T1", "a", "done"),
        ("T2", "b", "dropped"),
        ("T3", "c", "split → T4")
    ])));
    assert!(!all_done(&b(&[
        ("T1", "a", "done"),
        ("T2", "b", "in progress")
    ])));
    assert!(!all_done(&b(&[("T1", "a", "done"), ("T2", "b", "qc")])));
    assert!(
        !all_done(&b(&[("T1", "a", "done"), ("T2", "b", "finished")])),
        "unknown status"
    );
    assert!(!all_done(&b(&[("T1", "a", "dropped")])), "nothing done");
    assert!(!all_done(&b(&[])), "no rows");
}

struct Env {
    _d: tempfile::TempDir,
    app: App,
    repo: PathBuf,
    t: Instant,
}

impl Env {
    fn new() -> Env {
        let (d, mut app) = crate::ai_tests::ai_app();
        let state = d.path().join(".state");
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        app.ai.state_dir = Some(state);
        let repo = crate::ai_tests::canonical(&d);
        std::fs::create_dir_all(repo.join(".ai-dev-team/workspace")).unwrap();
        Env {
            _d: d,
            app,
            repo,
            t: Instant::now(),
        }
    }

    fn board(&self, rows: &[(&str, &str, &str)]) {
        let path = self.repo.join(".ai-dev-team/workspace/02_tasks.md");
        std::fs::write(path, board_md(rows)).unwrap();
    }

    fn report(&self) -> Option<String> {
        std::fs::read_to_string(self.repo.join(".ai-dev-team/workspace").join(REPORT)).ok()
    }

    fn pass(&mut self) {
        self.t += POLL;
        crate::event_loop::background_pass(&mut self.app, self.t);
    }

    fn notices(&self) -> Vec<String> {
        self.app.notices.iter().map(|n| n.text.clone()).collect()
    }
}

fn state(e: &Env) -> &Path {
    e.app.ai.state_dir.as_deref().unwrap()
}

/// AC-T15: after the last row is done, run-report.md exists and lists every row, the recorded
/// usage and every switch; nothing is written before, and a report newer than the board is
/// left alone.
#[test]
fn run_report_is_written_by_code_when_the_board_becomes_all_done() {
    let mut e = Env::new();
    for ev in fake_log().events {
        run_log::append(state(&e), &ev).unwrap();
    }
    e.board(&[
        ("T1", "Build the log", "done"),
        ("T2", "Write the report", "qc"),
    ]);
    e.pass();
    e.pass();
    assert_eq!(e.report(), None, "not all done: no report");

    e.board(&[
        ("T1", "Build the log", "done"),
        ("T2", "Write the report", "done"),
    ]);
    e.pass();
    let text = e.report().expect("the report once every row is done");
    for want in [
        "| T1 | Build the log | done |",
        "| T2 | Write the report | done |",
        "| claude@work | 2 |",
        "| claude@home | 1 |",
        "| claude@work | claude@home | usage limit (until ",
        "| claude@home | claude@work | chosen by the user |",
    ] {
        assert!(text.contains(want), "missing {want:?} in\n{text}");
    }
    let path = e.repo.join(".ai-dev-team/workspace").join(REPORT);
    let want = format!(
        "Every task on the board is finished; the run report is in {}",
        path.display()
    );
    assert!(
        e.notices().iter().any(|n| n.starts_with(&want)),
        "{:?}",
        e.notices()
    );
    assert!(
        e.app.docs.iter().all(|d| d.path.as_deref() != Some(&path)),
        "only a notice"
    );

    // Written once: a report newer than the board stays as it is.
    std::fs::write(&path, "kept").unwrap();
    e.pass();
    e.pass();
    assert_eq!(e.report().as_deref(), Some("kept"));

    // `/team report` rebuilds it on demand and opens it.
    let (c, arg) = crate::commands::slash::parse(Lang::En, "/team report").unwrap();
    (c.run)(&mut e.app, &arg).unwrap();
    assert!(
        e.report()
            .unwrap()
            .contains("| T2 | Write the report | done |")
    );
    let active = &e.app.docs[e.app.active];
    assert_eq!(active.path.as_deref(), Some(path.as_path()));

    // So does "Team: Run Report".
    std::fs::write(&path, "again").unwrap();
    assert!(e.app.run_command("team.report", CmdArgs::None));
    assert!(e.report().unwrap().contains("# Run report"));
}

/// A board finished while vr-ide was closed gets its report at the first look; a workspace
/// without a team board is never touched and `/team report` says why.
#[test]
fn run_report_for_a_board_finished_earlier_and_none_without_a_board() {
    let mut e = Env::new();
    e.board(&[("T1", "a", "done")]);
    e.pass();
    assert!(e.report().is_some(), "written at the first look");

    let (d, mut app) = crate::ai_tests::ai_app();
    let (c, arg) = crate::commands::slash::parse(Lang::En, "/team report").unwrap();
    let err = (c.run)(&mut app, &arg).unwrap_err();
    assert!(
        err.contains("no workspace folder has a task board"),
        "{err}"
    );
    crate::event_loop::background_pass(&mut app, Instant::now());
    assert!(!d.path().join(".ai-dev-team").exists(), "nothing created");
}
