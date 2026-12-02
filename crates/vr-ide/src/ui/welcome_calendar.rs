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
#[derive(Clone, Copy)]
struct Cols {
    /// Cells of the label column of a label/value row.
    list: u16,
    /// Where the second label of a two-column almanac row starts, and the cells its label takes.
    pair_x: u16,
    pair: u16,
}

/// The narrow strip.
const STRIP_COLS: Cols = Cols {
    list: 9,
    pair_x: 31,
    pair: 11,
};
/// The page: the value columns of the design image, measured on it (value 1 at 9.8 cells, label 2
/// at 28.9, value 2 at 38.7 of a 55.7-cell card).
const PAGE_COLS: Cols = Cols {
    list: 10,
    pair_x: 29,
    pair: 10,
};

/// `label` padded with spaces to the list gutter (two spaces at least).
fn gutter(label: &str, list: u16) -> String {
    let pad = list.max(text_width(label) + 2) - text_width(label);
    format!("{label}{}", " ".repeat(usize::from(pad)))
}

/// `label  a, b, c` wrapped at `w`, later rows under the first item.
fn wrap_list(
    label: (&str, Style),
    items: &[String],
    sep: &str,
    w: u16,
    cols: Cols,
    p: &Palette,
) -> Vec<CalLine> {
    let indent = cols.list.max(text_width(label.0) + 2);
    let mut lines = vec![CalLine::of(&[(&gutter(label.0, cols.list), label.1)])];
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
    let mut line = CalLine::of(&[(&gutter(label.0, STRIP_COLS.list), label.1)]);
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

/// The big numeral: the card's hot pink, bold, the colour of the today block.
fn accent(p: &Palette) -> Style {
    p.pink.add_modifier(Modifier::BOLD)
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

/// Cells of the hero's can chi column left of its values: the bar, a space, the label column
/// (`Tháng` and two cells).
const HERO_COLUMN_HEAD: u16 = 2 + 7;

/// Where the hero's text starts at least: the image leaves nine cells for the numeral.
const HERO_TEXT_X: u16 = 9;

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
    // The image leaves nine cells for the numeral; the narrow strip keeps the tight gap.
    let tx = if w >= PAGE_MIN_WIDTH {
        (text_width(&digits[0]) + 3).max(HERO_TEXT_X)
    } else {
        text_width(&digits[0]) + 3
    };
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
    let can_chi = [
        ("Ngày", day.day_can_chi.to_string()),
        ("Tháng", day.month_can_chi.to_string()),
        ("Năm", day.year_can_chi.to_string()),
    ];
    // The longest value ends at the right edge, as in the image.
    let longest = can_chi
        .iter()
        .map(|(_, v)| text_width(v))
        .max()
        .unwrap_or(0);
    let col_x = w.saturating_sub(HERO_COLUMN_HEAD + longest);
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
        p.pink
    } else {
        p.text
    }
}

/// The `i`-th of seven columns of a grid `w` cells wide: (first cell, cells), so the seven fill
/// `w` exactly, as the image's columns fill the card.
fn column_span(i: u16, w: u16) -> (u16, u16) {
    let x = i * w / 7;
    (x, (i + 1) * w / 7 - x)
}

/// The mark and the number of the lunar day under a solar day in `w` cells: `●` and `1/11` on
/// the first day of a lunar month, `○` and `15` on the full moon, else just the day; shorter
/// forms when the cell is narrow.
fn lunar_parts((day, month): (u8, u8), w: u16) -> (&'static str, String) {
    let mark = Moon::of_lunar_day(day).glyph();
    let forms = match day {
        1 => vec![
            (mark, format!("1/{month}")),
            ("", format!("1/{month}")),
            (mark, "1".to_string()),
            ("", "1".to_string()),
        ],
        15 => vec![(mark, "15".to_string()), ("", "15".to_string())],
        d => vec![("", d.to_string())],
    };
    forms
        .into_iter()
        .find(|(m, t)| text_width(m) + text_width(t) <= w)
        .unwrap_or(("", String::new()))
}

