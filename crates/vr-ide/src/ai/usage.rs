//! claude's usage and conversation id through its statusLine (AC-3, SEC-22..SEC-25, SEC-39).
//!
//! A claude session vr-ide starts gets `--settings <state>/ai-usage/<stem>.json`, a file holding
//! only `{"statusLine":{"type":"command","command":"'<exe>' --ai-statusline '<report>'"}}`.
//! claude runs that command through its shell (D2: the single quoting is the control) with its
//! status JSON on stdin; the helper ([`run_helper`]) keeps a bounded, validated copy of a few
//! fields in `<stem>.report` and prints a short status line for claude to show. vr-ide reads the
//! report on its refresh ([`Poll`]), validating every field again: the agent can write the file.
//!
//! The status JSON as claude 2.1.332 documents it for statusLine commands (fields used here):
//! `{"session_id": "<uuid>", "model": {"display_name": "Opus 5.5"}, "rate_limits":
//! {"five_hour": {"used_percentage": 63, "resets_at": <unix seconds>}, "seven_day": {...}}}`;
//! `rate_limits` and each window are optional (subscribers only, after the first answer).
//!
//! codex (AC-8, SEC-32) has no status command; its conversation id comes through its `notify`
//! program instead. Found in the binary of codex 0.144.1 (`@openai/codex-linux-x64`, not run):
//! the config key `notify` (an argv array, settable per run with `-c notify=<TOML>`; "the value
//! portion is parsed as TOML") is run by `hooks/src/legacy_notify.rs` after each finished turn
//! with one more argument, the JSON `{"type":"agent-turn-complete","thread-id":"<uuid>",
//! "turn-id":…,"cwd":…,"client":…,"input-messages":[…],"last-assistant-message":…}`.
//! `thread-id` is what `codex resume [SESSION_ID]` takes ("Conversation/session id (UUID)").
//! A codex session vr-ide starts gets `-c notify=["<exe>","--ai-codex-notify","<report>"]`
//! (built by the TOML serializer, run by codex without a shell); [`codex_helper`] keeps the
//! thread id alone, validated, as the report's `session_id`. No usage numbers come this way, and
//! no id before the first turn ends. codex's own files are never read.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;
use serde_json::{Map, Value, json};

use crate::cli::{AI_CODEX_NOTIFY_FLAG, AI_ROOTS_HOOK, AI_STATUSLINE_FLAG};

/// The folder under the state folder holding every session's settings and report.
pub const DIR: &str = "ai-usage";
/// Status JSON larger than this is ignored (SEC-23).
pub const MAX_STATUS: usize = 64 * 1024;
/// A codex notify payload larger than this is ignored. It carries the turn's messages, so it is
/// allowed more than the status JSON. Linux caps one argument at 128 KiB (`MAX_ARG_STRLEN`):
/// after a larger turn (a big paste) codex cannot start the helper at all (E2BIG), and that turn
/// reports no id — an earlier or later turn's report still gives it.
pub const MAX_NOTIFY: usize = 256 * 1024;
/// A report larger than this is ignored (SEC-25); the helper writes a few hundred bytes.
pub const MAX_REPORT: u64 = 4096;
/// The helper gives up on stdin after this long (SEC-23).
pub const HELPER_DEADLINE: Duration = Duration::from_secs(2);
/// A report is read at most this often per session (SEC-25).
pub const READ_GAP: Duration = Duration::from_secs(1);
/// At most this many names are looked at by the startup sweep (SEC-39).
pub const SWEEP_LIMIT: usize = 1000;
/// A dead-looking window's files stay this long (seconds) after their last change: the pid may
/// belong to another pid namespace or host sharing the state folder.
pub const SWEEP_AGE: i64 = 86_400;
/// A report is looked at (`lstat`) at most this often per session (SEC-39).
pub const STAT_GAP: Duration = Duration::from_millis(250);

const MODEL_MAX: usize = 64;
const LINE_MAX: usize = 120;
/// A `resets_at` later than now + 35 days is dropped (SEC-25); one in the past, however long
/// ago, means the window has started again ([`Window::at`], BASE-53).
const RESET_FUTURE: i64 = 35 * 86_400;
const SETTINGS_EXT: &str = ".json";
const REPORT_EXT: &str = ".report";
const TEMP_MARK: &str = ".tmp";

/// One usage window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// Finite, 0..=1000.
    pub used_percentage: f64,
    /// Unix seconds, within the accepted range.
    pub resets_at: Option<i64>,
}

/// What a report says; every field already validated.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    /// A canonical lowercase UUID ([`valid_session_id`]).
    pub session_id: Option<String>,
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
    /// Sanitised, at most 64 characters.
    pub model: Option<String>,
}

impl Window {
    /// The window as it stands at `now` (unix seconds, wall clock): once its reset has passed it
    /// has started again, nothing used and its next reset not known. A report or a stored
    /// record is read this way, so a used-up window never outlives its reset (A6).
    pub fn at(self, now: i64) -> Window {
        if self.resets_at.is_some_and(|t| t <= now) {
            Window {
                used_percentage: 0.0,
                resets_at: None,
            }
        } else {
            self
        }
    }
}

impl Usage {
    /// The report as it stands at `now`: each window through [`Window::at`].
    pub fn at(&self, now: i64) -> Usage {
        Usage {
            five_hour: self.five_hour.map(|w| w.at(now)),
            seven_day: self.seven_day.map(|w| w.at(now)),
            ..self.clone()
        }
    }
}

/// SEC-24: a session id is a canonical lowercase UUID, so it can never read as an option when
/// it is passed on as an argument.
pub fn valid_session_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, &c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(&c),
        })
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

pub fn parse_status(json: &[u8]) -> Option<Usage> {
    parse_status_at(json, now_secs())
}

