//! Traditional almanac tables: solar terms, the twelve day/hour spirits (hoàng đạo / hắc đạo),
//! the twelve officers (12 trực), the 28 lunar mansions and the travel directions.

use crate::cycle::{Branch, Stem};

/// One of the 24 solar terms (tiết khí), numbered from the March equinox (0 = Xuân phân,
/// sun longitude 0°); term `n` starts when the sun reaches `15 * n` degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SolarTerm(u8);

const SOLAR_TERM_NAMES: [&str; 24] = [
    "Xuân phân",
    "Thanh minh",
    "Cốc vũ",
    "Lập hạ",
    "Tiểu mãn",
    "Mang chủng",
    "Hạ chí",
    "Tiểu thử",
    "Đại thử",
    "Lập thu",
    "Xử thử",
    "Bạch lộ",
    "Thu phân",
    "Hàn lộ",
    "Sương giáng",
    "Lập đông",
    "Tiểu tuyết",
    "Đại tuyết",
    "Đông chí",
    "Tiểu hàn",
    "Đại hàn",
    "Lập xuân",
    "Vũ thủy",
    "Kinh trập",
];

impl SolarTerm {
    /// The term at `index` modulo 24.
    pub fn from_index(index: usize) -> SolarTerm {
        SolarTerm((index % 24) as u8)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub fn name(self) -> &'static str {
        SOLAR_TERM_NAMES[self.index()]
    }

    /// Sun longitude in degrees at which this term starts.
    pub fn longitude(self) -> u32 {
        self.0 as u32 * 15
    }
}

/// The twelve spirits that rule days and hours in turn. Six are auspicious (hoàng đạo), six are
/// not (hắc đạo).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spirit {
    ThanhLong,
    MinhDuong,
    ThienHinh,
    ChuTuoc,
    KimQuy,
    KimDuong,
    BachHo,
    NgocDuong,
    ThienLao,
    HuyenVu,
    TuMenh,
    CauTran,
}

const SPIRIT_NAMES: [&str; 12] = [
    "Thanh Long",
    "Minh Đường",
    "Thiên Hình",
    "Chu Tước",
    "Kim Quỹ",
    "Kim Đường",
    "Bạch Hổ",
    "Ngọc Đường",
    "Thiên Lao",
    "Huyền Vũ",
    "Tư Mệnh",
    "Câu Trận",
];

impl Spirit {
    pub const ALL: [Spirit; 12] = [
        Spirit::ThanhLong,
        Spirit::MinhDuong,
        Spirit::ThienHinh,
        Spirit::ChuTuoc,
        Spirit::KimQuy,
        Spirit::KimDuong,
        Spirit::BachHo,
        Spirit::NgocDuong,
        Spirit::ThienLao,
        Spirit::HuyenVu,
        Spirit::TuMenh,
        Spirit::CauTran,
    ];

    /// The spirit ruling a day (or hour) of branch `target` when the governing branch is
    /// `governing` (the lunar month's branch for days, the day's branch for hours).
    ///
    /// Thanh Long starts on branch `2 * governing + 8` (the rhyme "Dần Thân gia Tý, Mão Dậu gia
    /// Dần, Thìn Tuất gia Thìn, Tỵ Hợi gia Ngọ, Tý Ngọ gia Thân, Sửu Mùi gia Tuất") and the
    /// twelve spirits follow in order.
    pub fn ruling(governing: Branch, target: Branch) -> Spirit {
        let start = (2 * governing.index() + 8) % 12;
        Spirit::ALL[(target.index() + 12 - start) % 12]
    }

    pub fn name(self) -> &'static str {
        SPIRIT_NAMES[self as usize]
    }

    /// Hoàng đạo: Thanh Long, Minh Đường, Kim Quỹ, Kim Đường, Ngọc Đường, Tư Mệnh.
    pub fn is_auspicious(self) -> bool {
        matches!(
            self,
            Spirit::ThanhLong
                | Spirit::MinhDuong
                | Spirit::KimQuy
                | Spirit::KimDuong
                | Spirit::NgocDuong
                | Spirit::TuMenh
        )
    }

    /// "Thanh Long Hoàng Đạo" or "Thiên Lao Hắc Đạo".
    pub fn label(self) -> String {
        let kind = if self.is_auspicious() {
            "Hoàng Đạo"
        } else {
            "Hắc Đạo"
        };
        format!("{} {}", self.name(), kind)
    }
}

