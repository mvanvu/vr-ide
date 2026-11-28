//! Offline Vietnamese almanac (lịch vạn niên).
//!
//! [`Almanac::for_date`] turns a Gregorian date into a [`Day`]: weekday, lunar date with leap
//! flag (Vietnamese calendar, UTC+7, Hồ Ngọc Đức's algorithm in [`astro`]), can chi of the day,
//! month, year and hours, solar term, the day's spirit (hoàng đạo / hắc đạo), auspicious hours,
//! clashing age, the officer (12 trực) with things to do and avoid, the lunar mansion, travel
//! directions and a folk saying.
//!
//! Rule sets (traditional tables as printed in Vietnamese almanacs):
//! - Day spirit: governed by the branch of the lunar month (a leap month uses the month it
//!   repeats); hour spirits by the day branch. See [`Spirit::ruling`].
//! - Officer (12 trực): governed by the solar month, which starts at each "tiết" term (Lập xuân
//!   starts the Dần month); the officer repeats on the day a tiết begins. See [`Officer::ruling`].
//! - Clashing age: the branch opposite the day branch (lục xung).
//! - Travel: hỷ thần and tài thần by day stem. See [`Direction`].
//!
//! Pure computation: no I/O, no clock, no allocation beyond the returned values.

pub mod astro;
mod cycle;
mod sayings;
mod tables;

pub use astro::LunarDate;
pub use cycle::{Branch, CanChi, Stem, Weekday};
pub use sayings::SAYINGS;
pub use tables::{Direction, Mansion, Officer, SolarTerm, Spirit};

use astro::VIETNAM_TZ;

/// Years [`Almanac::try_for_date`] accepts.
///
/// Only 1901–2100 is checked against published tables. The outer years (1800–1900 and
/// 2101–2199) are checked for self-consistency only, not against a source: every day converts
/// to a lunar date and back, months follow in order, and month 11 holds the winter solstice.
pub const YEAR_RANGE: std::ops::RangeInclusive<i32> = 1800..=2199;

/// One of the twelve two-hour periods (giờ) of a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hour {
    pub can_chi: CanChi,
    /// Clock hour the period starts at (Tý starts at 23 the evening before).
    pub start: u8,
    /// Clock hour the period ends at.
    pub end: u8,
    pub spirit: Spirit,
}

impl Hour {
    /// Giờ hoàng đạo.
    pub fn is_auspicious(&self) -> bool {
        self.spirit.is_auspicious()
    }
}

/// Everything the almanac says about one solar day.
#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub weekday: Weekday,
    /// Julian day number.
    pub jdn: i64,
    pub lunar: LunarDate,
    /// Length (29 or 30) of the lunar month this day is in.
    pub lunar_month_days: u8,
    pub year_can_chi: CanChi,
    pub month_can_chi: CanChi,
    pub day_can_chi: CanChi,
    /// The twelve hours from Tý (23–1) to Hợi (21–23).
    pub hours: [Hour; 12],
    /// Solar term in force at the end of the day.
    pub solar_term: SolarTerm,
    /// True when `solar_term` begins during this day.
    pub solar_term_starts: bool,
    /// The day's spirit; [`Day::is_hoang_dao`] tells good from bad.
    pub spirit: Spirit,
    /// The officer (trực) of the day.
    pub officer: Officer,
    /// Age branch that clashes with the day (tuổi xung).
    pub clashing_branch: Branch,
    pub mansion: Mansion,
    /// Direction of hỷ thần for travel.
    pub joy_god: Direction,
    /// Direction of tài thần for travel.
    pub wealth_god: Direction,
    /// Folk saying of the day.
    pub saying: &'static str,
}

impl Day {
    /// Ngày hoàng đạo (true) or hắc đạo (false).
    pub fn is_hoang_dao(&self) -> bool {
        self.spirit.is_auspicious()
    }

    /// The six auspicious hours (giờ hoàng đạo), from Tý onwards.
    pub fn auspicious_hours(&self) -> impl Iterator<Item = &Hour> {
        self.hours.iter().filter(|h| h.is_auspicious())
    }