/// The kept fields of status JSON (or of a report, which has the same shape), checked against
/// `now` (unix seconds). `None`: too big, not JSON, or not an object.
pub fn parse_status_at(json: &[u8], now: i64) -> Option<Usage> {
    if json.len() > MAX_STATUS {
        return None;
    }
    let v: Value = serde_json::from_slice(json).ok()?;
    let o = v.as_object()?;
    let session_id = o
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|s| valid_session_id(s))
        .map(str::to_owned);
    let model = o
        .get("model")
        .and_then(|m| m.get("display_name"))
        .and_then(Value::as_str)
        .map(clean_model)
        .filter(|m| !m.is_empty());
    let limits = o.get("rate_limits");
    let window = |key: &str| {
        limits
            .and_then(|l| l.get(key))
            .and_then(|w| parse_window(w, now))
    };
    Some(Usage {
        session_id,
        five_hour: window("five_hour"),
        seven_day: window("seven_day"),
        model,
    })
}

fn clean_model(name: &str) -> String {
    crate::ui::safe_text::sanitize(name.trim())
        .chars()
        .take(MODEL_MAX)
        .collect()
}

/// One window of a report (or of the last usage kept per account, read against its `as_of`).
pub(super) fn parse_window(w: &Value, now: i64) -> Option<Window> {
    let used_percentage = w
        .get("used_percentage")?
        .as_f64()
        .filter(|p| p.is_finite())?
        .clamp(0.0, 1000.0);
    let resets_at = w
        .get("resets_at")
        .and_then(reset_time)
        .filter(|t| *t <= now + RESET_FUTURE);
    // A reset in the past, however long ago, has happened (BASE-53).
    Some(
        Window {
            used_percentage,
            resets_at,
        }
        .at(now),
    )
}

/// Unix seconds (an integer or a fraction) or an RFC 3339 time.
fn reset_time(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64()
                .filter(|f| f.is_finite() && f.abs() < 1e12)
                // In range by the filter; the fraction of a second is dropped.
                .map(|f| f.trunc() as i64)
        }),
        Value::String(s) => rfc3339(s),
        _ => None,
    }
}

/// `YYYY-MM-DDTHH:MM:SS[.frac](Z|±HH:MM)` → unix seconds.
fn rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if !(20..=40).contains(&b.len()) {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        let digits = b.get(from..to)?;
        if !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(digits).ok()?.parse().ok()
    };
    let at = |i: usize, set: &[u8]| b.get(i).is_some_and(|c| set.contains(c));
    if !(at(4, b"-") && at(7, b"-") && at(10, b"Tt") && at(13, b":") && at(16, b":")) {
        return None;
    }
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let from = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == from {
            return None;
        }
    }
    let offset = match b.get(i)? {
        b'Z' | b'z' if i + 1 == b.len() => 0,
        sign @ (b'+' | b'-') if i + 6 == b.len() && at(i + 3, b":") => {
            let (h, m) = (num(i + 1, i + 3)?, num(i + 4, i + 6)?);
            if h > 23 || m > 59 {
                return None;
            }
            let o = h * 3600 + m * 60;
            if *sign == b'-' { -o } else { o }
        }
        _ => return None,
    };
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's `days_from_civil`).
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Year, month, day of a day count since 1970-01-01 (H. Hinnant's `civil_from_days`).
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

// ---- display (AC-4) -------------------------------------------------------------------------

/// From this percent a window is nearly used up: warning colour in the tab, one notice.
pub const WARN_PERCENT: f64 = 90.0;

/// How long the notice of a window at [`WARN_PERCENT`] stays (B2): the tab keeps showing the
/// live percent in the warning colour, so the notice is news, not a standing message.
pub const USAGE_WARN_TTL: Duration = Duration::from_secs(15);

const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The whole-number part, so a shown `90%` always comes with the warning.
pub(super) fn shown(pct: f64) -> u32 {
    // Finite and within 0..=1000 by `parse_window`.
    pct.floor() as u32
}

/// The tab label's usage suffix (AC-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suffix {
    /// ` 5h 42% wk 87%`: each known window with its short name, leading space included.
    pub text: String,
    /// The part in the warning colour (char offset in `text`, chars): the windows at
    /// [`WARN_PERCENT`] or more, name and percent.
    pub warn: Option<(usize, usize)>,
}

/// The tab label's suffix: every known window as `<name> <percent>%`, the 5-hour one first
/// (`names`: the catalog's short names of the 5-hour and weekly windows). `None` while no
/// window is known.
pub fn usage_suffix(u: &Usage, names: [&str; 2]) -> Option<Suffix> {
    suffix_of(u, names)
}

/// The suffix of a narrow tab bar: ` 63/41%` for both windows (5-hour first, as in the full
/// form), ` 63%` for the 5-hour one alone; the weekly one alone keeps its name (` wk 41%`).
/// The whole text warns when a window is at [`WARN_PERCENT`] or more.
pub fn compact_suffix(u: &Usage, names: [&str; 2]) -> Option<Suffix> {
    let (Some(f), Some(w)) = (u.five_hour, u.seven_day) else {
        return match (u.five_hour, u.seven_day) {
            (Some(f), None) => {
                let text = format!(" {}%", shown(f.used_percentage));
                let warn = (f.used_percentage >= WARN_PERCENT).then(|| (1, text.len() - 1));
                Some(Suffix { text, warn })
            }
            _ => suffix_of(u, names),
        };
    };
    let text = format!(
        " {}/{}%",
        shown(f.used_percentage),
        shown(w.used_percentage)
    );
    let warns = f.used_percentage.max(w.used_percentage) >= WARN_PERCENT;
    let warn = warns.then(|| (1, text.len() - 1));
    Some(Suffix { text, warn })
}

/// The narrowest suffix (D97 as amended): the window nearer its limit alone, the 5-hour one on
/// a tie: bare as ` 63%`, the weekly one with its one-letter `mark` as ` 91%w`. It warns only
/// for the window it shows; the tab carries a warning of the other one with its `!` (D39).
pub fn one_window_suffix(u: &Usage, mark: &str) -> Option<Suffix> {
    let (w, mark) = match (u.five_hour, u.seven_day) {
        (Some(f), Some(w)) if shown(w.used_percentage) > shown(f.used_percentage) => (w, mark),
        (Some(f), _) => (f, ""),
        (None, Some(w)) => (w, mark),
        (None, None) => return None,
    };
    let text = format!(" {}%{mark}", shown(w.used_percentage));
    let warn = (w.used_percentage >= WARN_PERCENT).then(|| (1, text.chars().count() - 1));
    Some(Suffix { text, warn })
}

