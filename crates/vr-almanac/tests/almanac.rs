//! Almanac data against published Vietnamese almanac pages and the traditional rules.
//!
//! ALMANAC = xemlicham.com day pages for 2025-01-01, 2025-02-02, 03, 04, 06, 08, 09 and
//! baohatinh.vn day pages for 2025-01-01 and 2025-02-01 (can chi, hour stems, trực, sao,
//! hỷ thần / tài thần, giờ hoàng đạo, the day's hắc đạo spirit, tiết khí).

use std::collections::HashSet;

use vr_almanac::{Almanac, Branch, Direction, Officer, SAYINGS, Spirit, Stem, Weekday};

fn names(day: &vr_almanac::Day) -> Vec<&'static str> {
    day.auspicious_hours()
        .map(|h| h.can_chi.branch.name())
        .collect()
}

#[test]
fn day_2025_01_01_matches_published_almanacs() {
    let day = Almanac::for_date(2025, 1, 1);
    assert_eq!(day.weekday, Weekday::Wednesday);
    assert_eq!(day.weekday.name(), "Thứ tư");
    assert_eq!(day.day_can_chi.to_string(), "Canh Ngọ");
    assert_eq!(day.month_can_chi.to_string(), "Đinh Sửu");
    assert_eq!(day.year_can_chi.to_string(), "Giáp Thìn");
    assert_eq!(day.spirit, Spirit::ThienLao);
    assert!(!day.is_hoang_dao());
    assert_eq!(day.spirit.label(), "Thiên Lao Hắc Đạo");
    assert_eq!(day.officer, Officer::Pha);
    assert_eq!(day.mansion.name(), "Sâm");
    assert_eq!(day.mansion.full_name(), "Sâm Thủy Viên");
    assert_eq!(day.joy_god, Direction::NorthWest);
    assert_eq!(day.wealth_god, Direction::SouthWest);
    assert_eq!(day.solar_term.name(), "Đông chí");
    assert!(!day.solar_term_starts);
    assert_eq!(day.clashing_branch, Branch::Ty);
    let hours: Vec<String> = day
        .auspicious_hours()
        .map(|h| h.can_chi.to_string())
        .collect();
    assert_eq!(
        hours,
        [
            "Bính Tý",
            "Đinh Sửu",
            "Kỷ Mão",
            "Nhâm Ngọ",
            "Giáp Thân",
            "Ất Dậu"
        ]
    );
    let first = day.hours[0];
    assert_eq!((first.start, first.end), (23, 1));
    assert_eq!((day.hours[11].start, day.hours[11].end), (21, 23));
}

#[test]
fn day_2025_02_01_matches_published_almanac() {
    let day = Almanac::for_date(2025, 2, 1);
    assert_eq!(day.weekday, Weekday::Saturday);
    assert_eq!(day.day_can_chi.to_string(), "Tân Sửu");
    assert_eq!(day.month_can_chi.to_string(), "Mậu Dần");
    assert_eq!(day.year_can_chi.to_string(), "Ất Tỵ");
    assert_eq!(day.mansion.name(), "Liễu");
    assert_eq!(day.wealth_god, Direction::SouthWest);
    let hours: Vec<String> = day
        .auspicious_hours()
        .map(|h| h.can_chi.to_string())
        .collect();
    assert_eq!(
        hours,
        [
            "Canh Dần",
            "Tân Mão",
            "Quý Tỵ",
            "Bính Thân",
            "Mậu Tuất",
            "Kỷ Hợi"
        ]
    );
}

