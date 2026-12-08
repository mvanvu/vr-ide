//! The calendar of the welcome screen (AC-18, D53, D54, D91), drawn as the card of the design
//! (W1, 02_ui-spec-w1.md): the title with the month, the day's hero (big numeral, dates, can
//! chi), the month grid with solar and lunar days, then the almanac parts in the image's order;
//! what does not fit leaves from the bottom. In the narrow right column the grid is a week strip
//! with the same order. Everything is clipped to the column, never wrapped past it.

use ratatui::style::{Color, Modifier, Style};

use vr_almanac::{Almanac, Day, LunarDate, Weekday};

use ratatui::layout::Rect;

use super::{Palette, Pen, WelcomeHit, text_width};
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

// ---- the viewed month and the picked day (D-WS2-24) --------------------------------------------

/// A month: year, month.
type Month = (i32, u32);

fn month_of((y, m, _): Date) -> Month {
    (y, m)
}

/// Months since year 0, so months add as numbers.
fn month_index((y, m): Month) -> i64 {
    i64::from(y) * 12 + i64::from(m) - 1
}

fn month_at(i: i64) -> Month {
    (
        i32::try_from(i.div_euclid(12)).unwrap_or(i32::MAX),
        (i.rem_euclid(12) + 1) as u32,
    )
}

/// The first and the last month the almanac's tables cover.
pub(super) fn month_range() -> (Month, Month) {
    let years = vr_almanac::YEAR_RANGE;
    ((*years.start(), 1), (*years.end(), 12))
}

fn month_in_range(m: Month) -> bool {
    let (first, last) = month_range();
    (1..=12).contains(&m.1) && (month_index(first)..=month_index(last)).contains(&month_index(m))
}

/// `m` moved by `n` months; `None` past the almanac's range.
fn add_months(m: Month, n: i64) -> Option<Month> {
    let to = month_at(month_index(m).saturating_add(n));
    month_in_range(to).then_some(to)
}

/// The day shown when month `m` is chosen: today in today's month, else day `keep` (the last
/// day of the month when it is shorter).
fn day_in(m: Month, keep: u32, today: Date) -> Date {
    if m == month_of(today) {
        today
    } else {
        (m.0, m.1, keep.clamp(1, days_in_month(m.0, m.1)))
    }
}

/// What a click on the calendar card reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalHit {
    /// `‹` of the title row: the previous month.
    PrevMonth,
    /// `›` of the title row: the next month.
    NextMonth,
    /// The month and year of the title row: opens (or closes) the month picker.
    Label,
    /// The today control of the title row (shown away from today's month).
    Today,
    /// A day of the grid or the week strip.
    Day(Date),
    /// `‹` of the picker's year row.
    PrevYear,
    /// `›` of the picker's year row.
    NextYear,
    /// A month of the picker, in the picker's year.
    Month(u32),
    /// Any other cell of the open picker (a click there keeps it open).
    Picker,
}

/// The calendar card's state for this session only (never saved): the day picked and the
/// month picker. Nothing set: today. Every answer is computed from `today`, so a picked day in
/// the month that was today's when it was picked goes back to today when the date changes;
/// a day in another month stays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalView {
    day: Option<Date>,
    /// The date when `day` was picked.
    set_on: Option<Date>,
    /// The year the open month picker shows.
    picker: Option<i32>,
}

/// What the card draws: the day whose almanac and month show, today, the picker's year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub day: Date,
    pub today: Date,
    pub picker: Option<i32>,
    /// The lines around a filled square carry its fill as their meet colour (the window draws
    /// the fill up to them); off in a terminal, which has no half cells and could misread the
    /// colour code.
    pub meet: bool,
}

impl Shown {
    /// Today, no picker.
    pub fn of(today: Date) -> Shown {
        Shown {
            day: today,
            today,
            picker: None,
            meet: false,
        }
    }

    /// The month shown is not today's: the title row offers the today control.
    fn away(&self) -> bool {
        month_of(self.day) != month_of(self.today)
    }
}

impl CalView {
    pub fn shown(&self, today: Date) -> Shown {
        Shown {
            day: self.day(today),
            today,
            picker: self.picker,
            meet: false,
        }
    }

    /// The day shown on `today`.
    pub fn day(&self, today: Date) -> Date {
        match (self.day, self.set_on) {
            (Some(d), Some(on)) if on != today && month_of(d) == month_of(on) => today,
            (Some(d), _) if month_in_range(month_of(d)) => d,
            _ => today,
        }
    }

    fn set(&mut self, day: Date, today: Date) {
        self.day = Some(day);
        self.set_on = Some(today);
    }

    /// Moves the shown month by `n` (the picker closes); false, changing nothing, past the
    /// almanac's range.
    pub fn step_month(&mut self, n: i64, today: Date) -> bool {
        let cur = self.day(today);
        let Some(m) = add_months(month_of(cur), n) else {
            return false;
        };
        self.set(day_in(m, cur.2, today), today);
        self.picker = None;
        true
    }

    /// Back to today; the picker closes.
    pub fn go_today(&mut self) {
        *self = CalView::default();
    }

    /// Shows `day` and its month; false for a day the almanac does not cover.
    pub fn select(&mut self, day: Date, today: Date) -> bool {
        if !month_in_range(month_of(day)) || !(1..=days_in_month(day.0, day.1)).contains(&day.2) {
            return false;
        }
        self.set(day, today);
        self.picker = None;
        true
    }

    pub fn picker_open(&self) -> bool {
        self.picker.is_some()
    }

    /// Opens the month picker on the shown month's year.
    pub fn open_picker(&mut self, today: Date) {
        self.picker = Some(self.day(today).0);
    }

    pub fn close_picker(&mut self) {
        self.picker = None;
    }

    /// Moves the picker's year by `n`; false past the almanac's range or with no picker.
    pub fn step_picker_year(&mut self, n: i32) -> bool {
        let Some(y) = self.picker else {
            return false;
        };
        let to = y.saturating_add(n);
        if !vr_almanac::YEAR_RANGE.contains(&to) {
            return false;
        }
        self.picker = Some(to);
        true
    }

    /// Shows month `m` of the picker's year and closes the picker.
    pub fn pick_month(&mut self, m: u32, today: Date) -> bool {
        let Some(y) = self.picker else {
            return false;
        };
        if !month_in_range((y, m)) {
            return false;
        }
        let keep = self.day(today).2;
        self.set(day_in((y, m), keep, today), today);
        self.picker = None;
        true
    }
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
                format!("{} {solar}  ÂL {lunar}", weekday_title(day.weekday)),
                format!("{} {solar}  ÂL {lunar}", weekday_short(day.weekday)),
                format!("{solar}  ÂL {short}"),
                solar,
            ]
        }
        None => vec![solar],
    };
    forms.into_iter().find(|f| text_width(f) <= w)
}

/// One row of the calendar block: styled pieces from the left and the cells a click reaches
/// (x, width, target).
#[derive(Default, Clone)]
struct CalLine {
    left: Vec<(String, Style)>,
    hits: Vec<(u16, u16, CalHit)>,
}

impl CalLine {
    fn of(parts: &[(&str, Style)]) -> CalLine {
        CalLine {
            left: parts.iter().map(|(s, st)| (s.to_string(), *st)).collect(),
            hits: Vec::new(),
        }
    }

    fn push(&mut self, s: impl Into<String>, style: Style) -> &mut CalLine {
        self.left.push((s.into(), style));
        self
    }

    /// `push`, the cells of `s` reaching `hit`.
    fn push_hit(&mut self, s: impl Into<String>, style: Style, hit: CalHit) -> &mut CalLine {
        let s = s.into();
        let x = self.left_width();
        self.hits.push((x, text_width(&s), hit));
        self.push(s, style)
    }