/// True when any known window is at [`WARN_PERCENT`] or more.
pub fn any_warns(u: &Usage) -> bool {
    [u.five_hour, u.seven_day]
        .into_iter()
        .flatten()
        .any(|w| w.used_percentage >= WARN_PERCENT)
}

fn suffix_of(u: &Usage, names: [&str; 2]) -> Option<Suffix> {
    let mut text = String::new();
    let mut warn: Option<(usize, usize)> = None;
    for (name, w) in names.into_iter().zip([u.five_hour, u.seven_day]) {
        let Some(w) = w else {
            continue;
        };
        text.push(' ');
        let at = text.chars().count();
        text.push_str(&format!("{name} {}%", shown(w.used_percentage)));
        if w.used_percentage >= WARN_PERCENT {
            let end = text.chars().count();
            let start = warn.map_or(at, |(s, _)| s);
            warn = Some((start, end - start));
        }
    }
    (!text.is_empty()).then_some(Suffix { text, warn })
}

/// Every pass of the loop: a session's report, and the last report kept per account, whose
/// window has reached its reset is read again as it stands now ([`Usage::at`]): the tab and its
/// menu stop showing the used-up window without waiting for the tool's next report. True when
/// one changed.
pub(crate) fn roll_over(app: &mut crate::app::App, now: i64) -> bool {
    let mut changed = false;
    let mut roll = |u: &mut Usage| {
        let fresh = u.at(now);
        if fresh != *u {
            *u = fresh;
            changed = true;
        }
    };
    // A "used 9x% of its limit" warning is untrue once that window's reset passed (A4a QC).
    let mut untrue = Vec::new();
    for s in &mut app.ai.sessions {
        if let Some(u) = &mut s.usage {
            roll(u);
        }
        s.high_warned.shown.retain(|(t, text)| {
            let keep = *t > now;
            if !keep {
                untrue.push(text.clone());
            }
            keep
        });
    }
    for u in app.ai.account_usage.values_mut() {
        roll(u);
    }
    if !untrue.is_empty() {
        let before = app.notices.len();
        app.notices.retain(|n| !untrue.contains(&n.text));
        changed |= app.notices.len() != before;
    }
    changed
}

/// A reset time as local time (D26, D30): `15:00`, or `Dec 3 15:00` a day or more away; with
/// ` UTC` when the local zone could not be read.
pub fn reset_clock(at: i64, now: i64, zone: &super::limits::Zone) -> String {
    let local = at + zone.offset(at);
    let hm = local.rem_euclid(86_400);
    let mut clock = format!("{:02}:{:02}", hm / 3600, hm % 3600 / 60);
    if !zone.known {
        clock.push_str(" UTC");
    }
    if at - now < 86_400 {
        return clock;
    }
    let (_, month, day) = civil_from_days(local.div_euclid(86_400));
    let name = usize::try_from(month - 1)
        .ok()
        .and_then(|m| MONTH_NAMES.get(m))
        .unwrap_or(&"");
    format!("{name} {day} {clock}")
}

/// `claude@work`, or the tool alone on its default account; never screen text.
pub fn account_name(tool: &str, account: Option<&str>) -> String {
    account.map_or_else(|| tool.to_string(), |a| format!("{tool}@{a}"))
}

/// What `/ai usage` says: `claude@work: 5-hour 63% (resets 15:00) · weekly 41% (resets Dec 3
/// 15:00)`; a window the tool did not report says so.
pub fn usage_text(who: &str, u: &Usage, now: i64, zone: &super::limits::Zone) -> String {
    format!("{who}: {}", window_texts(u, now, zone).join(" · "))
}

/// Only claude reports usage windows (its statusLine); codex reports its id alone.
pub fn reports_usage(tool: &str) -> bool {
    tool == "claude"
}

/// Each window as `/ai usage` names it: `5-hour 63% (resets 15:00)`, `weekly not reported`.
pub fn window_texts(u: &Usage, now: i64, zone: &super::limits::Zone) -> Vec<String> {
    [("5-hour", u.five_hour), ("weekly", u.seven_day)]
        .into_iter()
        .map(|(name, w)| match w {
            Some(w) => {
                let reset = w
                    .resets_at
                    .map(|t| format!(" (resets {})", reset_clock(t, now, zone)))
                    .unwrap_or_default();
                format!("{name} {}%{reset}", shown(w.used_percentage))
            }
            None => format!("{name} not reported"),
        })
        .collect()
}

/// `/ai usage`: the active session's windows, reset times and account, as an info notice.
pub fn show(app: &mut crate::app::App, rest: &str) -> Result<(), String> {
    if !rest.trim().is_empty() {
        return Err("/ai usage takes no argument".into());
    }
    let s = app
        .ai
        .active_session()
        .ok_or("/ai usage: no AI session is active")?;
    let who = account_name(&s.tool, s.account.as_deref());
    if !reports_usage(&s.tool) {
        return Err(format!("/ai usage: {} does not report usage", s.tool));
    }
    let u = s
        .usage
        .as_ref()
        .filter(|u| u.five_hour.is_some() || u.seven_day.is_some())
        .ok_or_else(|| format!("/ai usage: no usage reported yet for {who}"))?;
    let now = now_secs();
    let text = usage_text(&who, &u.at(now), now, super::limits::Zone::local());
    app.info(text);
    Ok(())
}

/// The windows a session already warned about (AC-4): per window, the reset time of the one
/// warned last (`Some(None)`: warned, its reset not known); and the warnings still on screen
/// with the reset that makes them untrue, cleared by [`roll_over`] once it passes.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Warned {
    seen: [Option<Option<i64>>; 2],
    shown: Vec<(i64, String)>,
}

