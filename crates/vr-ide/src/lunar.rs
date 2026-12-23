//! Solar to lunar conversion of the Vietnamese calendar (UTC+7), after Hồ Ngọc Đức's algorithm:
//! months start on the local day of the new moon, month 11 holds the winter solstice, and in a
//! 13-month year the first month without a major solar term (trung khí) is the leap month.

use std::f64::consts::PI;

/// Hà Nội standard time, hours east of UTC.
const TZ: f64 = 7.0;

/// Julian day of the new moon nearest 1900-01-01 (lunation 0) and the mean synodic month.
const EPOCH_NEW_MOON: f64 = 2_415_021.076_998_695;
const SYNODIC_MONTH: f64 = 29.530_588_853;

/// A day of the lunisolar calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LunarDate {
    /// Month 1..=12; a leap month carries the number of the month it repeats.
    pub month: u8,
    /// Day 1..=30.
    pub day: u8,
    /// True for a leap (nhuận) month.
    pub leap: bool,
}

/// Julian day number of a Gregorian date.
pub(crate) fn jd_from_date(year: i32, month: u32, day: u32) -> i64 {
    let (y, m, d) = (i64::from(year), i64::from(month), i64::from(day));
    let a = (14 - m) / 12;
    let y = y + 4800 - a;
    let m = m + 12 * a - 3;
    d + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32045
}

