//! The sexagenary cycle (can chi) and the seven-day week.

use std::fmt;

/// Heavenly stem (thiên can).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stem {
    Giap,
    At,
    Binh,
    Dinh,
    Mau,
    Ky,
    Canh,
    Tan,
    Nham,
    Quy,
}

const STEM_NAMES: [&str; 10] = [
    "Giáp", "Ất", "Bính", "Đinh", "Mậu", "Kỷ", "Canh", "Tân", "Nhâm", "Quý",
];

impl Stem {
    pub const ALL: [Stem; 10] = [
        Stem::Giap,
        Stem::At,
        Stem::Binh,
        Stem::Dinh,
        Stem::Mau,
        Stem::Ky,
        Stem::Canh,
        Stem::Tan,
        Stem::Nham,
        Stem::Quy,
    ];

    /// The stem at `index` modulo 10 (0 = Giáp).
    pub fn from_index(index: i64) -> Stem {
        Stem::ALL[index.rem_euclid(10) as usize]
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        STEM_NAMES[self.index()]
    }
}

/// Earthly branch (địa chi).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Branch {
    Ty,
    Suu,
    Dan,
    Mao,
    Thin,
    Tij,
    Ngo,
    Mui,
    Than,
    Dau,
    Tuat,
    Hoi,
}

const BRANCH_NAMES: [&str; 12] = [
    "Tý", "Sửu", "Dần", "Mão", "Thìn", "Tỵ", "Ngọ", "Mùi", "Thân", "Dậu", "Tuất", "Hợi",
];

impl Branch {
    pub const ALL: [Branch; 12] = [
        Branch::Ty,
        Branch::Suu,
        Branch::Dan,
        Branch::Mao,
        Branch::Thin,
        Branch::Tij,
        Branch::Ngo,
        Branch::Mui,
        Branch::Than,
        Branch::Dau,
        Branch::Tuat,
        Branch::Hoi,
    ];

    /// The branch at `index` modulo 12 (0 = Tý).
    pub fn from_index(index: i64) -> Branch {
        Branch::ALL[index.rem_euclid(12) as usize]
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        BRANCH_NAMES[self.index()]
    }

    /// The branch six places away (lục xung): the age that clashes with this one.
    pub fn opposite(self) -> Branch {
        Branch::from_index(self.index() as i64 + 6)
    }
}

/// A stem–branch pair, shown as e.g. "Giáp Tý".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CanChi {
    pub stem: Stem,
    pub branch: Branch,
}

impl CanChi {
    pub fn new(stem: Stem, branch: Branch) -> CanChi {
        CanChi { stem, branch }
    }
}

impl fmt::Display for CanChi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.stem.name(), self.branch.name())
    }
}

/// Day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weekday {
    Sunday,
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
}

const WEEKDAY_NAMES: [&str; 7] = [
    "Chủ nhật",
    "Thứ hai",
    "Thứ ba",
    "Thứ tư",
    "Thứ năm",
    "Thứ sáu",
    "Thứ bảy",
];

impl Weekday {
    pub const ALL: [Weekday; 7] = [
        Weekday::Sunday,
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
    ];

    /// Weekday of a Julian day number.
    pub fn from_jdn(jdn: i64) -> Weekday {
        Weekday::ALL[(jdn + 1).rem_euclid(7) as usize]
    }

    pub fn name(self) -> &'static str {
        WEEKDAY_NAMES[self as usize]
    }
}