impl Warned {
    /// True when window `k` ending at `resets_at` was not warned about yet; records it. A
    /// report without a reset time is taken as the window already seen.
    fn first(&mut self, k: usize, resets_at: Option<i64>) -> bool {
        match self.seen[k] {
            Some(seen) if seen.is_none() || resets_at.is_none() || seen == resets_at => {
                if seen.is_none() {
                    self.seen[k] = Some(resets_at);
                }
                false
            }
            _ => {
                self.seen[k] = Some(resets_at);
                true
            }
        }
    }

    /// Nothing warned about yet (a new run's account, D36).
    pub fn none(&self) -> bool {
        self.seen == [None, None]
    }

    /// The session moved to another account (D36): its windows start unwarned, while the
    /// warnings shown for the account left still go once their reset passes.
    pub fn new_account(&mut self) {
        self.seen = [None, None];
    }
}

/// After a new report of session `i`: one warning per window that reached [`WARN_PERCENT`],
/// once per window (a new reset time is a new window). `now` is the wall clock for the reset
/// times, `at` the loop's clock the notices expire on (the one `background_pass` is given).
pub(crate) fn warn_high(app: &mut crate::app::App, i: usize, now: i64, at: Instant) {
    let Some(s) = app.ai.sessions.get_mut(i) else {
        return;
    };
    let Some(u) = s.usage.as_ref().map(|u| u.at(now)) else {
        return;
    };
    let who = account_name(&s.tool, s.account.as_deref());
    let mut texts = Vec::new();
    for (k, (name, w)) in [("5-hour", u.five_hour), ("weekly", u.seven_day)]
        .into_iter()
        .enumerate()
    {
        let Some(w) = w.filter(|w| w.used_percentage >= WARN_PERCENT) else {
            continue;
        };
        if !s.high_warned.first(k, w.resets_at) {
            continue;
        }
        let reset = w
            .resets_at
            .map(|t| {
                format!(
                    " (resets {})",
                    reset_clock(t, now, super::limits::Zone::local())
                )
            })
            .unwrap_or_default();
        let text = format!(
            "{who} used {}% of its {name} limit{reset}",
            shown(w.used_percentage)
        );
        if let Some(t) = w.resets_at {
            s.high_warned.shown.push((t, text.clone()));
        }
        texts.push(text);
    }
    // Timed (B2): a warning without one stayed until Escape, which the AI pane hands to the
    // tool, so it outlived the window it spoke of (a weekly one for days).
    for text in texts {
        app.push_notice(crate::app::Notice {
            level: crate::app::NoticeLevel::Warning,
            text,
            expires: Some(at + USAGE_WARN_TTL),
            until_next: false,
            detail: None,
        });
    }
}

/// The line the helper prints for claude: `Opus 5.5 · 5h 63%`, from the kept fields only.
pub fn status_line(u: &Usage) -> String {
    let mut parts = Vec::new();
    if let Some(m) = &u.model {
        parts.push(m.clone());
    }
    if let Some(w) = &u.five_hour {
        // Floored like the tab and the notices: 89.6 % is not 90 % yet.
        parts.push(format!("5h {}%", shown(w.used_percentage)));
    }
    parts
        .join(" · ")
        .chars()
        .filter(|c| !c.is_control())
        .take(LINE_MAX)
        .collect()
}

/// The report: the status JSON shape holding the kept fields only.
fn report_json(u: &Usage) -> Vec<u8> {
    let mut o = Map::new();
    if let Some(id) = &u.session_id {
        o.insert("session_id".into(), json!(id));
    }
    if let Some(m) = &u.model {
        o.insert("model".into(), json!({ "display_name": m }));
    }
    let mut limits = Map::new();
    for (key, w) in [("five_hour", &u.five_hour), ("seven_day", &u.seven_day)] {
        if let Some(w) = w {
            limits.insert(
                key.into(),
                json!({ "used_percentage": w.used_percentage, "resets_at": w.resets_at }),
            );
        }
    }
    if !limits.is_empty() {
        o.insert("rate_limits".into(), Value::Object(limits));
    }
    serde_json::to_vec(&Value::Object(o)).unwrap_or_default()
}

/// Writes `u` as the report at `path` (SEC-23): a private temp file in the same folder, fsync,
/// rename over it (a symlink there is replaced, never followed). `path` must pass the helper's
/// rules ([`open_report_dir`]).
pub fn write_report(path: &Path, u: &Usage) -> io::Result<()> {
    let (dir, name) = open_report_dir(path)?;
    write_at(&dir, &name, &report_json(u))
}

pub(crate) fn write_at(dir: &OwnedFd, name: &str, body: &[u8]) -> io::Result<()> {
    let tmp = format!("{name}{TEMP_MARK}{}", std::process::id());
    let _ = rustix::fs::unlinkat(dir, tmp.as_str(), AtFlags::empty());
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(dir, tmp.as_str(), flags, Mode::RUSR | Mode::WUSR)?;
    let mut f = File::from(fd);
    let res = f
        .write_all(body)
        .and_then(|()| f.sync_all())
        .and_then(|()| rustix::fs::renameat(dir, tmp.as_str(), dir, name).map_err(io::Error::from));
    if res.is_err() {
        let _ = rustix::fs::unlinkat(dir, tmp.as_str(), AtFlags::empty());
    }
    res
}

