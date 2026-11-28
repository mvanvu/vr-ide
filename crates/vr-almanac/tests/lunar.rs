//! Lunar conversion against published tables.
//!
//! Sources (see the task notes for details):
//! - HKO: Hong Kong Observatory, Gregorian–Lunar Calendar Conversion Table, yearly files
//!   `T{year}e.txt` (Chinese calendar, UTC+8). Used only where the UTC+7 and UTC+8 results agree,
//!   which `hko_rows_agree_in_both_time_zones` proves.
//! - VIWIKI: Vietnamese Wikipedia, "Tết Nguyên Đán", table of Tết dates in Hà Nội time (UTC+7),
//!   and its note that North Vietnam kept Tết Mậu Thân on 29 January 1968.
//! - ENWIKI: English Wikipedia, "Vietnamese calendar": Tết 1985 on 21 January (China: 20
//!   February) and the Vietnamese leap month from 21 March to 19 April 1985.
//! - ALMANAC: xemlicham.com and baohatinh.vn day pages for 2025-01-01 and 2025-02-01.

use vr_almanac::astro::{self, LunarDate, VIETNAM_TZ};
use vr_almanac::{Almanac, Branch, Stem, YEAR_RANGE};

const CHINA_TZ: f64 = 8.0;

#[derive(Clone, Copy)]
struct Row {
    solar: (i32, u32, u32),
    lunar: (u8, u8, i32, bool),
    source: &'static str,
}

// One argument per table column keeps the rows readable as a table.
#[allow(clippy::too_many_arguments)]
const fn row(
    y: i32,
    m: u32,
    d: u32,
    ld: u8,
    lm: u8,
    ly: i32,
    leap: bool,
    source: &'static str,
) -> Row {
    Row {
        solar: (y, m, d),
        lunar: (ld, lm, ly, leap),
        source,
    }
}

const L: bool = true;
const N: bool = false;

/// Rows where the Vietnamese and Chinese calendars agree; the expected value is the HKO table.
const HKO_ROWS: &[Row] = &[
    row(1901, 1, 20, 1, 12, 1900, N, "HKO 1901"),
    row(1901, 2, 19, 1, 1, 1901, N, "HKO 1901"),
    row(1901, 12, 11, 1, 11, 1901, N, "HKO 1901"),
    row(1910, 2, 9, 30, 12, 1909, N, "HKO 1910"),
    row(1910, 2, 10, 1, 1, 1910, N, "HKO 1910"),
    row(1930, 1, 30, 1, 1, 1930, N, "HKO 1930"),
    row(1930, 7, 26, 1, 6, 1930, L, "HKO 1930"),
    row(1930, 8, 23, 29, 6, 1930, L, "HKO 1930"),
    row(1930, 8, 24, 1, 7, 1930, N, "HKO 1930"),
    row(1950, 1, 18, 1, 12, 1949, N, "HKO 1950"),
    row(1950, 2, 17, 1, 1, 1950, N, "HKO 1950"),
    row(1950, 12, 9, 1, 11, 1950, N, "HKO 1950"),
    row(1968, 2, 28, 1, 2, 1968, N, "HKO 1968"),
    row(1968, 12, 20, 1, 11, 1968, N, "HKO 1968"),
    row(1984, 2, 2, 1, 1, 1984, N, "HKO 1984"),
    row(1984, 10, 24, 1, 10, 1984, N, "HKO 1984"),
    row(1985, 4, 20, 1, 3, 1985, N, "HKO 1985 + ENWIKI"),
    row(1985, 12, 12, 1, 11, 1985, N, "HKO 1985"),
    row(2007, 3, 19, 1, 2, 2007, N, "HKO 2007"),
    row(2007, 12, 10, 1, 11, 2007, N, "HKO 2007"),
    row(2017, 1, 28, 1, 1, 2017, N, "HKO 2017"),
    row(2017, 7, 23, 1, 6, 2017, L, "HKO 2017"),
    row(2017, 8, 21, 30, 6, 2017, L, "HKO 2017"),
    row(2017, 8, 22, 1, 7, 2017, N, "HKO 2017"),
    row(2020, 1, 25, 1, 1, 2020, N, "HKO 2020"),
    row(2020, 4, 23, 1, 4, 2020, N, "HKO 2020"),
    row(2020, 5, 23, 1, 4, 2020, L, "HKO 2020"),
    row(2020, 6, 20, 29, 4, 2020, L, "HKO 2020"),
    row(2020, 6, 21, 1, 5, 2020, N, "HKO 2020"),
    row(2020, 11, 15, 1, 10, 2020, N, "HKO 2020"),
    row(2023, 1, 22, 1, 1, 2023, N, "HKO 2023"),
    row(2023, 2, 20, 1, 2, 2023, N, "HKO 2023"),
    row(2023, 3, 22, 1, 2, 2023, L, "HKO 2023"),
    row(2023, 4, 19, 29, 2, 2023, L, "HKO 2023"),
    row(2023, 4, 20, 1, 3, 2023, N, "HKO 2023"),
    row(2023, 12, 13, 1, 11, 2023, N, "HKO 2023"),
    row(2025, 1, 29, 1, 1, 2025, N, "HKO 2025"),
    row(2025, 6, 25, 1, 6, 2025, N, "HKO 2025"),
    row(2025, 7, 25, 1, 6, 2025, L, "HKO 2025"),
    row(2025, 8, 22, 29, 6, 2025, L, "HKO 2025"),
    row(2025, 8, 23, 1, 7, 2025, N, "HKO 2025"),
    row(2025, 12, 20, 1, 11, 2025, N, "HKO 2025"),
    row(2030, 3, 4, 1, 2, 2030, N, "HKO 2030"),
    row(2033, 1, 31, 1, 1, 2033, N, "HKO 2033"),
    row(2033, 11, 22, 1, 11, 2033, N, "HKO 2033"),
    row(2050, 1, 23, 1, 1, 2050, N, "HKO 2050"),
    row(2050, 4, 21, 1, 3, 2050, L, "HKO 2050"),
    row(2050, 5, 21, 1, 4, 2050, N, "HKO 2050"),
    row(2075, 2, 15, 1, 1, 2075, N, "HKO 2075"),
    row(2075, 12, 8, 1, 11, 2075, N, "HKO 2075"),
    row(2100, 1, 10, 1, 12, 2099, N, "HKO 2100"),
    row(2100, 2, 9, 1, 1, 2100, N, "HKO 2100"),
    row(2100, 12, 31, 1, 12, 2100, N, "HKO 2100"),
];

