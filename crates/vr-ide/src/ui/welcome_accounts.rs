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
/// Longest name column; a longer name is cut with `…`.
const NAME_MAX: u16 = 16;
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

/// Every saved account in the order the block shows them: the active one, then the limited or
/// login-needed ones, then the rest; plus the clock they are read at.
pub(super) fn rows(app: &App) -> (Vec<Row>, i64) {
    #[cfg(test)]
    if let Some(t) = TEST_ROWS.with(|t| t.borrow().clone()) {
        return t;
    }
    let now = usage::now_secs();
    let Some(state) = app.ai.state_dir.as_deref() else {
        return (Vec::new(), now);
    };
    let known = limits::known(app);
    let mut entries: Vec<(&'static str, Option<String>)> = Vec::new();
    for tool in ["claude", "codex"] {
        let named = crate::ai::accounts::for_tool(state, tool);
        // The tool's own config is no account to pick once it has named ones (D63); before that
        // it is the one in use, listed when it has been seen.
        if named.is_empty() {
            entries.push((tool, None));
        }
        entries.extend(named.into_iter().map(|n| (tool, Some(n))));
    }
    let session = app.ai.sessions.get(app.ai.active);
    let active = session.map(|s| (s.tool.as_str(), s.account.as_deref()));
    (rows_from(&entries, &known, active, now), now)
}

/// The rows for `entries` (tool, account) from what is `known`; an own-config entry that was
/// never seen nor active is left out.
fn rows_from(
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
    out.sort_by_key(|r| (!r.active, !r.problem()));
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
    let past = w.resets_at.is_some_and(|t| t <= now);
    let shown = w.at(now);
    let mut cell = vec![
        (format!("{name} "), p.dim),
        (
            format!("{}%", pct(shown.used_percentage)),
            p.level(shown.used_percentage as f32),
        ),
    ];
    if resets {
        if past {
            cell.push((format!(" {}", i18n::t(lang, "welcome.acct_reset")), p.dim));
        } else if let Some(t) = shown.resets_at {
            cell.push((format!(" →{}", usage::reset_clock(t, now, zone)), p.text));
        }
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
        let full = match until {
            Some(u) => i18n::tf(
                lang,
                "welcome.acct_limited_until",
                &[("when", &usage::reset_clock(u, now, zone))],
            ),
            None => i18n::t(lang, "welcome.acct_limited").to_string(),
        };
        return vec![
            vec![(full, p.warn)],
            vec![(i18n::t(lang, "welcome.acct_limited").to_string(), p.warn)],
        ];
    }
    let working = r.login == Login::Working;
    if !r.reports_usage {
        let words = if working {
            vec![
                (i18n::t(lang, "welcome.acct_signed_in").to_string(), p.ok),
                (" · ".to_string(), p.dim),
                (i18n::t(lang, "welcome.acct_no_usage").to_string(), p.dim),
            ]
        } else {
            vec![(i18n::t(lang, "welcome.acct_unused").to_string(), p.dim)]
        };
        return vec![
            words,
            vec![(i18n::t(lang, "welcome.acct_unused").to_string(), p.dim)],
        ];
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
        return vec![vec![(words, if working { p.ok } else { p.dim })]];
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
            cell.push((format!("  {a}"), p.dim));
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

/// `name` cut to `w` cells with a trailing `…`.
fn clip_name(name: &str, w: u16) -> String {
    if text_width(name) <= w {
        return name.to_string();
    }
    let mut out = String::new();
    for c in name.chars() {
        if text_width(&out) + text_width(c.encode_utf8(&mut [0; 4])) + 1 > w {
            break;
        }
        out.push(c);
    }
    out.push('…');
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
    pen.put_right(row, &format!(" {tail}"), p.dim);
    let name_w = rows[..shown]
        .iter()
        .map(|r| text_width(&r.name))
        .max()
        .unwrap_or(0)
        .min(NAME_MAX)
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
