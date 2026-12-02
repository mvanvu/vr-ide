//! The calendar of the welcome screen (AC-18, D53, D54, D91), drawn as the card of the design
//! (W1, 02_ui-spec-w1.md): a rule with the month, the day's hero (big numeral, dates, can chi),
//! the month grid with solar and lunar days, then the almanac parts that fit, by priority. In the
//! narrow right column the grid is a week strip. Everything is clipped to the column, never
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

/// One row of the calendar block: styled pieces from the left.
#[derive(Default, Clone)]
struct CalLine {
    left: Vec<(String, Style)>,
}

impl CalLine {
    fn of(parts: &[(&str, Style)]) -> CalLine {
        CalLine {
            left: parts.iter().map(|(s, st)| (s.to_string(), *st)).collect(),
        }
    }

    fn push(&mut self, s: impl Into<String>, style: Style) -> &mut CalLine {
        self.left.push((s.into(), style));
        self
    }

    /// Unstyled spaces up to column `x` (nothing when the row already reaches it).
    fn pad_to(&mut self, x: u16) -> &mut CalLine {
        let w = self.left_width();
        if x > w {
            self.left
                .push((" ".repeat(usize::from(x - w)), Style::default()));
        }
        self
    }

    fn left_width(&self) -> u16 {
        self.left.iter().map(|(s, _)| text_width(s)).sum()
    }

    fn width(&self) -> u16 {
        self.left_width()
    }
}

/// Cells the label column of a label/value row takes, so Tiết, Ngày, Sao, Giờ tốt, Nên and Kiêng
/// start their values at one x.
const LIST_GUTTER: u16 = 9;
/// Where the second label of a two-column almanac row starts, and the cells its label takes.
const PAIR_X: u16 = 31;
const PAIR_GUTTER: u16 = 11;

/// `label` padded with spaces to the list gutter (two spaces at least).
fn gutter(label: &str) -> String {
    let pad = LIST_GUTTER.max(text_width(label) + 2) - text_width(label);
    format!("{label}{}", " ".repeat(usize::from(pad)))
}

