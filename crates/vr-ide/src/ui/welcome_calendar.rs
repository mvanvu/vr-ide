//! The calendar of the welcome screen (AC-18, D53, D54, D91): a month grid with the day's
//! page beside it (left-bottom form), or a week strip in the narrow right column; both end
//! in the almanac lines that fit, by priority. Everything is clipped to the column, never
//! wrapped past it.

use ratatui::style::{Modifier, Style};

use vr_almanac::{Almanac, Day, LunarDate, Weekday};

use super::{Palette, Pen, text_width};
use crate::ai::limits::Zone;
use crate::ai::usage::{civil_from_days, days_from_civil};
use crate::i18n::{self, Lang};

/// A solar date: year, month, day.
pub type Date = (i32, u32, u32);

/// The local calendar date at the instant `utc` (seconds since the epoch) in `zone`.
pub fn local_date(utc: i64, zone: &Zone) -> Date {
    let (y, m, d) = civil_from_days(utc.saturating_add(zone.offset(utc)).div_euclid(86_400));
    // A year past i32 is out of the almanac's range either way (D62).
    (i32::try_from(y).unwrap_or(i32::MAX), m as u32, d as u32)
}

/// The date every unit test sees unless it sets another one, so each screen with the welcome
/// behind it renders the same whatever the clock says.
#[cfg(test)]
pub const TEST_TODAY: Date = (2025, 1, 1);

#[cfg(test)]
thread_local! {
    static TODAY: std::cell::Cell<Date> = const { std::cell::Cell::new(TEST_TODAY) };
}

/// Sets the date the welcome screen shows on this test thread.
#[cfg(test)]
pub fn set_today(date: Date) {
    TODAY.with(|t| t.set(date));
}

#[cfg(test)]
pub(super) fn today() -> Date {
    TODAY.with(std::cell::Cell::get)
}

#[cfg(not(test))]
pub(super) fn today() -> Date {
    local_date(crate::ai::usage::now_secs(), Zone::local())
}

/// The almanac day of `date`, `None` outside its range (D62: the clock is input, so never
/// `for_date`). The last day is kept: the screen redraws every second while it shows.
pub(super) fn almanac_day(date: Date) -> Option<Day> {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(Date, Option<Day>)>> =
            const { std::cell::RefCell::new(None) };
    }
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if let Some((d, day)) = last.as_ref()
            && *d == date
        {
            return day.clone();
        }
        let day = Almanac::try_for_date(date.0, date.1, date.2);
        *last = Some((date, day.clone()));
        day
    })
}

fn solar_text((y, m, d): Date) -> String {
    format!("{d:02}/{m:02}/{y}")
}

fn lunar_text(l: &LunarDate) -> String {
    let leap = if l.leap { " (nhuận)" } else { "" };
    format!("{}/{}/{}{leap}", l.day, l.month, l.year)
}

/// "T2".."T7", "CN": the weekday as Vietnamese calendars abbreviate it.
fn weekday_short(w: Weekday) -> &'static str {
    match w {
        Weekday::Sunday => "CN",
        Weekday::Monday => "T2",
        Weekday::Tuesday => "T3",
        Weekday::Wednesday => "T4",
        Weekday::Thursday => "T5",
        Weekday::Friday => "T6",
        Weekday::Saturday => "T7",
    }
}

/// The one date line of the compact welcome (AC-18 "date lines only" at 40x12): the longest
/// of its forms that fits `w`, so it shortens instead of clipping.
pub(super) fn date_line(date: Date, day: Option<&Day>, w: u16) -> Option<String> {
    let solar = solar_text(date);
    let forms = match day {
        Some(day) => {
            let lunar = lunar_text(&day.lunar);
            let short = format!("{}/{}", day.lunar.day, day.lunar.month);
            vec![
                format!("{} {solar}  ÂL {lunar}", day.weekday.name()),
                format!("{} {solar}  ÂL {lunar}", weekday_short(day.weekday)),
                format!("{solar}  ÂL {short}"),
                solar,
            ]
        }
        None => vec![solar],
    };
    forms.into_iter().find(|f| text_width(f) <= w)
}

/// One row of the calendar block: styled pieces from the left, one piece at the right edge.
#[derive(Default)]
struct CalLine {
    left: Vec<(String, Style)>,
    right: Option<(String, Style)>,
}