/// The settings file of an open session, read and replaced in place by away mode (AW-1): `path`
/// must be `<state>/ai-usage/<stem>.json` in the private folder and still a regular file (a
/// closed session's file is never made again). `edit` gets its JSON and returns the new one, or
/// `None` to leave it as it is. True when the file was written.
pub(crate) fn rewrite_settings(
    path: &Path,
    edit: impl FnOnce(&Value) -> Option<Value>,
) -> io::Result<bool> {
    let refused = || io::Error::from(io::ErrorKind::PermissionDenied);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(refused)?;
    let stem = name.strip_suffix(SETTINGS_EXT).ok_or_else(refused)?;
    let parent = path.parent().ok_or_else(refused)?;
    if !path.is_absolute()
        || !is_stem(stem)
        || parent.file_name().and_then(|n| n.to_str()) != Some(DIR)
    {
        return Err(refused());
    }
    let dir = open_private_dir(parent)?;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let fd = rustix::fs::openat(&dir, name, flags, Mode::empty())?;
    if FileType::from_raw_mode(rustix::fs::fstat(&fd)?.st_mode) != FileType::RegularFile {
        return Err(refused());
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .take(MAX_STATUS as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_STATUS {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let current: Value =
        serde_json::from_slice(&bytes).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    let Some(next) = edit(&current) else {
        return Ok(false);
    };
    write_at(&dir, name, next.to_string().as_bytes())?;
    Ok(true)
}

/// Replaces an open session's roots file (P4-6) with `body`, atomically: `path` must be
/// `<state>/ai-usage/<stem>.roots` in the private folder, and the session's settings file must
/// still be there (a closed session's roots file is never made again).
pub(crate) fn rewrite_roots(path: &Path, body: &[u8]) -> io::Result<()> {
    let refused = || io::Error::from(io::ErrorKind::PermissionDenied);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(refused)?;
    let stem = name
        .strip_suffix(super::roots::ROOTS_EXT)
        .ok_or_else(refused)?;
    let parent = path.parent().ok_or_else(refused)?;
    if !path.is_absolute()
        || !is_stem(stem)
        || parent.file_name().and_then(|n| n.to_str()) != Some(DIR)
    {
        return Err(refused());
    }
    let dir = open_private_dir(parent)?;
    let settings = rustix::fs::statat(
        &dir,
        format!("{stem}{SETTINGS_EXT}").as_str(),
        AtFlags::SYMLINK_NOFOLLOW,
    )?;
    if FileType::from_raw_mode(settings.st_mode) != FileType::RegularFile {
        return Err(refused());
    }
    write_at(&dir, name, body)
}

/// Writes the report of a session whose settings file was there when the helper started; when
/// the session closed meanwhile (its settings file is gone), the report is taken back so none
/// outlives its session.
pub(crate) fn commit_report(dir: &OwnedFd, name: &str, body: &[u8]) -> io::Result<()> {
    write_at(dir, name, body)?;
    let settings = format!("{}{SETTINGS_EXT}", stem_of(name));
    if rustix::fs::statat(dir, settings.as_str(), AtFlags::SYMLINK_NOFOLLOW).is_err() {
        let _ = rustix::fs::unlinkat(dir, name, AtFlags::empty());
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(())
}

/// SEC-23: the report path is absolute, its name `<pid>-<n>-<32 hex>.report`, its folder a real
/// folder named `ai-usage` owned by this user without group / other bits, and the session's
/// settings file is still there (a session that closed gets no new report). Returns the folder,
/// opened without following a link, and the file name.
fn open_report_dir(path: &Path) -> io::Result<(OwnedFd, String)> {
    let refused = || io::Error::from(io::ErrorKind::PermissionDenied);
    if !path.is_absolute() {
        return Err(refused());
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(refused)?;
    let stem = name.strip_suffix(REPORT_EXT).ok_or_else(refused)?;
    if !is_stem(stem) {
        return Err(refused());
    }
    let parent = path.parent().ok_or_else(refused)?;
    if parent.file_name().and_then(|n| n.to_str()) != Some(DIR) {
        return Err(refused());
    }
    let dir = open_private_dir(parent)?;
    let settings = rustix::fs::statat(
        &dir,
        format!("{stem}{SETTINGS_EXT}").as_str(),
        AtFlags::SYMLINK_NOFOLLOW,
    )?;
    if FileType::from_raw_mode(settings.st_mode) != FileType::RegularFile {
        return Err(refused());
    }
    Ok((dir, name.to_string()))
}

/// A real folder (not a link) owned by this user with no group / other bits.
fn open_private_dir(dir: &Path) -> io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::open(dir, flags, Mode::empty())?;
    let st = rustix::fs::fstat(&fd)?;
    if st.st_uid != rustix::process::geteuid().as_raw() || st.st_mode & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(fd)
}

/// `<digits>-<digits>-<32 lowercase hex>`.
fn is_stem(s: &str) -> bool {
    let mut parts = s.split('-');
    let digits = |p: Option<&str>, max: usize| {
        p.is_some_and(|p| !p.is_empty() && p.len() <= max && p.bytes().all(|c| c.is_ascii_digit()))
    };
    digits(parts.next(), 10)
        && digits(parts.next(), 20)
        && parts.next().is_some_and(|h| {
            h.len() == 32 && h.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        })
        && parts.next().is_none()
}

pub fn read_report(path: &Path) -> Option<Usage> {
    read_report_at(path, now_secs())
}

/// SEC-25: opened without following a link and without blocking (a FIFO), a regular file of
/// this user of at most 4 KiB, every field validated again.
pub fn read_report_at(path: &Path, now: i64) -> Option<Usage> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = rustix::fs::open(path, flags, Mode::empty()).ok()?;
    let st = rustix::fs::fstat(&fd).ok()?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile
        || st.st_uid != rustix::process::geteuid().as_raw()
        || u64::try_from(st.st_size).map_or(true, |n| n > MAX_REPORT)
    {
        return None;
    }
    let mut buf = Vec::new();
    File::from(fd)
        .take(MAX_REPORT + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_REPORT {
        return None;
    }
    // A tool may report a window again after its reset (an idle run): it reads as reset.
    parse_status_at(&buf, now).map(|u| u.at(now))
}

/// `vr-ide --ai-statusline <report>` (SEC-23): runs before anything else in `main`, touches
/// no file but the report, prints nothing on bad input. Always exit code 0.
pub fn run_helper(report: &Path) -> i32 {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    helper(
        report,
        stdin.as_fd(),
        &mut out,
        Instant::now() + HELPER_DEADLINE,
        now_secs(),
    );
    let _ = out.flush();
    0
}

pub(crate) fn helper(
    report: &Path,
    input: BorrowedFd<'_>,
    out: &mut dyn Write,
    deadline: Instant,
    now: i64,
) {
    let Ok((dir, name)) = open_report_dir(report) else {
        return;
    };
    let Some(bytes) = read_bounded(input, MAX_STATUS, deadline) else {
        return;
    };
    let Some(u) = parse_status_at(&bytes, now) else {
        return;
    };
    if commit_report(&dir, &name, &report_json(&u)).is_err() {
        return;
    }
    let line = status_line(&u);
    if !line.is_empty() {
        let _ = writeln!(out, "{line}");
    }
}

/// The thread id of a codex notify payload (AC-8, SEC-32): only an `agent-turn-complete` event
/// with a canonical lowercase UUID ([`valid_session_id`]); every other field is skipped unread.
pub fn parse_codex_notify(payload: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Notify {
        #[serde(rename = "type")]
        kind: String,
        #[serde(rename = "thread-id")]
        thread_id: String,
    }
    if payload.len() > MAX_NOTIFY {
        return None;
    }
    let n: Notify = serde_json::from_str(payload).ok()?;
    (n.kind == "agent-turn-complete" && valid_session_id(&n.thread_id)).then_some(n.thread_id)
}

/// `vr-ide --ai-codex-notify <report> <json>` (SEC-32, rules of SEC-23): run by codex after a
/// turn, before anything else in `main`; touches no file but the report, prints nothing.
/// Always exit code 0.
pub fn run_codex_notify(report: &Path, payload: &OsStr) -> i32 {
    codex_helper(report, payload);
    0
}

pub(crate) fn codex_helper(report: &Path, payload: &OsStr) {
    let Ok((dir, name)) = open_report_dir(report) else {
        return;
    };
    let Some(id) = payload.to_str().and_then(parse_codex_notify) else {
        return;
    };
    let u = Usage {
        session_id: Some(id),
        ..Usage::default()
    };
    let _ = commit_report(&dir, &name, &report_json(&u));
}

/// Everything until end of input, or `None` past `limit` bytes or `deadline`.
pub(crate) fn read_bounded(fd: BorrowedFd<'_>, limit: usize, deadline: Instant) -> Option<Vec<u8>> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        if left.is_zero() {
            return None;
        }
        let timeout = Timespec {
            tv_sec: i64::try_from(left.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(left.subsec_nanos()),
        };
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => return None,
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => return None,
        }
        match rustix::io::read(fd, &mut chunk) {
            Ok(0) => return Some(buf),
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > limit {
                    return None;
                }
            }
            Err(Errno::INTR | Errno::AGAIN) => {}
            Err(_) => return None,
        }
    }
}

/// POSIX single quoting: the shell gives `s` back as one word, whatever it holds.
pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// A session's settings and report files; dropping this removes both (the session closed or
/// started again with new ones). For codex the settings file is only the marker the helper
/// checks: the session is still open.
#[derive(Debug)]
pub struct SessionFiles {
    pub settings: PathBuf,
    pub report: PathBuf,
    /// The argv items naming the channel, put before the tool's own arguments: claude
    /// `--settings <settings>`, codex `-c notify=[…]`.
    pub args: Vec<OsString>,
    /// The workspace grant's roots file (P4-6); `None`: no grant.
    pub roots: Option<super::roots::RootsFile>,
    /// A grant was asked for and its roots file could not be made: the session starts
    /// without it.
    pub grant_failed: bool,
    /// A native leader's overrides snapshot (M7b, AC-M12), the one file its settings allow it
    /// to read; removed with the session's other files.
    pub overrides: Option<crate::orch::mon_override::SnapshotFile>,
    /// The run is a team run ("AI: Start Team", `--plugin-dir <snapshot>`): away mode tells it
    /// the plugin's hang-up and return commands (AW-4, D195).
    pub team_run: bool,
}

impl Drop for SessionFiles {
    fn drop(&mut self) {
        // remove_file never follows a link.
        let _ = std::fs::remove_file(&self.settings);
        let _ = std::fs::remove_file(&self.report);
    }
}

/// A path that goes into the statusLine command: valid UTF-8, absolute, without control
/// characters or backslashes (some shells read `\` inside single quotes).
fn command_path(p: &Path) -> Result<&str, &'static str> {
    p.to_str()
        .filter(|s| p.is_absolute() && !s.chars().any(|c| c.is_control() || c == '\\'))
        .ok_or("vr-ide path unusable")
}

