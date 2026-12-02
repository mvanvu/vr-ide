//! R1: the run log is append-only, bounded, owner-only and validated on read.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;

const T0: i64 = 1_800_000_000;

fn state() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    (d, state)
}

fn usage(at: i64, account: Option<&str>, five: f64) -> Event {
    Event::Usage {
        at,
        tool: "claude".into(),
        account: account.map(str::to_string),
        five_hour: Some(five),
        seven_day: Some(12.0),
    }
}

fn switch(at: i64, from: Option<&str>, to: Option<&str>, reason: Reason) -> Event {
    Event::Switch {
        at,
        tool: "claude".into(),
        from: from.map(str::to_string),
        to: to.map(str::to_string),
        reason,
        team: false,
        limited_until: None,
        from_five_hour: None,
        from_seven_day: None,
    }
}

fn file(state: &Path, name: &str) -> PathBuf {
    state.join(DIR).join(name)
}

#[test]
fn run_log_appends_lines_and_reads_them_back_in_order() {
    let (_d, state) = state();
    assert_eq!(read(&state).unwrap(), Log::default(), "no log yet");
    let events = [
        usage(T0, Some("work"), 40.0),
        switch(T0 + 60, Some("work"), Some("home"), Reason::Limit),
        switch(T0 + 120, Some("home"), None, Reason::User),
    ];
    for e in &events {
        append(&state, e).unwrap();
    }
    let log = read(&state).unwrap();
    assert_eq!(log.events, events);
    assert_eq!(log.skipped, 0);
    let text = std::fs::read_to_string(file(&state, FILE)).unwrap();
    assert_eq!(text.lines().count(), 3, "one JSON object per line: {text}");
    assert!(text.contains(r#""kind":"switch""#) && text.contains(r#""reason":"limit""#));
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&state.join(DIR)), 0o700);
    assert_eq!(mode(&file(&state, FILE)), 0o600);
}

/// The cap: before a line would take the file past it, the file becomes the old one (the
/// older one replaced), so the log never grows past two files of the cap.
#[test]
fn run_log_rotates_at_the_cap_and_keeps_two_files() {
    let (_d, state) = state();
    let one = serde_json::to_string(&usage(T0, Some("work"), 1.0))
        .unwrap()
        .len() as u64
        + 1;
    let cap = one * 3;
    for n in 0..10 {
        append_capped(&state, &usage(T0 + n, Some("work"), 1.0), cap).unwrap();
        for name in [FILE, OLD] {
            let size = std::fs::metadata(file(&state, name)).map_or(0, |m| m.len());
            assert!(
                size <= cap,
                "{name} is {size} bytes after line {n}, cap {cap}"
            );
        }
    }
    let log = read_capped(&state, cap).unwrap();
    // 10 lines, 3 per file: line 9 in the file, 6..=8 in the old one, 0..=5 dropped.
    let ats: Vec<i64> = log.events.iter().map(Event::at).collect();
    assert_eq!(ats, (6..10).map(|n| T0 + n).collect::<Vec<_>>());
    assert_eq!(log.skipped, 0);
}