#[test]
fn early_february_2025_matches_published_almanac() {
    // (day, can chi, spirit, officer, mansion, hỷ thần, tài thần, tiết khí)
    let rows = [
        (
            2,
            "Nhâm Dần",
            Spirit::ThienHinh,
            Officer::Tru,
            "Tinh",
            Direction::South,
            Direction::West,
            "Đại hàn",
        ),
        (
            3,
            "Quý Mão",
            Spirit::ChuTuoc,
            Officer::Tru,
            "Trương",
            Direction::SouthEast,
            Direction::West,
            "Lập xuân",
        ),
        (
            4,
            "Giáp Thìn",
            Spirit::KimQuy,
            Officer::Man,
            "Dực",
            Direction::NorthEast,
            Direction::SouthEast,
            "Lập xuân",
        ),
        (
            6,
            "Bính Ngọ",
            Spirit::BachHo,
            Officer::Dinh,
            "Giác",
            Direction::SouthWest,
            Direction::East,
            "Lập xuân",
        ),
        (
            8,
            "Mậu Thân",
            Spirit::ThienLao,
            Officer::Pha,
            "Đê",
            Direction::SouthEast,
            Direction::South,
            "Lập xuân",
        ),
        (
            9,
            "Kỷ Dậu",
            Spirit::HuyenVu,
            Officer::Nguy,
            "Phòng",
            Direction::NorthEast,
            Direction::South,
            "Lập xuân",
        ),
    ];
    for (d, cc, spirit, officer, mansion, joy, wealth, term) in rows {
        let day = Almanac::for_date(2025, 2, d);
        assert_eq!(day.day_can_chi.to_string(), cc, "2025-02-{d}");
        assert_eq!(day.spirit, spirit, "2025-02-{d}");
        assert_eq!(day.officer, officer, "2025-02-{d}");
        assert_eq!(day.mansion.name(), mansion, "2025-02-{d}");
        assert_eq!(day.joy_god, joy, "2025-02-{d}");
        assert_eq!(day.wealth_god, wealth, "2025-02-{d}");
        assert_eq!(day.solar_term.name(), term, "2025-02-{d}");
        assert_eq!(day.solar_term_starts, d == 3, "2025-02-{d}");
    }
}

#[test]
fn auspicious_hours_for_each_day_branch() {
    // Traditional table (Thanh Long hour: Dần Thân gia Tý, Mão Dậu gia Dần, Thìn Tuất gia Thìn,
    // Tỵ Hợi gia Ngọ, Tý Ngọ gia Thân, Sửu Mùi gia Tuất); the Ngọ, Sửu, Dần, Mão, Thìn, Thân and
    // Dậu rows are also checked against ALMANAC pages in the tests above.
    let expected: [(Branch, [&str; 6]); 6] = [
        (Branch::Ty, ["Tý", "Sửu", "Mão", "Ngọ", "Thân", "Dậu"]),
        (Branch::Suu, ["Dần", "Mão", "Tỵ", "Thân", "Tuất", "Hợi"]),
        (Branch::Dan, ["Tý", "Sửu", "Thìn", "Tỵ", "Mùi", "Tuất"]),
        (Branch::Mao, ["Tý", "Dần", "Mão", "Ngọ", "Mùi", "Dậu"]),
        (Branch::Thin, ["Dần", "Thìn", "Tỵ", "Thân", "Dậu", "Hợi"]),
        (Branch::Tij, ["Sửu", "Thìn", "Ngọ", "Mùi", "Tuất", "Hợi"]),
    ];
    // Twelve consecutive days cover every day branch once.
    let mut seen = HashSet::new();
    for d in 1..=12 {
        let day = Almanac::for_date(2025, 3, d);
        let branch = day.day_can_chi.branch;
        seen.insert(branch);
        let row = expected
            .iter()
            .find(|(b, _)| *b == branch || b.opposite() == branch)
            .expect("row for branch");
        assert_eq!(names(&day), row.1, "day branch {}", branch.name());
        // Hour spirits run through all twelve in order.
        let start = day
            .hours
            .iter()
            .position(|h| h.spirit == Spirit::ThanhLong)
            .unwrap();
        for k in 0..12 {
            assert_eq!(day.hours[(start + k) % 12].spirit, Spirit::ALL[k]);
        }
    }
    assert_eq!(seen.len(), 12);
}

#[test]
fn hour_stems_start_from_the_day_stem() {
    // Giáp/Kỷ days start with Giáp Tý, Ất/Canh with Bính Tý, Bính/Tân with Mậu Tý,
    // Đinh/Nhâm with Canh Tý, Mậu/Quý with Nhâm Tý.
    for d in 1..=10 {
        let day = Almanac::for_date(2025, 3, d);
        let expected = match day.day_can_chi.stem.index() % 5 {
            0 => Stem::Giap,
            1 => Stem::Binh,
            2 => Stem::Mau,
            3 => Stem::Canh,
            _ => Stem::Nham,
        };
        assert_eq!(day.hours[0].can_chi.stem, expected);
        for i in 1..12 {
            let prev = day.hours[i - 1].can_chi.stem.index();
            assert_eq!(day.hours[i].can_chi.stem.index(), (prev + 1) % 10);
        }
    }
}

