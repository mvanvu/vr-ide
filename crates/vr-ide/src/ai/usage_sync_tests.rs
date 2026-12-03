//! D-WS2-10 (AC-U1, AC-U2): usage another session of the same account reported, in another
//! vr-ide window, reaches this window's tab, its menu and `/ai usage` within one read gap.
//! "Another window" is what it leaves behind: its record in the shared account state.

use std::path::PathBuf;
use std::time::Instant;

use vr_term::{Grid, TermStatus};

use super::*;
use crate::ai::AiSession;
use crate::ai::limits::{AccountState, Zone};
use crate::ai::spawn::StartMode;
use crate::ai::usage::Window;
use crate::commands::terminal::TermTab;

const ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";

struct Env {
    _d: tempfile::TempDir,
    state: PathBuf,
    app: App,
}

fn setup(accounts: &[&str]) -> Env {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join(".state");
    std::fs::create_dir(&state).unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    app.ai.state_dir = Some(state.clone());
    for name in accounts {
        crate::ai::accounts::create(&state, "claude", name).unwrap();
    }
    Env { _d: d, state, app }
}

fn session(tool: &str, account: Option<&str>) -> AiSession {
    AiSession::new(
        TermTab::fake(Grid::default(), tool, TermStatus::Running),
        tool,
        account.map(str::to_string),
        PathBuf::from("/w"),
        StartMode::New,
    )
}

fn window(pct: f64, resets_at: i64) -> Option<Window> {
    Some(Window {
        used_percentage: pct,
        resets_at: Some(resets_at),
    })
}

/// What another window leaves when its session on `key` reports: the account's last usage.
fn other_window_reports(state: &std::path::Path, key: &str, five: f64, week: f64, as_of: i64) {
    limits::update_state(state, |m| {
        let e: &mut AccountState = m.entry(key.to_string()).or_default();
        e.works = true;
        e.usage = Some(LastUsage {
            five_hour: window(five, as_of + 3600),
            seven_day: window(week, as_of + 3 * 86_400),
            as_of,
        });
    })
    .unwrap();
}

/// AC-U1 (the user's report, 11:53): tab 1 runs on `work` and read its own report two minutes
/// ago; a session on `work` in another vr-ide window reported since. The tab, `/ai usage` and
/// the next read show the other session's numbers; the tab's own id and model stay. Before
/// D-WS2-10 nothing read the shared record back into a tab: it kept 20 % until its own claude
/// reported again.
#[test]
fn a_report_from_another_window_reaches_this_tab() {
    let mut e = setup(&["work"]);
    let now = usage::now_secs();
    let mut s = session("claude", Some("work"));
    s.usage = Some(Usage {
        session_id: Some(ID.into()),
        model: Some("Opus 5.5".into()),
        five_hour: window(20.0, now + 3600),
        seven_day: window(10.0, now + 3 * 86_400),
    });
    s.usage_at = Some(now - 120);
    e.app.ai.sessions.push(s);
    other_window_reports(&e.state, "claude/work", 47.0, 33.0, now - 5);
    let t = Instant::now();
    assert!(tick(&mut e.app, t), "the tab's usage changed");
    let u = e.app.ai.sessions[0].usage.clone().unwrap();
    assert_eq!(u.five_hour, window(47.0, now - 5 + 3600));
    assert_eq!(u.seven_day, window(33.0, now - 5 + 3 * 86_400));
    assert_eq!(u.session_id.as_deref(), Some(ID), "its own id stays");
    assert_eq!(u.model.as_deref(), Some("Opus 5.5"));
    assert_eq!(e.app.ai.sessions[0].usage_at, Some(now - 5));
    e.app.ai.active = 0;
    usage::show(&mut e.app, "").unwrap();
    let said = crate::slash_tests::notices(&e.app);
    assert!(said.contains("claude@work: 5-hour 47% (resets "), "{said}");
    // Within the gap nothing is read again; at the gap the newer record comes (AC-U1: ≤ 60 s).
    other_window_reports(&e.state, "claude/work", 52.0, 34.0, now);
    assert!(!tick(&mut e.app, t + GAP / 2));
    assert_eq!(
        e.app.ai.sessions[0].usage.as_ref().unwrap().five_hour,
        window(47.0, now - 5 + 3600)
    );
    assert!(tick(&mut e.app, t + GAP));
    assert_eq!(
        e.app.ai.sessions[0].usage.as_ref().unwrap().five_hour,
        window(52.0, now + 3600)
    );
    assert!(GAP <= std::time::Duration::from_secs(60));
}