impl CalLine {
    fn of(parts: &[(&str, Style)]) -> CalLine {
        CalLine {
            left: parts.iter().map(|(s, st)| (s.to_string(), *st)).collect(),
            right: None,
        }
    }

    fn left_width(&self) -> u16 {
        self.left.iter().map(|(s, _)| text_width(s)).sum()
    }

    fn width(&self) -> u16 {
        let r = self.right.as_ref().map_or(0, |(s, _)| 2 + text_width(s));
        self.left_width() + r
    }
}

/// `left` with `right` at the right edge when both fit `w` on one row, else on two rows.
fn pair(left: CalLine, right: (String, Style), w: u16) -> Vec<CalLine> {
    let one = CalLine {
        left: left.left.clone(),
        right: Some(right.clone()),
    };
    if one.width() <= w {
        vec![one]
    } else {
        vec![
            left,
            CalLine {
                left: vec![right],
                right: None,
            },
        ]
    }
}

/// Cells the label column of a list row takes, so Giờ tốt, Nên and Kiêng start their values at one
/// x instead of three.
const LIST_GUTTER: u16 = 9;

/// `label` padded with spaces to the list gutter (two spaces at least).
fn gutter(label: &str) -> String {
    let pad = LIST_GUTTER.max(text_width(label) + 2) - text_width(label);
    format!("{label}{}", " ".repeat(usize::from(pad)))
}

/// `label  a, b, c` wrapped at `w`, later rows under the first item.
fn wrap_list(label: &str, items: &[String], sep: &str, w: u16, p: &Palette) -> Vec<CalLine> {
    let indent = LIST_GUTTER.max(text_width(label) + 2);
    let mut lines = vec![CalLine::of(&[(&gutter(label), p.dim)])];
    let mut x = indent;
    for (i, item) in items.iter().enumerate() {
        let last = i + 1 == items.len();
        let piece = if last {
            item.clone()
        } else {
            format!("{item}{}", sep.trim_end())
        };
        let pw = text_width(&piece);
        if x > indent && x + 1 + pw > w {
            lines.push(CalLine::of(&[(&" ".repeat(usize::from(indent)), p.dim)]));
            x = indent;
        } else if x > indent {
            lines.last_mut().unwrap().left.push((" ".into(), p.text));
            x += 1;
        }
        lines.last_mut().unwrap().left.push((piece, p.text));
        x += pw;
    }
    lines
}

/// `label  a, b, …` on one row: the whole items that fit `w`, a `…` when some are left out.
fn cut_list(label: &str, items: &[String], w: u16, p: &Palette) -> Vec<CalLine> {
    let mut line = CalLine::of(&[(&gutter(label), p.dim)]);
    let mut shown = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let rest = i + 1 < items.len();
        let mut text = shown.clone();
        text.push(item.as_str());
        let joined = text.join(", ");
        let tail = if rest { ", …" } else { "" };
        if line.left_width() + text_width(&joined) + text_width(tail) > w {
            break;
        }
        shown.push(item.as_str());
    }
    if shown.is_empty() {
        return Vec::new();
    }
    let mut text = shown.join(", ");
    if shown.len() < items.len() {
        text.push_str(", …");
    }
    line.left.push((text, p.text));
    vec![line]
}