/// Rows that only hold for the Vietnamese calendar (UTC+7).
const VIETNAM_ONLY_ROWS: &[Row] = &[
    row(
        1968,
        1,
        29,
        1,
        1,
        1968,
        N,
        "VIWIKI (North Vietnam, Tết Mậu Thân)",
    ),
    row(
        1984,
        12,
        22,
        1,
        12,
        1984,
        N,
        "ENWIKI (Tết 1985 one month before China)",
    ),
    row(1985, 1, 21, 1, 1, 1985, N, "ENWIKI + VIWIKI"),
    row(1985, 2, 20, 1, 2, 1985, N, "ENWIKI"),
    row(
        1985,
        3,
        21,
        1,
        2,
        1985,
        L,
        "ENWIKI (leap month 21 March – 19 April)",
    ),
    row(
        1985,
        4,
        19,
        30,
        2,
        1985,
        L,
        "ENWIKI (leap month 21 March – 19 April)",
    ),
    row(2007, 2, 17, 1, 1, 2007, N, "VIWIKI"),
    row(2030, 2, 2, 1, 1, 2030, N, "VIWIKI"),
    // HKO starts this month on 2020-12-15 (UTC+8); the new moon was the total solar eclipse of
    // 2020-12-14 at about 16:14 UTC (NASA eclipse catalogue), 23:14 in Hà Nội.
    row(
        2020,
        12,
        14,
        1,
        11,
        2020,
        N,
        "NASA eclipse 2020-12-14 + HKO 2020",
    ),
    row(2025, 1, 1, 2, 12, 2024, N, "ALMANAC"),
    row(2025, 2, 1, 4, 1, 2025, N, "ALMANAC"),
];

fn lunar_of(r: &Row) -> LunarDate {
    let (day, month, year, leap) = r.lunar;
    LunarDate {
        year,
        month,
        day,
        leap,
    }
}

fn check_vietnamese(rows: &[Row]) {
    for r in rows {
        let (y, m, d) = r.solar;
        let got = astro::solar_to_lunar(y, m, d, VIETNAM_TZ);
        assert_eq!(got, lunar_of(r), "{y:04}-{m:02}-{d:02} ({})", r.source);
        assert_eq!(
            astro::lunar_to_solar(lunar_of(r), VIETNAM_TZ),
            Some(r.solar),
            "lunar → solar for {y:04}-{m:02}-{d:02} ({})",
            r.source
        );
        let day = Almanac::for_date(y, m, d);
        assert_eq!(
            day.lunar,
            lunar_of(r),
            "Almanac::for_date {y:04}-{m:02}-{d:02}"
        );
    }
}