    /// Things the day is good for (from its officer).
    pub fn good_for(&self) -> &'static [&'static str] {
        self.officer.good_for()
    }

    /// Things to avoid on the day (from its officer).
    pub fn avoid(&self) -> &'static [&'static str] {
        self.officer.avoid()
    }
}

/// Entry point of the almanac.
pub struct Almanac;

impl Almanac {
    /// The almanac day for a Gregorian date.
    ///
    /// # Panics
    /// When the date does not exist or its year is outside [`YEAR_RANGE`]; use
    /// [`Almanac::try_for_date`] for unchecked input.
    pub fn for_date(year: i32, month: u32, day: u32) -> Day {
        Almanac::try_for_date(year, month, day)
            .unwrap_or_else(|| panic!("invalid almanac date {year:04}-{month:02}-{day:02}"))
    }

    /// The almanac day for a Gregorian date, or `None` for a date that does not exist or lies
    /// outside [`YEAR_RANGE`].
    pub fn try_for_date(year: i32, month: u32, day: u32) -> Option<Day> {
        if !YEAR_RANGE.contains(&year) || !is_valid_date(year, month, day) {
            return None;
        }
        Some(build_day(year, month, day))
    }
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn is_valid_date(year: i32, month: u32, day: u32) -> bool {
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

fn build_day(year: i32, month: u32, day: u32) -> Day {
    let jdn = astro::jd_from_date(year, month, day);
    let lunar = astro::solar_to_lunar(year, month, day, VIETNAM_TZ);
    let lunar_month_days = astro::lunar_month_days(jdn, VIETNAM_TZ);

    let ly = i64::from(lunar.year);
    let lm = i64::from(lunar.month);
    let year_can_chi = CanChi::new(Stem::from_index(ly + 6), Branch::from_index(ly + 8));
    let month_branch = Branch::from_index(lm + 1);
    let month_can_chi = CanChi::new(Stem::from_index(ly * 12 + lm + 3), month_branch);
    let day_can_chi = CanChi::new(Stem::from_index(jdn + 9), Branch::from_index(jdn + 1));

    // The Tý hour of a Giáp or Kỷ day is Giáp Tý; each following day pair shifts by two stems.
    let first_hour_stem = (day_can_chi.stem.index() as i64 % 5) * 2;
    let hours = std::array::from_fn(|i| {
        let branch = Branch::ALL[i];
        Hour {
            can_chi: CanChi::new(Stem::from_index(first_hour_stem + i as i64), branch),
            start: ((23 + 2 * i) % 24) as u8,
            end: ((1 + 2 * i) % 24) as u8,
            spirit: Spirit::ruling(day_can_chi.branch, branch),
        }
    });

    let term = astro::solar_term_index(jdn, VIETNAM_TZ);
    let solar_term = SolarTerm::from_index(term);
    let solar_term_starts = astro::solar_term_index_at_start(jdn, VIETNAM_TZ) != term;
    // Solar months start at the odd-numbered terms counted from Lập xuân (21), which opens Dần.
    let solar_month_branch = Branch::from_index(((term + 24 - 21) % 24 / 2 + 2) as i64);

    Day {
        year,
        month,
        day,
        weekday: Weekday::from_jdn(jdn),
        jdn,
        lunar,
        lunar_month_days,
        year_can_chi,
        month_can_chi,
        day_can_chi,
        hours,
        solar_term,
        solar_term_starts,
        spirit: Spirit::ruling(month_branch, day_can_chi.branch),
        officer: Officer::ruling(solar_month_branch, day_can_chi.branch),
        clashing_branch: day_can_chi.branch.opposite(),
        mansion: Mansion::of_jdn(jdn),
        joy_god: Direction::joy_god(day_can_chi.stem),
        wealth_god: Direction::wealth_god(day_can_chi.stem),
        saying: sayings::for_jdn(jdn),
    }
}