/// The program a session's tool reports through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    /// claude's statusLine command, run through its shell.
    StatusLine,
    /// codex's `notify` program, run as argv.
    Notify,
}

/// SEC-22: makes `<state>/ai-usage/` (0700, real folder of this user) and a new settings file
/// in it naming `exe` as the statusLine helper. `exe` must be an absolute, existing regular
/// file, not one replaced since start (` (deleted)`).
pub fn prepare(state: &Path, exe: &Path) -> Result<SessionFiles, &'static str> {
    prepare_claude(state, exe, &[], &[])
}

/// [`prepare`] for a claude session, the one settings file vr-ide writes for it:
/// - a team leader with the native tools (P2-9, SEC-O9) also allows exactly `allow`
///   (`permissions.allow`), written by code, never from settings;
/// - `plugins_off` (D118-6, AC-T9): the account's own ai-dev-team installs
///   (`ai-dev-team@<marketplace>`), each written `false` in `enabledPlugins` so only vr-ide's
///   `--plugin-dir` copy loads. A key of another shape is left out: one invalid value makes
///   claude ignore the whole file (P4-S1 (b)).
pub fn prepare_claude(
    state: &Path,
    exe: &Path,
    allow: &[&str],
    plugins_off: &[String],
) -> Result<SessionFiles, &'static str> {
    prepare_claude_granted(state, exe, allow, plugins_off, None)
}

/// [`prepare_claude`] with the workspace grant (P4-6) when `roots` is given: a roots file
/// holding it next to the settings file, `Read`/`Edit` allows for its roots
/// ([`super::roots::allow_rules`]) and the PreToolUse hook `'<exe>' hook-roots '<roots file>'`
/// in the same settings file. A roots file that cannot be made leaves all three out
/// (`grant_failed`).
pub fn prepare_claude_granted(
    state: &Path,
    exe: &Path,
    allow: &[&str],
    plugins_off: &[String],
    roots: Option<&super::roots::Grant>,
) -> Result<SessionFiles, &'static str> {
    prepare_channel(
        state,
        exe,
        Channel::StatusLine,
        allow,
        &[],
        plugins_off,
        roots,
    )
}