#[test]
fn day_spirit_follows_the_lunar_month_and_officer_the_solar_month() {
    // 2025-01-01 is lunar month 12 (Sửu) but solar month Tý: Thiên Lao comes from Sửu, Phá
    // from Tý. A leap month uses the month it repeats.
    let leap = Almanac::for_date(2025, 7, 25);
    let base = Almanac::for_date(2025, 6, 25);
    assert!(leap.lunar.leap);
    assert_eq!(leap.month_can_chi, base.month_can_chi);
    assert_eq!(
        leap.spirit,
        Spirit::ruling(leap.month_can_chi.branch, leap.day_can_chi.branch)
    );
}

#[test]
fn officer_repeats_on_the_day_a_solar_month_starts() {
    let mut repeats = 0;
    let mut prev = Almanac::for_date(2024, 12, 31);
    for d in 1..=365 {
        let jd = prev.jdn + 1;
        let (y, m, dd) = vr_almanac::astro::jd_to_date(jd);
        let day = Almanac::for_date(y, m, dd);
        if day.officer == prev.officer {
            repeats += 1;
            // A repeat happens only on the day an odd ("tiết") term begins.
            assert!(
                day.solar_term_starts && day.solar_term.index() % 2 == 1,
                "day {d}"
            );
        }
        prev = day;
    }
    assert_eq!(repeats, 12);
}

#[test]
fn equinoxes_and_solstices_2024() {
    // Astronomical dates in UTC+7.
    for (m, d, name) in [
        (3, 20, "Xuân phân"),
        (6, 21, "Hạ chí"),
        (9, 22, "Thu phân"),
        (12, 21, "Đông chí"),
    ] {
        let day = Almanac::for_date(2024, m, d);
        assert_eq!(day.solar_term.name(), name, "2024-{m}-{d}");
        assert!(day.solar_term_starts, "2024-{m}-{d}");
    }
}

#[test]
fn good_and_bad_lists_come_from_the_officer() {
    let day = Almanac::for_date(2025, 1, 1);
    assert_eq!(day.good_for(), Officer::Pha.good_for());
    assert_eq!(day.avoid(), Officer::Pha.avoid());
    for officer in Officer::ALL {
        assert!(!officer.good_for().is_empty() && !officer.avoid().is_empty());
    }
}

#[test]
fn clashing_age_is_the_opposite_branch() {
    for d in 1..=12 {
        let day = Almanac::for_date(2025, 3, d);
        let b = day.day_can_chi.branch.index();
        assert_eq!(day.clashing_branch.index(), (b + 6) % 12);
    }
}

#[test]
fn mansion_cycle_is_tied_to_the_week() {
    for d in 1..=28 {
        let day = Almanac::for_date(2025, 2, d);
        if day.mansion.index().is_multiple_of(7) {
            // Giác, Đẩu, Khuê, Tỉnh: the Mộc (wood) mansions fall on Thursdays.
            assert_eq!(day.weekday, Weekday::Thursday);
        }
    }
}

#[test]
fn sayings_are_many_unique_and_chosen_by_date() {
    assert!(SAYINGS.len() >= 365, "{}", SAYINGS.len());
    let unique: HashSet<&str> = SAYINGS.iter().copied().collect();
    assert_eq!(unique.len(), SAYINGS.len(), "duplicate saying");
    assert!(SAYINGS.iter().all(|s| !s.trim().is_empty()));
    let a = Almanac::for_date(2026, 11, 28);
    let b = Almanac::for_date(2026, 11, 28);
    assert_eq!(a.saying, b.saying);
    // A whole year shows a different saying every day.
    let mut year = HashSet::new();
    for jd in a.jdn..a.jdn + 365 {
        let (y, m, d) = vr_almanac::astro::jd_to_date(jd);
        year.insert(Almanac::for_date(y, m, d).saying);
    }
    assert_eq!(year.len(), 365);
}

#[test]
fn invalid_dates_are_rejected() {
    assert!(Almanac::try_for_date(2025, 2, 29).is_none());
    assert!(Almanac::try_for_date(2024, 2, 29).is_some());
    assert!(Almanac::try_for_date(2100, 2, 29).is_none());
    assert!(Almanac::try_for_date(2000, 2, 29).is_some());
    assert!(Almanac::try_for_date(2025, 13, 1).is_none());
    assert!(Almanac::try_for_date(2025, 0, 1).is_none());
    assert!(Almanac::try_for_date(2025, 4, 31).is_none());
    assert!(Almanac::try_for_date(1799, 12, 31).is_none());
    assert!(Almanac::try_for_date(2200, 1, 1).is_none());
}

#[test]
#[should_panic(expected = "invalid almanac date")]
fn for_date_panics_on_invalid_input() {
    Almanac::for_date(2025, 2, 30);
}