    /// `hit` over `w` cells from `x`, after the targets already on the row (the first match wins).
    fn hit(&mut self, x: u16, w: u16, hit: CalHit) -> &mut CalLine {
        self.hits.push((x, w, hit));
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

/// `cal_line`, and the screen cells of the row's click targets added to `hits`.
fn draw_line(pen: &mut Pen, row: u16, line: &CalLine, hits: &mut Vec<(Rect, WelcomeHit)>) {
    cal_line(pen, row, line);
    if row >= pen.rows() {
        return;
    }
    for &(x, w, hit) in &line.hits {
        if x < pen.width && w > 0 {
            let w = w.min(pen.width - x);
            hits.push((
                Rect::new(pen.left + x, pen.top + row, w, 1),
                WelcomeHit::Cal(hit),
            ));
        }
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

/// Digits of the tall numeral, the height of the image's (about four rows): four cells wide and
/// eight half rows high, `#` filled.
const TALL_DIGITS: [[&str; 8]; 10] = [
    [
        "####", "#..#", "#..#", "#..#", "#..#", "#..#", "#..#", "####",
    ],
    [
        ".##.", "###.", ".##.", ".##.", ".##.", ".##.", ".##.", "####",
    ],
    [
        "####", "...#", "...#", "####", "#...", "#...", "#...", "####",
    ],
    [
        "####", "...#", "...#", ".###", "...#", "...#", "...#", "####",
    ],
    [
        "#..#", "#..#", "#..#", "####", "...#", "...#", "...#", "...#",
    ],
    [
        "####", "#...", "#...", "####", "...#", "...#", "...#", "####",
    ],
    [
        "####", "#...", "#...", "####", "#..#", "#..#", "#..#", "####",
    ],
    [
        "####", "...#", "...#", "...#", "...#", "...#", "...#", "...#",
    ],
    [
        "####", "#..#", "#..#", "####", "#..#", "#..#", "#..#", "####",
    ],
    [
        "####", "#..#", "#..#", "####", "...#", "...#", "...#", "####",
    ],
];

/// The four rows of digit `d` of the tall numeral: two half rows per cell as `▀ ▄ █`.
fn tall_digit(d: u32) -> [String; 4] {
    let bits = TALL_DIGITS[d as usize % 10];
    std::array::from_fn(|r| {
        bits[2 * r]
            .chars()
            .zip(bits[2 * r + 1].chars())
            .map(|pair| match pair {
                ('#', '#') => '█',
                ('#', _) => '▀',
                (_, '#') => '▄',
                _ => ' ',
            })
            .collect()
    })
}

/// The rows of `n` in the tall font, its digits one cell apart.
fn tall_number(n: u32) -> [String; 4] {
    let digits: Vec<[String; 4]> = n
        .to_string()
        .chars()
        .map(|c| tall_digit(c.to_digit(10).unwrap_or(0)))
        .collect();
    std::array::from_fn(|r| {
        digits
            .iter()
            .map(|d| d[r].as_str())
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// Cells of the hero's can chi column left of its values: the bar, a space, the label column
/// (`Tháng` and two cells).
const HERO_COLUMN_HEAD: u16 = 2 + 7;

/// Where the hero's text starts at least: the image leaves nine cells for the numeral.
const HERO_TEXT_X: u16 = 9;

/// The day's head, as in the design: the numeral, then the weekday and both dates and, with
/// `column`, a rule and the can chi of the day, month and year at the right edge. Without the
/// column the day's can chi joins the lunar date when it fits. `tall` draws the image's form:
/// a numeral four rows high, the weekday on its top row and the dates on its two lowest rows (the
/// image's text spans the numeral's height), the bar along all four rows. `None` when it does
/// not fit `w`.
fn hero(
    day: &Day,
    date: Date,
    w: u16,
    column: bool,
    tall: bool,
    lang: Lang,
    p: &Palette,
) -> Option<Vec<CalLine>> {
    let digits: Vec<String> = if tall {
        tall_number(date.2).to_vec()
    } else {
        big_number(date.2).to_vec()
    };
    // The row of each of the three text lines.
    let text_rows: [usize; 3] = if tall { [0, 2, 3] } else { [0, 1, 2] };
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
    let rows: Vec<CalLine> = (0..digits.len())
        .map(|r| {
            let mut l = CalLine::default();
            l.push(digits[r].clone(), accent(p)).pad_to(tx);
            let line = text_rows.iter().position(|&t| t == r);
            if let Some(i) = line {
                l.left.extend(text[i].left.iter().cloned());
            }
            if column {
                l.pad_to(col_x).push("│", p.line);
                if let Some(i) = line {
                    let (label, value) = &can_chi[i];
                    l.pad_to(col_x + 2)
                        .push(*label, p.dim)
                        .pad_to(col_x + 9)
                        .push(value.clone(), p.text);
                }
            }
            l
        })
        .collect();
    rows.iter().all(|l| l.width() <= w).then_some(rows)
}

/// The picked day's cell when it is not today: filled like the today block, in the accent
/// instead of the pink (`Palette::picked`).
fn picked_style(p: &Palette) -> Style {
    p.picked
}

/// The style of a day number: today in the pink block, the picked day marked, Sundays pink.
fn day_style(date: Date, shown: Shown, p: &Palette) -> Style {
    if date == shown.today {
        p.today
    } else if date == shown.day {
        picked_style(p)
    } else if weekday_index(date) == 6 {
        p.pink
    } else {
        p.text
    }
}

/// Cells of a grid column's text, the width of the today block.
const GRID_CELL: u16 = 6;

/// Where the seven grid columns of a grid `w` cells wide start, and their step: the image's
/// equal step of 8 cells when it fits, else 7; what is left of `w` is split as margins, so each
/// column, its label and the today block have one width. `None` when not even a step of 7 fits.
fn grid_layout(w: u16) -> Option<(u16, u16)> {
    [8u16, 7]
        .into_iter()
        .map(|step| (step, 6 * step + GRID_CELL))
        .find(|&(_, span)| span <= w)
        .map(|(step, span)| ((w - span) / 2, step))
}

/// A blank row carrying the today block's edge: `glyph` (`▄` above the block, `▀` under it)
/// over its cells, so the block reaches into the blank rows as in the image.
fn block_edge(x: u16, glyph: &str, p: &Palette) -> CalLine {
    let mut l = CalLine::default();
    l.pad_to(x)
        .push(glyph.repeat(usize::from(GRID_CELL)), p.pink);
    l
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

/// The month grid of the image, in the pieces the page lays out.
struct Grid {
    /// The weekday heading.
    head: CalLine,
    /// The blank row under the heading (with the block's top edge when today is in week 1).
    head_gap: CalLine,
    /// The weeks, two rows each, a blank row between two weeks (with the block's edges).
    weeks: Vec<CalLine>,
    /// The blank row under the last week (with the block's bottom edge when today is in it).
    tail_gap: CalLine,
    /// The row of `weeks` holding the edge whose other edge is in `head_gap` (`Head`) or
    /// `tail_gap` (`Tail`), rows that can leave: the block shows both edges or neither.
    tie: Option<(usize, Edge)>,
}

/// The optional blank row of the grid that holds one of the today block's edges.
#[derive(Clone, Copy)]
enum Edge {
    Head,
    Tail,
}

/// The month grid of the image: the weekday heading, then per week the solar days and, under
/// them, the lunar days, both centred in their column; today is a pink block over the two rows
/// whose edges reach into the blank rows around them; the picked day is marked; Sunday's
/// numbers are pink; the new and full moon marks sit before the lunar number. Days of the other
/// months stay empty. A click on a day's two rows picks it. `None` when the columns do not fit
/// `w`.
fn month_grid(shown: Shown, w: u16, lang: Lang, p: &Palette) -> Option<Grid> {
    let (x0, step) = grid_layout(w)?;
    let col_x = |col: usize| x0 + col as u16 * step;
    let date = shown.day;
    let (y, m, _) = date;
    let mut head = CalLine::default();
    for (i, name) in weekday_names(lang).iter().enumerate() {
        let style = if i == 6 { p.pink } else { p.dim };
        head.pad_to(col_x(i)).push(center(name, GRID_CELL), style);
    }
    let first = weekday_index((y, m, 1));
    let days = days_in_month(y, m) as usize;
    let weeks = usize::from(weeks_in(date));
    // Today's block only in today's month.
    let today_slot = (month_of(shown.today) == (y, m)).then(|| first + shown.today.2 as usize - 1);
    let today_week = today_slot.map(|s| s / 7);
    let today_x = today_slot.map_or(0, |s| col_x(s % 7));
    // The blank row above week `week` (or under the last one at `weeks`).
    let gap = |week: usize| {
        if today_week == Some(week) {
            block_edge(today_x, "▄", p)
        } else if today_week.is_some_and(|t| t + 1 == week) {
            block_edge(today_x, "▀", p)
        } else {
            CalLine::default()
        }
    };
    let mut rows = Vec::new();
    for week in 0..weeks {
        if week > 0 {
            rows.push(gap(week));
        }
        let (mut solar, mut lunar) = (CalLine::default(), CalLine::default());
        for col in 0..7 {
            let slot = week * 7 + col;
            if slot < first || slot >= first + days {
                continue;
            }
            let d = (slot - first + 1) as u32;
            let this = (y, m, d);
            let x = col_x(col);
            let today = this == shown.today;
            let l = lunar_of(this);
            let (mark, num) = l
                .map(|l| lunar_parts(l, GRID_CELL))
                .unwrap_or(("", String::new()));
            let used = text_width(mark) + text_width(&num);
            let left = GRID_CELL.saturating_sub(used).div_ceil(2);
            let right = GRID_CELL.saturating_sub(used + left);
            let ld = l.map_or(0, |l| l.0);
            solar.hit(x, GRID_CELL, CalHit::Day(this));
            lunar.hit(x, GRID_CELL, CalHit::Day(this));
            solar
                .pad_to(x)
                .push(center(&d.to_string(), GRID_CELL), day_style(this, shown, p));
            lunar.pad_to(x);
            if today || this == shown.day {
                let fill = if today { p.today } else { picked_style(p) };
                lunar.push(center(&format!("{mark}{num}"), GRID_CELL), fill);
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
    Some(Grid {
        head,
        head_gap: gap(0),
        weeks: rows,
        tail_gap: gap(weeks),
        // Week `k` starts at row 3k - 1 (its blank row above it), so the gap above week k is
        // row 3k - 1 and the gap under it row 3k + 2.
        tie: match today_week {
            Some(0) if weeks > 1 => Some((2, Edge::Head)),
            Some(t) if t + 1 == weeks && t > 0 => Some((3 * t - 1, Edge::Tail)),
            _ => None,
        },
    })
}

/// Cells of a bordered column: the six of the cell's text and the border line shared with its
/// neighbour.
const BOX_STEP: u16 = GRID_CELL + 1;

/// Cells of the bordered grid: seven columns and one more border line.
pub(super) const BOX_WIDTH: u16 = 7 * BOX_STEP + 1;

/// The box-drawing glyph of a junction by the arms that leave it (corners rounded).
fn box_glyph(up: bool, down: bool, left: bool, right: bool) -> &'static str {
    match (up, down, left, right) {
        (false, true, false, true) => "╭",
        (false, true, true, false) => "╮",
        (true, false, false, true) => "╰",
        (true, false, true, false) => "╯",
        (true, true, false, true) => "├",
        (true, true, true, false) => "┤",
        (false, true, true, true) => "┬",
        (true, false, true, true) => "┴",
        (true, true, true, true) => "┼",
        (true, true, false, false) => "│",
        (false, false, true, true) => "─",
        _ => " ",
    }
}

/// The month grid as thin-bordered day cells (D-WS2-13): a rule over each week and one under
/// the last, the vertical lines shared by neighbours so a week costs three rows (the solar day,
/// the lunar day, one rule) instead of four; the lines are drawn only around days of the month.
/// Lines are the theme's separator tone (`sep`, 3:1 on the page), Sunday's cell has pink lines, today fills its cell,
/// the picked day is marked; a click on a cell picks its day. `None` when `w` is under
/// `BOX_WIDTH`.
fn bordered_grid(shown: Shown, w: u16, lang: Lang, p: &Palette) -> Option<Grid> {
    if w < BOX_WIDTH {
        return None;
    }
    let x0 = (w - BOX_WIDTH) / 2;
    let date = shown.day;
    let (y, m, _) = date;
    let first = weekday_index((y, m, 1));
    let days = days_in_month(y, m) as usize;
    let weeks = usize::from(weeks_in(date));
    let mut head = CalLine::default();
    for (i, name) in weekday_names(lang).iter().enumerate() {
        let style = if i == 6 { p.pink } else { p.dim };
        head.pad_to(x0 + 1 + i as u16 * BOX_STEP)
            .push(center(name, GRID_CELL), style);
    }
    // Whether the cell of week `r`, column `c` is a day of the month (off the grid: no).
    let has = |r: isize, c: isize| {
        if r < 0 || c < 0 || r >= weeks as isize || c >= 7 {
            return false;
        }
        let slot = r as usize * 7 + c as usize;
        slot >= first && slot < first + days
    };
    let rule_style = |pink: bool| if pink { p.pink } else { p.sep };
    // A line or junction is pink only when every day cell touching it is a Sunday: the line
    // between Saturday and Sunday and the junctions shared with other days keep the grid's tone.
    let sunday_only = |cells: &[(isize, isize)]| {
        let mut touching = cells.iter().filter(|&&(r, c)| has(r, c)).peekable();
        touching.peek().is_some() && touching.all(|&(_, c)| c == 6)
    };
    // The filled squares (today first, then the picked day) as (week, column), and the lines
    // touching one carry its fill as their meet colour: the window then paints the fill up to
    // the middle of those lines (vr_window `meet_color`); a terminal shows nothing of it.
    let square = |d: Date| {
        ((y, m) == month_of(d)).then(|| {
            let s = first + d.2 as usize - 1;
            ((s / 7) as isize, (s % 7) as isize)
        })
    };
    let filled: Vec<((isize, isize), Color)> =
        [(shown.today, p.today.bg), (shown.day, picked_style(p).bg)]
            .into_iter()
            .filter(|_| shown.meet)
            .filter_map(|(d, bg)| Some((square(d)?, bg?)))
            .collect();
    let meets = |style: Style, cells: &[(isize, isize)]| match filled
        .iter()
        .find(|(f, _)| cells.contains(f))
    {
        Some(&(_, c)) => style.underline_color(c),
        None => style,
    };
    let blank = || " ".repeat(usize::from(GRID_CELL));
    let mut rows = Vec::new();
    for i in 0..=weeks {
        let r = i as isize;
        // The rule over week `i` (under the last week when `i == weeks`).
        let mut rule = CalLine::default();
        rule.pad_to(x0);
        for j in 0..=7isize {
            let (up, down) = (
                has(r - 1, j - 1) || has(r - 1, j),
                has(r, j - 1) || has(r, j),
            );
            let (left, right) = (
                has(r - 1, j - 1) || has(r, j - 1),
                has(r - 1, j) || has(r, j),
            );
            let sunday = sunday_only(&[(r - 1, j - 1), (r - 1, j), (r, j - 1), (r, j)]);
            let glyph = box_glyph(up, down, left, right);
            rule.push(
                glyph,
                meets(
                    rule_style(sunday),
                    &[(r - 1, j - 1), (r - 1, j), (r, j - 1), (r, j)],
                ),
            );
            if j < 7 {
                if has(r - 1, j) || has(r, j) {
                    rule.push(
                        "─".repeat(usize::from(GRID_CELL)),
                        meets(rule_style(j == 6), &[(r - 1, j), (r, j)]),
                    );
                } else {
                    rule.push(blank(), Style::default());
                }
            }
        }
        rows.push(rule);
        if i == weeks {
            break;
        }
        let (mut solar, mut lunar) = (CalLine::default(), CalLine::default());
        solar.pad_to(x0);
        lunar.pad_to(x0);
        for j in 0..=7isize {
            let edge = has(r, j - 1) || has(r, j);
            let style = meets(
                rule_style(sunday_only(&[(r, j - 1), (r, j)])),
                &[(r, j - 1), (r, j)],
            );
            for line in [&mut solar, &mut lunar] {
                if edge {
                    line.push("│", style);
                } else {
                    line.push(" ", Style::default());
                }
            }
            if j == 7 || !has(r, j) {
                if j < 7 {
                    solar.push(blank(), Style::default());
                    lunar.push(blank(), Style::default());
                }
                continue;
            }
            let this = (y, m, (i * 7 + j as usize - first + 1) as u32);
            let l = lunar_of(this);
            let (mark, num) = l
                .map(|l| lunar_parts(l, GRID_CELL))
                .unwrap_or(("", String::new()));
            let used = text_width(mark) + text_width(&num);
            let left = GRID_CELL.saturating_sub(used).div_ceil(2);
            let right = GRID_CELL.saturating_sub(used + left);
            let ld = l.map_or(0, |l| l.0);
            let x = solar.left_width();
            solar.hit(x, GRID_CELL, CalHit::Day(this));
            lunar.hit(x, GRID_CELL, CalHit::Day(this));
            solar.push(
                center(&this.2.to_string(), GRID_CELL),
                day_style(this, shown, p),
            );
            if this == shown.today || this == shown.day {
                // The whole interior of the cell, both rows, carries the fill.
                let fill = if this == shown.today {
                    p.today
                } else {
                    picked_style(p)
                };
                lunar.push(center(&format!("{mark}{num}"), GRID_CELL), fill);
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
    Some(Grid {
        head,
        head_gap: CalLine::default(),
        weeks: rows,
        tail_gap: CalLine::default(),
        tie: None,
    })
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

/// The week of the shown day in cells of `cell` (4 or 5): the heading, the solar days with
/// their moon mark and the lunar days under them. Days of the next or last month stay empty, as
/// on the page. A click on a day picks it.
fn week_rows(shown: Shown, cell: u16, lang: Lang, p: &Palette) -> Vec<CalLine> {
    let date = shown.day;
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
        if d.1 != date.1 {
            continue;
        }
        let x = k as u16 * cell;
        let l = lunar_of(d);
        let ld = l.map_or(0, |l| l.0);
        solar.hit(x, cell, CalHit::Day(d));
        lunar.hit(x, cell, CalHit::Day(d));
        solar
            .pad_to(x)
            .push(format!("{:>3}", d.2), day_style(d, shown, p));
        // As on the page: the moon mark right before the lunar number, a cell of air kept
        // before the next column.
        let (mark, num) = l
            .map(|l| lunar_parts(l, cell - 1))
            .unwrap_or(("", String::new()));
        let pad = " ".repeat(usize::from(
            3u16.saturating_sub(text_width(mark) + text_width(&num)),
        ));
        lunar.pad_to(x);
        if d == shown.today || d == shown.day {
            let fill = if d == shown.today {
                p.today
            } else {
                picked_style(p)
            };
            lunar.push(format!("{pad}{mark}{num}"), fill);
        } else {
            lunar.push(pad, Style::default());
            if !mark.is_empty() {
                lunar.push(mark, p.accent);
            }
            lunar.push(num, lunar_style(ld, p));
        }
    }
    vec![head, solar, lunar]
}

/// Whether the week of `date` holds a new or full moon (its marks then need the legend).
fn week_has_moon(date: Date) -> bool {
    let monday = epoch_days(date) - weekday_index(date) as i64;
    (0..7).any(|k| {
        let d = date_of_epoch_days(monday + k);
        d.1 == date.1 && lunar_of(d).is_some_and(|(day, _)| Moon::of_lunar_day(day) != Moon::None)
    })
}

/// The good hours as boxes on the `surface` fill, three to a row (two below 38 cells), all of
/// one width with a cell of air between them. A row of boxes is three lines: a row of `▄`
/// (rounded by `▗ ▖`), the branch at the left and its hours at the right on the fill, a row of
/// `▀` (`▝ ▘`), so each box shows two rows of fill as in the image, and two rows of boxes keep
/// a row of air between them. Empty when a box cannot hold its widest entry.
fn hour_boxes(hours: &[(String, String)], w: u16, p: &Palette) -> Vec<Vec<CalLine>> {
    let cols: u16 = if w >= 38 { 3 } else { 2 };
    let bw = w.saturating_sub(cols - 1) / cols;
    let need = hours
        .iter()
        .map(|(n, s)| 1 + text_width(n) + 1 + text_width(s) + 1)
        .max()
        .unwrap_or(0);
    if hours.is_empty() || bw < need {
        return Vec::new();
    }
    let surface = p.surface;
    let edge = Style {
        fg: surface.bg,
        ..Style::default()
    };
    let name_style = p.text.patch(surface);
    let span_style = p.hour_span.patch(surface);
    let inner = usize::from(bw - 2);
    hours
        .chunks(usize::from(cols))
        .map(|row| {
            let (mut top, mut mid, mut bottom) =
                (CalLine::default(), CalLine::default(), CalLine::default());
            for (i, (name, span)) in row.iter().enumerate() {
                let x = i as u16 * (bw + 1);
                let gap = bw - 2 - text_width(name) - text_width(span);
                top.pad_to(x).push(format!("▗{}▖", "▄".repeat(inner)), edge);
                mid.pad_to(x)
                    .push(" ", surface)
                    .push(name.clone(), name_style)
                    .push(" ".repeat(usize::from(gap)), surface)
                    .push(span.clone(), span_style)
                    .push(" ", surface);
                bottom
                    .pad_to(x)
                    .push(format!("▝{}▘", "▀".repeat(inner)), edge);
            }
            vec![top, mid, bottom]
        })
        .collect()
}

/// `label value` in the almanac's columns: the label at 0, the value at the gutter.
fn labelled(l: &mut CalLine, x: u16, gutter: u16, label: &str, value: (&str, Style), p: &Palette) {
    l.pad_to(x).push(label, p.dim);
    let vx = (x + gutter).max(l.left_width() + 1);
    l.pad_to(vx).push(value.0, value.1);
}

/// `cols` with the second label column moved right of the widest left value (+2 air), so every
/// paired row keeps its second label in one column.
fn aligned_cols<'a>(cols: Cols, lefts: impl Iterator<Item = &'a str>) -> Cols {
    let widest = lefts.map(|v| cols.list + text_width(v)).max().unwrap_or(0);
    Cols {
        pair_x: cols.pair_x.max(widest + 2),
        ..cols
    }
}

/// The three layouts of a row of one or two label/value pairs, widest first: two columns, joined
/// on one row (`Tiết X · Trực Y`), one pair per row. Every layout keeps each label.
fn pair_forms(
    a: (&str, &str, Style),
    b: Option<(&str, &str, Style)>,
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
    let mut joined = one(a.0, a.1, a.2);
    joined
        .push(" · ", p.sep)
        .left
        .extend(one(b.0, b.1, b.2).left);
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

/// The saying of the day in quotes and italic, wrapped at `w`. The almanac picks it from the
/// date (its JDN), so the same day always shows the same saying (USER-13: code decides).
fn proverb(day: &Day, w: u16, p: &Palette) -> Vec<CalLine> {
    let Some(rows) = wrap_words(&format!("“{}”", day.saying), w) else {
        return Vec::new();
    };
    rows.iter()
        .map(|r| CalLine::of(&[(r, p.accent.add_modifier(Modifier::ITALIC))]))
        .collect()
}

/// The good hours of `day` as (branch, hours).
fn good_hours(day: &Day) -> Vec<(String, String)> {
    day.auspicious_hours()
        .map(|h| {
            (
                h.can_chi.branch.name().to_string(),
                format!("{}-{}", h.start, h.end),
            )
        })
        .collect()
}

/// The day's spirit in green on a good day, orange on a bad one.
fn spirit(day: &Day, p: &Palette) -> (String, Style) {
    let style = if day.is_hoang_dao() { p.ok } else { p.orange };
    (day.spirit.label(), style)
}

/// The day's star with its verdict, full name or short, green when good, orange when bad.
fn star(day: &Day, full: bool, p: &Palette) -> (String, Style) {
    let good = day.mansion.is_auspicious();
    let name = if full {
        day.mansion.full_name()
    } else {
        day.mansion.name()
    };
    let verdict = if good { " (tốt)" } else { " (xấu)" };
    (
        format!("{name}{verdict}"),
        if good { p.ok } else { p.orange },
    )
}

/// The two-column row with the second label broken after its first word onto the next row, as
/// the image does when that label leaves less than two cells before its value (`Xung tuổi`).
/// `None` when the label is one word or has the room.
fn broken_pair(
    a: (&str, &str, Style),
    b: (&str, &str, Style),
    cols: Cols,
    p: &Palette,
) -> Option<Vec<CalLine>> {
    let (first, rest) = b.0.split_once(' ')?;
    if text_width(b.0) + 2 <= cols.pair {
        return None;
    }
    let mut row = CalLine::default();
    labelled(&mut row, 0, cols.list, a.0, (a.1, a.2), p);
    let x = cols.pair_x.max(row.left_width() + 2);
    labelled(&mut row, x, cols.pair, first, (b.1, b.2), p);
    let mut next = CalLine::default();
    next.pad_to(x).push(rest, p.dim);
    Some(vec![row, next])
}

/// The title row of the card and of the strip (D-WS2-24): the title at the left; at the right
/// edge the today control (only away from today's month), then `‹ month · year ›`. `‹` and `›`
/// step the month (greyed and not clickable at the ends of the almanac's range), the label
/// opens the month picker. The first form that fits `w`: all of it, without the today control,
/// without the arrows, the title alone. Without `picker` (no room for the picker under it) the
/// label is plain text, not a control.
fn title_line(shown: Shown, w: u16, picker: bool, lang: Lang, p: &Palette) -> CalLine {
    let title = i18n::t(lang, "welcome.calendar");
    let month = i18n::tf(
        lang,
        "welcome.cal_month",
        &[("m", &shown.day.1), ("y", &shown.day.0)],
    );
    let today = i18n::t(lang, "welcome.cal_today");
    let cur = month_of(shown.day);
    let arrow = |s: &'static str, hit: CalHit, open: bool, line: &mut CalLine| {
        if open {
            line.push_hit(s, p.head, hit);
        } else {
            line.push(s, p.sep);
        }
    };
    let forms = [(true, true), (false, true), (false, false)];
    for (with_today, arrows) in forms {
        if with_today && !shown.away() {
            continue;
        }
        let nav = text_width(&month) + if arrows { 4 } else { 0 };
        let right = nav + if with_today { text_width(today) + 2 } else { 0 };
        if text_width(title) + 2 + right > w {
            continue;
        }
        let mut line = CalLine::of(&[(title, p.head)]);
        line.pad_to(w - right);
        if with_today {
            line.push_hit(today, p.accent, CalHit::Today)
                .push("  ", Style::default());
        }
        if arrows {
            arrow(
                "‹ ",
                CalHit::PrevMonth,
                add_months(cur, -1).is_some(),
                &mut line,
            );
        }
        if picker {
            // The heading style, like the arrows: the label is a control (it opens the picker).
            line.push_hit(month.clone(), p.head, CalHit::Label);
        } else {
            line.push(month.clone(), p.dim);
        }
        if arrows {
            arrow(
                " ›",
                CalHit::NextMonth,
                add_months(cur, 1).is_some(),
                &mut line,
            );
        }
        return line;
    }
    CalLine::of(&[(title, p.head)])
}

/// The month picker (D-WS2-24): the `‹ year ›` row (an arrow greyed and not clickable at the
/// end of the almanac's range) and the twelve months, four to a row in cells of up to 12, the
/// shown month in the button colours, today's month pink; with `gaps`, a blank row between two
/// rows of months. A click on any other cell of these rows keeps the picker open.
fn picker_rows(
    shown: Shown,
    year: i32,
    w: u16,
    lang: Lang,
    gaps: bool,
    p: &Palette,
) -> (CalLine, Vec<CalLine>) {
    let years = vr_almanac::YEAR_RANGE;
    let year_text = format!(" {year} ");
    let year_w = 2 + text_width(&year_text) + 2;
    let mut head = CalLine::default();
    head.pad_to(w.saturating_sub(year_w) / 2);
    if year > *years.start() {
        head.push_hit("‹ ", p.head, CalHit::PrevYear);
    } else {
        head.push("‹ ", p.sep);
    }
    head.push(year_text, p.text.add_modifier(Modifier::BOLD));
    if year < *years.end() {
        head.push_hit(" ›", p.head, CalHit::NextYear);
    } else {
        head.push(" ›", p.sep);
    }
    head.hit(0, w, CalHit::Picker);
    let names: Vec<&str> = i18n::t(lang, "welcome.cal_months")
        .split_whitespace()
        .collect();
    let cell = (w / 4).min(12);
    let x0 = w.saturating_sub(4 * cell) / 2;
    let blank = || {
        let mut l = CalLine::default();
        l.hit(0, w, CalHit::Picker);
        l
    };
    let mut rows = Vec::new();
    for r in 0..3u32 {
        if gaps && r > 0 {
            rows.push(blank());
        }
        let mut line = CalLine::default();
        for c in 0..4u32 {
            let m = r * 4 + c + 1;
            let name = names
                .get(m as usize - 1)
                .map_or_else(|| format!("T{m}"), |n| n.to_string());
            let style = if (year, m) == month_of(shown.day) {
                p.button
            } else if (year, m) == month_of(shown.today) {
                p.pink.add_modifier(Modifier::BOLD)
            } else {
                p.text
            };
            let x = x0 + c as u16 * cell;
            line.hit(x, cell, CalHit::Month(m));
            line.pad_to(x + 1)
                .push(center(&name, cell.saturating_sub(2)), style);
        }
        line.hit(0, w, CalHit::Picker);
        rows.push(line);
    }
    (head, rows)
}

/// `grid` with the month picker of `year` in its rows: the year row in place of the weekday
/// heading, the months in the weeks' rows (blank rows to their count), so nothing under it moves.
fn picker_grid(grid: Grid, shown: Shown, year: i32, w: u16, lang: Lang, p: &Palette) -> Grid {
    let (head, mut rows) = picker_rows(shown, year, w, lang, true, p);
    let n = grid.weeks.len();
    let blank = || {
        let mut l = CalLine::default();
        l.hit(0, w, CalHit::Picker);
        l
    };
    rows.truncate(n);
    rows.resize_with(n, blank);
    Grid {
        head,
        head_gap: blank(),
        weeks: rows,
        tail_gap: blank(),
        tie: None,
    }
}

/// Narrowest column that holds the grid and a useful page.
pub(super) const PAGE_MIN_WIDTH: u16 = 52;

/// Build ranks of the page's optional rows (`rank_rows` turns them into the order they leave
/// in): a row always shown; the image's base rhythm (one blank row between two sections); the
/// rest of the image's rhythm (the second blank rows, the blank rows between the facts and
/// between Nên and Kiêng, the four-row numeral, `Xung tuổi` on two rows).
const ALWAYS: u8 = 0;
const BASE: u8 = 1;
const EXTRA: u8 = 2;

/// A part of the page: its lines, the blank rows above it and, optionally, a taller form.
struct Unit {
    /// The blank rows above the part with their rank (`ALWAYS` stays); a blank row can carry
    /// the today block's edge.
    gaps: Vec<(u8, CalLine)>,
    lines: Vec<CalLine>,
    /// A taller form of the part, shown while its rank is kept.
    rich: Option<(u8, Vec<CalLine>)>,
    /// A part that only introduces the next one (a rule, a label): never the last shown.
    opener: bool,
    /// (row of `lines`, unit, blank row of that unit): the row shows blank unless that blank
    /// row shows too (the today block's two edges).
    tie: Option<(usize, usize, usize)>,
}

impl Unit {
    fn new(gaps: &[u8], lines: Vec<CalLine>) -> Unit {
        Unit {
            gaps: gaps.iter().map(|&g| (g, CalLine::default())).collect(),
            lines,
            rich: None,
            opener: false,
            tie: None,
        }
    }

    fn opener(mut self) -> Unit {
        self.opener = true;
        self
    }
}

/// Turns the build ranks into the order the optional rows leave in (the highest rank first):
/// the rest of the image's rhythm before its base rhythm, and in each the lowest row on the
/// page first. Returns the highest rank.
fn rank_rows(units: &mut [Unit]) -> u8 {
    // (build rank, unit, blank row index; `None` for the taller form), in page order.
    let mut slots: Vec<(u8, usize, Option<usize>)> = Vec::new();
    for (u, unit) in units.iter().enumerate() {
        for (g, (rank, _)) in unit.gaps.iter().enumerate() {
            if *rank != ALWAYS {
                slots.push((*rank, u, Some(g)));
            }
        }
        if let Some((rank, _)) = &unit.rich {
            slots.push((*rank, u, None));
        }
    }
    slots.sort_by_key(|s| s.0);
    for (i, &(_, u, g)) in slots.iter().enumerate() {
        let rank = u8::try_from(i + 1).unwrap_or(u8::MAX);
        match g {
            Some(g) => units[u].gaps[g].0 = rank,
            None => {
                if let Some(rich) = units[u].rich.as_mut() {
                    rich.0 = rank;
                }
            }
        }
    }
    u8::try_from(slots.len()).unwrap_or(u8::MAX)
}

/// The first of `forms` whose rows all fit `w`.
fn first_fit(forms: Vec<Vec<CalLine>>, w: u16) -> Vec<CalLine> {
    forms
        .into_iter()
        .find(|f| f.iter().all(|l| l.width() <= w))
        .unwrap_or_default()
}

/// `page_units` with the month grid as thin-bordered cells when `bordered`.
///
/// The parts of the page of the design image, top to bottom, at width `w`, with the image's
/// rhythm measured on it (one row is 29.5 px): the title; two blank rows; the hero (the numeral
/// four rows high); two blank rows; the weekday heading; a blank row; the weeks with a blank row
/// between two; a blank row; the legend; a blank row; a rule; a blank row; the four facts with a
/// blank row between two (`Xung tuổi` on two rows); a blank row; the good hours; a blank row;
/// Nên; a blank row; Kiêng; three blank rows; a rule; a blank row; the proverb. Returns the
/// parts, how many of them end with the legend (the least page) and the highest rank of the
/// optional rows.
fn page_units_in(
    day: &Day,
    shown: Shown,
    w: u16,
    lang: Lang,
    bordered: bool,
    p: &Palette,
) -> (Vec<Unit>, usize, u8) {
    let date = shown.day;
    let grid = if bordered {
        bordered_grid(shown, w, lang, p)
    } else {
        month_grid(shown, w, lang, p)
    };
    let Some(mut grid) = grid else {
        return (Vec::new(), 0, 0);
    };
    if let Some(year) = shown.picker {
        grid = picker_grid(grid, shown, year, w, lang, p);
    }
    let mut units = vec![Unit::new(&[], vec![title_line(shown, w, true, lang, p)])];
    if let Some(short) = hero(day, date, w, true, false, lang, p) {
        let mut u = Unit::new(&[BASE, EXTRA], short);
        u.rich = hero(day, date, w, true, true, lang, p).map(|tall| (EXTRA, tall));
        units.push(u);
    }
    units.push(Unit::new(&[BASE, EXTRA], vec![grid.head]));
    let weeks_unit = units.len();
    units.push(Unit {
        gaps: vec![(BASE, grid.head_gap)],
        lines: grid.weeks,
        rich: None,
        opener: false,
        tie: grid.tie.map(|(row, edge)| match edge {
            Edge::Head => (row, weeks_unit, 0),
            Edge::Tail => (row, weeks_unit + 1, 0),
        }),
    });
    units.push(Unit {
        gaps: vec![(BASE, grid.tail_gap)],
        lines: vec![legend(w, lang, p)],
        rich: None,
        opener: false,
        tie: None,
    });
    let grid_end = units.len();
    units.push(Unit::new(&[BASE], vec![rule_line(w, p)]).opener());
    // One x for the second label of every paired row (Trực, Xung tuổi, Tài thần), moved right
    // when a long left value (`Thanh Long Hoàng Đạo`) would otherwise push its own row out.
    let lefts = [
        day.solar_term.name().to_string(),
        spirit(day, p).0,
        day.joy_god.name().to_string(),
    ];
    let c = aligned_cols(PAGE_COLS, lefts.iter().map(|s| s.as_str()));
    let mut push = |u: Unit| {
        if !u.lines.is_empty() {
            units.push(u);
        }
    };
    let term = pair_forms(
        ("Tiết", day.solar_term.name(), p.text),
        Some(("Trực", day.officer.name(), p.text)),
        c,
        p,
    );
    push(Unit::new(&[BASE], first_fit(term, w)));
    let (spirit, spirit_style) = spirit(day, p);
    let spirit_a = ("Ngày", spirit.as_str(), spirit_style);
    let spirit_b = ("Xung tuổi", day.clashing_branch.name(), p.text);
    let mut u = Unit::new(
        &[EXTRA],
        first_fit(pair_forms(spirit_a, Some(spirit_b), c, p), w),
    );
    u.rich = broken_pair(spirit_a, spirit_b, c, p)
        .filter(|f| f.iter().all(|l| l.width() <= w))
        .map(|f| (EXTRA, f));
    push(u);
    let (star, star_style) = star(day, true, p);
    // The bordered page folds the gods onto the Sao row when the three fit one row, so its taller
    // grid keeps one more row of facts. The star starts at the value column of the rows above when that fits,
    // else right after its label; in each, the star's short name and a tighter separator are the
    // fallbacks.
    let folded = bordered
        .then(|| {
            let (short, _) = self::star(day, false, p);
            let (full, _) = self::star(day, true, p);
            let aligned = gutter("Sao", c.list);
            [aligned.as_str(), "Sao "]
                .into_iter()
                .flat_map(|label| {
                    [
                        (full.clone(), " · "),
                        (short.clone(), " · "),
                        (short.clone(), "  "),
                    ]
                    .map(|(name, sep)| (label, name, sep))
                })
                .map(|(label, name, sep)| {
                    let mut l = CalLine::of(&[(label, p.dim), (&name, star_style)]);
                    l.push(sep, p.sep)
                        .push("Hỷ thần ", p.dim)
                        .push(day.joy_god.name(), p.text)
                        .push(sep, p.sep)
                        .push("Tài thần ", p.dim)
                        .push(day.wealth_god.name(), p.text);
                    vec![l]
                })
                .collect::<Vec<_>>()
        })
        .map(|forms| first_fit(forms, w))
        .filter(|f| !f.is_empty());
    if let Some(row) = folded {
        push(Unit::new(&[EXTRA], row));
    } else {
        let star = pair_forms(("Sao", &star, star_style), None, c, p);
        push(Unit::new(&[EXTRA], first_fit(star, w)));
        let gods = pair_forms(
            ("Hỷ thần", day.joy_god.name(), p.text),
            Some(("Tài thần", day.wealth_god.name(), p.text)),
            c,
            p,
        );
        push(Unit::new(&[EXTRA], first_fit(gods, w)));
    }
    let pairs = good_hours(day);
    let label = ("Giờ tốt", p.dim);
    let boxes = hour_boxes(&pairs, w, p);
    if boxes.is_empty() {
        let names: Vec<String> = pairs.iter().map(|(n, _)| n.clone()).collect();
        push(Unit::new(&[BASE], wrap_list(label, &names, " ", w, c, p)));
    } else {
        // The label leads its boxes: never shown without the first row of them.
        push(Unit::new(&[BASE], vec![CalLine::of(&[label])]).opener());
        for row in boxes {
            push(Unit::new(&[], row));
        }
    }
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let nen = ("Nên", p.head.remove_modifier(Modifier::BOLD));
    let kieng = ("Kiêng", p.pink);
    push(Unit::new(
        &[BASE],
        wrap_list(nen, &list(day.good_for()), ", ", w, c, p),
    ));
    push(Unit::new(
        &[EXTRA],
        wrap_list(kieng, &list(day.avoid()), ", ", w, c, p),
    ));
    let saying = proverb(day, w, p);
    if !saying.is_empty() {
        push(Unit::new(&[BASE, EXTRA, EXTRA], vec![rule_line(w, p)]).opener());
        push(Unit::new(&[BASE], saying));
    }
    let top = rank_rows(&mut units);
    (units, grid_end, top)
}

/// The rows of the page that fit `rows` with the optional rows of rank up to `keep`, and how
/// many parts were shown.
fn take_units(units: &[Unit], keep: u8, rows: usize) -> (usize, Vec<CalLine>) {
    let mut out: Vec<CalLine> = Vec::new();
    let mut marks: Vec<(usize, bool)> = Vec::new();
    for u in units {
        let gaps: Vec<&CalLine> = u
            .gaps
            .iter()
            .filter(|(rank, _)| *rank <= keep)
            .map(|(_, l)| l)
            .collect();
        let lines = match &u.rich {
            Some((rank, rich)) if *rank <= keep => rich,
            _ => &u.lines,
        };
        if out.len() + gaps.len() + lines.len() > rows {
            break;
        }
        marks.push((out.len(), u.opener));
        out.extend(gaps.into_iter().cloned());
        let start = out.len();
        out.extend(lines.iter().cloned());
        if let Some((row, unit, gap)) = u.tie {
            let partner_shown = units
                .get(unit)
                .and_then(|p| p.gaps.get(gap))
                .is_some_and(|(rank, _)| *rank <= keep);
            if !partner_shown && row < lines.len() {
                out[start + row] = CalLine::default();
            }
        }
    }
    while let Some(&(len, true)) = marks.last() {
        out.truncate(len);
        marks.pop();
    }
    (marks.len(), out)
}

/// The page in `rows` rows: all of it with every row of the image's rhythm when they allow.
/// Else the parts stay and the optional rows leave (the rest of the rhythm first, then the base
/// blank rows, each from the bottom of the page up); when the parts alone do not fit, they leave
/// from the bottom (the proverb first). The blank rows between weeks never leave (D183): the
/// page shows from the title down to the legend with them, or not at all.
#[cfg(test)]
fn page_lines(day: &Day, date: Date, w: u16, rows: usize, lang: Lang, p: &Palette) -> Vec<CalLine> {
    page_lines_in(day, date, w, rows, lang, false, p)
}

#[cfg(test)]
fn page_lines_in(
    day: &Day,
    date: Date,
    w: u16,
    rows: usize,
    lang: Lang,
    bordered: bool,
    p: &Palette,
) -> Vec<CalLine> {
    page_best_in(day, Shown::of(date), w, rows, lang, bordered, p)
}

/// The page in `rows` rows in the plain or the bordered grid: the most parts that fit, the
/// optional rows of the highest rank they leave room for.
fn page_best_in(
    day: &Day,
    shown: Shown,
    w: u16,
    rows: usize,
    lang: Lang,
    bordered: bool,
    p: &Palette,
) -> Vec<CalLine> {
    let (units, grid_end, top) = page_units_in(day, shown, w, lang, bordered, p);
    if units.is_empty() {
        return Vec::new();
    }
    let mut best: Option<(usize, Vec<CalLine>)> = None;
    for keep in (0..=top).rev() {
        let (n, lines) = take_units(&units, keep, rows);
        if n >= grid_end && best.as_ref().is_none_or(|(b, _)| n > *b) {
            best = Some((n, lines));
        }
    }
    best.map(|(_, lines)| lines).unwrap_or_default()
}

/// Rows the page needs at least: the title, the hero, the weekday heading, two rows per week
/// with a blank row between two weeks, and the legend.
fn page_rows_needed(date: Date) -> u16 {
    1 + 3 + 1 + 3 * weeks_in(date) - 1 + 1
}

/// Rows the page needs at least with bordered cells: the title, the hero, the weekday heading,
/// the grid (a rule over each week and one under the last, so three rows per week and one) and
/// the legend.
fn page_rows_needed_bordered(date: Date) -> u16 {
    1 + 3 + 1 + 3 * weeks_in(date) + 1 + 1
}

/// The page in `rows` rows and whether it is bordered (D-WS2-20): thin-bordered day cells
/// whenever the column fits the grid (`BOX_WIDTH`) and the rows hold the bordered page down to
/// its legend; the parts that no longer fit leave from the bottom as on the plain page. The
/// plain grid only when the bordered one cannot show.
fn pick_page(
    width: u16,
    rows: u16,
    day: &Day,
    shown: Shown,
    lang: Lang,
    p: &Palette,
) -> (bool, Vec<CalLine>) {
    let n = usize::from(rows);
    if width >= BOX_WIDTH && rows >= page_rows_needed_bordered(shown.day) {
        let bordered = page_best_in(day, shown, width, n, lang, true, p);
        if !bordered.is_empty() {
            return (true, bordered);
        }
    }
    (false, page_best_in(day, shown, width, n, lang, false, p))
}

/// Rows of the whole page of the design image, every row of its rhythm included, at width `w`,
/// in the grid `pick_page` draws there when the rows allow (bordered from `BOX_WIDTH`): the
/// rows from which the page shows all.
fn page_full_rows(day: &Day, shown: Shown, w: u16, p: &Palette) -> u16 {
    let (units, _, top) = page_units_in(day, shown, w, Lang::Vi, w >= BOX_WIDTH, p);
    let (_, lines) = take_units(&units, top, usize::MAX);
    lines.len() as u16
}

/// Rows the left column keeps at least for the page, and the rows that show all of it; (0, 0)
/// when the page cannot show (column too narrow, date outside the almanac) and the strip is the
/// only form.
pub(super) fn page_reserve(width: u16, shown: Shown, p: &Palette) -> (u16, u16) {
    let Some(day) = almanac_day(shown.day) else {
        return (0, 0);
    };
    if width < PAGE_MIN_WIDTH {
        return (0, 0);
    }
    (
        page_rows_needed(shown.day),
        page_full_rows(&day, shown, width, p),
    )
}

/// The left-bottom form, the card of the design image, for the shown day: from `row` to the
/// bottom of the column; its click targets are added to `hits`. Returns false, drawing
/// nothing, when the column is too narrow or too short, or the almanac does not know the date.
pub(super) fn left_bottom(
    pen: &mut Pen,
    row: u16,
    shown: Shown,
    lang: Lang,
    p: &Palette,
    hits: &mut Vec<(Rect, WelcomeHit)>,
) -> bool {
    let Some(day) = almanac_day(shown.day) else {
        return false;
    };
    let rows = pen.rows().saturating_sub(row);
    if pen.width < PAGE_MIN_WIDTH || rows < page_rows_needed(shown.day) {
        return false;
    }
    let (_, lines) = pick_page(pen.width, rows, &day, shown, lang, p);
    for (i, line) in lines.iter().enumerate() {
        draw_line(pen, row + i as u16, line, hits);
    }
    !lines.is_empty()
}

/// The parts of the strip in the page's order, each in the first layout that fits `w`: the
/// day's head (the hero with `hero_head`, else its one-row form; empty when it does not fit),
/// then the month and year, the week, the legend when the week shows a moon mark, the facts,
/// the good hours (the label with the first row of boxes, then each further row), Nên, Kiêng
/// and the proverb under a rule. Parts that fit no layout of `w` are left out. With the month
/// picker open, the picker (year row, three rows of months) takes the week's place.
/// The strip's month picker of `year`: the year row over three rows of months, no blank rows.
fn strip_picker(shown: Shown, year: i32, w: u16, lang: Lang, p: &Palette) -> Vec<CalLine> {
    let (head, months) = picker_rows(shown, year, w, lang, false, p);
    let mut part = vec![head];
    part.extend(months);
    part
}

/// The strip has room for the month picker: its rows under the one-row head (the smallest the
/// strip draws) within the `rows` under the title, every row within `w`. Where it has not,
/// the title's month label is no control, so a click never opens a picker nobody would see.
fn strip_picker_fits(shown: Shown, w: u16, rows: usize, lang: Lang, p: &Palette) -> bool {
    let year = shown.picker.unwrap_or(shown.day.0);
    let part = strip_picker(shown, year, w, lang, p);
    part.len() < rows && part.iter().all(|l| l.width() <= w)
}

fn strip_parts(
    day: &Day,
    shown: Shown,
    w: u16,
    cell: u16,
    hero_head: bool,
    lang: Lang,
    p: &Palette,
) -> Vec<Vec<CalLine>> {
    let date = shown.day;
    let head = if hero_head {
        hero(day, date, w, false, false, lang, p).unwrap_or_default()
    } else {
        // The one-row head, the longest of its forms that fits: the hero's three rows in a line.
        [(true, true), (true, false), (false, false)]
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
                        .push(day.day_can_chi.to_string(), p.text);
                }
                line
            })
            .find(|l| l.width() <= w)
            .into_iter()
            .collect()
    };
    // The can chi row in the hero's order (Ngày, Tháng, Năm), the day left out when the head
    // holds it, cut from the end: the longest form that fits.
    let head_has_day = head
        .iter()
        .any(|l| l.left.iter().any(|(s, _)| s == "Ngày "));
    let can_chi = [
        ("Ngày ", day.day_can_chi.to_string()),
        ("Tháng ", day.month_can_chi.to_string()),
        ("Năm ", day.year_can_chi.to_string()),
    ];
    let can_chi = &can_chi[usize::from(head_has_day)..];
    let forms = (1..=can_chi.len())
        .rev()
        .map(|n| {
            let mut line = CalLine::default();
            for (i, (label, value)) in can_chi[..n].iter().enumerate() {
                if i > 0 {
                    line.push(" · ", p.sep);
                }
                line.push(*label, p.dim).push(value.clone(), p.text);
            }
            vec![line]
        })
        .collect();
    let c = STRIP_COLS;
    // The open picker takes the week's place and moves up first under the head, so it is drawn
    // whenever the head and its own rows fit (`strip_picker_fits`), the date forms leaving
    // before it.
    let mut rest: Vec<Vec<CalLine>> = Vec::new();
    if let Some(year) = shown.picker {
        rest.push(strip_picker(shown, year, w, lang, p));
        rest.push(first_fit(forms, w));
    } else {
        rest.push(first_fit(forms, w));
        if cell > 0 {
            rest.push(week_rows(shown, cell, lang, p));
            if week_has_moon(date) {
                rest.push(vec![legend(w, lang, p)]);
            }
        }
    }
    rest.push(first_fit(
        pair_forms(
            ("Tiết", day.solar_term.name(), p.text),
            Some(("Trực", day.officer.name(), p.text)),
            c,
            p,
        ),
        w,
    ));
    let (spirit, spirit_style) = spirit(day, p);
    rest.push(first_fit(
        pair_forms(
            ("Ngày", &spirit, spirit_style),
            Some(("Xung tuổi", day.clashing_branch.name(), p.text)),
            c,
            p,
        ),
        w,
    ));
    let (full_star, star_style) = star(day, true, p);
    let (short_star, _) = star(day, false, p);
    let mut stars = pair_forms(("Sao", &full_star, star_style), None, c, p);
    stars.push(vec![CalLine::of(&[
        ("Sao ", p.dim),
        (&short_star, star_style),
    ])]);
    rest.push(first_fit(stars, w));
    rest.push(first_fit(
        pair_forms(
            ("Hỷ thần", day.joy_god.name(), p.text),
            Some(("Tài thần", day.wealth_god.name(), p.text)),
            c,
            p,
        ),
        w,
    ));
    let pairs = good_hours(day);
    let label = ("Giờ tốt", p.dim);
    let boxes = hour_boxes(&pairs, w, p);
    if boxes.is_empty() {
        let names: Vec<String> = pairs.iter().map(|(n, _)| n.clone()).collect();
        let spans: Vec<String> = pairs.iter().map(|(n, s)| format!("{n} {s}")).collect();
        rest.push(first_fit(
            vec![
                wrap_list(label, &spans, ", ", w, c, p),
                wrap_list(label, &names, " ", w, c, p),
            ],
            w,
        ));
    } else {
        for (i, row) in boxes.into_iter().enumerate() {
            let mut part = if i == 0 {
                vec![CalLine::of(&[label])]
            } else {
                Vec::new()
            };
            part.extend(row);
            rest.push(part);
        }
    }
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let nen = ("Nên", p.head.remove_modifier(Modifier::BOLD));
    let kieng = ("Kiêng", p.pink);
    rest.push(wrap_list(nen, &list(day.good_for()), ", ", w, c, p));
    rest.push(wrap_list(kieng, &list(day.avoid()), ", ", w, c, p));
    let saying = proverb(day, w, p);
    if !saying.is_empty() {
        let mut part = vec![rule_line(w, p)];
        part.extend(saying);
        rest.push(part);
    }
    let mut parts = vec![head];
    parts.extend(
        rest.into_iter()
            .filter(|f| !f.is_empty() && f.iter().all(|l| l.width() <= w)),
    );
    parts
}

/// The narrow form: from `row` down a blank row, the title with the month, then the parts of
/// `strip_parts` in the page's order; the first part that does not fit the rows left and every
/// part under it leave (D183: from the bottom, never reordered). The hero heads it when every
/// part fits under it, else the one-row head. Nothing is drawn when not even the head fits.
pub(super) fn strip(
    pen: &mut Pen,
    row: u16,
    shown: Shown,
    lang: Lang,
    p: &Palette,
    hits: &mut Vec<(Rect, WelcomeHit)>,
) {
    let rule = row + 1;
    let rows = usize::from(pen.rows().saturating_sub(rule + 1));
    let date = shown.day;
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
    let tall = strip_parts(&day, shown, pen.width, cell, true, lang, p);
    let whole = |parts: &[Vec<CalLine>]| {
        !parts[0].is_empty() && parts.iter().map(Vec::len).sum::<usize>() <= rows
    };
    let parts = if whole(&tall) {
        tall
    } else {
        strip_parts(&day, shown, pen.width, cell, false, lang, p)
    };
    if parts[0].is_empty() || parts[0].len() > rows {
        return;
    }
    let mut lines: Vec<CalLine> = Vec::new();
    for part in &parts {
        if lines.len() + part.len() > rows {
            break;
        }
        lines.extend(part.iter().cloned());
    }
    let picker = strip_picker_fits(shown, pen.width, rows, lang, p);
    draw_line(
        pen,
        rule,
        &title_line(shown, pen.width, picker, lang, p),
        hits,
    );
    for (i, line) in lines.iter().enumerate() {
        draw_line(pen, rule + 1 + i as u16, line, hits);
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
            // The edges of the hour boxes and the today block.
            "▗",
            "▖",
            "▝",
            "▘",
            "▄",
            "▀",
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
    fn tall_numbers_are_four_rows_of_block_glyphs_one_cell_between_digits() {
        assert_eq!(
            tall_number(1),
            ["▄██ ", " ██ ", " ██ ", "▄██▄"].map(String::from)
        );
        for d in 0..=31 {
            let rows = tall_number(d);
            let w = text_width(&rows[0]);
            assert_eq!(w, if d < 10 { 4 } else { 9 }, "{d}");
            for r in &rows {
                assert_eq!(text_width(r), w, "{d}");
                assert!(r.chars().all(|c| " ▀▄█".contains(c)), "{d}: {r}");
            }
            assert!(rows[0].trim() != "" && rows[3].trim() != "", "{d}");
        }
        let all: Vec<[String; 4]> = (0..10).map(tall_digit).collect();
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
        let can_chi = [
            ("Ngày", day.day_can_chi.to_string()),
            ("Tháng", day.month_can_chi.to_string()),
            ("Năm", day.year_can_chi.to_string()),
        ];
        // The short form: three rows, one text line on each.
        let rows = hero(&day, (2026, 12, 1), 54, true, false, Lang::Vi, &p).unwrap();
        let t: Vec<String> = rows.iter().map(text).collect();
        assert_eq!(t.len(), 3);
        assert!(t[0].starts_with("▄█       Thứ Ba"), "{t:?}");
        assert!(t[1].contains("Dương lịch 01/12/2026"), "{t:?}");
        assert!(t[2].contains("Âm lịch 23/10"), "{t:?}");
        for (r, (label, value)) in can_chi.iter().enumerate() {
            let col = t[r].chars().skip(37).collect::<String>();
            assert!(col.starts_with("│ "), "{t:?}");
            assert_eq!(
                col.chars().skip(2).collect::<String>().trim_end(),
                format!("{label:<7}{value}")
            );
        }
        // The longest can chi value ends at the card's edge, as in the image.
        assert_eq!(rows[2].width(), 54);
        assert_eq!(style_at(&rows[0], 1).fg, p.pink.fg);
        assert!(style_at(&rows[0], 1).add_modifier.contains(Modifier::BOLD));
        // The image's form: the numeral four rows high, the weekday on its top row, the dates
        // on its two lowest rows; the bar runs along all four rows, the can chi beside the text.
        let tall = hero(&day, (2026, 12, 1), 54, true, true, Lang::Vi, &p).unwrap();
        let t: Vec<String> = tall.iter().map(text).collect();
        assert_eq!(t.len(), 4, "{t:?}");
        assert!(t[0].starts_with("▄██      Thứ Ba"), "{t:?}");
        assert!(!t[1].contains("Dương") && !t[1].contains("Âm"), "{t:?}");
        assert!(t[2].contains("Dương lịch 01/12/2026"), "{t:?}");
        assert!(t[3].starts_with("▄██▄     Âm lịch 23/10"), "{t:?}");
        for (r, line) in t.iter().enumerate() {
            assert_eq!(line.chars().nth(37), Some('│'), "row {r}: {t:?}");
        }
        for (r, (label, value)) in [0, 2, 3].into_iter().zip(&can_chi) {
            let col: String = t[r].chars().skip(39).collect();
            assert_eq!(col.trim_end(), format!("{label:<7}{value}"), "{t:?}");
        }
        assert_eq!(t[1].chars().skip(38).collect::<String>().trim(), "");
        // Without the column (a narrow strip) the day's can chi joins the lunar date.
        let narrow = hero(&day, (2026, 12, 1), 36, false, false, Lang::Vi, &p).unwrap();
        assert!(text(&narrow[2]).contains(&format!("Âm lịch 23/10 · Ngày {}", day.day_can_chi)));
        assert!(!narrow.iter().any(|l| text(l).contains('│')));
        // Too narrow for even the dates: no hero.
        assert!(hero(&day, (2026, 12, 1), 20, false, false, Lang::Vi, &p).is_none());
    }

    /// The x of each cell of `l` drawn in `style`'s background.
    fn filled(l: &CalLine, bg: Option<ratatui::style::Color>) -> Vec<u16> {
        (0..l.width())
            .filter(|&x| style_at(l, x).bg == bg)
            .collect()
    }

    #[test]
    fn the_grid_columns_step_eight_cells_and_the_today_block_is_one_width() {
        let p = palette();
        // At the page's 54 cells: labels at 2, 10, .., 50, a margin of two cells on each side.
        let grid = month_grid(Shown::of((2026, 12, 1)), 54, Lang::Vi, &p).unwrap();
        let head = text(&grid.head);
        let xs: Vec<usize> = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"]
            .iter()
            .map(|l| head.find(l).unwrap())
            .collect();
        assert_eq!(xs, [2, 10, 18, 26, 34, 42, 50], "{head:?}");
        assert_eq!(head.trim_end().len(), 52);
        // Today on each weekday of a week (Mon 7 .. Sun 13 Dec): a block of six cells at the
        // column's start, the number centred on the label.
        for (col, d) in (7..=13).enumerate() {
            let g = month_grid(Shown::of((2026, 12, d)), 54, Lang::Vi, &p).unwrap();
            // Week 2 of December: rows 3 and 4 of the weeks (week 1, a gap, then week 2).
            for row in [&g.weeks[3], &g.weeks[4]] {
                let cells = filled(row, p.today.bg);
                let x = 8 * col as u16;
                assert_eq!(cells, (x..x + 6).collect::<Vec<_>>(), "{d} Dec");
            }
            let solar = text(&g.weeks[3]);
            let at = solar.chars().take(8 * col + 6).collect::<String>();
            assert!(at.trim_end().ends_with(&d.to_string()), "{solar:?}");
        }
        // A grid narrower than the page steps seven cells, centred in its width.
        let narrow = month_grid(Shown::of((2026, 12, 1)), 50, Lang::Vi, &p).unwrap();
        let head = text(&narrow.head);
        assert_eq!(head.find("T3").unwrap() - head.find("T2").unwrap(), 7);
        assert_eq!(head.find("T2").unwrap(), 1 + 2);
        assert!(month_grid(Shown::of((2026, 12, 1)), 47, Lang::Vi, &p).is_none());
    }

    #[test]
    fn the_month_grid_marks_today_the_moons_and_the_first_lunar_day() {
        let p = palette();
        let date = (2026, 12, 1);
        let lunar = lunar_of_month(2026, 12);
        let grid = month_grid(Shown::of(date), 54, Lang::Vi, &p).unwrap();
        // Two rows per week and a blank row between two weeks.
        assert_eq!(grid.weeks.len(), 5 * 2 + 4);
        assert_eq!(
            text(&grid.head).split_whitespace().collect::<Vec<_>>(),
            ["T2", "T3", "T4", "T5", "T6", "T7", "CN"]
        );
        // T2..T7 muted, CN pink, none bold.
        assert_eq!(style_at(&grid.head, 2).fg, p.dim.fg);
        assert_eq!(style_at(&grid.head, 50), p.pink);
        // Today (1 Dec, a Tuesday): the pink block over both rows of column T3 (cells 8..14),
        // the solar day over the lunar day; its edges reach into the blank rows around it: `▄`
        // in the row under the heading, `▀` in the row under the week.
        for x in 8..14 {
            assert_eq!(style_at(&grid.weeks[0], x), p.today, "solar {x}");
            assert_eq!(style_at(&grid.weeks[1], x), p.today, "lunar {x}");
        }
        assert_eq!(text(&grid.weeks[0])[8..14].trim(), "1");
        assert_eq!(
            text(&grid.weeks[1])[8..14].trim(),
            lunar[0].unwrap().0.to_string()
        );
        assert_ne!(style_at(&grid.weeks[0], 14).bg, p.today.bg);
        assert_eq!(text(&grid.head_gap).trim(), "▄▄▄▄▄▄");
        assert_eq!(text(&grid.head_gap).find('▄'), Some(8));
        assert_eq!(style_at(&grid.head_gap, 8).fg, p.today.bg);
        assert_eq!(style_at(&grid.head_gap, 8).bg, None);
        assert_eq!(text(&grid.weeks[2]).trim(), "▀▀▀▀▀▀");
        assert_eq!(text(&grid.weeks[2]).chars().position(|c| c == '▀'), Some(8));
        assert!(grid.weeks[5].left.is_empty() && grid.tail_gap.left.is_empty());
        // Today in the last week: the edge goes under it, into the row over the legend.
        let last = month_grid(Shown::of((2026, 12, 31)), 54, Lang::Vi, &p).unwrap();
        assert_eq!(text(&last.tail_gap).trim(), "▀▀▀▀▀▀");
        assert_eq!(text(&last.weeks[11]).trim(), "▄▄▄▄▄▄");
        assert!(last.head_gap.left.is_empty());
        // Another day: bright solar number, muted lunar number under it.
        let two = text(&grid.weeks[0]).find('2').unwrap() as u16;
        assert_eq!(style_at(&grid.weeks[0], two).fg, p.text.fg);
        assert_eq!(style_at(&grid.weeks[1], two).fg, p.dim.fg);
        // Sunday's numbers are pink: 6 Dec.
        assert_eq!(style_at(&grid.weeks[0], 51), p.pink);
        // The new moon (9 Dec, lunar 1/11) and the full moon (23 Dec, lunar 15) in the accent.
        let new = text(&grid.weeks[4]);
        assert!(new.contains("●1/11"), "{new:?}");
        let at = new.chars().position(|c| c == '●').unwrap() as u16;
        assert_eq!(style_at(&grid.weeks[4], at), p.accent);
        assert_eq!(style_at(&grid.weeks[4], at + 1).fg, p.dim.fg);
        assert!(
            style_at(&grid.weeks[4], at + 1)
                .add_modifier
                .contains(Modifier::BOLD)
        );
        let full = text(&grid.weeks[10]);
        assert!(full.contains("○15"), "{full:?}");
        let at = full.chars().position(|c| c == '○').unwrap() as u16;
        assert_eq!(style_at(&grid.weeks[10], at), p.accent);
        assert!(grid.weeks.iter().all(|l| l.width() <= 54));
    }

    #[test]
    fn the_week_strip_has_the_lunar_row_and_leaves_other_months_empty() {
        let p = palette();
        let rows = week_rows(Shown::of((2026, 12, 1)), 5, Lang::Vi, &p);
        assert_eq!(rows.len(), 3);
        // Monday 30 Nov belongs to another month: empty, as on the page; today in the block.
        assert!(
            text(&rows[1]).starts_with("       1    2"),
            "{:?}",
            text(&rows[1])
        );
        assert!(!text(&rows[1]).contains("30"));
        assert_eq!(style_at(&rows[1], 7), p.today);
        assert_eq!(style_at(&rows[2], 7), p.today);
    }

    #[test]
    fn good_hours_are_boxes_two_rows_of_fill_a_row_of_air_between_box_rows() {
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
            assert_eq!(r.len(), 3, "a row of boxes is three lines");
            let (top, mid, bottom) = (text(&r[0]), text(&r[1]), text(&r[2]));
            // Three boxes of 17 cells, one cell of air between them, the spare cell at the right.
            for x0 in [0usize, 18, 36] {
                let t: String = top.chars().skip(x0).take(17).collect();
                let b: String = bottom.chars().skip(x0).take(17).collect();
                assert_eq!(t, format!("▗{}▖", "▄".repeat(15)), "{top:?}");
                assert_eq!(b, format!("▝{}▘", "▀".repeat(15)), "{bottom:?}");
                for x in x0 as u16..x0 as u16 + 17 {
                    assert_eq!(style_at(&r[1], x).bg, surface, "{x} in {mid:?}");
                    assert_eq!(style_at(&r[0], x).fg, surface, "{x} in {top:?}");
                    assert_eq!(style_at(&r[0], x).bg, None);
                    assert_eq!(style_at(&r[2], x).fg, surface, "{x} in {bottom:?}");
                }
            }
            for x in [17, 35] {
                assert_eq!(style_at(&r[1], x).bg, None);
                assert_eq!(top.chars().nth(x as usize), Some(' '));
            }
            assert_eq!(r[1].width(), 53);
        }
        // Two rows of fill per box (the half blocks and the text row) and a row of air between
        // the rows of boxes (the free halves of `▀` and `▄`): never merged.
        assert!(text(&rows[0][2]).starts_with('▝') && text(&rows[1][0]).starts_with('▗'));
        assert!(
            text(&rows[0][1]).starts_with(" Tý"),
            "{:?}",
            text(&rows[0][1])
        );
        assert!(text(&rows[0][1]).contains("23-1 "));
        assert_eq!(style_at(&rows[0][1], 1).fg, p.text.fg);
        assert_eq!(style_at(&rows[0][1], 13).fg, p.dim.fg);
        // Narrower: two to a row.
        assert_eq!(hour_boxes(&hours, 36, &p).len(), 3);
        assert!(hour_boxes(&hours, 20, &p).is_empty());
    }

    #[test]
    fn the_proverb_is_the_almanac_saying_of_the_date_in_quotes() {
        let p = palette();
        let a = Almanac::for_date(2026, 12, 1);
        let rows = proverb(&a, 54, &p);
        let quote: String = rows.iter().map(text).collect::<Vec<_>>().join(" ");
        assert_eq!(quote, format!("“{}”", a.saying));
        assert!(
            style_at(&rows[0], 0)
                .add_modifier
                .contains(Modifier::ITALIC)
        );
        assert_eq!(Almanac::for_date(2026, 12, 1).saying, a.saying);
        let days: std::collections::HashSet<&str> = (1..=10)
            .map(|d| Almanac::for_date(2026, 12, d).saying)
            .collect();
        assert!(days.len() > 1, "one saying for ten days");
    }

    #[test]
    fn the_plain_page_of_a_thanh_long_day_keeps_the_second_labels_in_one_column() {
        // P5-W U-6 on the plain page, where the gods keep their own row (the bordered page folds
        // them onto the Sao row).
        let p = palette();
        let date = (2026, 11, 28);
        let day = Almanac::for_date(2026, 11, 28);
        let rows = usize::from(page_full_rows(&day, Shown::of(date), 54, &p));
        let lines: Vec<String> = page_lines(&day, date, 54, rows, Lang::Vi, &p)
            .iter()
            .map(text)
            .collect();
        assert!(
            lines.iter().any(|r| r.contains("Thanh Long Hoàng Đạo")),
            "{lines:#?}"
        );
        let col = |label: &str| {
            let r = lines
                .iter()
                .find(|r| r.contains(label))
                .unwrap_or_else(|| panic!("no {label} row: {lines:#?}"));
            r[..r.find(label).unwrap()].chars().count()
        };
        // The whole page breaks `Xung tuổi` over two rows: its first word marks the column.
        assert_eq!(col("Trực"), col("Xung"), "{lines:#?}");
        assert_eq!(col("Trực"), col("Tài thần"), "{lines:#?}");
    }

    #[test]
    fn the_page_keeps_the_week_gaps_and_drops_its_rhythm_then_parts_from_the_bottom() {
        let p = palette();
        let date = (2026, 12, 1);
        let day = Almanac::for_date(2026, 12, 1);
        let lines_for = |rows: usize| -> Vec<String> {
            page_lines(&day, date, 54, rows, Lang::Vi, &p)
                .iter()
                .map(text)
                .collect()
        };
        let blanks = |l: &[String]| {
            l.iter()
                .filter(|r| r.chars().all(|c| " ▄▀".contains(c)))
                .count()
        };
        let has = |l: &[String], needle: &str| l.iter().any(|r| r.contains(needle));
        // The whole image: 57 rows (the full rows follow the bordered grid drawn at 54 cells).
        assert_eq!(page_full_rows(&day, Shown::of(date), 54, &p), 57);
        // The bordered grid is two rows taller; on this day the gods fold onto the Sao row, which
        // frees their row and the blank row above it, so the whole bordered page is 57 rows too.
        let bordered = page_lines_in(&day, date, 54, 59, Lang::Vi, true, &p);
        assert_eq!(bordered.len(), 57);
        assert!(
            bordered
                .iter()
                .map(text)
                .any(|r| r.starts_with("Sao ") && r.contains("Hỷ thần") && r.contains("Tài thần")),
            "{:#?}",
            bordered.iter().map(text).collect::<Vec<_>>()
        );
        let all = lines_for(57);
        assert_eq!(all.len(), 57);
        // Every part, no optional row: 37 rows, the only blank rows the four between weeks.
        let parts = lines_for(37);
        assert_eq!(parts.len(), 37, "{parts:#?}");
        assert!(has(&parts, "“"), "{parts:#?}");
        assert_eq!(blanks(&parts), 4, "{parts:#?}");
        // One row more: the highest blank row of the base rhythm (under the title) comes back.
        let more = lines_for(38);
        assert!(
            more[1].trim().is_empty() && more[2].contains("Thứ Ba"),
            "{more:#?}"
        );
        // One row less than every part: the proverb leaves (with its rule), the rest stays and a
        // freed row goes back to the rhythm.
        let less = lines_for(36);
        assert!(!has(&less, "“") && has(&less, "Kiêng"), "{less:#?}");
        assert!(!less.last().unwrap().starts_with('─'), "{less:#?}");
        // The order parts leave in is the page's, from the bottom: at each height the shown
        // parts are a prefix of the whole page's.
        let order = [
            "CALENDAR",
            "Thứ Ba",
            "T2",
            "trăng non",
            "Tiết",
            "Xung",
            "Sao ",
            "Hỷ thần",
            "Giờ tốt",
            "11-13",
            "Nên",
            "Kiêng",
            "“",
        ];
        for rows in 20..=57 {
            let l = lines_for(rows);
            let shown: Vec<bool> = order.iter().map(|n| has(&l, n)).collect();
            let k = shown.iter().take_while(|s| **s).count();
            assert!(shown[k..].iter().all(|s| !s), "{rows}: {shown:?}\n{l:#?}");
            // The weeks keep their blank rows at every height (D183).
            let first = l.iter().position(|r| r.contains(" 7 ")).unwrap();
            assert!(
                l[first - 1].chars().all(|c| " ▄▀".contains(c)),
                "{rows}\n{l:#?}"
            );
            assert!(
                l[first + 2].chars().all(|c| " ▄▀".contains(c)),
                "{rows}\n{l:#?}"
            );
        }
        // The least: title, hero, heading, the weeks with their blank rows, the legend.
        let least = lines_for(usize::from(page_rows_needed(date)));
        assert_eq!(least.len(), 20, "{least:#?}");
        assert!(least[19].contains("trăng non"), "{least:#?}");
        // Less than that: no page (the weeks are never pressed together).
        assert!(lines_for(19).is_empty());
    }

    #[test]
    fn the_bordered_grid_draws_thin_cells_around_the_days_of_the_month() {
        let p = palette();
        let grid = bordered_grid(Shown::of((2026, 12, 1)), 54, Lang::Vi, &p).unwrap();
        let rows: Vec<String> = grid.weeks.iter().map(text).collect();
        // Five weeks: a rule over each, one under the last, two text rows per week.
        assert_eq!(rows.len(), 5 * 3 + 1, "{rows:#?}");
        assert!(rows.iter().all(|r| r.chars().count() <= 54), "{rows:#?}");
        // 1 Dec is a Tuesday: the first week has no Monday cell, so its rule starts at T3.
        assert_eq!(
            rows[0].trim_end(),
            format!(
                "{}╭──────┬──────┬──────┬──────┬──────┬──────╮",
                " ".repeat(9)
            )
        );
        // The last week ends at Thursday 31 Dec.
        assert!(
            rows[15].contains("╰──────┴──────┴──────┴──────╯"),
            "{rows:#?}"
        );
        // Rounded corners, no square ones.
        assert!(rows.iter().all(|r| !r.contains(['┌', '┐', '└', '┘'])));
        // Lines are the theme's line colour, Sunday's own lines pink, today's cell filled. The
        // line Sunday shares with a Saturday of the month keeps the line colour.
        assert_eq!(style_at(&grid.weeks[0], 9), p.sep);
        assert_eq!(style_at(&grid.weeks[0], 51), p.pink);
        assert_eq!(style_at(&grid.weeks[1], 44), p.sep);
        assert_eq!(style_at(&grid.weeks[1], 51), p.pink);
        assert_eq!(style_at(&grid.weeks[1], 10), p.today);
        assert_eq!(style_at(&grid.weeks[2], 10), p.today);
        // The moon marks stay (9 Dec is the new moon, lunar 1/11).
        assert!(rows.iter().any(|r| r.contains("●1/11")), "{rows:#?}");
        // Narrower than the grid: no bordered form.
        assert!(bordered_grid(Shown::of((2026, 12, 1)), 49, Lang::Vi, &p).is_none());
    }

    #[test]
    fn the_page_is_bordered_from_three_rows_per_week_plus_seven() {
        // A five-week month (2026-12) and a six-week one (2026-08).
        for (date, weeks) in [((2026, 12, 1), 5u16), ((2026, 8, 1), 6)] {
            assert_eq!(weeks_in(date), weeks, "{date:?}");
            let edge = 3 * weeks + 7;
            assert_eq!(page_rows_needed_bordered(date), edge);
            let day = almanac_day(date).unwrap();
            let p = palette();
            let b = |w, rows| pick_page(w, rows, &day, Shown::of(date), Lang::Vi, &p).0;
            assert!(!b(54, edge - 1), "{date:?}");
            assert!(b(54, edge), "{date:?}");
            assert!(b(BOX_WIDTH, edge), "{date:?}");
            assert!(!b(BOX_WIDTH - 1, 90), "{date:?}");
        }
        assert_eq!(page_rows_needed_bordered((2026, 8, 1)), 25);
    }

    #[test]
    fn the_page_is_bordered_whenever_the_grid_fits_and_drops_sections_from_the_bottom() {
        // D-WS2-20: the bordered grid wins over the facts; what no longer fits leaves from the
        // bottom in the page's order.
        let p = palette();
        let shows =
            |lines: &[CalLine], needle: &str| lines.iter().any(|l| text(l).contains(needle));
        // Each section of the page by a text only it shows, top to bottom.
        let sections = [
            "trăng non",
            "Tiết",
            "Xung",
            "Sao",
            "Tài thần",
            "Giờ tốt",
            "Nên",
            "Kiêng",
            "“",
        ];
        for date in [(2026, 12, 1), (2026, 11, 1), (2027, 2, 1)] {
            let day = almanac_day(date).expect("almanac date");
            let edge = page_rows_needed_bordered(date);
            for rows in 18..=70u16 {
                let (bordered, lines) = pick_page(54, rows, &day, Shown::of(date), Lang::Vi, &p);
                assert_eq!(bordered, rows >= edge, "{date:?} {rows}");
                let shown: Vec<bool> = sections.iter().map(|n| shows(&lines, n)).collect();
                let k = shown.iter().take_while(|s| **s).count();
                assert!(shown[k..].iter().all(|s| !s), "{date:?} {rows}: {shown:?}");
            }
            // Tall enough, the bordered page shows every section.
            let (bordered, lines) = pick_page(54, 70, &day, Shown::of(date), Lang::Vi, &p);
            assert!(bordered, "{date:?}");
            assert!(sections.iter().all(|n| shows(&lines, n)), "{date:?}");
        }
    }

    #[test]
    fn december_2026_at_forty_rows_is_bordered_with_the_gods_folded_onto_sao() {
        // 120x40: the page gets 26 rows of the 54-column left column.
        let p = palette();
        let date = (2026, 12, 1);
        let day = almanac_day(date).expect("almanac date");
        let (bordered, lines) = pick_page(54, 26, &day, Shown::of(date), Lang::Vi, &p);
        assert!(bordered);
        let sao = lines
            .iter()
            .map(text)
            .find(|r| r.contains("Sao"))
            .expect("Sao row");
        assert!(sao.contains("Hỷ thần") && sao.contains("Tài thần"), "{sao}");
        // The aligned fold ("Sao" padded to the value column) is 60 cells here, so the row keeps
        // the star right after its label rather than losing the fold and the borders.
        assert_eq!(
            sao,
            "Sao Chủy (xấu) · Hỷ thần Đông Bắc · Tài thần Chính Nam"
        );
    }

    /// The value column of the row whose text starts with `label` (cells to its first value).
    fn value_col(lines: &[String], label: &str) -> usize {
        let r = lines
            .iter()
            .find(|r| r.starts_with(label))
            .unwrap_or_else(|| panic!("no {label} row: {lines:#?}"));
        let rest = &r[label.len()..];
        label.chars().count() + rest.chars().take_while(|c| *c == ' ').count()
    }

    #[test]
    fn the_folded_sao_row_starts_its_star_at_the_value_column_when_that_fits() {
        let p = palette();
        // A wide page: the aligned form with the full star name fits.
        let date = (2026, 12, 1);
        let day = Almanac::for_date(2026, 12, 1);
        let wide: Vec<String> = page_lines_in(&day, date, 80, 80, Lang::Vi, true, &p)
            .iter()
            .map(text)
            .collect();
        assert_eq!(
            value_col(&wide, "Sao"),
            value_col(&wide, "Tiết"),
            "{wide:#?}"
        );
        assert!(
            wide.iter().any(|r| r.starts_with("Sao")
                && r.contains("Chủy Hỏa Hầu (xấu) · Hỷ thần Đông Bắc · Tài thần Chính Nam")),
            "{wide:#?}"
        );
        // 2 Dec 2026 at 120x40 (26 rows of the 54-cell column): the short star with two spaces
        // fits the value column exactly, and the page stays bordered.
        let date = (2026, 12, 2);
        let day = Almanac::for_date(2026, 12, 2);
        let (bordered, lines) = pick_page(54, 26, &day, Shown::of(date), Lang::Vi, &p);
        let lines: Vec<String> = lines.iter().map(text).collect();
        assert!(bordered, "{lines:#?}");
        assert!(
            lines
                .iter()
                .any(|r| r == "Sao       Sâm (tốt)  Hỷ thần Tây Bắc  Tài thần Tây Nam"),
            "{lines:#?}"
        );
        // The 54-cell page of a year of days: the folded row is aligned whenever the aligned form
        // fits (short star, two spaces), and right after its label only when it does not.
        let mut aligned = 0;
        for m in 1..=12 {
            for d in 1..=28 {
                let date = (2027, m, d);
                let day = Almanac::for_date(2027, m, d);
                let lines: Vec<String> = page_lines_in(&day, date, 54, 80, Lang::Vi, true, &p)
                    .iter()
                    .map(text)
                    .collect();
                let Some(sao) = lines.iter().find(|r| r.starts_with("Sao")) else {
                    continue;
                };
                if !sao.contains("Hỷ thần") {
                    continue;
                }
                if value_col(&lines, "Sao") == value_col(&lines, "Tiết") {
                    aligned += 1;
                    assert!(sao.contains("  Hỷ thần "), "{date:?}: {sao}");
                } else {
                    assert!(sao.starts_with("Sao "), "{date:?}: {sao}");
                    // The narrowest aligned form: short star, two spaces.
                    let tight = format!(
                        "{}{}  Hỷ thần {}  Tài thần {}",
                        gutter("Sao", PAGE_COLS.list),
                        star(&day, false, &p).0,
                        day.joy_god.name(),
                        day.wealth_god.name()
                    );
                    assert!(text_width(&tight) > 54, "{date:?}: {sao}");
                }
            }
        }
        assert!(aligned > 0, "no aligned fold in 2027");
    }

    #[test]
    fn the_bordered_page_needs_the_rows_of_the_grid() {
        let p = palette();
        let date = (2026, 12, 1);
        let day = Almanac::for_date(2026, 12, 1);
        let need = usize::from(page_rows_needed_bordered(date));
        assert_eq!(need, 22);
        let lines = page_lines_in(&day, date, 54, need, Lang::Vi, true, &p);
        assert_eq!(lines.len(), need);
        assert!(text(&lines[need - 1]).contains("trăng non"));
        assert!(page_lines_in(&day, date, 54, need - 1, Lang::Vi, true, &p).is_empty());
    }

    // ---- D-WS2-24: the shown month, the picked day, the picker ----------------------------------

    const TODAY: Date = (2026, 12, 8);

    fn away(day: Date) -> Shown {
        Shown {
            day,
            today: TODAY,
            picker: None,
            meet: false,
        }
    }

    fn hits(l: &CalLine) -> Vec<(u16, u16, CalHit)> {
        l.hits.clone()
    }

    /// The x (in cells) where `needle` starts on `l`.
    fn x_of(l: &CalLine, needle: &str) -> u16 {
        let t = text(l);
        let i = t
            .find(needle)
            .unwrap_or_else(|| panic!("{needle:?} not in {t:?}"));
        text_width(&t[..i])
    }

    #[test]
    fn months_add_across_years_and_stop_at_the_almanacs_range() {
        assert_eq!(month_range(), ((1800, 1), (2199, 12)));
        assert_eq!(add_months((2026, 12), 1), Some((2027, 1)));
        assert_eq!(add_months((2027, 1), -1), Some((2026, 12)));
        assert_eq!(add_months((2026, 3), -15), Some((2024, 12)));
        assert_eq!(add_months((2026, 12), 24), Some((2028, 12)));
        assert_eq!(add_months((1800, 1), -1), None);
        assert_eq!(add_months((2199, 12), 1), None);
        assert_eq!(add_months((1800, 1), 0), Some((1800, 1)));
        assert_eq!(add_months((2199, 12), -1), Some((2199, 11)));
        assert!(!month_in_range((1799, 12)) && !month_in_range((2200, 1)));
        assert!(!month_in_range((2026, 0)) && !month_in_range((2026, 13)));
        // The day kept when the month changes: today in today's month, else the same day number,
        // cut to the month's length (leap years too).
        assert_eq!(day_in((2026, 12), 31, TODAY), TODAY);
        assert_eq!(day_in((2027, 2), 31, TODAY), (2027, 2, 28));
        assert_eq!(day_in((2028, 2), 30, TODAY), (2028, 2, 29));
        assert_eq!(day_in((2027, 4), 31, TODAY), (2027, 4, 30));
        assert_eq!(day_in((2027, 1), 15, TODAY), (2027, 1, 15));
    }

    #[test]
    fn the_view_steps_months_picks_days_and_returns_to_today() {
        let mut v = CalView::default();
        assert_eq!(v.shown(TODAY), Shown::of(TODAY));
        assert!(v.step_month(1, TODAY));
        assert_eq!(v.day(TODAY), (2027, 1, 8));
        assert!(v.step_month(-1, TODAY));
        assert_eq!(v.day(TODAY), TODAY, "today's month shows today");
        assert!(v.step_month(-2, TODAY));
        assert_eq!(v.day(TODAY), (2026, 10, 8));
        assert!(v.select((2026, 10, 31), TODAY));
        assert!(v.step_month(1, TODAY));
        assert_eq!(v.day(TODAY), (2026, 11, 30), "31 cut to November's 30");
        // Days that do not exist or that the almanac does not cover are refused.
        assert!(!v.select((2026, 2, 30), TODAY));
        assert!(!v.select((1799, 12, 31), TODAY));
        assert!(!v.select((2200, 1, 1), TODAY));
        assert_eq!(v.day(TODAY), (2026, 11, 30));
        v.go_today();
        assert_eq!(v, CalView::default());
        // The ends of the range: the step is refused and nothing changes.
        assert!(v.select((2199, 12, 5), TODAY));
        assert!(!v.step_month(1, TODAY));
        assert_eq!(v.day(TODAY), (2199, 12, 5));
        assert!(v.select((1800, 1, 5), TODAY));
        assert!(!v.step_month(-1, TODAY));
        assert_eq!(v.day(TODAY), (1800, 1, 5));
    }

    #[test]
    fn a_day_picked_in_todays_month_goes_back_to_today_when_the_date_changes() {
        let mut v = CalView::default();
        assert!(v.select((2026, 12, 20), TODAY));
        assert_eq!(v.day(TODAY), (2026, 12, 20));
        assert_eq!(
            v.day((2026, 12, 9)),
            (2026, 12, 9),
            "midnight: back to today"
        );
        // A day of another month stays.
        assert!(v.select((2027, 3, 3), TODAY));
        assert_eq!(v.day((2026, 12, 9)), (2027, 3, 3));
        // The month turning at midnight: the old today's month was shown, so the new today shows.
        let eve = (2026, 12, 31);
        assert!(v.select((2026, 12, 15), eve));
        assert_eq!(v.day((2027, 1, 1)), (2027, 1, 1));
        // Never picked: always today.
        assert_eq!(CalView::default().day((2030, 5, 5)), (2030, 5, 5));
    }

    /// The strip of a 40-column right part `h` rows high from row 0: its click targets.
    fn strip_hits(shown: Shown, h: u16) -> Vec<CalHit> {
        let p = palette();
        let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 40, h));
        let mut pen = Pen {
            buf: &mut buf,
            left: 0,
            width: 40,
            top: 0,
            bottom: h,
        };
        let mut hits = Vec::new();
        strip(&mut pen, 0, shown, Lang::Vi, &p, &mut hits);
        hits.into_iter()
            .filter_map(|(_, h)| match h {
                WelcomeHit::Cal(c) => Some(c),
                _ => None,
            })
            .collect()
    }

    /// Review FT-CALNAV re-check: the strip's month label is a control exactly where the
    /// picker can be drawn under the title; at every height that shows the week the picker
    /// fits (it takes the week's place, first under the head), and opened it is drawn.
    #[test]
    fn the_strip_label_is_a_control_only_where_its_picker_is_drawn() {
        let mut plain_label = 0;
        for h in 3..=30u16 {
            let closed = strip_hits(Shown::of(TODAY), h);
            if !closed.contains(&CalHit::PrevMonth) {
                continue;
            }
            let label = closed.contains(&CalHit::Label);
            let week = closed.iter().any(|c| matches!(c, CalHit::Day(_)));
            assert!(!week || label, "h {h}: the week fits, the picker must too");
            let open = strip_hits(
                Shown {
                    picker: Some(2026),
                    ..Shown::of(TODAY)
                },
                h,
            );
            let drawn = open.contains(&CalHit::Month(12)) && open.contains(&CalHit::Month(1));
            assert_eq!(label, drawn, "h {h}: label control iff the picker is drawn");
            plain_label += usize::from(!label);
        }
        assert!(
            plain_label > 0,
            "some height shows the title without the control"
        );
    }

    #[test]
    fn the_picker_opens_on_the_shown_year_steps_years_in_range_and_picks_a_month() {
        let mut v = CalView::default();
        assert!(!v.picker_open());
        assert!(!v.step_picker_year(1), "no picker");
        assert!(!v.pick_month(3, TODAY), "no picker");
        v.open_picker(TODAY);
        assert_eq!(v.shown(TODAY).picker, Some(2026));
        assert!(v.step_picker_year(1));
        assert!(v.pick_month(2, TODAY));
        assert!(!v.picker_open());
        assert_eq!(v.day(TODAY), (2027, 2, 8));
        // The picker's year stops at the ends of the almanac's range.
        assert!(v.select((2199, 6, 1), TODAY));
        v.open_picker(TODAY);
        assert!(!v.step_picker_year(1));
        assert_eq!(v.shown(TODAY).picker, Some(2199));
        assert!(v.step_picker_year(-1));
        v.close_picker();
        assert!(!v.picker_open());
        assert!(v.select((1800, 6, 1), TODAY));
        v.open_picker(TODAY);
        assert!(!v.step_picker_year(-1));
        // Stepping the month or picking a day closes it.
        assert!(v.step_month(1, TODAY));
        assert!(!v.picker_open());
        v.open_picker(TODAY);
        assert!(v.select((1800, 7, 2), TODAY));
        assert!(!v.picker_open());
        v.open_picker(TODAY);
        v.go_today();
        assert!(!v.picker_open());
    }

    #[test]
    fn the_title_row_has_the_arrows_around_the_month_and_the_today_control_away_from_it() {
        let p = palette();
        for lang in [Lang::Vi, Lang::En] {
            let t = title_line(Shown::of(TODAY), 54, true, lang, &p);
            assert_eq!(t.width(), 54);
            let s = text(&t);
            assert!(s.starts_with("CALENDAR "), "{s}");
            assert!(s.ends_with("‹ Tháng 12 · 2026 ›"), "{s}");
            assert!(!s.contains("Today") && !s.contains("Hôm nay"), "{s}");
            assert_eq!(
                hits(&t),
                vec![
                    (35, 2, CalHit::PrevMonth),
                    (37, 15, CalHit::Label),
                    (52, 2, CalHit::NextMonth)
                ]
            );
            assert_eq!(style_at(&t, 35), p.head);
            assert_eq!(style_at(&t, 40), p.head, "the label reads as a control");
        }
        let vi = title_line(away((2026, 11, 10)), 54, true, Lang::Vi, &p);
        assert!(
            text(&vi).ends_with("Hôm nay  ‹ Tháng 11 · 2026 ›"),
            "{}",
            text(&vi)
        );
        assert_eq!(hits(&vi)[0], (26, 7, CalHit::Today));
        assert_eq!(style_at(&vi, 26), p.accent);
        let en = title_line(away((2027, 1, 8)), 54, true, Lang::En, &p);
        assert!(
            text(&en).ends_with("Today  ‹ Tháng 1 · 2027 ›"),
            "{}",
            text(&en)
        );
        assert_eq!(hits(&en)[0], (29, 5, CalHit::Today));
        // A picked day of today's month: no today control (the month is today's).
        let same = title_line(away((2026, 12, 20)), 54, true, Lang::En, &p);
        assert!(!text(&same).contains("Today"));
    }

    #[test]
    fn the_title_row_greys_an_arrow_at_the_range_end_and_narrows_by_dropping_parts() {
        let p = palette();
        let first = title_line(Shown::of((1800, 1, 1)), 54, true, Lang::Vi, &p);
        assert!(text(&first).ends_with("‹ Tháng 1 · 1800 ›"));
        assert_eq!(style_at(&first, 36), p.sep);
        assert!(hits(&first).iter().all(|h| h.2 != CalHit::PrevMonth));
        assert!(hits(&first).iter().any(|h| h.2 == CalHit::NextMonth));
        let last = title_line(Shown::of((2199, 12, 31)), 54, true, Lang::Vi, &p);
        assert_eq!(style_at(&last, 52), p.sep);
        assert!(hits(&last).iter().all(|h| h.2 != CalHit::NextMonth));
        // Away from today's month in a narrow column: the today control leaves first, then the
        // arrows, then the month.
        let shown = away((2026, 11, 10));
        let full = 8 + 2 + 7 + 2 + 19;
        assert!(text(&title_line(shown, full, true, Lang::Vi, &p)).contains("Hôm nay"));
        let t = title_line(shown, full - 1, true, Lang::Vi, &p);
        assert!(!text(&t).contains("Hôm nay") && text(&t).ends_with("‹ Tháng 11 · 2026 ›"));
        let t = title_line(shown, 8 + 2 + 19 - 1, true, Lang::Vi, &p);
        assert!(text(&t).ends_with(" Tháng 11 · 2026") && !text(&t).contains('‹'));
        let t = title_line(shown, 8 + 2 + 15, true, Lang::Vi, &p);
        assert_eq!(text(&t), "CALENDAR  Tháng 11 · 2026");
        assert_eq!(hits(&t), vec![(10, 15, CalHit::Label)]);
        let t = title_line(shown, 8 + 2 + 15 - 1, true, Lang::Vi, &p);
        assert_eq!(text(&t), "CALENDAR");
        assert!(hits(&t).is_empty());
    }

    #[test]
    fn the_bordered_and_the_plain_page_start_with_the_title_row() {
        let p = palette();
        let day = Almanac::for_date(2026, 12, 8);
        for lang in [Lang::Vi, Lang::En] {
            let want = text(&title_line(Shown::of(TODAY), 54, true, lang, &p));
            // 22 rows: the smallest bordered page of a five-week month; 20: the plain one.
            for (rows, bordered) in [(40, true), (22, true), (21, false), (20, false)] {
                let (b, lines) = pick_page(54, rows, &day, Shown::of(TODAY), lang, &p);
                assert_eq!(b, bordered, "{rows}");
                assert_eq!(text(&lines[0]), want, "{rows}");
                assert_eq!(hits(&lines[0]).len(), 3, "{rows}");
            }
        }
    }

    #[test]
    fn the_picker_shows_the_year_row_and_twelve_months_four_to_a_row() {
        let p = palette();
        let shown = Shown {
            day: (2026, 3, 5),
            today: TODAY,
            picker: Some(2026),
            meet: false,
        };
        let (head, rows) = picker_rows(shown, 2026, 54, Lang::Vi, true, &p);
        assert_eq!(text(&head).trim(), "‹  2026  ›");
        assert_eq!(
            hits(&head),
            vec![
                (22, 2, CalHit::PrevYear),
                (30, 2, CalHit::NextYear),
                (0, 54, CalHit::Picker)
            ]
        );
        assert_eq!(
            rows.len(),
            5,
            "three rows of months, a blank row between two"
        );
        let names: Vec<Vec<String>> = rows
            .iter()
            .map(|l| text(l).split_whitespace().map(str::to_string).collect())
            .collect();
        assert_eq!(names[0], ["T1", "T2", "T3", "T4"]);
        assert!(names[1].is_empty() && names[3].is_empty());
        assert_eq!(names[2], ["T5", "T6", "T7", "T8"]);
        assert_eq!(names[4], ["T9", "T10", "T11", "T12"]);
        // Cells of 12 from x 3; the target is the whole cell, the picker's own last.
        let months: Vec<_> = hits(&rows[0]);
        assert_eq!(months[0], (3, 12, CalHit::Month(1)));
        assert_eq!(months[3], (39, 12, CalHit::Month(4)));
        assert_eq!(months[4], (0, 54, CalHit::Picker));
        assert_eq!(hits(&rows[1]), vec![(0, 54, CalHit::Picker)]);
        // The shown month in the button colours, today's month pink.
        assert_eq!(style_at(&rows[0], x_of(&rows[0], "T3")), p.button);
        assert_eq!(
            style_at(&rows[4], x_of(&rows[4], "T12")),
            p.pink.add_modifier(Modifier::BOLD)
        );
        assert_eq!(style_at(&rows[0], x_of(&rows[0], "T1")), p.text);
        // At the ends of the range the year's arrow is greyed and has no target.
        let (first, _) = picker_rows(shown, 1800, 54, Lang::Vi, true, &p);
        assert_eq!(style_at(&first, 22), p.sep);
        assert!(hits(&first).iter().all(|h| h.2 != CalHit::PrevYear));
        let (last, _) = picker_rows(shown, 2199, 54, Lang::Vi, true, &p);
        assert!(hits(&last).iter().all(|h| h.2 != CalHit::NextYear));
        // The strip's form: no blank rows.
        let (_, tight) = picker_rows(shown, 2026, 36, Lang::Vi, false, &p);
        assert_eq!(tight.len(), 3);
    }

    #[test]
    fn the_open_picker_takes_the_grids_rows_so_nothing_under_it_moves() {
        let p = palette();
        let day = Almanac::for_date(2026, 12, 8);
        let mut shown = Shown::of(TODAY);
        for rows in [20u16, 22, 26, 40, 70] {
            shown.picker = None;
            let (b, grid) = pick_page(54, rows, &day, shown, Lang::Vi, &p);
            shown.picker = Some(2026);
            let (pb, picker) = pick_page(54, rows, &day, shown, Lang::Vi, &p);
            assert_eq!((pb, picker.len()), (b, grid.len()), "{rows}");
            let all: Vec<String> = picker.iter().map(text).collect();
            assert!(
                all.iter().any(|l| l.trim() == "‹  2026  ›"),
                "{rows}: {all:?}"
            );
            assert!(
                !all.iter().any(|l| l.contains("CN") || l.contains('┼')),
                "{rows}"
            );
            // The rows under the grid are those of the page without the picker.
            let tail = grid.len() - 1;
            assert_eq!(text(&picker[tail]), text(&grid[tail]), "{rows}");
        }
    }

    /// The style of the solar number `n` in the grid rows `rows` (the first row holding it as a
    /// whole number), and the targets of that row.
    fn day_cell(rows: &[CalLine], n: u32) -> (Style, Vec<(u16, u16, CalHit)>, u16) {
        let needle = n.to_string();
        for l in rows {
            let t = text(l);
            let found = t
                .match_indices(needle.as_str())
                .find(|(i, _)| {
                    let before = t[..*i].chars().last();
                    let after = t[i + needle.len()..].chars().next();
                    !before.is_some_and(|c| c.is_ascii_digit() || c == '/')
                        && !after.is_some_and(|c| c.is_ascii_digit() || c == '/')
                })
                .map(|(i, _)| text_width(&t[..i]));
            if let Some(x) = found {
                return (style_at(l, x), hits(l), x);
            }
        }
        panic!("{n} not in the grid");
    }

    #[test]
    fn the_picked_day_is_marked_and_today_keeps_its_block() {
        let p = palette();
        let shown = away((2026, 12, 20));
        let bordered = bordered_grid(shown, 54, Lang::Vi, &p).unwrap();
        let plain = month_grid(shown, 54, Lang::Vi, &p).unwrap();
        for rows in [&bordered.weeks, &plain.weeks] {
            let (style, targets, x) = day_cell(rows, 20);
            assert_eq!(style, picked_style(&p));
            assert!(
                style.bg.is_some() && style.bg != p.today.bg,
                "filled, not like today"
            );
            assert!(
                targets
                    .iter()
                    .any(|&(hx, w, h)| h == CalHit::Day((2026, 12, 20)) && hx <= x && x < hx + w),
                "{targets:?}"
            );
            assert_eq!(day_cell(rows, 8).0, p.today);
            assert_eq!(day_cell(rows, 13).0, p.pink, "a Sunday stays pink");
        }
        // Every day of the month is a target on both of its rows.
        let days: std::collections::BTreeSet<Date> = bordered
            .weeks
            .iter()
            .flat_map(|l| l.hits.iter())
            .filter_map(|h| match h.2 {
                CalHit::Day(d) => Some(d),
                _ => None,
            })
            .collect();
        assert_eq!(days.len(), 31);
        let per_day = bordered
            .weeks
            .iter()
            .flat_map(|l| l.hits.iter())
            .filter(|h| h.2 == CalHit::Day((2026, 12, 1)))
            .count();
        assert_eq!(per_day, 2);
        // A month without today: no today block and no block edges anywhere.
        let other = away((2026, 11, 10));
        for g in [
            bordered_grid(other, 54, Lang::Vi, &p).unwrap(),
            month_grid(other, 54, Lang::Vi, &p).unwrap(),
        ] {
            let lines: Vec<&CalLine> = std::iter::once(&g.head_gap)
                .chain(g.weeks.iter())
                .chain(std::iter::once(&g.tail_gap))
                .collect();
            assert!(
                lines
                    .iter()
                    .all(|l| l.left.iter().all(|(_, s)| *s != p.today))
            );
            assert!(
                lines
                    .iter()
                    .all(|l| !text(l).contains('▄') && !text(l).contains('▀'))
            );
            assert!(g.tie.is_none());
            assert_eq!(day_cell(&g.weeks, 10).0, picked_style(&p));
        }
    }

    #[test]
    fn the_week_strip_shows_the_picked_days_week_with_its_mark_and_targets() {
        let p = palette();
        let rows = week_rows(away((2026, 12, 10)), 5, Lang::Vi, &p);
        let (style, targets, _) = day_cell(&rows[1..2], 10);
        assert_eq!(style, picked_style(&p));
        assert!(targets.contains(&(15, 5, CalHit::Day((2026, 12, 10)))));
        assert_eq!(day_cell(&rows[1..2], 8).0, p.today);
        assert!(text(&rows[1]).contains("13") && !text(&rows[1]).contains("14"));
        // Another month's week: no today, the picked day marked.
        let rows = week_rows(away((2027, 1, 13)), 5, Lang::Vi, &p);
        assert_eq!(day_cell(&rows[1..2], 13).0, picked_style(&p));
        assert!(rows[1].left.iter().all(|(_, s)| *s != p.today));
    }

    // ---- today's fill and Sunday's border (user, 13:51) ------------------------------------------

    /// Every interior cell of `day`'s square (both rows, the six cells between its lines) has
    /// the fill `want`.
    fn assert_filled(grid: &Grid, day: Date, want: Style) {
        let mut rows = 0;
        for l in &grid.weeks {
            for &(x, w, hit) in &l.hits {
                if hit != CalHit::Day(day) {
                    continue;
                }
                rows += 1;
                assert_eq!(w, GRID_CELL);
                for dx in 0..w {
                    assert_eq!(
                        style_at(l, x + dx).bg,
                        want.bg,
                        "{day:?} cell {dx} of {:?}",
                        text(l)
                    );
                }
                // The lines either side keep the grid's tone or Sunday's pink, never the fill.
                assert_ne!(style_at(l, x - 1).bg, want.bg);
                assert_ne!(style_at(l, x + w).bg, want.bg);
            }
        }
        assert_eq!(rows, 2, "{day:?}");
    }

    #[test]
    fn today_and_the_picked_day_fill_the_whole_interior_of_their_square() {
        let p = palette();
        assert!(p.today.bg.is_some() && p.picked.bg.is_some());
        assert_ne!(p.today.bg, p.picked.bg);
        // Today on a weekday, a Sunday, the first and the last day, and on a new-moon day.
        for today in [
            (2026, 12, 1),
            (2026, 12, 8),
            (2026, 12, 9),
            (2026, 12, 13),
            (2026, 12, 31),
        ] {
            let g = bordered_grid(Shown::of(today), 54, Lang::Vi, &p).unwrap();
            assert_filled(&g, today, p.today);
        }
        let shown = Shown {
            day: (2026, 12, 20),
            today: (2026, 12, 8),
            picker: None,
            meet: false,
        };
        let g = bordered_grid(shown, 54, Lang::Vi, &p).unwrap();
        assert_filled(&g, (2026, 12, 8), p.today);
        assert_filled(&g, (2026, 12, 20), p.picked);
        // The plain grid's cells too (the today block also has its edges in the blank rows).
        let g = month_grid(shown, 54, Lang::Vi, &p).unwrap();
        for (day, want) in [((2026, 12, 8), p.today), ((2026, 12, 20), p.picked)] {
            let filled: Vec<_> = g
                .weeks
                .iter()
                .flat_map(|l| l.hits.iter().map(move |h| (l, *h)))
                .filter(|(_, h)| h.2 == CalHit::Day(day))
                .collect();
            assert_eq!(filled.len(), 2);
            for (l, (x, w, _)) in filled {
                assert!(
                    (x..x + w).all(|cx| style_at(l, cx).bg == want.bg),
                    "{day:?}"
                );
            }
        }
    }

    /// Box glyphs drawn pink in a bordered grid must belong to Sunday cells alone: the Sunday
    /// column's own rules (x0+43..x0+48), its right edge (x0+49) and the line at x0+42 only
    /// where no Saturday cell touches it. Each Sunday cell's own rules and right edge are pink.
    #[test]
    fn sundays_pink_border_never_reaches_the_lines_of_other_days() {
        let p = palette();
        let boxes = "─│╭╮╰╯├┤┬┴┼";
        for date in [
            (2027, 2, 10),
            (2026, 12, 1),
            (2026, 11, 28),
            (2026, 8, 5),
            (2027, 3, 3),
        ] {
            let g = bordered_grid(Shown::of(date), 54, Lang::Vi, &p).unwrap();
            let x0 = (54 - BOX_WIDTH) / 2;
            let (y, m, _) = date;
            let first = weekday_index((y, m, 1));
            let days = days_in_month(y, m) as usize;
            let weeks = usize::from(weeks_in(date));
            let has = |r: isize, c: usize| {
                r >= 0
                    && (r as usize) < weeks
                    && (first..first + days).contains(&(r as usize * 7 + c))
            };
            for (k, l) in g.weeks.iter().enumerate() {
                // Rule rows are 0, 3, 6, ...: the rule over week k/3; else week k/3's rows.
                let weeks_touching: Vec<isize> = if k % 3 == 0 {
                    vec![(k / 3) as isize - 1, (k / 3) as isize]
                } else {
                    vec![(k / 3) as isize]
                };
                let saturday = weeks_touching.iter().any(|&r| has(r, 5));
                let sunday = weeks_touching.iter().any(|&r| has(r, 6));
                let mut x = 0;
                for ch in text(l).chars() {
                    let s = ch.to_string();
                    if boxes.contains(ch) {
                        let pink = style_at(l, x).fg == p.pink.fg;
                        let own = (x0 + 43..=x0 + 49).contains(&x)
                            || (x == x0 + 42 && !saturday && sunday);
                        assert!(
                            !pink || own,
                            "{date:?} row {k} x {x} {s:?} is pink: {:?}",
                            text(l)
                        );
                        if sunday && own && x != x0 + 42 {
                            assert!(pink, "{date:?} row {k} x {x} {s:?} is not pink");
                        }
                        if x == x0 + 42 && saturday {
                            assert_eq!(
                                style_at(l, x).fg,
                                p.sep.fg,
                                "{date:?} row {k}: Sat|Sun line"
                            );
                        }
                    }
                    x += text_width(&s);
                }
            }
        }
    }

    /// The border cells of today's and the picked day's squares carry that square's fill as
    /// their meet colour (the window paints the fill up to the lines); no other cell does.
    #[test]
    fn the_lines_around_a_filled_square_carry_its_fill_as_the_meet_colour() {
        let p = palette();
        let boxes = "─│╭╮╰╯├┤┬┴┼";
        // Today on a Tuesday, picked a Sunday; then today on a Sunday next to nothing picked.
        for (today, day) in [
            ((2026, 12, 8), (2026, 12, 20)),
            ((2026, 12, 13), (2026, 12, 13)),
        ] {
            let shown = Shown {
                day,
                today,
                picker: None,
                meet: true,
            };
            let g = bordered_grid(shown, 54, Lang::Vi, &p).unwrap();
            let x0 = (54 - BOX_WIDTH) / 2;
            let first = weekday_index((2026, 12, 1));
            let at = |d: Date| {
                let s = first + d.2 as usize - 1;
                (s / 7, (s % 7) as u16)
            };
            let around = |d: Date, k: usize, x: u16| {
                let (wk, c) = at(d);
                let (left, right) = (x0 + c * BOX_STEP, x0 + (c + 1) * BOX_STEP);
                let rule = (k == 3 * wk || k == 3 * wk + 3) && (left..=right).contains(&x);
                let side = (k == 3 * wk + 1 || k == 3 * wk + 2) && (x == left || x == right);
                rule || side
            };
            let mut seen = 0;
            for (k, l) in g.weeks.iter().enumerate() {
                let mut x = 0;
                for ch in text(l).chars() {
                    let st = style_at(l, x);
                    let want = if around(today, k, x) {
                        p.today.bg
                    } else if day != today && around(day, k, x) {
                        p.picked.bg
                    } else {
                        None
                    };
                    if boxes.contains(ch) {
                        assert_eq!(st.underline_color, want, "{today:?} row {k} x {x} {ch:?}");
                        seen += usize::from(want.is_some());
                    } else {
                        assert_eq!(st.underline_color, None, "row {k} x {x} {ch:?}");
                    }
                    x += text_width(&ch.to_string());
                }
            }
            // Eight rule cells above and below, two side cells on each of two rows, per square.
            let squares = if day == today { 1 } else { 2 };
            assert_eq!(seen, squares * (2 * 8 + 4), "{today:?}");
        }
        // A terminal gets no meet colour (no half cells; a terminal without the underline
        // colour code could misread it).
        let g = bordered_grid(Shown::of((2026, 12, 8)), 54, Lang::Vi, &p).unwrap();
        assert!(
            g.weeks
                .iter()
                .all(|l| l.left.iter().all(|(_, s)| s.underline_color.is_none()))
        );
    }
}
