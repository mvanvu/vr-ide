//! The local date and time shown in the first row without tabs and in the window title, with
//! the Vietnamese lunar day and month.

use ratatui::text::Span;

use crate::app::App;
use crate::lunar;
use crate::time::Zone;

/// 2026-12-23 10:12 UTC: what tests show, so screens do not change between runs.
const TEST_NOW: i64 = 1_798_020_720;

/// Julian day number of 1970-01-01.
const UNIX_EPOCH_JDN: i64 = 2_440_588;

/// The minute on screen.
#[derive(Debug, Clone)]
pub struct Clock {
    /// Unix seconds that replace the system clock (tests).
    pub wall: Option<i64>,
    /// Local minutes since 1970 as last read.
    local: i64,
    /// The UTC minute [`Clock::due`] saw last.
    minute: i64,
}

impl Default for Clock {
    fn default() -> Self {
        let mut clock = Clock {
            wall: cfg!(test).then_some(TEST_NOW),
            local: 0,
            minute: 0,
        };
        clock.due();
        clock.refresh();
        clock
    }
}

impl Clock {
    /// Local minutes since 1970.
    pub fn stamp(&self) -> i64 {
        self.local
    }

    fn secs(&self) -> i64 {
        self.wall.unwrap_or_else(crate::time::now_secs)
    }

    /// A new minute began since the last call; asks the system for the time only, so it is
    /// cheap enough for every pass of the loop.
    pub(crate) fn due(&mut self) -> bool {
        let minute = self.secs().div_euclid(60);
        std::mem::replace(&mut self.minute, minute) != minute
    }

    /// Reads the time and the time zone again; true when the minute shown changed.
    pub fn refresh(&mut self) -> bool {
        let secs = self.secs();
        let local = (secs + offset(secs)).div_euclid(60);
        std::mem::replace(&mut self.local, local) != local
    }
}

/// Seconds east of UTC at `secs` on this machine.
fn offset(secs: i64) -> i64 {
    if cfg!(test) {
        return 0;
    }
    let zone = Zone::current();
    if zone.known {
        zone.offset(secs)
    } else {
        crate::time::utc_offset(secs)
    }
}

/// The text as `(date and time, lunar date)`, the second with its leading gap; parts are
/// dropped whole (lunar, weekday, year, date) until the two fit in `width` cells.
pub(crate) fn line(app: &App, width: usize) -> (String, String) {
    let local = app.clock.stamp();
    let (days, minutes) = (local.div_euclid(1440), local.rem_euclid(1440));
    let (year, month, day) = lunar::jd_to_date(days + UNIX_EPOCH_JDN);
    let time = format!("{:02}:{:02}", minutes / 60, minutes % 60);
    let short = format!("{day:02}/{month:02}");
    let date = format!("{short}/{year}  {time}");
    let full = format!("{}, {date}", weekday(app, days));
    let moon = lunar::solar_to_lunar(year, month, day);
    let moon_date = format!("{}/{}", moon.day, moon.month);
    let args: &[(&str, &dyn std::fmt::Display)] = &[("date", &moon_date)];
    let moon_text = if moon.leap {
        app.tf("clock.leap", args)
    } else {
        app.tf("clock.lunar", args)
    };
    let lunar_part = format!("  {moon_text}");
    let cells = |s: &str| Span::raw(s).width();
    if cells(&full) + cells(&lunar_part) <= width {
        return (full, lunar_part);
    }
    let main = [full, date, format!("{short}  {time}"), time]
        .into_iter()
        .find(|s| cells(s) <= width)
        .unwrap_or_default();
    (main, String::new())
}