/// `label  a, b, c` wrapped at `w`, later rows under the first item.
fn wrap_list(
    label: (&str, Style),
    items: &[String],
    sep: &str,
    w: u16,
    p: &Palette,
) -> Vec<CalLine> {
    let indent = LIST_GUTTER.max(text_width(label.0) + 2);
    let mut lines = vec![CalLine::of(&[(&gutter(label.0), label.1)])];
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
fn cut_list(label: (&str, Style), items: &[String], w: u16, p: &Palette) -> Vec<CalLine> {
    let mut line = CalLine::of(&[(&gutter(label.0), label.1)]);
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
    /// layout, not in how much they show: a wider layout is never traded for more rows).
    fn one_of(priority: u8, forms: Vec<Vec<CalLine>>, w: u16) -> CalItem {
        let one = forms
            .into_iter()
            .find(|f| !f.is_empty() && f.iter().all(|l| l.width() <= w));
        CalItem::new(priority, one.into_iter().collect(), w)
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
}

/// `s` centred in `w` cells (the odd cell goes to the left), padded to `w`.
fn center(s: &str, w: u16) -> String {
    let sw = text_width(s);
    let left = w.saturating_sub(sw).div_ceil(2);
    let right = w.saturating_sub(sw + left);
    format!(
        "{}{s}{}",
        " ".repeat(usize::from(left)),
        " ".repeat(usize::from(right))
    )
}

/// The colour of the day's numeral: the today chip's, so the two read as one accent (the hot
/// pink of the design in the default theme).
fn accent(p: &Palette) -> Style {
    p.button.bg.map_or(p.name, |c| {
        Style::default().fg(c).add_modifier(Modifier::BOLD)
    })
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Moon {
    None,
    /// Lunar day 1 (mùng 1).
    New,
    /// Lunar day 15 (rằm).
    Full,
}

impl Moon {
    fn of_lunar_day(day: u8) -> Moon {
        match day {
            1 => Moon::New,
            15 => Moon::Full,
            _ => Moon::None,
        }
    }

    fn glyph(self) -> &'static str {
        let glyphs = moon_glyphs(render_width);
        match self {
            Moon::New => glyphs.0,
            Moon::Full => glyphs.1,
            Moon::None => " ",
        }
    }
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

/// A lunar (day, month); `None` out of the almanac's range.
type Lunar = Option<(u8, u8)>;
type MonthLunar = ((i32, u32), Vec<Lunar>);

/// The lunar day and month of each day of a month; computed once per month (the screen redraws
/// each second).
fn lunar_of_month(y: i32, m: u32) -> Vec<Lunar> {
    thread_local! {
        static CACHE: std::cell::RefCell<Vec<MonthLunar>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((_, v)) = c.iter().find(|(k, _)| *k == (y, m)) {
            return v.clone();
        }
        let v: Vec<Lunar> = (1..=days_in_month(y, m))
            .map(|d| Almanac::try_for_date(y, m, d).map(|day| (day.lunar.day, day.lunar.month)))
            .collect();
        if c.len() >= 6 {
            c.remove(0);
        }
        c.push(((y, m), v.clone()));
        v
    })
}

fn lunar_of((y, m, d): Date) -> Lunar {
    lunar_of_month(y, m)
        .get((d as usize).wrapping_sub(1))
        .copied()
        .flatten()
}

#[cfg(test)]
fn moons_of_month(y: i32, m: u32) -> Vec<Moon> {
    lunar_of_month(y, m)
        .into_iter()
        .map(|l| l.map_or(Moon::None, |(d, _)| Moon::of_lunar_day(d)))
        .collect()
}

fn weeks_in((y, m, _): Date) -> u16 {
    ((weekday_index((y, m, 1)) as u32 + days_in_month(y, m)).div_ceil(7)) as u16
}

// ---- the parts of the card ---------------------------------------------------------------------

/// Digits of the day's numeral: three rows of three cells.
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

/// The rows of `n` in the block font, its digits one cell apart.
fn big_number(n: u32) -> [String; 3] {
    let digits: Vec<[&str; 3]> = n
        .to_string()
        .chars()
        .map(|c| big_digit(c.to_digit(10).unwrap_or(0)))
        .collect();
    std::array::from_fn(|r| digits.iter().map(|d| d[r]).collect::<Vec<_>>().join(" "))
}

/// Cells the hero's can chi column takes at the right edge: the rule, a space, the label column
/// and the longest value (`Canh Thân`).
const HERO_COLUMN: u16 = 2 + 7 + 9;

/// The day's head, as in the design: the numeral, then the weekday and both dates and, with
/// `column`, a rule and the can chi of the day, month and year at the right edge. Without the
/// column the day's can chi joins the lunar date when it fits. `None` when it does not fit `w`.
fn hero(
    day: &Day,
    date: Date,
    w: u16,
    column: bool,
    lang: Lang,
    p: &Palette,
) -> Option<Vec<CalLine>> {
    let digits = big_number(date.2);
    let tx = text_width(&digits[0]) + 2;
    let mut text: [CalLine; 3] = Default::default();
    text[0].push(
        weekday_title(day.weekday),
        p.text.add_modifier(Modifier::BOLD),
    );
    text[1].push(
        format!(
            "{} {}",
            i18n::t(lang, "welcome.cal_solar"),
            solar_text(date)
        ),
        p.dim,
    );
    text[2]
        .push(format!("{} ", i18n::t(lang, "welcome.cal_lunar")), p.dim)
        .push(lunar_short(&day.lunar), p.text);
    let col_x = w.saturating_sub(HERO_COLUMN);
    let column = column && text.iter().all(|l| tx + l.width() + 2 <= col_x);
    if !column {
        let mut with_day = text[2].clone();
        with_day
            .push(" · ", p.sep)
            .push("Ngày ", p.dim)
            .push(day.day_can_chi.to_string(), p.text);
        if tx + with_day.width() <= w {
            text[2] = with_day;
        }
    }
    let can_chi = [
        ("Ngày", day.day_can_chi.to_string()),
        ("Tháng", day.month_can_chi.to_string()),
        ("Năm", day.year_can_chi.to_string()),
    ];
    let rows: Vec<CalLine> = (0..3)
        .map(|r| {
            let mut l = CalLine::default();
            l.push(digits[r].clone(), accent(p)).pad_to(tx);
            l.left.extend(text[r].left.iter().cloned());
            if column {
                let (label, value) = &can_chi[r];
                l.pad_to(col_x).push("│", p.line).pad_to(col_x + 2);
                l.push(*label, p.dim)
                    .pad_to(col_x + 9)
                    .push(value.clone(), p.text);
            }
            l
        })
        .collect();
    rows.iter().all(|l| l.width() <= w).then_some(rows)
}

/// The style of a day number: today in the chip, a day of another month dim, Sundays in the
/// alarm colour.
fn day_style(date: Date, today: Date, in_month: bool, p: &Palette) -> Style {
    if date == today {
        p.button
    } else if !in_month {
        p.dim
    } else if weekday_index(date) == 6 {
        // The heading carries the weight; a bold red column of numbers is too loud.
        p.crit.remove_modifier(Modifier::BOLD)
    } else {
        p.text
    }
}

/// The lunar day under a solar day in `w` cells: `●1/11` on the first day of a lunar month,
/// `○15` on the full moon, else the day; shorter forms when the cell is narrow.
fn lunar_label((day, month): (u8, u8), w: u16) -> String {
    let mark = Moon::of_lunar_day(day).glyph();
    let forms = match day {
        1 => vec![
            format!("{mark}1/{month}"),
            format!("1/{month}"),
            format!("{mark}1"),
            "1".to_string(),
        ],
        15 => vec![format!("{mark}15"), "15".to_string()],
        d => vec![d.to_string()],
    };
    forms
        .into_iter()
        .find(|f| text_width(f) <= w)
        .unwrap_or_default()
}

/// The lunar style: dim, bold on the new and full moon (the design lifts them).
fn lunar_style(day: u8, p: &Palette) -> Style {
    if Moon::of_lunar_day(day) == Moon::None {
        p.dim
    } else {
        p.dim.add_modifier(Modifier::BOLD)
    }
}

/// The seven weekday names, Monday first.
fn weekday_names(lang: Lang) -> Vec<&'static str> {
    i18n::t(lang, "welcome.cal_weekdays")
        .split_whitespace()
        .take(7)
        .collect()
}

/// The month of `date` in columns of `w / 7` cells (the last cell of each is air): the weekday
/// heading, then one row per week (`{solar:>2}{moon}{lunar}`) or, `tall`, two (the solar day and
/// the lunar day centred under it). Days of the other months stay empty, as in the design; today
/// is a filled block. Empty when a cell is too narrow.
fn month_rows(date: Date, w: u16, tall: bool, lang: Lang, p: &Palette) -> Vec<CalLine> {
    let cw = (w / 7).min(8);
    let cc = cw.saturating_sub(1);
    if cc < 6 {
        return Vec::new();
    }
    let (y, m, _) = date;
    let mut head = CalLine::default();
    for (i, name) in weekday_names(lang).iter().enumerate() {
        let style = if i == 6 { p.crit } else { p.dim };
        let s = if tall {
            center(name, cc)
        } else {
            format!("{name:>2}")
        };
        head.pad_to(i as u16 * cw).push(s, style);
    }
    let mut rows = vec![head];
    let first = weekday_index((y, m, 1));
    let days = days_in_month(y, m) as usize;
    for week in 0..usize::from(weeks_in(date)) {
        let (mut solar, mut lunar) = (CalLine::default(), CalLine::default());
        for col in 0..7 {
            let slot = week * 7 + col;
            if slot < first || slot >= first + days {
                continue;
            }
            let d = (slot - first + 1) as u32;
            let x = col as u16 * cw;
            let this = (y, m, d);
            let style = day_style(this, date, true, p);
            let today = this == date;
            let l = lunar_of(this);
            let ld = l.map_or(0, |l| l.0);
            solar.pad_to(x);
            if tall {
                let text = l.map(|l| lunar_label(l, cc)).unwrap_or_default();
                let lstyle = if today { p.button } else { lunar_style(ld, p) };
                solar.push(center(&d.to_string(), cc), style);
                lunar.pad_to(x).push(center(&text, cc), lstyle);
            } else {
                let short = match l {
                    Some((1, month)) if month < 10 => format!("1/{month}"),
                    Some((day, _)) => day.to_string(),
                    None => String::new(),
                };
                let mark = Moon::of_lunar_day(ld).glyph();
                if today {
                    solar.push(format!("{d:>2}{mark}{short:<3}"), p.button);
                } else {
                    solar
                        .push(format!("{d:>2}"), style)
                        .push(mark, p.dim)
                        .push(format!("{short:<3}"), lunar_style(ld, p));
                }
            }
        }
        rows.push(solar);
        if tall {
            rows.push(lunar);
        }
    }
    rows
}

/// The week of `date` in cells of `cell` (4 or 5): the heading, the solar days with their moon
/// mark and, `tall`, the lunar days under them. Days of the next or last month are dim.
fn week_rows(date: Date, cell: u16, tall: bool, lang: Lang, p: &Palette) -> Vec<CalLine> {
    let mut head = CalLine::default();
    for (i, name) in weekday_names(lang).iter().enumerate() {
        let style = if i == 6 { p.crit } else { p.dim };
        head.pad_to(i as u16 * cell)
            .push(format!("{name:>3}"), style);
    }
    let (mut solar, mut lunar) = (CalLine::default(), CalLine::default());
    let monday = epoch_days(date) - weekday_index(date) as i64;
    for k in 0..7 {
        let d = date_of_epoch_days(monday + k);
        let x = k as u16 * cell;
        let style = day_style(d, date, d.1 == date.1, p);
        let l = lunar_of(d);
        let ld = l.map_or(0, |l| l.0);
        solar.pad_to(x).push(format!("{:>3}", d.2), style);
        if Moon::of_lunar_day(ld) != Moon::None {
            solar.push(Moon::of_lunar_day(ld).glyph(), p.dim);
        }
        let short = match l {
            Some((1, month)) if month < 10 => format!("1/{month}"),
            Some((day, _)) => day.to_string(),
            None => String::new(),
        };
        let lstyle = if d == date {
            p.button
        } else {
            lunar_style(ld, p)
        };
        lunar.pad_to(x).push(format!("{short:>3}"), lstyle);
    }
    let mut rows = vec![head, solar];
    if tall {
        rows.push(lunar);
    }
    rows
}

/// Most cells a good-hour box takes: wider boxes only spread name and hours apart.
const BOX_MAX: u16 = 18;

/// The good hours as filled boxes, three to a row (two below 38 cells): the branch at the left,
/// its hours at the right. Empty when a box cannot hold its widest entry.
fn hour_boxes(hours: &[(String, String)], w: u16, p: &Palette) -> Vec<CalLine> {
    let cols: u16 = if w >= 38 { 3 } else { 2 };
    let bw = (w.saturating_sub(cols - 1) / cols).min(BOX_MAX);
    let need = hours
        .iter()
        .map(|(n, s)| 1 + text_width(n) + 1 + text_width(s) + 1)
        .max()
        .unwrap_or(0);
    if hours.is_empty() || bw < need {
        return Vec::new();
    }
    let surface = p
        .line
        .fg
        .map_or(Style::default(), |c| Style::default().bg(c));
    let text = p.text.patch(surface);
    hours
        .chunks(usize::from(cols))
        .map(|row| {
            let mut l = CalLine::default();
            for (i, (name, span)) in row.iter().enumerate() {
                let gap = bw - 2 - text_width(name) - text_width(span);
                l.pad_to(i as u16 * (bw + 1))
                    .push(" ", surface)
                    .push(name.clone(), text.add_modifier(Modifier::BOLD))
                    .push(" ".repeat(usize::from(gap)), surface)
                    .push(span.clone(), text)
                    .push(" ", surface);
            }
            l
        })
        .collect()
}

/// `label value` in the almanac's columns: the label at 0, the value at the gutter.
fn labelled(l: &mut CalLine, x: u16, gutter: u16, label: &str, value: (&str, Style), p: &Palette) {
    l.pad_to(x).push(label, p.dim);
    let vx = (x + gutter).max(l.left_width() + 1);
    l.pad_to(vx).push(value.0, value.1);
}

/// The three layouts of a row of one or two label/value pairs, widest first: two columns, joined
/// on one row (`Tiết X · Trực Y`), one pair per row. `joined` overrides the joined row.
fn pair_forms(
    a: (&str, &str, Style),
    b: Option<(&str, &str, Style)>,
    joined: Option<CalLine>,
    p: &Palette,
) -> Vec<Vec<CalLine>> {
    let mut columns = CalLine::default();
    labelled(&mut columns, 0, LIST_GUTTER, a.0, (a.1, a.2), p);
    let Some(b) = b else {
        let short = CalLine::of(&[(&format!("{} ", a.0), p.dim), (a.1, a.2)]);
        return vec![vec![columns], vec![short]];
    };
    let x = PAIR_X.max(columns.left_width() + 2);
    labelled(&mut columns, x, PAIR_GUTTER, b.0, (b.1, b.2), p);
    let one = |l: &str, v: &str, s: Style| CalLine::of(&[(&format!("{l} "), p.dim), (v, s)]);
    let joined = joined.unwrap_or_else(|| {
        let mut j = one(a.0, a.1, a.2);
        j.push(" · ", p.sep).left.extend(one(b.0, b.1, b.2).left);
        j
    });
    vec![
        vec![columns],
        vec![joined],
        vec![one(a.0, a.1, a.2), one(b.0, b.1, b.2)],
    ]
}

/// `● new moon  ○ full moon` at the right edge of `w`.
fn legend(w: u16, lang: Lang, p: &Palette) -> CalLine {
    let mut l = CalLine::default();
    l.push(Moon::New.glyph(), p.dim)
        .push(format!(" {}  ", i18n::t(lang, "welcome.cal_new")), p.dim)
        .push(Moon::Full.glyph(), p.dim)
        .push(format!(" {}", i18n::t(lang, "welcome.cal_full")), p.dim);
    let pad = w.saturating_sub(l.width());
    l.left
        .insert(0, (" ".repeat(usize::from(pad)), Style::default()));
    l
}

fn rule_line(w: u16, p: &Palette) -> CalLine {
    CalLine::of(&[(&"─".repeat(usize::from(w)), p.line)])
}

/// The saying of the day under a rule, in quotes and italic. The almanac picks it from the
/// date (its JDN), so the same day always shows the same saying (USER-13: code decides).
fn proverb(day: &Day, w: u16, p: &Palette) -> Vec<CalLine> {
    let Some(rows) = wrap_words(&format!("“{}”", day.saying), w) else {
        return Vec::new();
    };
    let mut lines = vec![rule_line(w, p)];
    lines.extend(
        rows.iter()
            .map(|r| CalLine::of(&[(r, p.dim.add_modifier(Modifier::ITALIC))])),
    );
    lines
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// The left-bottom page: the hero with its can chi column and the month grid.
    Page,
    /// The narrow column: the date in the rule (or the hero) and a week strip.
    Strip { cell: u16 },
}

/// Every part of the card for `day` at width `w`, in display order, with its forms and priority
/// (02_ui-spec-w1.md). The first item is the head (hero or its one-row lunar form).
fn card_items(
    day: &Day,
    date: Date,
    w: u16,
    shape: Shape,
    lang: Lang,
    p: &Palette,
) -> Vec<CalItem> {
    let (dc, mc, yc) = (
        day.day_can_chi.to_string(),
        day.month_can_chi.to_string(),
        day.year_can_chi.to_string(),
    );
    let spirit = (
        day.spirit.label(),
        if day.is_hoang_dao() { p.ok } else { p.warn },
    );
    let good: Vec<&vr_almanac::Hour> = day.auspicious_hours().collect();
    let names: Vec<String> = good
        .iter()
        .map(|h| h.can_chi.branch.name().to_string())
        .collect();
    let spans: Vec<String> = good
        .iter()
        .map(|h| format!("{} {}–{}", h.can_chi.branch.name(), h.start, h.end))
        .collect();
    let pairs: Vec<(String, String)> = good
        .iter()
        .map(|h| {
            (
                h.can_chi.branch.name().to_string(),
                format!("{}–{}", h.start, h.end),
            )
        })
        .collect();
    let hours_label = ("Giờ tốt", p.dim);
    let mut boxes = vec![CalLine::of(&[hours_label])];
    boxes.extend(hour_boxes(&pairs, w, p));
    let boxes = if boxes.len() > 1 { boxes } else { Vec::new() };
    let hours = vec![
        wrap_list(hours_label, &names, " ", w, p),
        wrap_list(hours_label, &spans, ", ", w, p),
        boxes,
    ];
    let good_mansion = day.mansion.is_auspicious();
    let mansion_style = if good_mansion { p.ok } else { p.warn };
    let verdict = if good_mansion { " (tốt)" } else { " (xấu)" };
    let full_star = format!("{}{verdict}", day.mansion.full_name());
    let short_star = format!("{}{verdict}", day.mansion.name());
    let mut star = pair_forms(("Sao", &full_star, mansion_style), None, None, p);
    star.push(vec![CalLine::of(&[
        ("Sao ", p.dim),
        (&short_star, mansion_style),
    ])]);
    let term = pair_forms(
        ("Tiết", day.solar_term.name(), p.text),
        Some(("Trực", day.officer.name(), p.text)),
        None,
        p,
    );
    let clash = CalLine::of(&[
        (&spirit.0, spirit.1),
        (" · ", p.sep),
        ("Xung tuổi ", p.dim),
        (day.clashing_branch.name(), p.text),
    ]);
    let spirit_forms = pair_forms(
        ("Ngày", &spirit.0, spirit.1),
        Some(("Xung tuổi", day.clashing_branch.name(), p.text)),
        Some(clash),
        p,
    );
    let gods = pair_forms(
        ("Hỷ thần", day.joy_god.name(), p.text),
        Some(("Tài thần", day.wealth_god.name(), p.text)),
        None,
        p,
    );
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (good_for, avoid) = (list(day.good_for()), list(day.avoid()));
    let good_label = ("Nên", p.head.remove_modifier(Modifier::BOLD));
    let avoid_label = ("Kiêng", p.crit.remove_modifier(Modifier::BOLD));
    let good_for_forms = vec![
        cut_list(good_label, &good_for, w, p),
        wrap_list(good_label, &good_for, ", ", w, p),
    ];
    let avoid_forms = vec![
        cut_list(avoid_label, &avoid, w, p),
        wrap_list(avoid_label, &avoid, ", ", w, p),
    ];
    let mut items = Vec::new();
    match shape {
        Shape::Page => {
            let head = hero(day, date, w, true, lang, p).unwrap_or_default();
            items.push(CalItem::new(1, vec![head], w));
            items.push(CalItem::new(
                2,
                vec![
                    month_rows(date, w, false, lang, p),
                    month_rows(date, w, true, lang, p),
                ],
                w,
            ));
        }
        Shape::Strip { cell } => {
            let lunar = [
                (lunar_text(&day.lunar), true),
                (lunar_short(&day.lunar), true),
                (lunar_short(&day.lunar), false),
            ]
            .into_iter()
            .map(|(l, with_day)| {
                let mut line = CalLine::default();
                line.push(format!("{} ", i18n::t(lang, "welcome.cal_lunar")), p.dim)
                    .push(l, p.text);
                if with_day {
                    line.push(" · ", p.sep)
                        .push("Ngày ", p.dim)
                        .push(dc.clone(), p.text);
                }
                line
            })
            .find(|l| l.width() <= w);
            let big = hero(day, date, w, false, lang, p).unwrap_or_default();
            items.push(CalItem::new(1, vec![lunar.into_iter().collect(), big], w));
            let week = if cell > 0 {
                vec![
                    week_rows(date, cell, false, lang, p),
                    week_rows(date, cell, true, lang, p),
                ]
            } else {
                Vec::new()
            };
            items.push(CalItem::new(2, week, w));
        }
    }
    items.push(CalItem::new(11, vec![vec![legend(w, lang, p)]], w).late());
    if shape == Shape::Page {
        items.push(CalItem::new(12, vec![vec![rule_line(w, p)]], w).late());
    } else {
        let months = vec![
            vec![CalLine::of(&[
                ("Tháng ", p.dim),
                (&mc, p.text),
                (" · ", p.sep),
                ("Năm ", p.dim),
                (&yc, p.text),
            ])],
            vec![CalLine::of(&[("Tháng ", p.dim), (&mc, p.text)])],
        ];
        items.push(CalItem::one_of(6, months, w));
    }
    items.push(CalItem::one_of(4, term, w));
    items.push(CalItem::one_of(5, spirit_forms, w));
    items.push(CalItem::one_of(9, star, w));
    items.push(CalItem::one_of(10, gods, w));
    items.push(CalItem::new(3, hours, w));
    items.push(CalItem::new(7, good_for_forms, w));
    items.push(CalItem::new(8, avoid_forms, w));
    items.push(CalItem::new(13, vec![proverb(day, w, p)], w).late());
    items
}

/// The card's rule: the title at the left, `right` (the month) at the right edge when both fit.
fn header(pen: &mut Pen, row: u16, title: &str, right: Option<&str>, p: &Palette) {
    pen.rule(row, title, p.head, p.line);
    if let Some(r) = right {
        let r = format!(" {r}");
        if text_width(title) + 4 + text_width(&r) <= pen.width {
            pen.put_right(row, &r, p.dim);
        }
    }
}

/// Narrowest column that holds the grid and a useful page.
pub(super) const PAGE_MIN_WIDTH: u16 = 52;

/// Rows the left-bottom form needs at least: the rule, the hero, the weekday heading, a row per
/// week and one almanac row. Less than that and the narrow form on the right shows more of the
/// day.
fn page_rows_needed(date: Date) -> u16 {
    1 + 3 + 1 + weeks_in(date) + 1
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

/// The left-bottom form, the card of the design: from `row` to the bottom of the column, the
/// rule with the month, the hero, the month grid and the almanac parts that fit by priority.
/// Returns false, drawing nothing, when the column is too narrow or too short, or the almanac
/// does not know the date.
pub(super) fn left_bottom(pen: &mut Pen, row: u16, lang: Lang, p: &Palette) -> bool {
    let date = today();
    let Some(day) = almanac_day(date) else {
        return false;
    };
    let rows = pen.rows().saturating_sub(row);
    if pen.width < PAGE_MIN_WIDTH || rows < page_rows_needed(date) {
        return false;
    }
    let month = i18n::tf(lang, "welcome.cal_month", &[("m", &date.1), ("y", &date.0)]);
    header(pen, row, i18n::t(lang, "welcome.calendar"), Some(&month), p);
    let items = card_items(&day, date, pen.width, Shape::Page, lang, p);
    let chosen = fit(&items, usize::from(rows - 1));
    for (i, line) in chosen_lines(items, chosen).iter().enumerate() {
        cal_line(pen, row + 1 + i as u16, line);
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

/// The narrow form: from `row` down a blank row, the rule, the day's head (the lunar row, or
/// the hero when rows allow), the week strip and the almanac parts that fit by priority.
/// Nothing is drawn when not even the head fits.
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
        pen.rule(rule, title, p.head, p.line);
        cal_line(pen, rule + 1, &line);
        return;
    };
    let cell = match pen.width {
        35.. => 5,
        28..=34 => 4,
        _ => 0,
    };
    let items = card_items(&day, date, pen.width, Shape::Strip { cell }, lang, p);
    let chosen = fit(&items, rows);
    let Some(head) = chosen[0] else {
        return;
    };
    // The hero carries the weekday and the date; the one-row head leaves them to the rule.
    if items[0].forms[head].len() > 1 {
        let month = i18n::tf(lang, "welcome.cal_month", &[("m", &date.1), ("y", &date.0)]);
        header(pen, rule, title, Some(&month), p);
    } else {
        header(
            pen,
            rule,
            &strip_label(lang, date, &day, pen.width),
            None,
            p,
        );
    }
    for (i, line) in chosen_lines(items, chosen).iter().enumerate() {
        cal_line(pen, rule + 1 + i as u16, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ColorDepth, Theme};

    fn palette() -> Palette {
        Palette::new(&Theme::synthwave_with(ColorDepth::TrueColor))
    }

    fn text(l: &CalLine) -> String {
        l.left.iter().map(|(s, _)| s.as_str()).collect()
    }

    /// The style of the cell at `x` of `l`.
    fn style_at(l: &CalLine, x: u16) -> Style {
        let mut at = 0;
        for (s, st) in &l.left {
            let w = text_width(s);
            if x < at + w {
                return *st;
            }
            at += w;
        }
        panic!("{x} is past {:?}", text(l));
    }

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
            let solar = i18n::t(lang, "welcome.cal_solar");
            let lunar = i18n::t(lang, "welcome.cal_lunar");
            assert!(!solar.is_empty() && solar != "welcome.cal_solar");
            assert!(!lunar.is_empty() && lunar != "welcome.cal_lunar");
        }
        assert_eq!(i18n::t(Lang::Vi, "welcome.cal_solar"), "Dương lịch");
        assert_eq!(i18n::t(Lang::Vi, "welcome.cal_new"), "trăng non");
        assert_eq!(i18n::t(Lang::Vi, "welcome.cal_full"), "trăng tròn");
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

    #[test]
    fn big_numbers_are_three_rows_of_block_glyphs_one_cell_between_digits() {
        let one = big_number(1);
        assert_eq!(
            one.iter().map(|r| text_width(r)).collect::<Vec<_>>(),
            [3, 3, 3]
        );
        let twelve = big_number(12);
        assert_eq!(
            twelve[0],
            format!("{} {}", big_digit(1)[0], big_digit(2)[0])
        );
        for d in 0..=31 {
            let rows = big_number(d);
            let w = text_width(&rows[0]);
            assert_eq!(w, if d < 10 { 3 } else { 7 }, "{d}");
            for r in &rows {
                assert_eq!(text_width(r), w, "{d}");
                assert!(r.chars().all(|c| " ▀▄█".contains(c)), "{d}: {r}");
            }
            // Every digit draws something on its top and bottom rows: none reads as blank.
            assert!(rows[0].trim() != "" && rows[2].trim() != "", "{d}");
        }
        // Each of the ten digits is told apart from the others.
        let all: Vec<[&str; 3]> = (0..10).map(big_digit).collect();
        for i in 0..10 {
            for j in i + 1..10 {
                assert_ne!(all[i], all[j], "{i} and {j}");
            }
        }
    }

    #[test]
    fn the_hero_puts_numeral_dates_and_can_chi_where_the_design_has_them() {
        let p = palette();
        let day = Almanac::for_date(2026, 12, 1);
        let rows = hero(&day, (2026, 12, 1), 54, true, Lang::Vi, &p).unwrap();
        let t: Vec<String> = rows.iter().map(text).collect();
        assert!(t[0].starts_with("▄█   Thứ Ba"), "{t:?}");
        assert!(t[1].contains("Dương lịch 01/12/2026"), "{t:?}");
        assert!(t[2].contains("Âm lịch 23/10"), "{t:?}");
        for (r, (label, value)) in [
            ("Ngày", day.day_can_chi.to_string()),
            ("Tháng", day.month_can_chi.to_string()),
            ("Năm", day.year_can_chi.to_string()),
        ]
        .iter()
        .enumerate()
        {
            let col = t[r].chars().skip(36).collect::<String>();
            assert!(col.starts_with("│ "), "{t:?}");
            assert_eq!(col.chars().skip(2).collect::<String>().trim_end(), {
                format!("{label:<7}{value}")
            });
            assert!(rows[r].width() <= 54);
        }
        assert_eq!(style_at(&rows[0], 1).fg, p.button.bg);
        assert!(style_at(&rows[0], 1).add_modifier.contains(Modifier::BOLD));
        // Without the column (a narrow strip) the day's can chi joins the lunar date.
        let narrow = hero(&day, (2026, 12, 1), 36, false, Lang::Vi, &p).unwrap();
        assert!(text(&narrow[2]).contains(&format!("Âm lịch 23/10 · Ngày {}", day.day_can_chi)));
        assert!(!narrow.iter().any(|l| text(l).contains('│')));
        // Too narrow for even the dates: no hero.
        assert!(hero(&day, (2026, 12, 1), 20, false, Lang::Vi, &p).is_none());
    }

    #[test]
    fn the_month_grid_marks_today_the_moons_and_the_first_lunar_day() {
        let p = palette();
        let date = (2026, 12, 1);
        let lunar = lunar_of_month(2026, 12);
        let new = lunar.iter().position(|l| l.unwrap().0 == 1).unwrap() as u32 + 1;
        let full = lunar.iter().position(|l| l.unwrap().0 == 15).unwrap() as u32 + 1;
        let new_month = lunar[new as usize - 1].unwrap().1;
        // Two rows per week: heading, then solar and lunar rows, the first day a Tuesday.
        let tall = month_rows(date, 54, true, Lang::Vi, &p);
        assert_eq!(tall.len(), 1 + 2 * 5);
        let head = text(&tall[0]);
        assert_eq!(
            head.split_whitespace().collect::<Vec<_>>(),
            ["T2", "T3", "T4", "T5", "T6", "T7", "CN"]
        );
        assert_eq!(
            style_at(&tall[0], head.find("CN").unwrap() as u16).fg,
            p.crit.fg
        );
        // Today: column T3 (cells 7..13), a filled block over both rows.
        assert_eq!(&text(&tall[1])[..13], format!("{}1  ", " ".repeat(10)));
        for x in 7..13 {
            assert_eq!(style_at(&tall[1], x), p.button, "{x}");
            assert_eq!(style_at(&tall[2], x), p.button, "{x}");
        }
        assert_eq!(
            text(&tall[2])[7..13].trim(),
            lunar[0].unwrap().0.to_string()
        );
        let lunar_rows: String = tall
            .iter()
            .skip(2)
            .step_by(2)
            .map(text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            lunar_rows.contains(&format!("●1/{new_month}")),
            "{lunar_rows}"
        );
        assert!(lunar_rows.contains("○15"), "{lunar_rows}");
        let week_of = |d: u32| (weekday_index((2026, 12, 1)) + d as usize - 1) / 7;
        assert!(text(&tall[2 + 2 * week_of(full)]).contains("○15"));
        assert!(text(&tall[2 + 2 * week_of(new)]).contains('●'));
        // One row per week: `{solar:>2}{moon}{lunar}` in each six-cell column.
        let short = month_rows(date, 54, false, Lang::Vi, &p);
        assert_eq!(short.len(), 1 + 5);
        assert!(text(&short[0]).starts_with("T2     T3"));
        assert_eq!(
            &text(&short[1])[7..13],
            format!(" 1 {:<3}", lunar[0].unwrap().0)
        );
        assert!(text(&short[1 + week_of(full)]).contains("○15"));
        // Too narrow for six-cell columns: no grid.
        assert!(month_rows(date, 41, false, Lang::Vi, &p).is_empty());
    }

    #[test]
    fn the_week_strip_shows_the_lunar_row_when_tall() {
        let p = palette();
        let rows = week_rows((2026, 12, 1), 5, true, Lang::Vi, &p);
        assert_eq!(rows.len(), 3);
        // Monday 30 Nov (another month, dim), then today in the chip.
        assert!(
            text(&rows[1]).starts_with(" 30    1"),
            "{:?}",
            text(&rows[1])
        );
        assert_eq!(style_at(&rows[1], 1), p.dim);
        assert_eq!(style_at(&rows[1], 7), p.button);
        assert_eq!(style_at(&rows[2], 7), p.button);
        assert_eq!(week_rows((2026, 12, 1), 5, false, Lang::Vi, &p).len(), 2);
    }

    #[test]
    fn good_hours_are_filled_boxes_name_left_hours_right() {
        let p = palette();
        let hours: Vec<(String, String)> = [
            ("Tý", "23–1"),
            ("Dần", "3–5"),
            ("Mão", "5–7"),
            ("Ngọ", "11–13"),
            ("Mùi", "13–15"),
            ("Dậu", "17–19"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let rows = hour_boxes(&hours, 54, &p);
        assert_eq!(rows.len(), 2);
        let surface = p.line.fg;
        for r in &rows {
            assert!(r.width() <= 54);
            // Boxes of 17 cells with one cell of air between.
            for x in (0..17).chain(18..35).chain(36..53) {
                assert_eq!(style_at(r, x).bg, surface, "{x} in {:?}", text(r));
            }
            assert_eq!(style_at(r, 17).bg, None);
        }
        let gap = " ".repeat(9);
        assert_eq!(
            text(&rows[0]),
            format!(" Tý{gap}23–1   Dần{gap}3–5   Mão{gap}5–7 ")
        );
        assert!(style_at(&rows[0], 1).add_modifier.contains(Modifier::BOLD));
        // Narrower: two to a row.
        assert_eq!(hour_boxes(&hours, 36, &p).len(), 3);
        // Too narrow for a box: none.
        assert!(hour_boxes(&hours, 20, &p).is_empty());
    }

    #[test]
    fn the_proverb_is_the_almanac_saying_of_the_date_in_quotes() {
        let p = palette();
        let a = Almanac::for_date(2026, 12, 1);
        let rows = proverb(&a, 54, &p);
        assert!(text(&rows[0]).chars().all(|c| c == '─'));
        let quote: String = rows[1..].iter().map(text).collect::<Vec<_>>().join(" ");
        assert_eq!(quote, format!("“{}”", a.saying));
        assert!(
            style_at(&rows[1], 0)
                .add_modifier
                .contains(Modifier::ITALIC)
        );
        // The same date always gives the same saying; the next day the almanac's next one.
        assert_eq!(Almanac::for_date(2026, 12, 1).saying, a.saying);
        let days: std::collections::HashSet<&str> = (1..=10)
            .map(|d| Almanac::for_date(2026, 12, d).saying)
            .collect();
        assert!(days.len() > 1, "one saying for ten days");
    }

    #[test]
    fn the_page_keeps_hero_grid_and_hours_first_and_drops_the_proverb_first() {
        let p = palette();
        let date = (2026, 12, 1);
        let day = Almanac::for_date(2026, 12, 1);
        let lines_for = |rows: usize| -> Vec<String> {
            let items = card_items(&day, date, 54, Shape::Page, Lang::Vi, &p);
            let chosen = fit(&items, rows);
            chosen_lines(items, chosen).iter().map(text).collect()
        };
        // The minimum (page_rows_needed less the rule): hero, one-row weeks, the hour names.
        let least = lines_for(usize::from(page_rows_needed(date)) - 1);
        assert_eq!(least.len(), 10);
        assert!(least[9].starts_with("Giờ tốt  "), "{least:?}");
        // 120x40 has 15: the two-column rows come in, the proverb and the legend stay out.
        let mid = lines_for(15).join("\n");
        for need in ["Tiết", "Xung tuổi", "Nên", "Kiêng", "Sao"] {
            assert!(mid.contains(need), "{need}:\n{mid}");
        }
        assert!(!mid.contains('“') && !mid.contains("trăng non"), "{mid}");
        // Plenty of rows: everything, the grid in two rows per week, the boxes, the proverb.
        let all = lines_for(40).join("\n");
        assert!(
            all.contains("trăng non") && all.contains('“') && all.contains("Hỷ thần"),
            "{all}"
        );
        assert!(all.contains("1/11"), "{all}");
    }
}
