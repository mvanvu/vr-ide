//! The welcome's ACCOUNTS block (C3b): every saved AI account with the active marker, its
//! sign-in state, 5-hour and weekly use with the reset, and "limited until". A view over the
//! shared account state ([`limits::known`]); it reads, never writes.

use std::collections::BTreeMap;

use ratatui::style::Style;

use super::{Palette, Pen, text_width};
use crate::ai::limits::{self, AccountState, Login, Zone};
use crate::ai::usage::{self, Window};
use crate::app::App;
use crate::i18n::{self, Lang};

/// Rows of accounts the block draws at most (the rule is one more).
const MAX_ROWS: u16 = 7;
/// Usage older than this shows "as of HH:MM" (seconds).
const OLD_AFTER: i64 = 600;
/// Cells of the marker column (`▶ `, `· `).
const MARKER: u16 = 2;

/// One account as the block draws it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    /// `claude@work`, or the tool alone on its own config.
    pub name: String,
    /// The account of the active AI session.
    pub active: bool,
    /// The tool reports usage windows (claude); codex says "usage not reported".
    pub reports_usage: bool,
    pub login: Login,
    /// Limited until this time; `None` inside is a limit whose end is not known.
    pub limit: Option<Option<i64>>,
    pub usage: Option<limits::LastUsage>,
}

impl Row {
    /// Limited or in need of a login: the rows the `! n` count and the sort put first.
    fn problem(&self) -> bool {
        self.limit.is_some() || self.login == Login::Needed
    }
}

#[cfg(test)]
thread_local! {
    /// Rows and the clock a test draws instead of the state on disk.
    pub(crate) static TEST_ROWS: std::cell::RefCell<Option<(Vec<Row>, i64)>> =
        const { std::cell::RefCell::new(None) };
}

/// Every saved account in the order the block shows them: the active one, then login needed,
/// then limited, then the rest; plus the clock they are read at.
pub(super) fn rows(app: &App) -> (Vec<Row>, i64) {
    #[cfg(test)]
    if let Some(t) = TEST_ROWS.with(|t| t.borrow().clone()) {
        return t;
    }
    let now = usage::now_secs();
    // An SSH workspace's agents use the server's own login (D36 Q4): this machine's accounts
    // are neither read nor listed there (R25, SEC-R19).
    if app.is_remote() {
        return (Vec::new(), now);
    }
    let Some(state) = app.ai.state_dir.as_deref() else {
        return (Vec::new(), now);
    };
    let (known, entries) = scan(app, state);
    let session = app.ai.sessions.get(app.ai.active);
    let active = session.map(|s| (s.tool.as_str(), s.account.as_deref()));
    (rows_from(&entries, &known, active, now), now)
}

type Entries = Vec<(&'static str, Option<String>)>;

/// How long the state file and the account folders are not read again.
const SCAN_TTL: std::time::Duration = std::time::Duration::from_secs(1);

struct Scan {
    at: std::time::Instant,
    state: std::path::PathBuf,
    known: BTreeMap<String, AccountState>,
    entries: Entries,
}

thread_local! {
    /// The last scan: the welcome draws many times a second, the files change rarely.
    static SCAN: std::cell::RefCell<Option<Scan>> = const { std::cell::RefCell::new(None) };
}

/// What is known of the accounts and the (tool, account) pairs on disk, read at most once per
/// [`SCAN_TTL`]. The clock-dependent parts (resets, "as of") are worked out at each draw from
/// the cached records, so they stay live; a state write by another window shows within the TTL.
fn scan(app: &App, state: &std::path::Path) -> (BTreeMap<String, AccountState>, Entries) {
    let fresh = |s: &Scan| s.state == state && s.at.elapsed() < SCAN_TTL;
    // Tests change the state between draws: no cache there.
    if !cfg!(test)
        && let Some(s) = SCAN.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|s| fresh(s))
                .map(|s| (s.known.clone(), s.entries.clone()))
        })
    {
        return s;
    }
    let known = limits::known(app);
    let mut entries: Entries = Vec::new();
    for tool in ["claude", "codex"] {
        let named = crate::ai::accounts::for_tool(state, tool);
        // The tool's own config is no account to pick once it has named ones (D63); before that
        // it is the one in use, listed when it has been seen.
        if named.is_empty() {
            entries.push((tool, None));
        }
        entries.extend(named.into_iter().map(|n| (tool, Some(n))));
    }
    SCAN.with(|c| {
        *c.borrow_mut() = Some(Scan {
            at: std::time::Instant::now(),
            state: state.to_path_buf(),
            known: known.clone(),
            entries: entries.clone(),
        });
    });
    (known, entries)
}

