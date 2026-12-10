//! Wall-clock helpers: unix seconds, civil dates, the local time zone and the clock text.

use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// A zone file larger than this is not one.
const ZONE_MAX: u64 = 256 * 1024;

/// Unix seconds now; 0 when the clock is before the epoch.
pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's `days_from_civil`).
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Year, month, day of a day count since 1970-01-01 (H. Hinnant's `civil_from_days`).
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// Seconds east of UTC at `secs`, from the system's zone file (TZif: the last transition not
/// after the time decides); 0 when it cannot be read.
pub(crate) fn utc_offset(secs: i64) -> i64 {
    if cfg!(test) {
        return 0;
    }
    static ZONE: std::sync::OnceLock<Vec<(i64, i64)>> = std::sync::OnceLock::new();
    let zone = ZONE.get_or_init(|| {
        std::fs::read("/etc/localtime")
            .ok()
            .and_then(|b| parse_tzif(&b))
            .unwrap_or_default()
    });
    zone.iter()
        .rev()
        .find(|(at, _)| *at <= secs)
        .or(zone.first())
        .map_or(0, |(_, off)| *off)
}

/// (transition time, offset after it), oldest first; the first entry is the zone's base.
pub(crate) fn parse_tzif(b: &[u8]) -> Option<Vec<(i64, i64)>> {
    let be = |at: usize, n: usize| -> Option<i64> {
        let s = b.get(at..at + n)?;
        Some(match n {
            4 => i64::from(i32::from_be_bytes(s.try_into().ok()?)),
            _ => i64::from_be_bytes(s.try_into().ok()?),
        })
    };
    let header = |at: usize| -> Option<[usize; 6]> {
        if b.get(at..at + 4)? != b"TZif" {
            return None;
        }
        let mut c = [0usize; 6];
        for (i, v) in c.iter_mut().enumerate() {
            *v = usize::try_from(be(at + 20 + 4 * i, 4)?).ok()?;
        }
        Some(c)
    };
    // Counts: isut, isstd, leap, time, type, char.
    let mut at = 0;
    let mut c = header(at)?;
    let mut size = 4;
    if b.get(4).is_some_and(|v| *v >= b'2') {
        at += 44 + c[3] * 5 + c[4] * 6 + c[5] + c[2] * 8 + c[1] + c[0];
        c = header(at)?;
        size = 8;
    }
    let times = at + 44;
    let idx = times + c[3] * size;
    let types = idx + c[3];
    let offset = |t: usize| be(types + 6 * t, 4);
    let mut out = vec![(i64::MIN, offset(0)?)];
    for i in 0..c[3] {
        let t = usize::from(*b.get(idx + i)?);
        out.push((be(times + i * size, size)?, offset(t)?));
    }
    Some(out)
}

/// `14:32`, local time.
pub fn clock(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let local = (secs + utc_offset(secs)).rem_euclid(86_400);
    format!("{:02}:{:02}", local / 3600, local % 3600 / 60)
}

/// The zone local times are read in.
#[derive(Debug, Clone, Default)]
pub struct Zone {
    /// Its name as the tools print it (`Europe/Berlin`), when known.
    pub name: Option<String>,
    /// (transition time, offset after it), oldest first; empty is UTC.
    offsets: Vec<(i64, i64)>,
    /// The zone was read: without it no local time on screen is believed.
    pub known: bool,
}

impl Zone {
    pub fn fixed(name: &str, offset: i64) -> Zone {
        Zone::with_offsets(name, vec![(i64::MIN, offset)])
    }

    pub fn with_offsets(name: &str, offsets: Vec<(i64, i64)>) -> Zone {
        Zone {
            name: Some(name.to_string()),
            offsets,
            known: true,
        }
    }

    pub(crate) fn utc() -> Zone {
        Zone::fixed("UTC", 0)
    }

    pub fn unknown() -> Zone {
        Zone::default()
    }

    /// The zone vr-ide runs in (`TZ`, else `/etc/localtime`), read once; UTC under test.
    pub fn local() -> &'static Zone {
        static LOCAL: std::sync::OnceLock<Zone> = std::sync::OnceLock::new();
        LOCAL.get_or_init(|| {
            if cfg!(test) {
                return Zone::utc();
            }
            load_zone(std::env::var("TZ").ok().as_deref(), Path::new("/"))
        })
    }

    /// Seconds east of UTC at the instant `utc`.
    pub fn offset(&self, utc: i64) -> i64 {
        self.offsets
            .iter()
            .rev()
            .find(|(at, _)| *at <= utc)
            .or(self.offsets.first())
            .map_or(0, |(_, off)| *off)
    }

    /// The instant a local wall time names, with the offset in force then (summer time).
    pub(crate) fn to_utc(&self, local: i64) -> i64 {
        let guess = local - self.offset(local);
        local - self.offset(guess)
    }

    /// `shown` (a zone printed beside a time) is this zone.
    pub fn is(&self, shown: &str) -> bool {
        let norm = |n: &str| {
            let n = n.strip_prefix("Etc/").unwrap_or(n);
            match n {
                "UCT" | "Universal" | "Zulu" => "UTC".to_string(),
                n => n.to_string(),
            }
        };
        self.name.as_deref().is_some_and(|n| norm(n) == norm(shown))
    }
}