/// A path as a claude permission rule pattern names it: absolute, UTF-8, no control, glob,
/// escape, brace or parenthesis characters (it would widen or break the rule); written `/<path>`
/// (`//abs`, as [`super::roots::allow_rules`] does). `#` and `!` stay allowed: a gitignore-style
/// pattern gives them a meaning only at its start, and this one always starts with `//`.
fn rule_path(p: &Path) -> Option<String> {
    let text = p.to_str()?;
    let usable = p.is_absolute()
        && text != "/"
        && !text
            .chars()
            .any(|c| c.is_control() || "*?[]\\{}()".contains(c));
    usable.then(|| format!("/{}", text.trim_end_matches('/')))
}

/// [`prepare_claude`] for a native team leader (P2-9 SEC-O9, M7b AC-M12 SEC-M7): its settings
/// allow exactly the team server's tools plus `Read(<snapshot>)` when it has an overrides
/// snapshot, and deny `Edit` and `Write` under `<state>/team/**`, where vr-ide keeps the
/// overrides, their index and the team state; no workspace grant (D142). The snapshot goes with
/// the returned files. A state or snapshot path a rule cannot name refuses the whole file (the
/// leader then starts on the prose path), never a settings file without the deny.
pub fn prepare_leader(
    state: &Path,
    exe: &Path,
    plugins_off: &[String],
    overrides: Option<crate::orch::mon_override::SnapshotFile>,
) -> Result<SessionFiles, &'static str> {
    let team = rule_path(&state.join(crate::orch::mon_override::TEAM_DIR))
        .ok_or("state folder path unusable")?;
    let read = match &overrides {
        Some(s) => Some(format!(
            "Read({})",
            rule_path(s.path()).ok_or("run folder path unusable")?
        )),
        None => None,
    };
    let mut allow = vec![super::spawn::TEAM_ALLOW];
    allow.extend(read.as_deref());
    let deny = [format!("Edit({team}/**)"), format!("Write({team}/**)")];
    let mut files = prepare_channel(
        state,
        exe,
        Channel::StatusLine,
        &allow,
        &deny,
        plugins_off,
        None,
    )?;
    files.overrides = overrides;
    Ok(files)
}

/// SEC-32: the files of a codex session and `-c notify=["<exe>","--ai-codex-notify","<report>"]`,
/// the TOML array written by the serializer; the paths follow the rules of [`prepare`]. This
/// replaces the user's own `notify` setting for that run.
pub fn prepare_codex(state: &Path, exe: &Path) -> Result<SessionFiles, &'static str> {
    prepare_channel(state, exe, Channel::Notify, &[], &[], &[], None)
}

/// `enabledPlugins` with `false` for each of `keys` that is `ai-dev-team@<marketplace>`.
fn plugins_off_value(keys: &[String]) -> Option<Value> {
    let prefix = format!("{}@", super::spawn::PLUGIN_NAME);
    let off: Map<String, Value> = keys
        .iter()
        .filter(|k| {
            k.strip_prefix(&prefix)
                .is_some_and(super::plugin_installs::usable_marketplace)
        })
        .map(|k| (k.clone(), Value::Bool(false)))
        .collect();
    (!off.is_empty()).then_some(Value::Object(off))
}

fn prepare_channel(
    state: &Path,
    exe: &Path,
    channel: Channel,
    allow: &[&str],
    deny: &[String],
    plugins_off: &[String],
    roots: Option<&super::roots::Grant>,
) -> Result<SessionFiles, &'static str> {
    let exe_text = command_path(exe)?;
    if exe_text.ends_with(" (deleted)") || !std::fs::metadata(exe).is_ok_and(|m| m.is_file()) {
        return Err("vr-ide path unusable");
    }
    command_path(state).map_err(|_| "state folder path unusable")?;
    const DIR_UNUSABLE: &str = "usage folder unusable";
    let dir_path = state.join(DIR);
    crate::recovery::create_private_dir(&dir_path).map_err(|_| DIR_UNUSABLE)?;
    // Drops group / other bits, refuses a link or another owner.
    super::accounts::secure(&dir_path).map_err(|_| DIR_UNUSABLE)?;
    let dir = open_private_dir(&dir_path).map_err(|_| DIR_UNUSABLE)?;
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let stem = format!(
        "{}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed),
        random_hex().ok_or("no random bytes")?
    );
    let settings_name = format!("{stem}{SETTINGS_EXT}");
    let report = dir_path.join(format!("{stem}{REPORT_EXT}"));
    let report_text = command_path(&report).map_err(|_| "state folder path unusable")?;
    let settings = dir_path.join(&settings_name);
    // P4-6: the grant's roots file first, so its path can go into the hook command; dropped
    // (and removed) with the files on any later failure.
    let mut grant_failed = false;
    let mut roots_file = None;
    let mut hook = None;
    if let (Channel::StatusLine, Some(list)) = (channel, roots) {
        let name = format!("{stem}{}", super::roots::ROOTS_EXT);
        match super::roots::RootsFile::create(&dir, &dir_path, &name, list) {
            Ok(f) => match command_path(&f.path) {
                Ok(text) => {
                    hook = Some(format!(
                        "{} {AI_ROOTS_HOOK} {}",
                        shell_quote(exe_text),
                        shell_quote(text)
                    ));
                    roots_file = Some(f);
                }
                Err(_) => grant_failed = true,
            },
            Err(_) => grant_failed = true,
        }
    }
    let (body, args) = match channel {
        Channel::StatusLine => {
            let command = format!(
                "{} {AI_STATUSLINE_FLAG} {}",
                shell_quote(exe_text),
                shell_quote(report_text)
            );
            let mut body = json!({ "statusLine": { "type": "command", "command": command } });
            let mut allow: Vec<String> = allow.iter().map(|s| s.to_string()).collect();
            if let (Some(f), Some(hook)) = (&roots_file, &hook) {
                allow.extend(super::roots::allow_rules(&f.start));
                body["hooks"] = json!({ "PreToolUse": [super::roots::hook_entry(hook)] });
            }
            if !allow.is_empty() {
                body["permissions"] = json!({ "allow": allow });
            }
            if !deny.is_empty() {
                body["permissions"]["deny"] = json!(deny);
            }
            if let Some(off) = plugins_off_value(plugins_off) {
                body["enabledPlugins"] = off;
            }
            let args = vec![OsString::from("--settings"), settings.clone().into()];
            (body, args)
        }
        Channel::Notify => {
            let argv = [exe_text, AI_CODEX_NOTIFY_FLAG, report_text];
            let value = toml::Value::Array(
                argv.iter()
                    .map(|s| toml::Value::String(s.to_string()))
                    .collect(),
            );
            let args = vec![OsString::from("-c"), format!("notify={value}").into()];
            (json!({ "notify": argv }), args)
        }
    };
    let body = body.to_string();
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(&dir, settings_name.as_str(), flags, Mode::RUSR | Mode::WUSR)
        .map_err(|_| DIR_UNUSABLE)?;
    let files = SessionFiles {
        settings,
        report,
        args,
        roots: roots_file,
        grant_failed,
        overrides: None,
        team_run: false,
    };
    rustix::fs::fchmod(&fd, Mode::RUSR | Mode::WUSR).map_err(|_| DIR_UNUSABLE)?;
    File::from(fd)
        .write_all(body.as_bytes())
        .map_err(|_| DIR_UNUSABLE)?;
    Ok(files)
}