#[test]
fn table_has_at_least_forty_dates_from_1900_to_2100() {
    let total = HKO_ROWS.len() + VIETNAM_ONLY_ROWS.len();
    assert!(total >= 40, "{total} rows");
    let years: Vec<i32> = HKO_ROWS
        .iter()
        .chain(VIETNAM_ONLY_ROWS)
        .map(|r| r.solar.0)
        .collect();
    assert!(years.iter().any(|&y| y <= 1901) && years.contains(&2100));
}

#[test]
fn vietnamese_lunar_dates_match_hko_rows() {
    check_vietnamese(HKO_ROWS);
}

#[test]
fn vietnamese_only_rows_match() {
    check_vietnamese(VIETNAM_ONLY_ROWS);
}

#[test]
fn hko_rows_agree_in_both_time_zones() {
    for r in HKO_ROWS {
        let (y, m, d) = r.solar;
        assert_eq!(
            astro::solar_to_lunar(y, m, d, CHINA_TZ),
            lunar_of(r),
            "UTC+8 {y:04}-{m:02}-{d:02} ({})",
            r.source
        );
    }
}

#[test]
fn leap_months_2020_2023_2025() {
    for (y, m, d, month) in [(2020, 6, 1, 4), (2023, 4, 1, 2), (2025, 8, 1, 6)] {
        let day = Almanac::for_date(y, m, d);
        assert!(day.lunar.leap, "{y}-{m}-{d}");
        assert_eq!(day.lunar.month, month);
    }
    assert_eq!(Almanac::for_date(2020, 5, 23).lunar_month_days, 29);
    assert_eq!(Almanac::for_date(2017, 7, 23).lunar_month_days, 30);
    assert_eq!(Almanac::for_date(1985, 3, 21).lunar_month_days, 30);
}

/// Tết (1/1) in Hà Nội time, VIWIKI table, plus ENWIKI for 1985.
const TET: &[(i32, u32, u32)] = &[
    (1985, 1, 21),
    (1990, 1, 27),
    (2000, 2, 5),
    (2001, 1, 24),
    (2002, 2, 12),
    (2003, 2, 1),
    (2004, 1, 22),
    (2005, 2, 9),
    (2006, 1, 29),
    (2007, 2, 17),
    (2008, 2, 7),
    (2009, 1, 26),
    (2010, 2, 14),
    (2012, 1, 23),
    (2015, 2, 19),
    (2017, 1, 28),
    (2020, 1, 25),
    (2021, 2, 12),
    (2023, 1, 22),
    (2024, 2, 10),
    (2025, 1, 29),
    (2026, 2, 17),
    (2027, 2, 6),
    (2028, 1, 26),
    (2030, 2, 2),
    (2033, 1, 31),
    (2034, 2, 19),
    (2040, 2, 12),
    (2050, 1, 23),
    (2060, 2, 2),
    (2070, 2, 11),
    (2080, 1, 22),
    (2090, 1, 30),
];

#[test]
fn tet_dates() {
    assert!(TET.len() >= 20);
    for &(y, m, d) in TET {
        let tet = LunarDate {
            year: y,
            month: 1,
            day: 1,
            leap: false,
        };
        assert_eq!(
            astro::lunar_to_solar(tet, VIETNAM_TZ),
            Some((y, m, d)),
            "Tết {y}"
        );
        assert_eq!(astro::solar_to_lunar(y, m, d, VIETNAM_TZ), tet, "Tết {y}");
        let eve = astro::jd_to_date(astro::jd_from_date(y, m, d) - 1);
        let before = astro::solar_to_lunar(eve.0, eve.1, eve.2, VIETNAM_TZ);
        assert_eq!((before.month, before.year), (12, y - 1), "eve of Tết {y}");
    }
}

#[test]
fn vietnamese_and_chinese_new_year_differ() {
    // (Vietnamese Tết, Chinese New Year from HKO).
    let cases = [
        ((1968, 1, 29), (1968, 1, 30)),
        ((1985, 1, 21), (1985, 2, 20)),
        ((2007, 2, 17), (2007, 2, 18)),
        ((2030, 2, 2), (2030, 2, 3)),
    ];
    for ((vy, vm, vd), cn) in cases {
        let tet = LunarDate {
            year: vy,
            month: 1,
            day: 1,
            leap: false,
        };
        assert_eq!(astro::solar_to_lunar(vy, vm, vd, VIETNAM_TZ), tet);
        assert_ne!(
            astro::solar_to_lunar(vy, vm, vd, CHINA_TZ),
            tet,
            "China {vy}"
        );
        assert_eq!(astro::lunar_to_solar(tet, CHINA_TZ), Some(cn), "China {vy}");
    }
}