/// Words of `s` wrapped at `w` (a word wider than `w` leaves the text unshown).
fn wrap_words(s: &str, w: u16) -> Option<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    for word in s.split_whitespace() {
        let ww = text_width(word);
        if ww > w {
            return None;
        }
        match lines.last_mut() {
            Some(l) if text_width(l) + 1 + ww <= w => {
                l.push(' ');
                l.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    Some(lines)
}

/// One part of the block, with its layouts from fewest rows to most.
struct CalItem {
    /// Lower is kept first when rows run out.
    priority: u8,
    /// A late part only gets rows after every other part has had its fullest form.
    late: bool,
    forms: Vec<Vec<CalLine>>,
}

impl CalItem {
    /// Keeps only the forms whose every row fits `w`.
    fn new(priority: u8, forms: Vec<Vec<CalLine>>, w: u16) -> CalItem {
        let mut forms: Vec<Vec<CalLine>> = forms
            .into_iter()
            .filter(|f| !f.is_empty() && f.iter().all(|l| l.width() <= w))
            .collect();
        forms.sort_by_key(Vec::len);
        CalItem {
            priority,
            late: false,
            forms,
        }
    }

    fn late(mut self) -> CalItem {
        self.late = true;
        self
    }

    /// The first of `forms` that fits `w`, as the only form (for parts whose forms differ in
    /// wording, not in rows).
    fn first_fit(priority: u8, forms: Vec<CalLine>, w: u16) -> CalItem {
        let one = forms.into_iter().find(|l| l.width() <= w);
        CalItem::new(priority, one.map(|l| vec![vec![l]]).unwrap_or_default(), w)
    }
}

/// The form each item gets in `rows` rows. Per group (the regular parts, then the late ones):
/// first every part its smallest form by priority (one that does not fit is left out), then
/// the spare rows go to larger forms by priority.
fn fit(items: &[CalItem], rows: usize) -> Vec<Option<usize>> {
    let mut chosen = vec![None; items.len()];
    let mut free = rows;
    for late in [false, true] {
        let mut order: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].late == late)
            .collect();
        order.sort_by_key(|&i| items[i].priority);
        for &i in &order {
            if let Some(first) = items[i].forms.first()
                && first.len() <= free
            {
                chosen[i] = Some(0);
                free -= first.len();
            }
        }
        for &i in &order {
            let Some(f) = chosen[i] else { continue };
            let base = items[i].forms[f].len();
            if let Some(g) = (f + 1..items[i].forms.len())
                .rev()
                .find(|&g| items[i].forms[g].len() - base <= free)
            {
                free -= items[i].forms[g].len() - base;
                chosen[i] = Some(g);
            }
        }
    }
    chosen
}

/// The lines of the chosen forms, in display order.
fn chosen_lines(items: Vec<CalItem>, chosen: Vec<Option<usize>>) -> Vec<CalLine> {
    items
        .into_iter()
        .zip(chosen)
        .filter_map(|(item, f)| f.map(|f| item.forms.into_iter().nth(f).unwrap()))
        .flatten()
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Under a month grid and a 7-row page (six-week month): the page ends with the spirit.
    Page,
    /// Under a month grid and a 6-row page (four or five weeks): the spirit is on the tiết row.
    PageShort,
    /// Under a week strip in a narrow column: the date is in the rule, the rest is here.
    Strip,
}

