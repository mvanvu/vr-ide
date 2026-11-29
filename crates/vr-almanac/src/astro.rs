//! Lunar calendar conversion after Hồ Ngọc Đức's algorithm: months start on the local day of the
//! new moon, month 11 holds the winter solstice, and in a 13-month year the first month without
//! a major solar term (trung khí) is the leap month.

use std::f64::consts::PI;

/// Hà Nội standard time (UTC+7), used by the Vietnamese calendar.
pub const VIETNAM_TZ: f64 = 7.0;

/// Julian day of the new moon nearest 1900-01-01 (lunation 0) and the mean synodic month, used
/// to count lunations.
const EPOCH_NEW_MOON: f64 = 2_415_021.076_998_695;
const SYNODIC_MONTH: f64 = 29.530_588_853;

/// A date in the lunisolar calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LunarDate {
    /// Lunar year number (the Gregorian year in which it mostly falls).
    pub year: i32,
    /// Month 1..=12; a leap month carries the number of the month it repeats.
    pub month: u8,
    /// Day 1..=30.
    pub day: u8,
    /// True for a leap (intercalary, nhuận) month.
    pub leap: bool,
}

/// Julian day number of a Gregorian (Julian before 1582-10-15) date.
pub fn jd_from_date(year: i32, month: u32, day: u32) -> i64 {
    let (y, m, d) = (i64::from(year), i64::from(month), i64::from(day));
    let a = (14 - m) / 12;
    let y = y + 4800 - a;
    let m = m + 12 * a - 3;
    let jd = d + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32045;
    if jd < 2_299_161 {
        d + (153 * m + 2) / 5 + 365 * y + y / 4 - 32083
    } else {
        jd
    }
}

/// Gregorian date of a Julian day number.
pub fn jd_to_date(jd: i64) -> (i32, u32, u32) {
    let (b, c) = if jd > 2_299_160 {
        let a = jd + 32044;
        let b = (4 * a + 3) / 146_097;
        (b, a - b * 146_097 / 4)
    } else {
        (0, jd + 32082)
    };
    let d = (4 * c + 3) / 1461;
    let e = c - 1461 * d / 4;
    let m = (5 * e + 2) / 153;
    let day = e - (153 * m + 2) / 5 + 1;
    let month = m + 3 - 12 * (m / 10);
    let year = b * 100 + d - 4800 + m / 10;
    (year as i32, month as u32, day as u32)
}

/// Julian date (UTC) of the `k`-th new moon after 1900-01-01 (Meeus' series as used by Hồ Ngọc
/// Đức).
fn new_moon(k: i64) -> f64 {
    let k = k as f64;
    let t = k / 1236.85;
    let t2 = t * t;
    let t3 = t2 * t;
    let dr = PI / 180.0;
    let mut jd1 = 2_415_020.759_33 + 29.530_588_68 * k + 0.000_117_8 * t2 - 0.000_000_155 * t3;
    jd1 += 0.000_33 * ((166.56 + 132.87 * t - 0.009_173 * t2) * dr).sin();
    let m = 359.2242 + 29.105_356_08 * k - 0.000_033_3 * t2 - 0.000_003_47 * t3;
    let mpr = 306.0253 + 385.816_918_06 * k + 0.010_730_6 * t2 + 0.000_012_36 * t3;
    let f = 21.2964 + 390.670_506_46 * k - 0.001_652_8 * t2 - 0.000_002_39 * t3;
    let mut c1 = (0.1734 - 0.000_393 * t) * (m * dr).sin() + 0.0021 * (2.0 * dr * m).sin();
    c1 = c1 - 0.4068 * (mpr * dr).sin() + 0.0161 * (dr * 2.0 * mpr).sin();
    c1 -= 0.0004 * (dr * 3.0 * mpr).sin();
    c1 = c1 + 0.0104 * (dr * 2.0 * f).sin() - 0.0051 * (dr * (m + mpr)).sin();
    c1 = c1 - 0.0074 * (dr * (m - mpr)).sin() + 0.0004 * (dr * (2.0 * f + m)).sin();
    c1 = c1 - 0.0004 * (dr * (2.0 * f - m)).sin() - 0.0006 * (dr * (2.0 * f + mpr)).sin();
    c1 = c1 + 0.0010 * (dr * (2.0 * f - mpr)).sin() + 0.0005 * (dr * (2.0 * mpr + m)).sin();
    let delta_t = if t < -11.0 {
        0.001 + 0.000_839 * t + 0.000_226_1 * t2 - 0.000_008_45 * t3 - 0.000_000_081 * t * t3
    } else {
        -0.000_278 + 0.000_265 * t + 0.000_262 * t2
    };
    jd1 + c1 - delta_t
}

/// Apparent sun longitude in radians, 0..2π, at Julian date `jd` (UTC).
fn sun_longitude(jd: f64) -> f64 {
    let t = (jd - 2_451_545.0) / 36525.0;
    let t2 = t * t;
    let dr = PI / 180.0;
    let m = 357.529_10 + 35_999.050_30 * t - 0.000_155_9 * t2 - 0.000_000_48 * t * t2;
    let l0 = 280.466_45 + 36_000.769_83 * t + 0.000_303_2 * t2;
    let mut dl = (1.914_600 - 0.004_817 * t - 0.000_014 * t2) * (dr * m).sin();
    dl += (0.019_993 - 0.000_101 * t) * (dr * 2.0 * m).sin() + 0.000_290 * (dr * 3.0 * m).sin();
    let l = (l0 + dl) * dr;
    l - 2.0 * PI * (l / (2.0 * PI)).floor()
}