#[test]
fn year_can_chi_follows_the_lunar_year() {
    let cases = [
        ((1968, 1, 29), Stem::Mau, Branch::Than),
        ((1985, 1, 21), Stem::At, Branch::Suu),
        ((2007, 2, 17), Stem::Dinh, Branch::Hoi),
        ((2030, 2, 2), Stem::Canh, Branch::Tuat),
        ((2026, 2, 17), Stem::Binh, Branch::Ngo),
        ((2027, 2, 6), Stem::Dinh, Branch::Mui),
        ((2025, 1, 1), Stem::Giap, Branch::Thin),
    ];
    for ((y, m, d), stem, branch) in cases {
        let cc = Almanac::for_date(y, m, d).year_can_chi;
        assert_eq!((cc.stem, cc.branch), (stem, branch), "{y}-{m}-{d}");
    }
}

#[test]
fn lunar_to_solar_rejects_missing_dates() {
    // 2025 has a leap 6th month, not a leap 5th; leap 4th of 2020 has 29 days.
    let leap5 = LunarDate {
        year: 2025,
        month: 5,
        day: 1,
        leap: true,
    };
    assert_eq!(astro::lunar_to_solar(leap5, VIETNAM_TZ), None);
    let day30 = LunarDate {
        year: 2020,
        month: 4,
        day: 30,
        leap: true,
    };
    assert_eq!(astro::lunar_to_solar(day30, VIETNAM_TZ), None);
    let leap_in_common_year = LunarDate {
        year: 2024,
        month: 3,
        day: 1,
        leap: true,
    };
    assert_eq!(astro::lunar_to_solar(leap_in_common_year, VIETNAM_TZ), None);
}

/// Self-consistency over all of `YEAR_RANGE` (1800–2199): the published rows above pin only
/// 1901–2100.
#[test]
fn every_day_of_the_supported_range_round_trips() {
    let start = astro::jd_from_date(*YEAR_RANGE.start(), 1, 1);
    let end = astro::jd_from_date(*YEAR_RANGE.end(), 12, 31);
    let mut prev: Option<LunarDate> = None;
    for jd in start..=end {
        let (y, m, d) = astro::jd_to_date(jd);
        assert_eq!(astro::jd_from_date(y, m, d), jd);
        let lunar = astro::solar_to_lunar(y, m, d, VIETNAM_TZ);
        assert_eq!(
            astro::lunar_to_solar(lunar, VIETNAM_TZ),
            Some((y, m, d)),
            "{lunar:?}"
        );
        if let Some(p) = prev {
            if lunar.day != 1 {
                assert_eq!(
                    (lunar.day, lunar.month, lunar.leap),
                    (p.day + 1, p.month, p.leap)
                );
            } else {
                assert!(p.day == 29 || p.day == 30, "{y}-{m}-{d} after {p:?}");
                // A new month is the next number, or the leap repeat of the same number.
                let next = p.month % 12 + 1;
                assert!(
                    (lunar.month == next && !lunar.leap)
                        || (lunar.month == p.month && lunar.leap && !p.leap),
                    "{y}-{m}-{d}: {lunar:?} after {p:?}"
                );
            }
        }
        prev = Some(lunar);
    }
}

/// Month 11 must hold the winter solstice in every year of `YEAR_RANGE`; this guards the
/// month-11 and leap-month searches, which start from a mean-lunation estimate.
#[test]
fn month_11_holds_the_winter_solstice_in_every_year() {
    const DONG_CHI: usize = 18;
    for year in YEAR_RANGE {
        let solstice = (astro::jd_from_date(year, 12, 15)..=astro::jd_from_date(year, 12, 25))
            .find(|&jd| {
                astro::solar_term_index(jd, VIETNAM_TZ) == DONG_CHI
                    && astro::solar_term_index_at_start(jd, VIETNAM_TZ) != DONG_CHI
            })
            .unwrap_or_else(|| panic!("no winter solstice found in December {year}"));
        let month_11 = LunarDate {
            year,
            month: 11,
            day: 1,
            leap: false,
        };
        let (y, m, d) = astro::lunar_to_solar(month_11, VIETNAM_TZ).expect("month 11 exists");
        let start = astro::jd_from_date(y, m, d);
        let days = i64::from(astro::lunar_month_days(start, VIETNAM_TZ));
        assert!(
            (0..30).contains(&(solstice - start)) && solstice - start < days,
            "{year}: month 11 starts {y}-{m}-{d}, solstice is {} days later",
            solstice - start
        );
        let at_solstice = astro::jd_to_date(solstice);
        let lunar = astro::solar_to_lunar(at_solstice.0, at_solstice.1, at_solstice.2, VIETNAM_TZ);
        assert_eq!((lunar.month, lunar.leap, lunar.year), (11, false, year));
    }
}