/// The almanac lines for `day` at width `w`, in display order.
fn almanac_items(day: &Day, w: u16, p: &Palette, shape: Shape) -> Vec<CalItem> {
    let (dc, mc, yc) = (
        day.day_can_chi.to_string(),
        day.month_can_chi.to_string(),
        day.year_can_chi.to_string(),
    );
    let term = day.solar_term.name();
    let spirit = (
        day.spirit.label(),
        if day.is_hoang_dao() { p.ok } else { p.warn },
    );
    let clash = (format!("Xung tuổi {}", day.clashing_branch.name()), p.text);
    let good: Vec<&vr_almanac::Hour> = day.auspicious_hours().collect();
    let names: Vec<String> = good
        .iter()
        .map(|h| h.can_chi.branch.name().to_string())
        .collect();
    let spans: Vec<String> = good
        .iter()
        .map(|h| format!("{} {}–{}", h.can_chi.branch.name(), h.start, h.end))
        .collect();
    let hours = vec![
        wrap_list("Giờ tốt", &names, " ", w, p),
        wrap_list("Giờ tốt", &spans, ", ", w, p),
    ];
    let mansion_style = if day.mansion.is_auspicious() {
        p.ok
    } else {
        p.warn
    };
    let verdict = if day.mansion.is_auspicious() {
        " (tốt)"
    } else {
        " (xấu)"
    };
    let officer = |star: &str| {
        CalLine::of(&[
            ("Trực ", p.dim),
            (day.officer.name(), p.text),
            (" · ", p.sep),
            ("Sao ", p.dim),
            (star, mansion_style),
        ])
    };
    let short_star = format!("{}{verdict}", day.mansion.name());
    let full_star = format!("{}{verdict}", day.mansion.full_name());
    let saying = wrap_words(&format!("“{}”", day.saying), w)
        .map(|rows| {
            rows.iter()
                .map(|r| CalLine::of(&[(r, p.dim.add_modifier(Modifier::ITALIC))]))
                .collect()
        })
        .unwrap_or_default();
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (good_for, avoid) = (list(day.good_for()), list(day.avoid()));
    let good_for_forms = vec![
        cut_list("Nên", &good_for, w, p),
        wrap_list("Nên", &good_for, ", ", w, p),
    ];
    let avoid_forms = vec![
        cut_list("Kiêng", &avoid, w, p),
        wrap_list("Kiêng", &avoid, ", ", w, p),
    ];
    let joy = (day.joy_god.name(), day.wealth_god.name());
    let travel = {
        let one = CalLine::of(&[
            ("Xuất hành  ", p.dim),
            ("Hỷ thần ", p.dim),
            (joy.0, p.text),
            (" · ", p.sep),
            ("Tài thần ", p.dim),
            (joy.1, p.text),
        ]);
        if one.width() <= w {
            vec![one]
        } else {
            pair(
                CalLine::of(&[("Hỷ thần ", p.dim), (joy.0, p.text)]),
                (format!("Tài thần {}", joy.1), p.text),
                w,
            )
        }
    };
    match shape {
        Shape::Page | Shape::PageShort => {
            let (term_forms, officer_forms);
            if shape == Shape::Page {
                // The spirit is drawn on the page itself; the tiết has the clash at its right edge.
                term_forms = vec![pair(
                    CalLine::of(&[("Tiết ", p.dim), (term, p.text)]),
                    clash.clone(),
                    w,
                )];
                officer_forms = vec![vec![officer(&short_star)], vec![officer(&full_star)]];
            } else {
                let tiet = CalLine::of(&[
                    ("Tiết ", p.dim),
                    (term, p.text),
                    (" · ", p.sep),
                    (&spirit.0, spirit.1),
                    (" · ", p.sep),
                    (&clash.0, clash.1),
                ]);
                if tiet.width() <= w {
                    term_forms = vec![vec![tiet]];
                    officer_forms = vec![vec![officer(&short_star)], vec![officer(&full_star)]];
                } else {
                    term_forms = vec![pair(
                        CalLine::of(&[("Tiết ", p.dim), (term, p.text)]),
                        spirit.clone(),
                        w,
                    )];
                    officer_forms = vec![
                        pair(officer(&short_star), clash.clone(), w),
                        pair(officer(&full_star), clash, w),
                    ];
                }
            }
            vec![
                CalItem::new(1, term_forms, w),
                CalItem::new(2, hours, w),
                CalItem::new(3, good_for_forms, w),
                CalItem::new(4, avoid_forms, w),
                CalItem::new(5, officer_forms, w).late(),
                CalItem::new(6, vec![saying], w).late(),
                CalItem::new(7, vec![travel], w).late(),
            ]
        }
        Shape::Strip => {
            let lunar_forms = [
                (lunar_text(&day.lunar), true),
                (lunar_short(&day.lunar), true),
                (lunar_short(&day.lunar), false),
            ]
            .into_iter()
            .map(|(l, with_day)| {
                let mut parts = vec![("Âm lịch ", p.dim), (&l as &str, p.text)];
                let tail = [(" · ", p.sep), ("Ngày ", p.dim), (&dc, p.text)];
                if with_day {
                    parts.extend(tail);
                }
                CalLine::of(&parts)
            })
            .collect();
            let month_forms = vec![
                CalLine::of(&[
                    ("Tháng ", p.dim),
                    (&mc, p.text),
                    (" · ", p.sep),
                    ("Tiết ", p.dim),
                    (term, p.text),
                ]),
                CalLine::of(&[("Tháng ", p.dim), (&mc, p.text)]),
            ];
            let spirit_forms = vec![
                CalLine::of(&[(&spirit.0, spirit.1), (" · ", p.sep), (&clash.0, clash.1)]),
                CalLine::of(&[(&spirit.0, spirit.1)]),
            ];
            vec![
                CalItem::first_fit(1, lunar_forms, w),
                CalItem::first_fit(2, month_forms, w),
                CalItem::first_fit(3, spirit_forms, w),
                CalItem::new(4, hours, w),
                CalItem::first_fit(5, vec![CalLine::of(&[("Năm ", p.dim), (&yc, p.text)])], w),
                CalItem::first_fit(6, vec![officer(&short_star)], w),
                CalItem::new(7, good_for_forms, w),
                CalItem::new(8, avoid_forms, w),
                CalItem::new(9, vec![saying], w),
                CalItem::new(10, vec![travel], w),
            ]
        }
    }
}