/// Sun longitude split into `sectors` equal parts (12 major terms, 24 solar terms), taken at the
/// local midnight that starts day `jdn`.
fn sun_sector(jdn: i64, tz: f64, sectors: f64) -> i64 {
    (sun_longitude(jdn as f64 - 0.5 - tz / 24.0) / (2.0 * PI) * sectors).floor() as i64
}

/// Local day number of the `k`-th new moon.
fn new_moon_day(k: i64, tz: f64) -> i64 {
    (new_moon(k) + 0.5 + tz / 24.0).floor() as i64
}

/// Start day of the 11th lunar month (the one holding the winter solstice) of `year`.
fn lunar_month_11(year: i32, tz: f64) -> i64 {
    let off = jd_from_date(year, 12, 31) - 2_415_021;
    let k = (off as f64 / SYNODIC_MONTH).floor() as i64;
    let nm = new_moon_day(k, tz);
    if sun_sector(nm, tz, 12.0) >= 9 {
        new_moon_day(k - 1, tz)
    } else {
        nm
    }
}

/// Offset in months from month 11 (starting at `a11`) of the first month without a major
/// solar term: the leap month of a 13-month year.
fn leap_month_offset(a11: i64, tz: f64) -> i64 {
    let k = ((a11 as f64 - EPOCH_NEW_MOON) / SYNODIC_MONTH + 0.5).floor() as i64;
    let mut i = 1;
    let mut arc = sun_sector(new_moon_day(k + i, tz), tz, 12.0);
    loop {
        let last = arc;
        i += 1;
        arc = sun_sector(new_moon_day(k + i, tz), tz, 12.0);
        if arc == last || i >= 14 {
            break;
        }
    }
    i - 1
}

/// Start day and lunation index of the lunar month containing `jdn`.
///
/// The mean-lunation estimate can miss by one month when the true new moon falls far from the
/// mean one (e.g. 2054-05-07 lies before the estimated lunation's start), so the index is
/// adjusted until the day lies inside the month.
fn month_start(jdn: i64, tz: f64) -> (i64, i64) {
    let mut k = ((jdn as f64 - EPOCH_NEW_MOON) / SYNODIC_MONTH).floor() as i64 + 1;
    while new_moon_day(k, tz) > jdn {
        k -= 1;
    }
    while new_moon_day(k + 1, tz) <= jdn {
        k += 1;
    }
    (new_moon_day(k, tz), k)
}

/// Lunar date of a solar day, in time zone `tz` hours east of UTC.
pub fn solar_to_lunar(year: i32, month: u32, day: u32, tz: f64) -> LunarDate {
    let jdn = jd_from_date(year, month, day);
    let (start, _) = month_start(jdn, tz);
    let mut a11 = lunar_month_11(year, tz);
    let mut b11 = a11;
    let mut lunar_year;
    if a11 >= start {
        lunar_year = year;
        a11 = lunar_month_11(year - 1, tz);
    } else {
        lunar_year = year + 1;
        b11 = lunar_month_11(year + 1, tz);
    }
    let lunar_day = jdn - start + 1;
    let diff = (start - a11) / 29;
    let mut leap = false;
    let mut lunar_month = diff + 11;
    if b11 - a11 > 365 {
        let leap_diff = leap_month_offset(a11, tz);
        if diff >= leap_diff {
            lunar_month = diff + 10;
            leap = diff == leap_diff;
        }
    }
    if lunar_month > 12 {
        lunar_month -= 12;
    }
    if lunar_month >= 11 && diff < 4 {
        lunar_year -= 1;
    }
    LunarDate {
        year: lunar_year,
        month: lunar_month as u8,
        day: lunar_day as u8,
        leap,
    }
}

/// Solar date of a lunar date, or `None` when the date does not exist (a leap flag on a month
/// that is not leap that year, or a day past the month's end).
pub fn lunar_to_solar(lunar: LunarDate, tz: f64) -> Option<(i32, u32, u32)> {
    if !(1..=12).contains(&lunar.month) || !(1..=30).contains(&lunar.day) {
        return None;
    }
    let (a11, b11) = if lunar.month < 11 {
        (
            lunar_month_11(lunar.year - 1, tz),
            lunar_month_11(lunar.year, tz),
        )
    } else {
        (
            lunar_month_11(lunar.year, tz),
            lunar_month_11(lunar.year + 1, tz),
        )
    };
    let k = (0.5 + (a11 as f64 - EPOCH_NEW_MOON) / SYNODIC_MONTH).floor() as i64;
    let mut off = (i64::from(lunar.month) - 11).rem_euclid(12);
    if b11 - a11 > 365 {
        let leap_off = leap_month_offset(a11, tz);
        let leap_month = (leap_off - 2).rem_euclid(12);
        if lunar.leap && i64::from(lunar.month) != leap_month {
            return None;
        }
        if lunar.leap || off >= leap_off {
            off += 1;
        }
    } else if lunar.leap {
        return None;
    }
    let start = new_moon_day(k + off, tz);
    let jdn = start + i64::from(lunar.day) - 1;
    if jdn >= new_moon_day(k + off + 1, tz) {
        return None;
    }
    Some(jd_to_date(jdn))
}

/// Number of days (29 or 30) of the lunar month containing the day `jdn`.
pub fn lunar_month_days(jdn: i64, tz: f64) -> u8 {
    let (start, k) = month_start(jdn, tz);
    (new_moon_day(k + 1, tz) - start) as u8
}

/// Index 0..24 of the solar term in force at the end of day `jdn` (0 = Xuân phân).
pub fn solar_term_index(jdn: i64, tz: f64) -> usize {
    sun_sector(jdn + 1, tz, 24.0) as usize
}

/// Index 0..24 of the solar term in force at the start of day `jdn`.
pub fn solar_term_index_at_start(jdn: i64, tz: f64) -> usize {
    sun_sector(jdn, tz, 24.0) as usize
}