/// The newest read of the account wins: a tab whose own report is newer than the record keeps
/// it; a tab whose usage was not read here (set by hand) keeps it; a tab with no usage yet
/// takes the record; a record whose windows have all reset gives nothing (AC-U2); another
/// account's record and a tool without usage are left alone.
#[test]
fn only_a_newer_record_replaces_a_tabs_usage() {
    let mut e = setup(&["work", "home"]);
    let now = usage::now_secs();
    let own = Usage {
        five_hour: window(60.0, now + 3600),
        ..Usage::default()
    };
    let mut newer_own = session("claude", Some("work"));
    newer_own.usage = Some(own.clone());
    newer_own.usage_at = Some(now);
    let mut by_hand = session("claude", Some("work"));
    by_hand.usage = Some(own.clone());
    let fresh = session("claude", Some("work"));
    let other = session("claude", Some("home"));
    let codex = session("codex", None);
    e.app.ai.sessions = vec![newer_own, by_hand, fresh, other, codex];
    other_window_reports(&e.state, "claude/work", 40.0, 30.0, now - 60);
    assert!(tick(&mut e.app, Instant::now()));
    let s = &e.app.ai.sessions;
    assert_eq!(s[0].usage, Some(own.clone()), "its own newer report");
    assert_eq!(s[1].usage, Some(own), "set by hand");
    assert_eq!(
        s[2].usage.as_ref().and_then(|u| u.five_hour),
        window(40.0, now - 60 + 3600),
        "no usage yet: the account's"
    );
    assert_eq!(s[3].usage, None, "another account");
    assert_eq!(s[4].usage, None, "codex reports none");
    // A record of `home` whose windows reset since it was read: nothing to show.
    limits::update_state(&e.state, |m| {
        m.entry("claude/home".into()).or_default().usage = Some(LastUsage {
            five_hour: window(100.0, now - 10),
            seven_day: None,
            as_of: now - 7200,
        });
    })
    .unwrap();
    e.app.ai.usage_sync.next_read = None;
    tick(&mut e.app, Instant::now());
    assert_eq!(
        e.app.ai.sessions[3].usage, None,
        "a reset window is no reading"
    );
}

/// The tab menu shows each account's newest reading: the shared record over this run's older
/// copy, with the time it was read once older than ten minutes (AC-U2); a fresh one without.
#[test]
fn the_tab_menu_shows_the_newest_reading_with_its_age() {
    use crate::ai::tab_menu::Row;
    let mut e = setup(&["work", "home", "alt"]);
    let now = usage::now_secs();
    e.app.ai.sessions.push(session("claude", Some("work")));
    e.app.ai.account_usage.insert(
        "claude/home".into(),
        Usage {
            five_hour: window(5.0, now + 3600),
            ..Usage::default()
        },
    );
    other_window_reports(&e.state, "claude/home", 30.0, 20.0, now - 1200);
    other_window_reports(&e.state, "claude/alt", 70.0, 50.0, now - 30);
    crate::ai::tab_menu::open(&mut e.app, 0, (0, 0));
    let rows = &e.app.ai.menu.as_ref().expect("menu").rows;
    let usage_of = |name: &str| {
        rows.iter()
            .find_map(|r| match r {
                Row::Account { name: n, usage, .. } if n == name => Some(usage.clone()),
                _ => None,
            })
            .unwrap()
    };
    let when = usage::reset_clock(now - 1200, now, Zone::local());
    assert_eq!(usage_of("home"), format!("5h 30% · wk 20% (as of {when})"));
    assert_eq!(usage_of("alt"), "5h 70% · wk 50%");
}

/// AC-U3: the sync only reads. The state file and the account folders are as they were.
#[test]
fn the_sync_writes_nothing() {
    let mut e = setup(&["work"]);
    let now = usage::now_secs();
    other_window_reports(&e.state, "claude/work", 47.0, 33.0, now);
    e.app.ai.sessions.push(session("claude", Some("work")));
    let file = e.state.join(limits::STATE_FILE);
    let before = std::fs::read(&file).unwrap();
    let names = |p: &std::path::Path| {
        let mut v: Vec<_> = std::fs::read_dir(p)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        v.sort();
        v
    };
    let listed = names(&e.state);
    let inside = names(&e.state.join("accounts/work"));
    assert!(tick(&mut e.app, Instant::now()));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(names(&e.state), listed);
    assert_eq!(names(&e.state.join("accounts/work")), inside);
}