/// "Thứ bảy" as "Thứ Bảy": each word capitalised, the way a wall calendar prints a weekday.
fn weekday_title(w: Weekday) -> String {
    w.name()
        .split(' ')
        .map(|word| {
            let mut cs = word.chars();
            cs.next()
                .map(|c| c.to_uppercase().chain(cs).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn lunar_short(l: &LunarDate) -> String {
    let leap = if l.leap { " nhuận" } else { "" };
    format!("{}/{}{leap}", l.day, l.month)
}

fn cal_line(pen: &mut Pen, row: u16, line: &CalLine) {
    let mut x = 0;
    for (s, st) in &line.left {
        x = pen.put(x, row, s, *st);
    }
    if let Some((s, st)) = &line.right {
        pen.put_right(row, s, *st);
    }
}

// ---- month arithmetic and moon marks ----------------------------------------------------------

const MOON_NEW: &str = "●";
const MOON_FULL: &str = "○";
/// Drawn instead of the pair above when the window renderer paints them two cells wide (they
/// are East Asian ambiguous width): the grid would shift by a cell.
const MOON_NEW_FALLBACK: &str = "*";
const MOON_FULL_FALLBACK: &str = "o";

/// Cells the window renderer gives `s`: its own width function, so the check follows the real
/// rule. Without the window (no `window` feature) the text width stands in.
fn render_width(s: &str) -> u16 {
    #[cfg(feature = "window")]
    {
        let mut cell = ratatui::buffer::Cell::default();
        cell.set_symbol(s);
        vr_window::cell_width(&cell)
    }
    #[cfg(not(feature = "window"))]
    {
        text_width(s)
    }
}

/// The new / full moon glyphs, given how many cells `width` says each takes.
fn moon_glyphs(width: impl Fn(&str) -> u16) -> (&'static str, &'static str) {
    if width(MOON_NEW) == 1 && width(MOON_FULL) == 1 {
        (MOON_NEW, MOON_FULL)
    } else {
        (MOON_NEW_FALLBACK, MOON_FULL_FALLBACK)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Moon {
    None,
    /// Lunar day 1 (mùng 1).
    New,
    /// Lunar day 15 (rằm).
    Full,
}

/// Days since the epoch of `date`.
fn epoch_days((y, m, d): Date) -> i64 {
    days_from_civil(i64::from(y), i64::from(m), i64::from(d))
}

fn date_of_epoch_days(days: i64) -> Date {
    let (y, m, d) = civil_from_days(days);
    (i32::try_from(y).unwrap_or(i32::MAX), m as u32, d as u32)
}

/// 0 = Monday .. 6 = Sunday (1970-01-01 was a Thursday).
fn weekday_index(date: Date) -> usize {
    (epoch_days(date) + 3).rem_euclid(7) as usize
}

fn days_in_month(y: i32, m: u32) -> u32 {
    let (ny, nm) = if m == 12 {
        (y.saturating_add(1), 1)
    } else {
        (y, m + 1)
    };
    (epoch_days((ny, nm, 1)) - epoch_days((y, m, 1))) as u32
}

type MonthMoons = ((i32, u32), Vec<Moon>);

/// The moon mark of each day of a month; computed once per month (the screen redraws each
/// second), out of the almanac's range there are none.
fn moons_of_month(y: i32, m: u32) -> Vec<Moon> {
    thread_local! {
        static CACHE: std::cell::RefCell<Vec<MonthMoons>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((_, v)) = c.iter().find(|(k, _)| *k == (y, m)) {
            return v.clone();
        }
        let v: Vec<Moon> = (1..=days_in_month(y, m))
            .map(
                |d| match Almanac::try_for_date(y, m, d).map(|day| day.lunar.day) {
                    Some(1) => Moon::New,
                    Some(15) => Moon::Full,
                    _ => Moon::None,
                },
            )
            .collect();
        if c.len() >= 6 {
            c.remove(0);
        }
        c.push(((y, m), v.clone()));
        v
    })
}

fn moon_of((y, m, d): Date) -> Moon {
    moons_of_month(y, m)
        .get(d as usize - 1)
        .copied()
        .unwrap_or(Moon::None)
}

/// A day number right-aligned in three cells with its moon mark in the fourth: today in the
/// chip colours (the mark stays outside the chip), Sundays red.
fn day_cell(pen: &mut Pen, x: u16, row: u16, date: Date, today: Date, in_month: bool, p: &Palette) {
    let glyphs = moon_glyphs(render_width);
    let style = if date == today {
        p.button
    } else if !in_month {
        p.dim
    } else if weekday_index(date) == 6 {
        // The heading carries the weight; a bold red column of numbers is too loud.
        p.crit.remove_modifier(Modifier::BOLD)
    } else {
        p.text
    };
    pen.put(x, row, &format!("{:>3}", date.2), style);
    let mark = match moon_of(date) {
        Moon::New => glyphs.0,
        Moon::Full => glyphs.1,
        Moon::None => return,
    };
    pen.put(x + 3, row, mark, p.dim);
}

/// The seven weekday headings, Monday first, Sunday in the alarm colour.
fn weekday_head(pen: &mut Pen, row: u16, cell: u16, lang: Lang, p: &Palette) {
    for (i, name) in i18n::t(lang, "welcome.cal_weekdays")
        .split_whitespace()
        .take(7)
        .enumerate()
    {
        let style = if i == 6 { p.crit } else { p.dim };
        pen.put(i as u16 * cell, row, &format!("{name:>3}"), style);
    }
}

/// Digits of the day's page numeral: three rows of three cells.
fn big_digit(d: u32) -> [&'static str; 3] {
    match d {
        0 => ["█▀█", "█ █", "▀▀▀"],
        1 => ["▄█ ", " █ ", "▄█▄"],
        2 => ["▀▀█", "▄▀▀", "▀▀▀"],
        3 => ["▀▀█", " ▀█", "▀▀▀"],
        4 => ["█ █", "▀▀█", "  ▀"],
        5 => ["█▀▀", "▀▀█", "▀▀▀"],
        6 => ["█▀▀", "█▀█", "▀▀▀"],
        7 => ["▀▀█", "  █", "  ▀"],
        8 => ["█▀█", "█▀█", "▀▀▀"],
        _ => ["█▀█", "▀▀█", "▀▀▀"],
    }
}

/// The rule of the block, with the moon legend at its right end.
fn calendar_rule(pen: &mut Pen, row: u16, label: &str, legend: bool, lang: Lang, p: &Palette) {
    pen.rule(row, label, p.head, p.line);
    if !legend {
        return;
    }
    let glyphs = moon_glyphs(render_width);
    let (new, full) = (
        i18n::t(lang, "welcome.cal_new"),
        i18n::t(lang, "welcome.cal_full"),
    );
    let w = 1
        + text_width(glyphs.0)
        + 1
        + text_width(new)
        + 1
        + text_width(glyphs.1)
        + 1
        + text_width(full);
    if pen.width < text_width(label) + 4 + w {
        return;
    }
    let mut x = pen.width - w;
    for (s, st) in [
        (" ", p.dim),
        (glyphs.0, p.dim),
        (" ", p.dim),
        (new, p.dim),
        (" ", p.dim),
        (glyphs.1, p.dim),
        (" ", p.dim),
        (full, p.dim),
    ] {
        x = pen.put(x, row, s, st);
    }
}

/// Width of the month grid (7 cells of 4), its divider and the page beside it.
const GRID_W: u16 = 28;
const PAGE_X: u16 = GRID_W + 2;
/// The page: the numeral rows and the three can chi rows. A six-week month has one more row
/// under the grid, which holds the day's spirit; shorter months put it on the tiết row.
const PAGE_ROWS: u16 = 6;
/// Narrowest column that holds the grid and a useful page.
pub(super) const PAGE_MIN_WIDTH: u16 = 52;

/// Rows the left-bottom form needs: the rule, the grid or page (whichever is taller) and one row
/// each of tiết, giờ tốt, nên and kiêng. Less than that and the narrow form on the right shows
/// more of the day.
fn page_rows_needed(date: Date) -> u16 {
    1 + (1 + weeks_in(date)).max(PAGE_ROWS) + 4
}

/// Rows the left column keeps for the month grid and the day's page; 0 when that form cannot
/// show (column too narrow, date outside the almanac) and the strip is the only form.
pub(super) fn page_reserve(width: u16) -> u16 {
    let date = today();
    if width < PAGE_MIN_WIDTH || almanac_day(date).is_none() {
        0
    } else {
        page_rows_needed(date)
    }
}

fn weeks_in((y, m, _): Date) -> u16 {
    ((weekday_index((y, m, 1)) as u32 + days_in_month(y, m)).div_ceil(7)) as u16
}

/// The left-bottom form: the month grid, the day's page beside it and the almanac lines under
/// them, from `row` to the bottom of the column. Returns false, drawing nothing, when the
/// column is too narrow or too short, or the almanac does not know the date.
pub(super) fn left_bottom(pen: &mut Pen, row: u16, lang: Lang, p: &Palette) -> bool {
    let date = today();
    let Some(day) = almanac_day(date) else {
        return false;
    };
    let rows = pen.rows().saturating_sub(row);
    if pen.width < PAGE_MIN_WIDTH || rows < page_rows_needed(date) {
        return false;
    }
    calendar_rule(pen, row, i18n::t(lang, "welcome.calendar"), true, lang, p);
    let top = row + 1;
    let weeks = weeks_in(date);
    let block = (1 + weeks).max(PAGE_ROWS);
    let spirit_on_page = block > PAGE_ROWS;
    weekday_head(pen, top, 4, lang, p);
    let first = weekday_index((date.0, date.1, 1));
    for d in 1..=days_in_month(date.0, date.1) {
        let slot = first + d as usize - 1;
        let (r, c) = (slot / 7, slot % 7);
        day_cell(
            pen,
            c as u16 * 4,
            top + 1 + r as u16,
            (date.0, date.1, d),
            date,
            true,
            p,
        );
    }
    // The page: the day as a big numeral, its month and lunar day, then the can chi.
    let digits: Vec<[&str; 3]> = date
        .2
        .to_string()
        .chars()
        .map(|c| big_digit(c.to_digit(10).unwrap_or(0)))
        .collect();
    for line in 0..3 {
        let mut x = PAGE_X;
        for (i, d) in digits.iter().enumerate() {
            if i > 0 {
                x += 1;
            }
            x = pen.put(x, top + line as u16, d[line], p.name);
        }
    }
    let tx = PAGE_X + 8;
    pen.put(tx, top, &weekday_title(day.weekday), p.name);
    let month = i18n::tf(lang, "welcome.cal_month", &[("m", &date.1), ("y", &date.0)]);
    pen.put(tx, top + 1, &month, p.text);
    let lunar = lunar_short(&day.lunar);
    let label = if text_width(&format!("Âm lịch {lunar}")) <= pen.width.saturating_sub(tx) {
        "Âm lịch "
    } else {
        "ÂL "
    };
    let x = pen.put(tx, top + 2, label, p.dim);
    pen.put(x, top + 2, &lunar, p.text);
    for (i, (label, value)) in [
        ("Ngày ", day.day_can_chi.to_string()),
        ("Tháng ", day.month_can_chi.to_string()),
        ("Năm ", day.year_can_chi.to_string()),
    ]
    .iter()
    .enumerate()
    {
        let x = pen.put(PAGE_X, top + 3 + i as u16, label, p.dim);
        pen.put(x, top + 3 + i as u16, value, p.text);
    }
    if spirit_on_page {
        let spirit = if day.is_hoang_dao() { p.ok } else { p.warn };
        pen.put(PAGE_X, top + 6, &day.spirit.label(), spirit);
    }
    let below = top + block;
    let free = usize::from(pen.rows().saturating_sub(below));
    let shape = if spirit_on_page {
        Shape::Page
    } else {
        Shape::PageShort
    };
    let items = almanac_items(&day, pen.width, p, shape);
    let chosen = fit(&items, free);
    for (i, line) in chosen_lines(items, chosen).iter().enumerate() {
        cal_line(pen, below + i as u16, line);
    }
    true
}

/// The rule label of the strip form: `LỊCH · Thứ Bảy 28/11/2026`, the longest form that fits.
fn strip_label(lang: Lang, date: Date, day: &Day, w: u16) -> String {
    let title = i18n::t(lang, "welcome.calendar");
    let solar = solar_text(date);
    [
        format!("{title} · {} {solar}", weekday_title(day.weekday)),
        format!("{title} · {} {solar}", weekday_short(day.weekday)),
        format!("{title} · {solar}"),
    ]
    .into_iter()
    .find(|l| text_width(l) + 4 <= w)
    .unwrap_or_else(|| title.to_string())
}

/// The narrow form: from `row` down a blank row, the rule with the date, the week strip and
/// the almanac lines that fit by priority. Nothing is drawn when not even the date fits.
pub(super) fn strip(pen: &mut Pen, row: u16, lang: Lang, p: &Palette) {
    let rule = row + 1;
    let rows = usize::from(pen.rows().saturating_sub(rule + 1));
    let date = today();
    let title = i18n::t(lang, "welcome.calendar");
    let Some(day) = almanac_day(date) else {
        let line = CalLine::of(&[(&solar_text(date), p.text), ("  không có lịch âm", p.dim)]);
        if rows == 0 || line.width() > pen.width {
            return;
        }
        calendar_rule(pen, rule, title, false, lang, p);
        cal_line(pen, rule + 1, &line);
        return;
    };
    let cell = match pen.width {
        35.. => 5,
        28..=34 => 4,
        _ => 0,
    };
    // The strip needs its two rows and at least the lunar line under them.
    let strip_rows = if cell > 0 && rows >= 3 { 2 } else { 0 };
    let items = almanac_items(&day, pen.width, p, Shape::Strip);
    let chosen = fit(&items, rows - strip_rows);
    if strip_rows == 0 && chosen.first().copied().flatten().is_none() {
        return;
    }
    let label = strip_label(lang, date, &day, pen.width);
    calendar_rule(pen, rule, &label, false, lang, p);
    if strip_rows > 0 {
        weekday_head(pen, rule + 1, cell, lang, p);
        let monday = epoch_days(date) - weekday_index(date) as i64;
        for k in 0..7 {
            let d = date_of_epoch_days(monday + k);
            let in_month = d.1 == date.1;
            day_cell(pen, k as u16 * cell, rule + 2, d, date, in_month, p);
        }
    }
    let first = rule + 1 + strip_rows as u16;
    for (i, line) in chosen_lines(items, chosen).iter().enumerate() {
        cal_line(pen, first + i as u16, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_moon_marks_use_the_fallback_when_the_renderer_paints_them_two_cells_wide() {
        assert_eq!(moon_glyphs(|_| 1), (MOON_NEW, MOON_FULL));
        assert_eq!(moon_glyphs(|_| 2), (MOON_NEW_FALLBACK, MOON_FULL_FALLBACK));
        assert_eq!(moon_glyphs(|g| if g == MOON_FULL { 2 } else { 1 }).0, "*");
    }

    /// The window renderer's own width function (`vr_window::cell_width`) says one cell for each
    /// glyph the grid draws, so the pair stays and no fallback is chosen.
    #[test]
    fn the_real_cell_width_of_the_marks_is_one_so_the_glyphs_stay() {
        for g in [
            MOON_NEW,
            MOON_FULL,
            MOON_NEW_FALLBACK,
            MOON_FULL_FALLBACK,
            "│",
        ] {
            assert_eq!(render_width(g), 1, "{g}");
            #[cfg(feature = "window")]
            assert_eq!(
                vr_window::cell_width(&ratatui::buffer::Cell::new(g)),
                1,
                "{g}"
            );
        }
        assert_eq!(moon_glyphs(render_width), (MOON_NEW, MOON_FULL));
    }

    #[test]
    fn both_languages_give_seven_weekday_headings_and_a_month_title() {
        for lang in [Lang::En, Lang::Vi] {
            assert_eq!(
                i18n::t(lang, "welcome.cal_weekdays")
                    .split_whitespace()
                    .count(),
                7
            );
            let title = i18n::tf(lang, "welcome.cal_month", &[("m", &11), ("y", &2026)]);
            assert!(title.contains("11") && title.contains("2026"), "{title}");
        }
    }

    #[test]
    fn month_arithmetic_is_monday_first() {
        // 1 Nov 2026 is a Sunday, 1 Feb 2027 a Monday, 1 Jan 2025 a Wednesday.
        assert_eq!(weekday_index((2026, 11, 1)), 6);
        assert_eq!(weekday_index((2027, 2, 1)), 0);
        assert_eq!(weekday_index((2025, 1, 1)), 2);
        assert_eq!((weeks_in((2026, 11, 28)), weeks_in((2027, 2, 10))), (6, 4));
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 12), 31);
    }

    #[test]
    fn moons_mark_lunar_day_one_and_fifteen() {
        // Nov 2026: lunar day 1 falls on one day and 15 on one day; the almanac says which.
        let moons = moons_of_month(2026, 11);
        let new: Vec<usize> = (0..30).filter(|&i| moons[i] == Moon::New).collect();
        let full: Vec<usize> = (0..30).filter(|&i| moons[i] == Moon::Full).collect();
        assert_eq!((new.len(), full.len()), (1, 1), "{new:?} {full:?}");
        let day = |i: usize| Almanac::for_date(2026, 11, i as u32 + 1).lunar.day;
        assert_eq!((day(new[0]), day(full[0])), (1, 15));
    }
}