/// The twelve officers (12 trực) that rule days in turn; Kiến falls on the day whose branch is
/// the branch of the solar month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Officer {
    Kien,
    Tru,
    Man,
    Binh,
    Dinh,
    Chap,
    Pha,
    Nguy,
    Thanh,
    Thu,
    Khai,
    Be,
}

struct OfficerInfo {
    name: &'static str,
    good_for: &'static [&'static str],
    avoid: &'static [&'static str],
}

const OFFICERS: [OfficerInfo; 12] = [
    OfficerInfo {
        name: "Kiến",
        good_for: &["xuất hành", "khai trương", "nhậm chức", "cầu tài"],
        avoid: &["động thổ", "đào giếng", "an táng"],
    },
    OfficerInfo {
        name: "Trừ",
        good_for: &["dọn dẹp", "trừ bỏ việc cũ", "chữa bệnh", "cúng giải hạn"],
        avoid: &["cưới hỏi", "khai trương", "đi xa"],
    },
    OfficerInfo {
        name: "Mãn",
        good_for: &["cầu tài", "cầu phúc", "tế tự", "mở kho"],
        avoid: &["kiện tụng", "nhậm chức", "động thổ"],
    },
    OfficerInfo {
        name: "Bình",
        good_for: &["sửa nhà", "làm đường", "san nền", "việc thường ngày"],
        avoid: &["đào mương", "khởi kiện"],
    },
    OfficerInfo {
        name: "Định",
        good_for: &["cưới hỏi", "nhập học", "ký kết", "mua bán"],
        avoid: &["kiện tụng", "xuất hành", "chữa bệnh"],
    },
    OfficerInfo {
        name: "Chấp",
        good_for: &["lập khế ước", "giao dịch", "xây đắp", "trồng cây"],
        avoid: &["dời nhà", "xuất hành", "xuất tiền"],
    },
    OfficerInfo {
        name: "Phá",
        good_for: &["phá dỡ nhà cũ", "chữa bệnh"],
        avoid: &["cưới hỏi", "khai trương", "ký kết", "xuất hành"],
    },
    OfficerInfo {
        name: "Nguy",
        good_for: &["cúng tế", "tu sửa nhỏ"],
        avoid: &["leo cao", "đi thuyền", "đi xa", "việc mạo hiểm"],
    },
    OfficerInfo {
        name: "Thành",
        good_for: &[
            "khai trương",
            "cưới hỏi",
            "nhập học",
            "xây dựng",
            "vào nhà mới",
        ],
        avoid: &["kiện tụng", "tranh chấp"],
    },
    OfficerInfo {
        name: "Thu",
        good_for: &["thu hoạch", "thu nợ", "mua sắm", "nhập kho"],
        avoid: &["an táng", "khai trương", "xuất hành"],
    },
    OfficerInfo {
        name: "Khai",
        good_for: &[
            "khai trương",
            "động thổ",
            "nhập học",
            "nhậm chức",
            "cưới hỏi",
        ],
        avoid: &["an táng", "chôn cất"],
    },
    OfficerInfo {
        name: "Bế",
        good_for: &["đắp đê", "lấp hố", "xây tường", "nghỉ ngơi"],
        avoid: &["khai trương", "nhậm chức", "xuất hành", "chữa mắt"],
    },
];

impl Officer {
    pub const ALL: [Officer; 12] = [
        Officer::Kien,
        Officer::Tru,
        Officer::Man,
        Officer::Binh,
        Officer::Dinh,
        Officer::Chap,
        Officer::Pha,
        Officer::Nguy,
        Officer::Thanh,
        Officer::Thu,
        Officer::Khai,
        Officer::Be,
    ];

    /// The officer of a day with branch `day` in the solar month with branch `month`.
    pub fn ruling(month: Branch, day: Branch) -> Officer {
        Officer::ALL[(day.index() + 12 - month.index()) % 12]
    }

    pub fn name(self) -> &'static str {
        OFFICERS[self as usize].name
    }

    /// Things the day is good for (việc nên làm).
    pub fn good_for(self) -> &'static [&'static str] {
        OFFICERS[self as usize].good_for
    }

    /// Things to avoid on the day (việc nên kiêng).
    pub fn avoid(self) -> &'static [&'static str] {
        OFFICERS[self as usize].avoid
    }
}

/// One of the 28 lunar mansions (nhị thập bát tú); they rule days in an unbroken cycle tied to
/// the week (Giác always falls on a Thursday).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Mansion(u8);

struct MansionInfo {
    name: &'static str,
    full_name: &'static str,
    auspicious: bool,
}