/// The month grid of the image: the weekday heading, then per week the solar days and, under
/// them, the lunar days, both centred in their column; today is a filled block over the two
/// rows; Sunday's numbers are pink; the new and full moon marks sit before the lunar number.
/// `week_gap` puts a blank row between weeks. Days of the other months stay empty. Empty when
/// a column is too narrow.
fn month_grid(date: Date, w: u16, week_gap: bool, lang: Lang, p: &Palette) -> Vec<CalLine> {
    if w / 7 < 7 {
        return Vec::new();
    }
    let (y, m, _) = date;
    let mut head = CalLine::default();
    for (i, name) in weekday_names(lang).iter().enumerate() {
        let (x, cw) = column_span(i as u16, w);
        let style = if i == 6 { p.pink } else { p.dim };
        head.pad_to(x).push(center(name, cw - 1), style);
    }
    let mut rows = vec![head];
    if week_gap {
        rows.push(CalLine::default());
    }
    let first = weekday_index((y, m, 1));
    let days = days_in_month(y, m) as usize;
    for week in 0..usize::from(weeks_in(date)) {
        if week > 0 && week_gap {
            rows.push(CalLine::default());
        }
        let (mut solar, mut lunar) = (CalLine::default(), CalLine::default());
        for col in 0..7 {
            let slot = week * 7 + col;
            if slot < first || slot >= first + days {
                continue;
            }
            let d = (slot - first + 1) as u32;
            let this = (y, m, d);
            let (x, cw) = column_span(col as u16, w);
            let cc = cw - 1;
            let today = this == date;
            let l = lunar_of(this);
            let (mark, num) = l.map(|l| lunar_parts(l, cc)).unwrap_or(("", String::new()));
            let shown = text_width(mark) + text_width(&num);
            let left = cc.saturating_sub(shown).div_ceil(2);
            let right = cc.saturating_sub(shown + left);
            let ld = l.map_or(0, |l| l.0);
            solar
                .pad_to(x)
                .push(center(&d.to_string(), cc), day_style(this, date, true, p));
            lunar.pad_to(x);
            if today {
                lunar.push(center(&format!("{mark}{num}"), cc), p.button);
            } else {
                lunar.push(" ".repeat(usize::from(left)), Style::default());
                if !mark.is_empty() {
                    lunar.push(mark, p.accent);
                }
                lunar.push(num, lunar_style(ld, p));
                lunar.push(" ".repeat(usize::from(right)), Style::default());
            }
        }
        rows.push(solar);
        rows.push(lunar);
    }
    rows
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

/// The week of `date` in cells of `cell` (4 or 5): the heading, the solar days with their moon
/// mark and, `tall`, the lunar days under them. Days of the next or last month are dim.
fn week_rows(date: Date, cell: u16, tall: bool, lang: Lang, p: &Palette) -> Vec<CalLine> {
    let mut head = CalLine::default();
    for (i, name) in weekday_names(lang).iter().enumerate() {
        let style = if i == 6 { p.pink } else { p.dim };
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

/// The good hours as boxes on the `surface` fill, three to a row (two below 38 cells), together
/// as wide as `w`: the branch at the left, its hours at the right. A cell column of air between
/// boxes stands for the image's gap. Empty when a box cannot hold its widest entry.
fn hour_boxes(hours: &[(String, String)], w: u16, p: &Palette) -> Vec<CalLine> {
    let cols: u16 = if w >= 38 { 3 } else { 2 };
    let room = w.saturating_sub(cols - 1);
    let need = hours
        .iter()
        .map(|(n, s)| 1 + text_width(n) + 1 + text_width(s) + 1)
        .max()
        .unwrap_or(0);
    if hours.is_empty() || room / cols < need {
        return Vec::new();
    }
    let surface = p.surface;
    let name_style = p.text.patch(surface);
    let span_style = p.dim.patch(surface);
    hours
        .chunks(usize::from(cols))
        .map(|row| {
            let mut l = CalLine::default();
            for (i, (name, span)) in row.iter().enumerate() {
                let i = i as u16;
                // The first boxes take the cells that do not divide evenly.
                let x = i * (room / cols) + i.min(room % cols) + i;
                let bw = room / cols + u16::from(i < room % cols);
                let gap = bw - 2 - text_width(name) - text_width(span);
                l.pad_to(x)
                    .push(" ", surface)
                    .push(name.clone(), name_style)
                    .push(" ".repeat(usize::from(gap)), surface)
                    .push(span.clone(), span_style)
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
    cols: Cols,
    p: &Palette,
) -> Vec<Vec<CalLine>> {
    let mut columns = CalLine::default();
    labelled(&mut columns, 0, cols.list, a.0, (a.1, a.2), p);
    let Some(b) = b else {
        let short = CalLine::of(&[(&format!("{} ", a.0), p.dim), (a.1, a.2)]);
        return vec![vec![columns], vec![short]];
    };
    let x = cols.pair_x.max(columns.left_width() + 2);
    labelled(&mut columns, x, cols.pair, b.0, (b.1, b.2), p);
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
    l.push(Moon::New.glyph(), p.accent)
        .push(format!(" {}  ", i18n::t(lang, "welcome.cal_new")), p.dim)
        .push(Moon::Full.glyph(), p.accent)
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
            .map(|r| CalLine::of(&[(r, p.accent.add_modifier(Modifier::ITALIC))])),
    );
    lines
}

/// Every part of the card for `day` at width `w`, in display order, with its forms and priority
/// (02_ui-spec-w1.md). The first item is the head (hero or its one-row lunar form).
fn card_items(day: &Day, date: Date, w: u16, cell: u16, lang: Lang, p: &Palette) -> Vec<CalItem> {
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
        .map(|h| format!("{} {}-{}", h.can_chi.branch.name(), h.start, h.end))
        .collect();
    let pairs: Vec<(String, String)> = good
        .iter()
        .map(|h| {
            (
                h.can_chi.branch.name().to_string(),
                format!("{}-{}", h.start, h.end),
            )
        })
        .collect();
    let hours_label = ("Giờ tốt", p.dim);
    let mut boxes = vec![CalLine::of(&[hours_label])];
    boxes.extend(hour_boxes(&pairs, w, p));
    let boxes = if boxes.len() > 1 { boxes } else { Vec::new() };
    let hours = vec![
        wrap_list(hours_label, &names, " ", w, STRIP_COLS, p),
        wrap_list(hours_label, &spans, ", ", w, STRIP_COLS, p),
        boxes,
    ];
    let good_mansion = day.mansion.is_auspicious();
    let mansion_style = if good_mansion { p.ok } else { p.warn };
    let verdict = if good_mansion { " (tốt)" } else { " (xấu)" };
    let full_star = format!("{}{verdict}", day.mansion.full_name());
    let short_star = format!("{}{verdict}", day.mansion.name());
    let mut star = pair_forms(
        ("Sao", &full_star, mansion_style),
        None,
        None,
        STRIP_COLS,
        p,
    );
    star.push(vec![CalLine::of(&[
        ("Sao ", p.dim),
        (&short_star, mansion_style),
    ])]);
    let term = pair_forms(
        ("Tiết", day.solar_term.name(), p.text),
        Some(("Trực", day.officer.name(), p.text)),
        None,
        STRIP_COLS,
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
        STRIP_COLS,
        p,
    );
    let gods = pair_forms(
        ("Hỷ thần", day.joy_god.name(), p.text),
        Some(("Tài thần", day.wealth_god.name(), p.text)),
        None,
        STRIP_COLS,
        p,
    );
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (good_for, avoid) = (list(day.good_for()), list(day.avoid()));
    let good_label = ("Nên", p.head.remove_modifier(Modifier::BOLD));
    let avoid_label = ("Kiêng", p.pink);
    let good_for_forms = vec![
        cut_list(good_label, &good_for, w, p),
        wrap_list(good_label, &good_for, ", ", w, STRIP_COLS, p),
    ];
    let avoid_forms = vec![
        cut_list(avoid_label, &avoid, w, p),
        wrap_list(avoid_label, &avoid, ", ", w, STRIP_COLS, p),
    ];
    let mut items = Vec::new();
    {
        // The one-row head, the longest of its forms that fits: the hero's three rows in a line.
        let lunar = [(true, true), (true, false), (false, false)]
            .into_iter()
            .map(|(with_weekday, with_day)| {
                let mut line = CalLine::default();
                if with_weekday {
                    line.push(
                        format!("{} ", weekday_title(day.weekday)),
                        p.text.add_modifier(Modifier::BOLD),
                    );
                }
                line.push(solar_text(date), p.dim)
                    .push(" · ", p.sep)
                    .push(format!("{} ", i18n::t(lang, "welcome.cal_lunar")), p.dim)
                    .push(lunar_short(&day.lunar), p.text);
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
    items.push(CalItem::new(11, vec![vec![legend(w, lang, p)]], w).late());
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

/// The strip's title row: the title at the left (no rule), `right` (the month) at the right
/// edge when both fit.
fn header(pen: &mut Pen, row: u16, title: &str, right: Option<&str>, p: &Palette) {
    pen.put(0, row, title, p.head);
    if let Some(r) = right
        && text_width(title) + 2 + text_width(r) <= pen.width
    {
        pen.put_right(row, r, p.dim);
    }
}

/// Narrowest column that holds the grid and a useful page.
pub(super) const PAGE_MIN_WIDTH: u16 = 52;

/// A part of the page with the blank row above it. `gap` is the rank of that blank row (0 none):
/// when rows run short the highest rank goes first, then the blank rows between weeks, and only
/// then do parts leave from the bottom.
struct Unit {
    gap: u8,
    lines: Vec<CalLine>,
    /// A part that only introduces the next one (a rule): never the last shown.
    opener: bool,
}

/// Ranks of the blank rows, top to bottom: under the title, under the hero, under the grid, under
/// the facts' rule, over the good hours, over the boxes, between the box rows, over Nên, over the
/// last rule.
const SECTION_GAPS: u8 = 9;

/// The first of `forms` whose rows all fit `w`.
fn first_fit(forms: Vec<Vec<CalLine>>, w: u16) -> Vec<CalLine> {
    forms
        .into_iter()
        .find(|f| f.iter().all(|l| l.width() <= w))
        .unwrap_or_default()
}

/// The parts of the page of the design image, top to bottom, at width `w`: the title row, the
/// hero, the month grid with its legend, a rule, the four rows of facts, the good hours, Nên and
/// Kiêng, a rule and the proverb. `week_gap` keeps the blank row between weeks.
fn page_units(day: &Day, date: Date, w: u16, week_gap: bool, lang: Lang, p: &Palette) -> Vec<Unit> {
    let unit = |gap: u8, lines: Vec<CalLine>| Unit {
        gap,
        lines,
        opener: false,
    };
    let month = i18n::tf(lang, "welcome.cal_month", &[("m", &date.1), ("y", &date.0)]);
    let mut title = CalLine::of(&[(i18n::t(lang, "welcome.calendar"), p.head)]);
    title
        .pad_to(w.saturating_sub(text_width(&month)))
        .push(month, p.dim);
    let mut units = vec![unit(0, vec![title])];
    if let Some(hero) = hero(day, date, w, true, lang, p) {
        units.push(unit(1, hero));
    }
    let mut grid = month_grid(date, w, week_gap, lang, p);
    if week_gap {
        grid.push(CalLine::default());
    }
    grid.push(legend(w, lang, p));
    units.push(unit(2, grid));
    units.push(Unit {
        gap: 3,
        lines: vec![rule_line(w, p)],
        opener: true,
    });
    let spirit_style = if day.is_hoang_dao() { p.ok } else { p.warn };
    let spirit = day.spirit.label();
    let good_mansion = day.mansion.is_auspicious();
    let star = format!(
        "{}{}",
        day.mansion.full_name(),
        if good_mansion { " (tốt)" } else { " (xấu)" }
    );
    let star_style = if good_mansion { p.ok } else { p.warn };
    let c = PAGE_COLS;
    let facts = [
        pair_forms(
            ("Tiết", day.solar_term.name(), p.text),
            Some(("Trực", day.officer.name(), p.text)),
            None,
            c,
            p,
        ),
        pair_forms(
            ("Ngày", &spirit, spirit_style),
            Some(("Xung tuổi", day.clashing_branch.name(), p.text)),
            None,
            c,
            p,
        ),
        pair_forms(("Sao", &star, star_style), None, None, c, p),
        pair_forms(
            ("Hỷ thần", day.joy_god.name(), p.text),
            Some(("Tài thần", day.wealth_god.name(), p.text)),
            None,
            c,
            p,
        ),
    ];
    for (i, forms) in facts.into_iter().enumerate() {
        let lines = first_fit(forms, w);
        if !lines.is_empty() {
            units.push(unit(if i == 0 { 4 } else { 0 }, lines));
        }
    }
    let good: Vec<&vr_almanac::Hour> = day.auspicious_hours().collect();
    let pairs: Vec<(String, String)> = good
        .iter()
        .map(|h| {
            (
                h.can_chi.branch.name().to_string(),
                format!("{}-{}", h.start, h.end),
            )
        })
        .collect();
    let label = ("Giờ tốt", p.dim);
    let boxes = hour_boxes(&pairs, w, p);
    if boxes.is_empty() {
        let names: Vec<String> = pairs.iter().map(|(n, _)| n.clone()).collect();
        units.push(unit(5, wrap_list(label, &names, " ", w, c, p)));
    } else {
        // The image keeps air between the label and the boxes and between the box rows.
        units.push(unit(5, vec![CalLine::of(&[label])]));
        for (i, row) in boxes.into_iter().enumerate() {
            units.push(unit(if i == 0 { 6 } else { 7 }, vec![row]));
        }
    }
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let nen = ("Nên", p.head.remove_modifier(Modifier::BOLD));
    let kieng = ("Kiêng", p.pink);
    units.push(unit(
        8,
        wrap_list(nen, &list(day.good_for()), ", ", w, c, p),
    ));
    units.push(unit(0, wrap_list(kieng, &list(day.avoid()), ", ", w, c, p)));
    let saying = proverb(day, w, p);
    if !saying.is_empty() {
        units.push(unit(9, saying));
    }
    units
}

/// The rows of the page that fit `rows`, from the units' blank rows kept up to rank `keep`, and
/// how many parts were shown.
fn take_units(units: &[Unit], keep: u8, rows: usize) -> (usize, Vec<CalLine>) {
    let mut out: Vec<CalLine> = Vec::new();
    let mut marks: Vec<(usize, bool)> = Vec::new();
    for u in units {
        let blank = u.gap != 0 && u.gap <= keep;
        if out.len() + usize::from(blank) + u.lines.len() > rows {
            break;
        }
        marks.push((out.len(), u.opener));
        if blank {
            out.push(CalLine::default());
        }
        out.extend(u.lines.iter().cloned());
    }
    while let Some(&(len, true)) = marks.last() {
        out.truncate(len);
        marks.pop();
    }
    (marks.len(), out)
}

/// The page in `rows` rows: all of it with every blank row when they allow; else the blank rows
/// go first (the lowest on the page first), then the blank rows between weeks, and the parts
/// leave from the bottom (proverb first). The grid is kept whole or not at all:
/// empty when it does not fit.
fn page_lines(day: &Day, date: Date, w: u16, rows: usize, lang: Lang, p: &Palette) -> Vec<CalLine> {
    // The title, the hero and the grid come first: fewer parts than that is no page.
    const GRID_AT: usize = 3;
    for week_gap in [true, false] {
        let units = page_units(day, date, w, week_gap, lang, p);
        let mut best: Option<(usize, Vec<CalLine>)> = None;
        for keep in (0..=SECTION_GAPS).rev() {
            let (n, lines) = take_units(&units, keep, rows);
            if n >= GRID_AT && best.as_ref().is_none_or(|(b, _)| n > *b) {
                best = Some((n, lines));
            }
        }
        if let Some((_, lines)) = best {
            return lines;
        }
    }
    Vec::new()
}

/// Rows the page needs at least: the title, the hero, the weekday heading, two rows per week
/// and the legend, with no blank row.
fn page_rows_needed(date: Date) -> u16 {
    1 + 3 + 1 + 2 * weeks_in(date) + 1
}

/// Rows of the whole page of the design image, every blank row included, at width `w`.
fn page_full_rows(day: &Day, date: Date, w: u16, p: &Palette) -> u16 {
    let units = page_units(day, date, w, true, Lang::Vi, p);
    let (_, lines) = take_units(&units, SECTION_GAPS, usize::MAX);
    lines.len() as u16
}

/// Rows the left column keeps at least for the page, and the rows that show all of it; (0, 0)
/// when the page cannot show (column too narrow, date outside the almanac) and the strip is the
/// only form.
pub(super) fn page_reserve(width: u16, p: &Palette) -> (u16, u16) {
    let date = today();
    let Some(day) = almanac_day(date) else {
        return (0, 0);
    };
    if width < PAGE_MIN_WIDTH {
        return (0, 0);
    }
    (page_rows_needed(date), page_full_rows(&day, date, width, p))
}

/// The left-bottom form, the card of the design image: from `row` to the bottom of the column.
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
    let lines = page_lines(&day, date, pen.width, usize::from(rows), lang, p);
    for (i, line) in lines.iter().enumerate() {
        cal_line(pen, row + i as u16, line);
    }
    !lines.is_empty()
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
    let items = card_items(&day, date, pen.width, cell, lang, p);
    let chosen = fit(&items, rows);
    if chosen[0].is_none() {
        return;
    }
    let month = i18n::tf(lang, "welcome.cal_month", &[("m", &date.1), ("y", &date.0)]);
    header(pen, rule, title, Some(&month), p);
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
        assert!(t[0].starts_with("▄█       Thứ Ba"), "{t:?}");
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
            let col = t[r].chars().skip(37).collect::<String>();
            assert!(col.starts_with("│ "), "{t:?}");
            assert_eq!(col.chars().skip(2).collect::<String>().trim_end(), {
                format!("{label:<7}{value}")
            });
            assert!(rows[r].width() <= 54);
        }
        // The longest can chi value ends at the card's edge, as in the image.
        assert_eq!(rows[2].width(), 54);
        assert_eq!(style_at(&rows[0], 1).fg, p.pink.fg);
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
        // Two rows per week and a blank row between weeks and under the heading.
        let grid = month_grid(date, 54, true, Lang::Vi, &p);
        assert_eq!(grid.len(), 1 + 1 + 5 * 2 + 4);
        assert_eq!(month_grid(date, 54, false, Lang::Vi, &p).len(), 1 + 5 * 2);
        let head = text(&grid[0]);
        assert_eq!(
            head.split_whitespace().collect::<Vec<_>>(),
            ["T2", "T3", "T4", "T5", "T6", "T7", "CN"]
        );
        // T2..T7 muted, CN pink, none bold.
        assert_eq!(style_at(&grid[0], 10).fg, p.dim.fg);
        assert_eq!(style_at(&grid[0], head.find("CN").unwrap() as u16), p.pink);
        // Today (1 Dec, a Tuesday): a block of the button fill over both rows of column T3,
        // dark bold text on it: the solar day over the lunar day.
        for x in 7..14 {
            assert_eq!(style_at(&grid[2], x), p.button, "solar {x}");
            assert_eq!(style_at(&grid[3], x), p.button, "lunar {x}");
        }
        assert_eq!(text(&grid[2])[7..14].trim(), "1");
        assert_eq!(
            text(&grid[3])[7..14].trim(),
            lunar[0].unwrap().0.to_string()
        );
        // The block stops at its column: the next cell is not filled.
        assert_ne!(style_at(&grid[2], 14).bg, p.button.bg);
        // Another day: bright solar number, muted lunar number under it.
        let two = text(&grid[2]).find('2').unwrap() as u16;
        assert_eq!(style_at(&grid[2], two).fg, p.text.fg);
        assert_eq!(style_at(&grid[3], two).fg, p.dim.fg);
        // Sunday's numbers are pink: 6 Dec.
        assert_eq!(style_at(&grid[2], 49), p.pink);
        // The new moon (9 Dec, lunar 1/11) and the full moon (23 Dec, lunar 15) in the accent.
        let new = text(&grid[6]);
        assert!(new.contains("●1/11"), "{new:?}");
        let at = new.chars().position(|c| c == '●').unwrap() as u16;
        assert_eq!(style_at(&grid[6], at), p.accent);
        assert_eq!(style_at(&grid[6], at + 1).fg, p.dim.fg);
        assert!(
            style_at(&grid[6], at + 1)
                .add_modifier
                .contains(Modifier::BOLD)
        );
        let full = text(&grid[12]);
        assert!(full.contains("○15"), "{full:?}");
        let at = full.chars().position(|c| c == '○').unwrap() as u16;
        assert_eq!(style_at(&grid[12], at), p.accent);
        // The seven columns fill the grid's width: the last day of a week reaches the edge.
        assert!(grid.iter().all(|l| l.width() <= 54));
        // A column of six cells holds no block: no grid.
        assert!(month_grid(date, 41, true, Lang::Vi, &p).is_empty());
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
    fn good_hours_are_boxes_on_their_own_fill_name_left_hours_right() {
        let p = palette();
        let hours: Vec<(String, String)> = [
            ("Tý", "23-1"),
            ("Dần", "3-5"),
            ("Mão", "5-7"),
            ("Ngọ", "11-13"),
            ("Mùi", "13-15"),
            ("Dậu", "17-19"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let rows = hour_boxes(&hours, 54, &p);
        assert_eq!(rows.len(), 2);
        let surface = p.surface.bg;
        assert!(surface.is_some());
        for r in &rows {
            // Three boxes of 18, 17 and 17 cells with one cell of air between: 54 in all.
            assert_eq!(r.width(), 54);
            for x in (0..18).chain(19..36).chain(37..54) {
                assert_eq!(style_at(r, x).bg, surface, "{x} in {:?}", text(r));
            }
            assert_eq!(style_at(r, 18).bg, None);
            assert_eq!(style_at(r, 36).bg, None);
        }
        assert!(text(&rows[0]).starts_with(" Tý"), "{:?}", text(&rows[0]));
        assert!(text(&rows[0]).contains("23-1 "), "{:?}", text(&rows[0]));
        // The name in the text colour, the hours muted.
        assert_eq!(style_at(&rows[0], 1).fg, p.text.fg);
        assert_eq!(style_at(&rows[0], 14).fg, p.dim.fg);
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
    fn the_page_has_the_images_order_and_drops_blank_rows_then_parts_from_the_bottom() {
        let p = palette();
        let date = (2026, 12, 1);
        let day = Almanac::for_date(2026, 12, 1);
        let lines_for = |rows: usize| -> Vec<String> {
            page_lines(&day, date, 54, rows, Lang::Vi, &p)
                .iter()
                .map(text)
                .collect()
        };
        // The whole image: 44 rows with every blank row.
        assert_eq!(page_full_rows(&day, date, 54, &p), 44);
        let all = lines_for(44);
        assert_eq!(all.len(), 44);
        let at = |needle: &str| all.iter().position(|l| l.contains(needle)).unwrap();
        assert!(all[0].starts_with("CALENDAR") && all[0].ends_with("Tháng 12 · 2026"));
        assert!(all[1].trim().is_empty());
        assert!(all[2].contains("Thứ Ba"));
        let order = [
            at("Thứ Ba"),
            at("T2"),
            at("trăng non"),
            at("Tiết"),
            at("Xung tuổi"),
            at("Sao "),
            at("Hỷ thần"),
            at("Giờ tốt"),
            at("Nên"),
            at("Kiêng"),
            at("“"),
        ];
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}\n{all:#?}");
        // The blank row between two weeks, and none above the first.
        let solar: Vec<usize> = (0..all.len())
            .filter(|&i| all[i].contains(" 7 ") || all[i].contains(" 14 "))
            .collect();
        assert!(
            solar.len() >= 2 && all[solar[0] + 2].trim().is_empty(),
            "{all:#?}"
        );
        // One row less: the blank row over the last rule goes first, nothing leaves.
        let less = lines_for(43);
        assert!(less.iter().any(|l| l.contains('“')), "{less:#?}");
        assert_eq!(less.iter().filter(|l| l.trim().is_empty()).count(), 14);
        // 24 rows (120x40 under the START block): the blank rows between sections are gone, the
        // weeks keep theirs, and the parts leave from the bottom.
        let mid = lines_for(24);
        assert_eq!(mid.len(), 24, "{mid:#?}");
        assert!(mid.iter().any(|l| l.contains("Tiết")), "{mid:#?}");
        assert!(
            !mid.iter().any(|l| l.contains('“') || l.contains("Kiêng")),
            "{mid:#?}"
        );
        // The least: no blank row at all, the grid whole.
        let least = lines_for(usize::from(page_rows_needed(date)));
        assert_eq!(least.len(), 16, "{least:#?}");
        assert!(least[15].contains("trăng non"), "{least:#?}");
        // Less than that: no page.
        assert!(lines_for(usize::from(page_rows_needed(date)) - 1).is_empty());
    }
}