/// 32 lowercase hex characters from the OS.
fn random_hex() -> Option<String> {
    let mut bytes = [0u8; 16];
    let mut filled = 0;
    while filled < bytes.len() {
        match rustix::rand::getrandom(&mut bytes[filled..], rustix::rand::GetRandomFlags::empty()) {
            Ok(0) => return None,
            Ok(n) => filled += n,
            Err(Errno::INTR) => {}
            Err(_) => return None,
        }
    }
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// SEC-22, SEC-39: removes the usage files of vr-ide windows that ended: their pid is not a live
/// process of this user and the newest file of their stem is older than [`SWEEP_AGE`]. Looks at
/// no more than [`SWEEP_LIMIT`] names; nothing is followed.
pub fn sweep(state: &Path) {
    let Ok(dir) = open_private_dir(&state.join(DIR)) else {
        return;
    };
    let Ok(entries) = rustix::fs::Dir::read_from(&dir) else {
        return;
    };
    let me = std::process::id();
    let candidates: Vec<String> = entries
        .take(SWEEP_LIMIT)
        .map_while(Result::ok)
        .filter_map(|e| e.file_name().to_str().ok().map(str::to_owned))
        .filter(|n| owner_pid(n).is_some_and(|pid| pid != me && !alive(pid)))
        .collect();
    // The newest file of each stem: a live window this pid namespace cannot see (a container,
    // a state folder on a network share) keeps its files recent; idle ones go after a day.
    let mut newest: std::collections::HashMap<&str, i64> = Default::default();
    for name in &candidates {
        // `st_mtime` is narrower than i64 on some targets.
        #[allow(clippy::useless_conversion)]
        let mtime = rustix::fs::statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_or(i64::MAX, |st| i64::from(st.st_mtime));
        let e = newest.entry(stem_of(name)).or_insert(i64::MIN);
        *e = (*e).max(mtime);
    }
    let cutoff = now_secs() - SWEEP_AGE;
    for name in &candidates {
        if newest.get(stem_of(name)).is_some_and(|&t| t < cutoff) {
            let _ = rustix::fs::unlinkat(&dir, name.as_str(), AtFlags::empty());
        }
    }
}

fn stem_of(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// The vr-ide pid a usage file name starts with: `<stem>.json`, `<stem>.report`, `<stem>.roots`
/// (P4-6) or a writer's `<stem>.report.tmp<pid>` / `<stem>.roots.tmp<pid>`.
fn owner_pid(name: &str) -> Option<u32> {
    let (stem, rest) = name.split_at(name.find('.')?);
    if !is_stem(stem) {
        return None;
    }
    let temp = [REPORT_EXT, super::roots::ROOTS_EXT].iter().any(|ext| {
        rest.strip_prefix(ext)
            .and_then(|r| r.strip_prefix(TEMP_MARK))
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
    });
    if !(rest == SETTINGS_EXT || rest == REPORT_EXT || rest == super::roots::ROOTS_EXT || temp) {
        return None;
    }
    stem.split('-').next()?.parse().ok()
}

/// A live process this user may signal; one of another user does not count.
fn alive(pid: u32) -> bool {
    i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// When a session's report was last looked at (SEC-25, SEC-39).
#[derive(Debug, Default)]
pub struct Poll {
    /// (mtime s, mtime ns, size, inode) at the last read.
    seen: Option<(i64, i64, u64, u64)>,
    read_at: Option<Instant>,
    checked_at: Option<Instant>,
}

impl Poll {
    /// One `lstat` at most every [`STAT_GAP`]; a read only when the file changed and the last
    /// read is [`READ_GAP`] ago. `Some(result)` when it read (`None` inside: unusable report).
    pub fn check(&mut self, path: &Path, now: Instant) -> Option<Option<Usage>> {
        if self
            .checked_at
            .is_some_and(|t| now.saturating_duration_since(t) < STAT_GAP)
        {
            return None;
        }
        self.checked_at = Some(now);
        let m = std::fs::symlink_metadata(path).ok()?;
        let key = (m.mtime(), m.mtime_nsec(), m.size(), m.ino());
        if self.seen == Some(key) {
            return None;
        }
        if self
            .read_at
            .is_some_and(|t| now.saturating_duration_since(t) < READ_GAP)
        {
            return None;
        }
        self.seen = Some(key);
        self.read_at = Some(now);
        Some(read_report(path))
    }
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "usage_leader_tests.rs"]
mod leader_tests;