const fn mansion(name: &'static str, full_name: &'static str, auspicious: bool) -> MansionInfo {
    MansionInfo {
        name,
        full_name,
        auspicious,
    }
}

const MANSIONS: [MansionInfo; 28] = [
    mansion("Giác", "Giác Mộc Giao", true),
    mansion("Cang", "Cang Kim Long", false),
    mansion("Đê", "Đê Thổ Lạc", false),
    mansion("Phòng", "Phòng Nhật Thố", true),
    mansion("Tâm", "Tâm Nguyệt Hồ", false),
    mansion("Vĩ", "Vĩ Hỏa Hổ", true),
    mansion("Cơ", "Cơ Thủy Báo", true),
    mansion("Đẩu", "Đẩu Mộc Giải", true),
    mansion("Ngưu", "Ngưu Kim Ngưu", false),
    mansion("Nữ", "Nữ Thổ Bức", false),
    mansion("Hư", "Hư Nhật Thử", false),
    mansion("Nguy", "Nguy Nguyệt Yến", false),
    mansion("Thất", "Thất Hỏa Trư", true),
    mansion("Bích", "Bích Thủy Du", true),
    mansion("Khuê", "Khuê Mộc Lang", false),
    mansion("Lâu", "Lâu Kim Cẩu", true),
    mansion("Vị", "Vị Thổ Trĩ", true),
    mansion("Mão", "Mão Nhật Kê", false),
    mansion("Tất", "Tất Nguyệt Ô", true),
    mansion("Chủy", "Chủy Hỏa Hầu", false),
    mansion("Sâm", "Sâm Thủy Viên", true),
    mansion("Tỉnh", "Tỉnh Mộc Hãn", true),
    mansion("Quỷ", "Quỷ Kim Dương", false),
    mansion("Liễu", "Liễu Thổ Chương", false),
    mansion("Tinh", "Tinh Nhật Mã", false),
    mansion("Trương", "Trương Nguyệt Lộc", true),
    mansion("Dực", "Dực Hỏa Xà", false),
    mansion("Chẩn", "Chẩn Thủy Dẫn", true),
];

impl Mansion {
    /// The mansion ruling the day with Julian day number `jdn`.
    ///
    /// Anchored on 2025-02-06 (JDN 2460713), a Giác day in published Vietnamese almanacs.
    pub fn of_jdn(jdn: i64) -> Mansion {
        Mansion((jdn + 11).rem_euclid(28) as u8)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// Short name, e.g. "Giác".
    pub fn name(self) -> &'static str {
        MANSIONS[self.index()].name
    }

    /// Full name with element and animal, e.g. "Giác Mộc Giao".
    pub fn full_name(self) -> &'static str {
        MANSIONS[self.index()].full_name
    }

    /// Cát tú (true) or hung tú (false).
    pub fn is_auspicious(self) -> bool {
        MANSIONS[self.index()].auspicious
    }
}

/// A compass direction for travel (hướng xuất hành).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
    NorthWest,
}

impl Direction {
    pub fn name(self) -> &'static str {
        match self {
            Direction::North => "Chính Bắc",
            Direction::NorthEast => "Đông Bắc",
            Direction::East => "Chính Đông",
            Direction::SouthEast => "Đông Nam",
            Direction::South => "Chính Nam",
            Direction::SouthWest => "Tây Nam",
            Direction::West => "Chính Tây",
            Direction::NorthWest => "Tây Bắc",
        }
    }

    /// Hỷ thần (god of joy) by day stem: Giáp Kỷ Đông Bắc, Ất Canh Tây Bắc, Bính Tân Tây Nam,
    /// Đinh Nhâm Chính Nam, Mậu Quý Đông Nam.
    pub fn joy_god(stem: Stem) -> Direction {
        match stem.index() % 5 {
            0 => Direction::NorthEast,
            1 => Direction::NorthWest,
            2 => Direction::SouthWest,
            3 => Direction::South,
            _ => Direction::SouthEast,
        }
    }

    /// Tài thần (god of wealth) by day stem: Giáp Ất Đông Nam, Bính Đinh Chính Đông, Mậu Kỷ
    /// Chính Nam, Canh Tân Tây Nam, Nhâm Quý Chính Tây.
    pub fn wealth_god(stem: Stem) -> Direction {
        match stem.index() / 2 {
            0 => Direction::SouthEast,
            1 => Direction::East,
            2 => Direction::South,
            3 => Direction::SouthWest,
            _ => Direction::West,
        }
    }
}