/// A read takes at most the cap plus one line of each file, however large it was made.
#[test]
fn run_log_read_is_bounded_and_skips_bad_lines() {
    let (_d, state) = state();
    append(&state, &usage(T0, Some("work"), 1.0)).unwrap();
    let path = file(&state, FILE);
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("not json\n");
    text.push_str(&format!("{}\n", "x".repeat(LINE_MAX + 5)));
    // Out of bounds: a percentage past 1000, a bad account name, a switch to itself, a time
    // before 2001.
    text.push_str(&format!(
        "{}\n",
        r#"{"kind":"usage","at":1800000000,"tool":"claude","account":"work","five_hour":5000,"seven_day":null}"#
    ));
    text.push_str(&format!(
        "{}\n",
        r#"{"kind":"usage","at":1800000000,"tool":"claude","account":"../x","five_hour":1,"seven_day":null}"#
    ));
    text.push_str(&format!(
        "{}\n",
        r#"{"kind":"switch","at":1800000000,"tool":"claude","from":"a","to":"a","reason":"user"}"#
    ));
    text.push_str(&format!(
        "{}\n",
        r#"{"kind":"switch","at":5,"tool":"claude","from":"a","to":"b","reason":"user"}"#
    ));
    std::fs::write(&path, &text).unwrap();
    let log = read(&state).unwrap();
    assert_eq!(log.events, [usage(T0, Some("work"), 1.0)]);
    assert_eq!(log.skipped, 6);

    // A file far past the cap: only the bound is read, the cut line counts as skipped.
    let line = serde_json::to_string(&usage(T0, Some("work"), 1.0)).unwrap() + "\n";
    std::fs::write(&path, line.repeat(1000)).unwrap();
    let cap = line.len() as u64 * 10;
    let log = read_capped(&state, cap).unwrap();
    let most = (cap as usize + LINE_MAX) / line.len();
    assert!(
        log.events.len() <= most && log.events.len() >= 10,
        "{} events",
        log.events.len()
    );
}

#[test]
fn run_log_refuses_links_and_out_of_bounds_events() {
    let (d, state) = state();
    // An event that fails its own bounds is never written.
    let bad = usage(T0, Some("Work!"), 1.0);
    assert!(append(&state, &bad).is_err());
    // A team start carries a folder key, never a path or anything else.
    let run = |repo: &str| Event::Run {
        at: T0,
        repo: repo.into(),
    };
    for repo in ["/home/u/repo", "0123456789ABCDEF", "0123456789abcde", ""] {
        assert!(!run(repo).valid(), "{repo:?}");
        assert!(append(&state, &run(repo)).is_err(), "{repo:?}");
    }
    assert!(run("0123456789abcdef").valid());
    assert!(
        !state.join(DIR).exists(),
        "nothing created for a refused event"
    );

    // The file as a link to elsewhere: neither written through nor read.
    let elsewhere = d.path().join("elsewhere");
    std::fs::write(&elsewhere, "").unwrap();
    std::fs::create_dir(state.join(DIR)).unwrap();
    std::fs::set_permissions(state.join(DIR), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, file(&state, FILE)).unwrap();
    assert!(append(&state, &usage(T0, None, 1.0)).is_err());
    assert!(read(&state).is_err());
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "");

    // The folder as a link.
    let (d2, state2) = self::state();
    let dir = d2.path().join("dir");
    std::fs::create_dir(&dir).unwrap();
    std::os::unix::fs::symlink(&dir, state2.join(DIR)).unwrap();
    assert!(append(&state2, &usage(T0, None, 1.0)).is_err());
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
}

/// A `switch` line written before vr-ide's away mode was removed carries `"away":true`: it still
/// reads as that switch, not as a skipped line.
#[test]
fn an_old_switch_line_with_the_away_field_still_reads() {
    use std::io::Write as _;
    let (_d, state) = state();
    append(&state, &usage(T0, Some("work"), 40.0)).unwrap();
    let old = format!(
        "{{\"kind\":\"switch\",\"at\":{},\"tool\":\"claude\",\"from\":\"work\",\"to\":\"home\",\
         \"reason\":\"limit\",\"team\":false,\"away\":true}}\n",
        T0 + 60
    );
    std::fs::OpenOptions::new()
        .append(true)
        .open(file(&state, FILE))
        .unwrap()
        .write_all(old.as_bytes())
        .unwrap();
    let log = read(&state).unwrap();
    assert_eq!(log.skipped, 0, "{:?}", log.events);
    assert_eq!(
        log.events,
        [
            usage(T0, Some("work"), 40.0),
            switch(T0 + 60, Some("work"), Some("home"), Reason::Limit),
        ]
    );
}