/// The weekday of `days` since 1970-01-01, a Thursday.
fn weekday(app: &App, days: i64) -> &'static str {
    match (days + 3).rem_euclid(7) {
        0 => app.t("clock.mon"),
        1 => app.t("clock.tue"),
        2 => app.t("clock.wed"),
        3 => app.t("clock.thu"),
        4 => app.t("clock.fri"),
        5 => app.t("clock.sat"),
        _ => app.t("clock.sun"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_tests::app_with_file;
    use crate::i18n::Lang;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    /// Unix seconds of a UTC date and time.
    fn utc(y: i32, m: u32, d: u32, hour: i64, min: i64) -> i64 {
        (crate::lunar::jd_from_date(y, m, d) - 2_440_588) * 86_400 + hour * 3600 + min * 60
    }

    fn app_at(lang: Lang, secs: i64) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let mut app = crate::app_tests::empty_app();
        app.settings.language = lang;
        app.clock.wall = Some(secs);
        app.clock.refresh();
        (dir, app)
    }

    fn joined(app: &App, width: usize) -> String {
        let (a, b) = line(app, width);
        a + &b
    }

    #[test]
    fn clock_line_in_both_languages() {
        let t = utc(2026, 12, 23, 10, 12);
        let (_d, app) = app_at(Lang::Vi, t);
        assert_eq!(joined(&app, 200), "Thứ Tư, 23/12/2026  10:12  15/11 ÂL");
        let (_d, app) = app_at(Lang::En, t);
        assert_eq!(
            joined(&app, 200),
            "Wednesday, 23/12/2026  10:12  lunar 15/11"
        );
    }

    #[test]
    fn clock_line_marks_a_leap_month() {
        let t = utc(2025, 7, 25, 8, 5);
        let (_d, app) = app_at(Lang::Vi, t);
        assert_eq!(
            joined(&app, 200),
            "Thứ Sáu, 25/07/2025  08:05  1/6 nhuận ÂL"
        );
        let (_d, app) = app_at(Lang::En, t);
        assert_eq!(
            joined(&app, 200),
            "Friday, 25/07/2025  08:05  lunar 1/6 leap"
        );
    }

    #[test]
    fn clock_line_drops_whole_parts_when_narrow() {
        let (_d, app) = app_at(Lang::En, utc(2026, 12, 23, 10, 12));
        for (width, want) in [
            (40, "Wednesday, 23/12/2026  10:12"),
            (27, "23/12/2026  10:12"),
            (16, "23/12  10:12"),
            (11, "10:12"),
            (4, ""),
        ] {
            assert_eq!(joined(&app, width), want, "{width}");
        }
    }

    #[test]
    fn clock_minute_turns_over_at_midnight_and_new_year() {
        // 23:59 then 00:00: Tết 2027 begins with the solar day.
        let (_d, mut app) = app_at(Lang::Vi, utc(2027, 2, 5, 23, 59));
        assert_eq!(joined(&app, 200), "Thứ Sáu, 05/02/2027  23:59  29/12 ÂL");
        app.clock.wall = Some(utc(2027, 2, 6, 0, 0));
        assert!(app.clock.refresh());
        assert_eq!(joined(&app, 200), "Thứ Bảy, 06/02/2027  00:00  1/1 ÂL");
    }

    #[test]
    fn clock_changes_once_a_minute_and_follows_a_step_back() {
        let t = utc(2026, 12, 23, 10, 12);
        let (_d, mut app) = app_at(Lang::En, t);
        app.clock.wall = Some(t + 59);
        assert!(!app.clock.refresh());
        app.clock.wall = Some(t + 60);
        assert!(app.clock.refresh());
        app.clock.wall = Some(t - 3600);
        assert!(app.clock.refresh());
        assert!(joined(&app, 200).contains("09:12"));
    }

    fn first_row(app: &App, width: u16) -> String {
        let area = Rect::new(0, 0, width, 1);
        let mut buf = Buffer::empty(area);
        crate::ui::tabs::render(&mut buf, area, app, &crate::theme::Theme::default());
        (0..width)
            .filter_map(|x| buf.cell((x, 0)))
            .map(|c| c.symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn clock_first_row_at_three_widths() {
        let t = utc(2026, 12, 23, 10, 12);
        for (lang, want) in [
            (
                Lang::Vi,
                [
                    " Thứ Tư, 23/12/2026  10:12  15/11 ÂL",
                    " Thứ Tư, 23/12/2026  10:12  15/11 ÂL",
                    " Thứ Tư, 23/12/2026  10:12",
                ],
            ),
            (
                Lang::En,
                [
                    " Wednesday, 23/12/2026  10:12  lunar 15/11",
                    " Wednesday, 23/12/2026  10:12  lunar 15/11",
                    " Wednesday, 23/12/2026  10:12",
                ],
            ),
        ] {
            let (_d, app) = app_at(lang, t);
            let got = [120, 60, 30].map(|w| first_row(&app, w));
            assert_eq!(got, want, "{lang:?}");
        }
    }

    #[test]
    fn clock_title_has_the_line_and_no_folder() {
        let (_d, _p, app, _) = app_with_file("a\n");
        assert_eq!(
            app.title(),
            "vr-ide — Wednesday, 23/12/2026  10:12  lunar 15/11"
        );
        let empty = crate::app_tests::empty_app();
        assert_eq!(empty.title(), app.title());
    }

    #[test]
    fn clock_tick_redraws_only_while_the_row_shows() {
        let t = utc(2026, 12, 23, 10, 12);
        for (mut app, shows) in [
            (crate::app_tests::empty_app(), true),
            (app_with_file("a\n").2, false),
        ] {
            app.layout.tabs = Rect::new(0, 0, 40, 1);
            app.tick(std::time::Instant::now());
            app.dirty = false;
            app.clock.wall = Some(t + 60);
            app.tick(std::time::Instant::now());
            assert_eq!(app.dirty, shows);
            assert!(app.title().contains("10:13"));
        }
    }
}