/// The rows for `entries` (tool, account) from what is `known`; an own-config entry that was
/// never seen nor active is left out.
pub(crate) fn rows_from(
    entries: &[(&str, Option<String>)],
    known: &BTreeMap<String, AccountState>,
    active: Option<(&str, Option<&str>)>,
    now: i64,
) -> Vec<Row> {
    let mut out: Vec<Row> = entries
        .iter()
        .filter_map(|(tool, account)| {
            let key = limits::state_key(tool, account.as_deref())?;
            let is_active = active == Some((*tool, account.as_deref()));
            let state = known.get(&key).copied();
            if account.is_none() && state.is_none() && !is_active {
                return None;
            }
            let state = state.unwrap_or_default();
            let limit = state
                .limited_until
                .filter(|&t| t > now)
                .map(|t| (!state.guessed).then_some(t));
            Some(Row {
                name: usage::account_name(tool, account.as_deref()),
                active: is_active,
                reports_usage: usage::reports_usage(tool),
                login: state.login(),
                limit,
                usage: state.usage,
            })
        })
        .collect();
    // D99: the active one, then login needed (the one to act on), then limited, then the rest.
    out.sort_by_key(|r| (!r.active, r.login != Login::Needed, r.limit.is_none()));
    out
}

type Seg = (String, Style);

fn width_of(cell: &[Seg]) -> u16 {
    cell.iter().map(|(s, _)| text_width(s)).sum()
}

/// `15:00` / `Dec 3 15:00`; the date form for a time a day or more back.
fn clock(at: i64, now: i64, zone: &Zone) -> String {
    if now - at >= 86_400 {
        usage::reset_clock(at, at - 86_400, zone)
    } else {
        usage::reset_clock(at, now, zone)
    }
}

/// One window as `5h 63% →15:00`, or `5h 0% reset` once its reset has passed (BASE-53).
fn window(
    name: &str,
    w: Window,
    resets: bool,
    lang: Lang,
    now: i64,
    zone: &Zone,
    p: &Palette,
) -> Vec<Seg> {
    // A window past its reset reads `5h reset` in every form (BASE-53): the 0 % that `Window::at`
    // gives is only "started again", another machine may have used it since, and `5h 0%` alone
    // would not say it was a reset.
    if w.resets_at.is_some_and(|t| t <= now) {
        return vec![
            (format!("{name} "), p.dim),
            (i18n::t(lang, "welcome.acct_reset").to_string(), p.text),
        ];
    }
    let mut cell = vec![
        (format!("{name} "), p.dim),
        (
            format!("{}%", pct(w.used_percentage)),
            p.level(w.used_percentage as f32),
        ),
    ];
    if let (true, Some(t)) = (resets, w.resets_at) {
        cell.push((format!(" →{}", usage::reset_clock(t, now, zone)), p.text));
    }
    cell
}