/// A zone name that may name a file under the zoneinfo folder: no absolute path, no `..`, no
/// POSIX rule string.
fn valid_zone_name(name: &str) -> bool {
    name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-+".contains(&b))
        && name
            .split('/')
            .all(|c| !c.is_empty() && !c.starts_with('.'))
}

/// The zone the C library would use with `TZ` = `tz`, files read under `root`.
fn load_zone(tz: Option<&str>, root: &Path) -> Zone {
    let read = |p: &Path| -> Option<Vec<(i64, i64)>> {
        let file = std::fs::File::open(p).ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(ZONE_MAX).read_to_end(&mut bytes).ok()?;
        parse_tzif(&bytes)
    };
    let zoneinfo = root.join("usr/share/zoneinfo");
    match tz.map(|t| t.strip_prefix(':').unwrap_or(t)) {
        Some("") => Zone::utc(),
        Some(name) if valid_zone_name(name) => match read(&zoneinfo.join(name)) {
            Some(offsets) => Zone::with_offsets(name, offsets),
            None => Zone::unknown(),
        },
        Some(_) => Zone::unknown(),
        None => {
            let link = root.join("etc/localtime");
            if link.symlink_metadata().is_err() {
                // No zone file: the C library runs in UTC.
                return Zone::utc();
            }
            let Some(offsets) = read(&link) else {
                return Zone::unknown();
            };
            let from_link = std::fs::read_link(&link).ok().and_then(|t| {
                let t = t.to_str()?;
                let (_, name) = t.split_once("zoneinfo/")?;
                let name = name
                    .strip_prefix("posix/")
                    .or_else(|| name.strip_prefix("right/"))
                    .unwrap_or(name);
                Some(name.to_string())
            });
            let name = from_link
                .or_else(|| {
                    let text = std::fs::read_to_string(root.join("etc/timezone")).ok()?;
                    Some(text.trim().to_string())
                })
                .filter(|n| valid_zone_name(n));
            Zone {
                name,
                offsets,
                known: true,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version-1 zone file: base offset 0, one transition at t = 1000 to +07:00.
    #[test]
    fn zone_file_offsets_are_read_and_damaged_files_refused() {
        let mut b = b"TZif".to_vec();
        b.extend([0u8; 16]);
        for count in [0u32, 0, 0, 1, 2, 4] {
            b.extend(count.to_be_bytes());
        }
        b.extend(1000i32.to_be_bytes());
        b.push(1);
        for off in [0i32, 25_200] {
            b.extend(off.to_be_bytes());
            b.extend([0, 0]);
        }
        b.extend(b"UTC\0");
        assert_eq!(parse_tzif(&b), Some(vec![(i64::MIN, 0), (1000, 25_200)]));
        assert_eq!(parse_tzif(&b[..50]), None);
        assert_eq!(parse_tzif(b"not a zone file"), None);
        assert_eq!(
            clock(UNIX_EPOCH + std::time::Duration::from_secs(52_320)),
            "14:32"
        );
    }

    /// A TZif v1 file with one transition from `before` to `after` at `at`.
    fn tzif(before: i32, after: i32, at: i32) -> Vec<u8> {
        let mut b = b"TZif".to_vec();
        b.extend([0u8; 16]);
        for n in [0u32, 0, 0, 1, 2, 4] {
            b.extend(n.to_be_bytes());
        }
        b.extend(at.to_be_bytes());
        b.push(1);
        for off in [before, after] {
            b.extend(off.to_be_bytes());
            b.extend([0, 0]);
        }
        b.extend(b"AAA\0");
        b
    }

    #[test]
    fn local_zone_follows_tz_and_localtime() {
        let root = tempfile::tempdir().unwrap();
        let zi = root.path().join("usr/share/zoneinfo");
        std::fs::create_dir_all(zi.join("Test")).unwrap();
        std::fs::write(zi.join("Test/Plus2"), tzif(3600, 7200, 1000)).unwrap();
        std::fs::write(zi.join("Test/Plus5"), tzif(18_000, 18_000, 0)).unwrap();
        std::fs::create_dir(root.path().join("etc")).unwrap();
        // No /etc/localtime and no TZ: the C library's UTC.
        let z = load_zone(None, root.path());
        assert!(z.known && z.is("UTC") && z.offset(5000) == 0);
        std::os::unix::fs::symlink(zi.join("Test/Plus5"), root.path().join("etc/localtime"))
            .unwrap();
        let z = load_zone(None, root.path());
        assert_eq!(z.name.as_deref(), Some("Test/Plus5"));
        assert_eq!(z.offset(5000), 18_000);
        // TZ wins over /etc/localtime, with or without the leading colon.
        for tz in ["Test/Plus2", ":Test/Plus2"] {
            let z = load_zone(Some(tz), root.path());
            assert!(z.known && z.is("Test/Plus2"), "{tz}");
            assert_eq!((z.offset(500), z.offset(5000)), (3600, 7200));
        }
        let z = load_zone(Some(""), root.path());
        assert!(z.known && z.is("UTC"));
        // A zone we cannot read is not guessed.
        for tz in [
            "Test/Missing",
            "../etc/passwd",
            "/usr/share/zoneinfo/Test/Plus2",
            "Test/../Test/Plus2",
            "CET-1CEST,M3.5.0,M10.5.0/3",
        ] {
            let z = load_zone(Some(tz), root.path());
            assert!(!z.known, "{tz}");
        }
    }

    #[test]
    fn civil_dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        for days in [-800_000, -1, 0, 19_000, 25_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }
}