/// Gregorian date of a Julian day number.
pub(crate) fn jd_to_date(jd: i64) -> (i32, u32, u32) {
    let a = jd + 32044;
    let b = (4 * a + 3) / 146_097;
    let c = a - b * 146_097 / 4;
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

/// The major solar term (0..12) in force at the local midnight that starts day `jdn`.
fn sun_sector(jdn: i64) -> i64 {
    (sun_longitude(jdn as f64 - 0.5 - TZ / 24.0) / (2.0 * PI) * 12.0).floor() as i64
}

/// Local day number of the `k`-th new moon.
fn new_moon_day(k: i64) -> i64 {
    (new_moon(k) + 0.5 + TZ / 24.0).floor() as i64
}

/// Start day of the 11th lunar month (the one holding the winter solstice) of `year`.
fn lunar_month_11(year: i32) -> i64 {
    let off = jd_from_date(year, 12, 31) - 2_415_021;
    let k = (off as f64 / SYNODIC_MONTH).floor() as i64;
    let nm = new_moon_day(k);
    if sun_sector(nm) >= 9 {
        new_moon_day(k - 1)
    } else {
        nm
    }
}

/// Offset in months from month 11 (starting at `a11`) of the first month without a major
/// solar term: the leap month of a 13-month year.
fn leap_month_offset(a11: i64) -> i64 {
    let k = ((a11 as f64 - EPOCH_NEW_MOON) / SYNODIC_MONTH + 0.5).floor() as i64;
    let mut i = 1;
    let mut arc = sun_sector(new_moon_day(k + i));
    loop {
        let last = arc;
        i += 1;
        arc = sun_sector(new_moon_day(k + i));
        if arc == last || i >= 14 {
            break;
        }
    }
    i - 1
}

/// Start day of the lunar month containing `jdn`. The mean-lunation estimate can miss by one
/// month (e.g. 2054-05-07), so it is adjusted until the day lies inside the month.
fn month_start(jdn: i64) -> i64 {
    let mut k = ((jdn as f64 - EPOCH_NEW_MOON) / SYNODIC_MONTH).floor() as i64 + 1;
    while new_moon_day(k) > jdn {
        k -= 1;
    }
    while new_moon_day(k + 1) <= jdn {
        k += 1;
    }
    new_moon_day(k)
}

/// Lunar date of a solar day.
pub(crate) fn solar_to_lunar(year: i32, month: u32, day: u32) -> LunarDate {
    let jdn = jd_from_date(year, month, day);
    let start = month_start(jdn);
    let mut a11 = lunar_month_11(year);
    let mut b11 = a11;
    if a11 >= start {
        a11 = lunar_month_11(year - 1);
    } else {
        b11 = lunar_month_11(year + 1);
    }
    let diff = (start - a11) / 29;
    let mut leap = false;
    let mut lunar_month = diff + 11;
    if b11 - a11 > 365 {
        let leap_diff = leap_month_offset(a11);
        if diff >= leap_diff {
            lunar_month = diff + 10;
            leap = diff == leap_diff;
        }
    }
    if lunar_month > 12 {
        lunar_month -= 12;
    }
    LunarDate {
        month: lunar_month as u8,
        day: (jdn - start + 1) as u8,
        leap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (solar year, month, day, lunar day, lunar month, leap). HKO: Hong Kong Observatory
    /// conversion tables, on days where UTC+7 and UTC+8 agree. VN: Vietnamese-only days (Tết
    /// table and "Vietnamese calendar" of Wikipedia, NASA eclipse 2020-12-14).
    const ROWS: &[(i32, u32, u32, u8, u8, bool)] = &[
        // HKO
        (1901, 1, 20, 1, 12, false),
        (1901, 2, 19, 1, 1, false),
        (1910, 2, 9, 30, 12, false),
        (1910, 2, 10, 1, 1, false),
        (1930, 7, 26, 1, 6, true),
        (1930, 8, 24, 1, 7, false),
        (1968, 2, 28, 1, 2, false),
        (1984, 10, 24, 1, 10, false),
        (1985, 4, 20, 1, 3, false),
        (2007, 3, 19, 1, 2, false),
        (2017, 7, 23, 1, 6, true),
        (2017, 8, 21, 30, 6, true),
        (2017, 8, 22, 1, 7, false),
        (2020, 5, 23, 1, 4, true),
        (2020, 6, 20, 29, 4, true),
        (2020, 6, 21, 1, 5, false),
        (2023, 3, 22, 1, 2, true),
        (2023, 4, 19, 29, 2, true),
        (2023, 4, 20, 1, 3, false),
        (2025, 6, 25, 1, 6, false),
        (2025, 7, 25, 1, 6, true),
        (2025, 8, 22, 29, 6, true),
        (2025, 8, 23, 1, 7, false),
        (2033, 11, 22, 1, 11, false),
        (2050, 4, 21, 1, 3, true),
        (2075, 12, 8, 1, 11, false),
        (2100, 12, 31, 1, 12, false),
        // VN
        (1968, 1, 29, 1, 1, false),
        (1984, 12, 22, 1, 12, false),
        (1985, 1, 21, 1, 1, false),
        (1985, 3, 21, 1, 2, true),
        (1985, 4, 19, 30, 2, true),
        (2007, 2, 17, 1, 1, false),
        (2020, 12, 14, 1, 11, false),
        (2025, 1, 1, 2, 12, false),
        (2025, 2, 1, 4, 1, false),
    ];

    /// Tết (1/1) in Hà Nội time, Vietnamese Wikipedia table.
    const TET: &[(i32, u32, u32)] = &[
        (1985, 1, 21),
        (1990, 1, 27),
        (2000, 2, 5),
        (2007, 2, 17),
        (2012, 1, 23),
        (2024, 2, 10),
        (2025, 1, 29),
        (2026, 2, 17),
        (2027, 2, 6),
        (2028, 1, 26),
        (2030, 2, 2),
        (2033, 1, 31),
        (2050, 1, 23),
        (2090, 1, 30),
    ];

    #[test]
    fn lunar_dates_match_published_rows() {
        for &(y, m, d, day, month, leap) in ROWS {
            assert_eq!(
                solar_to_lunar(y, m, d),
                LunarDate { month, day, leap },
                "{y:04}-{m:02}-{d:02}"
            );
        }
    }

    #[test]
    fn lunar_tet_is_1_1_and_the_eve_is_in_month_12() {
        for &(y, m, d) in TET {
            let tet = solar_to_lunar(y, m, d);
            assert_eq!((tet.month, tet.day, tet.leap), (1, 1, false), "Tết {y}");
            let (ey, em, ed) = jd_to_date(jd_from_date(y, m, d) - 1);
            assert_eq!(solar_to_lunar(ey, em, ed).month, 12, "eve of Tết {y}");
        }
    }

    #[test]
    fn lunar_julian_day_round_trips() {
        assert_eq!(jd_from_date(1970, 1, 1), 2_440_588);
        for jd in jd_from_date(1999, 12, 25)..jd_from_date(2001, 3, 5) {
            let (y, m, d) = jd_to_date(jd);
            assert_eq!(jd_from_date(y, m, d), jd);
        }
    }
}