/// What the row says after its name, richest first; the block takes the first that fits.
fn candidates(r: &Row, lang: Lang, now: i64, zone: &Zone, p: &Palette) -> Vec<Vec<Seg>> {
    if r.login == Login::Needed {
        return vec![vec![(
            i18n::t(lang, "welcome.acct_login").to_string(),
            p.crit,
        )]];
    }
    if let Some(until) = r.limit {
        let plain = i18n::t(lang, "welcome.acct_limited").to_string();
        // The time stays as long as it can: the long form, then `limited →17:20`, then the word.
        let mut cells = Vec::new();
        if let Some(u) = until {
            let when = usage::reset_clock(u, now, zone);
            cells.push(vec![(
                i18n::tf(lang, "welcome.acct_limited_until", &[("when", &when)]),
                p.warn,
            )]);
            cells.push(vec![(
                i18n::tf(lang, "welcome.acct_limited_to", &[("when", &when)]),
                p.warn,
            )]);
        }
        cells.push(vec![(plain, p.warn)]);
        return cells;
    }
    let working = r.login == Login::Working;
    if !r.reports_usage {
        let words = if working {
            vec![
                (i18n::t(lang, "welcome.acct_signed_in").to_string(), p.ok),
                (" · ".to_string(), p.text),
                (i18n::t(lang, "welcome.acct_no_usage").to_string(), p.text),
            ]
        } else {
            vec![(i18n::t(lang, "welcome.acct_unused").to_string(), p.text)]
        };
        // A signed-in account never falls back to "not used yet".
        let short = if working {
            (i18n::t(lang, "welcome.acct_signed_in").to_string(), p.ok)
        } else {
            (i18n::t(lang, "welcome.acct_unused").to_string(), p.text)
        };
        return vec![words, vec![short]];
    }
    let Some(last) = r
        .usage
        .map(|l| l.at(now))
        .filter(|l| l.five_hour.is_some() || l.seven_day.is_some())
    else {
        let words = if working {
            i18n::t(lang, "welcome.acct_signed_in").to_string()
        } else {
            i18n::t(lang, "welcome.acct_unused").to_string()
        };
        return vec![vec![(words, if working { p.ok } else { p.text })]];
    };
    let raw = r.usage.unwrap_or(last);
    let names = [
        i18n::t(lang, "tabs.usage_5h").to_string(),
        i18n::t(lang, "tabs.usage_week").to_string(),
    ];
    let windows: Vec<(&str, Window)> = [
        (names[0].as_str(), raw.five_hour),
        (names[1].as_str(), raw.seven_day),
    ]
    .into_iter()
    .filter_map(|(n, w)| w.map(|w| (n, w)))
    .collect();
    let old = now - last.as_of >= OLD_AFTER;
    let as_of = old.then(|| {
        i18n::tf(
            lang,
            "welcome.acct_as_of",
            &[("when", &clock(last.as_of, now, zone))],
        )
    });
    let join = |ws: &[(&str, Window)], resets: bool, gap: &str, tail: bool| {
        let mut cell: Vec<Seg> = Vec::new();
        for (i, (n, w)) in ws.iter().enumerate() {
            if i > 0 {
                cell.push((gap.to_string(), p.dim));
            }
            cell.extend(window(n, *w, resets, lang, now, zone, p));
        }
        if let (true, Some(a)) = (tail, &as_of) {
            cell.push((format!("  {a}"), p.text));
        }
        cell
    };
    // The window nearer its limit alone, the 5-hour one on a tie.
    let nearer: Vec<(&str, Window)> = windows
        .iter()
        .copied()
        .reduce(|a, b| {
            if pct(b.1.at(now).used_percentage) > pct(a.1.at(now).used_percentage) {
                b
            } else {
                a
            }
        })
        .into_iter()
        .collect();
    // Old usage keeps its "as of" before its reset times: the times are as old as the numbers.
    let mut out = vec![
        join(&windows, true, "   ", true),
        join(&windows, false, "  ", true),
    ];
    if old {
        out.push(join(&windows, true, "   ", false));
        out.push(join(&windows, false, "  ", false));
    }
    out.push(join(&nearer, true, "", false));
    out.push(join(&nearer, false, "", false));
    out
}

/// `name` cut to `w` cells in the middle (`claude@wo…25-q1`): accounts named alike differ at the
/// end, so the end stays. Account names are ASCII (`accounts::validate`).
fn clip_name(name: &str, w: u16) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= usize::from(w) {
        return name.to_string();
    }
    let keep = usize::from(w).saturating_sub(1);
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// Draws the block from `row` of the column down to its bottom: a rule with the count, then
/// the accounts that fit (at most [`MAX_ROWS`]). Nothing is drawn without a rule and one row,
/// or without accounts. Returns the rows used.
pub(super) fn draw(
    pen: &mut Pen,
    row: u16,
    rows: &[Row],
    lang: Lang,
    now: i64,
    zone: &Zone,
    p: &Palette,
) -> u16 {
    let free = pen.rows().saturating_sub(row);
    if rows.is_empty() || free < 2 || pen.width < 16 {
        return 0;
    }
    let shown = rows.len().min(usize::from((free - 1).min(MAX_ROWS)));
    let hidden = &rows[shown..];
    let mut tail = rows.len().to_string();
    let problems = hidden.iter().filter(|r| r.problem()).count();
    if problems > 0 {
        tail.push_str(&format!(" · ! {problems}"));
    }
    pen.rule(
        row,
        i18n::t(lang, "welcome.section_accounts"),
        p.head,
        p.line,
    );
    pen.put_right(row, &format!(" {tail}"), p.text);
    let name_w = rows[..shown]
        .iter()
        .map(|r| text_width(&r.name))
        .max()
        .unwrap_or(0)
        .min(pen.width.saturating_sub(MARKER) / 2);
    for (i, r) in rows[..shown].iter().enumerate() {
        let y = row + 1 + i as u16;
        let (mark, style) = if r.active {
            ("▶ ", p.name)
        } else {
            ("· ", p.dim)
        };
        pen.put(0, y, mark, style);
        let name_style = if r.active { p.name } else { p.text };
        pen.put(MARKER, y, &clip_name(&r.name, name_w), name_style);
        let x = MARKER + name_w + 2;
        let room = pen.width.saturating_sub(x);
        let cells = candidates(r, lang, now, zone, p);
        let cell = cells
            .iter()
            .find(|c| width_of(c) <= room)
            .or(cells.last())
            .cloned()
            .unwrap_or_default();
        let mut cx = x;
        for (s, st) in cell {
            cx = pen.put(cx, y, &s, st);
        }
    }
    1 + shown as u16
}

/// The whole-number part, as the tab shows it (a shown `90%` is never below 90).
fn pct(p: f64) -> u32 {
    p.floor() as u32
}
