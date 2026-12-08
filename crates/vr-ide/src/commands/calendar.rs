//! `calendar.*` commands (D-WS2-24): the month the welcome screen's calendar card shows, its
//! month picker, and what a click on the card does. No default keys (keymap.toml can bind
//! them). The view lives in [`App::cal_view`] for this session only; vr-ide code decides every
//! step from today's date and the almanac's range, the user only points.

use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::App;
use crate::ui::welcome::{CalHit, WelcomeHit, calendar_today};

pub const PREV_MONTH: &str = "calendar.prev_month";
pub const NEXT_MONTH: &str = "calendar.next_month";
pub const CHOOSE_MONTH: &str = "calendar.choose_month";
pub const TODAY: &str = "calendar.today";

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: PREV_MONTH,
        title: "Calendar: Previous Month",
        run: prev_month,
    },
    CommandSpec {
        name: NEXT_MONTH,
        title: "Calendar: Next Month",
        run: next_month,
    },
    CommandSpec {
        name: CHOOSE_MONTH,
        title: "Calendar: Choose Month…",
        run: choose_month,
    },
    CommandSpec {
        name: TODAY,
        title: "Calendar: Today",
        run: today,
    },
];

/// The last drawn welcome screen holds a target of the card for which `want` is true. The
/// targets are those of the last frame, so they count only while the welcome screen is up.
fn drawn(app: &App, want: impl Fn(CalHit) -> bool) -> bool {
    app.docs.is_empty()
        && app
            .welcome_hits
            .iter()
            .any(|(_, h)| matches!(h, WelcomeHit::Cal(c) if want(*c)))
}

/// The month picker is on screen, not only open in the session's state.
fn picker_drawn(app: &App) -> bool {
    drawn(app, |c| c == CalHit::Picker)
}

/// A calendar command whose part of the card is not on screen would change what nobody sees:
/// it says where the calendar is and changes nothing. True when a target `want` accepts was
/// drawn and the command may act.
fn drawn_or_notice(app: &mut App, want: impl Fn(CalHit) -> bool) -> bool {
    if drawn(app, want) {
        return true;
    }
    let text = app.t("welcome.cal_hidden");
    app.info(text);
    false
}

/// [`drawn_or_notice`] for the card as a whole.
fn card_or_notice(app: &mut App) -> bool {
    drawn_or_notice(app, |_| true)
}

/// Moves the shown month by `n`; at the end of the almanac's range it stays and says how far
/// the calendar goes.
fn step(app: &mut App, n: i64) -> CmdResult {
    if !card_or_notice(app) {
        return Ok(());
    }
    if !app.cal_view.step_month(n, calendar_today()) {
        let ((fy, fm), (ly, lm)) = crate::ui::welcome::calendar_range();
        let text = app.tf(
            "welcome.cal_range",
            &[
                ("first", &format!("{fm}/{fy}")),
                ("last", &format!("{lm}/{ly}")),
            ],
        );
        app.info(text);
    }
    Ok(())
}

fn prev_month(app: &mut App, _: CmdArgs) -> CmdResult {
    step(app, -1)
}

fn next_month(app: &mut App, _: CmdArgs) -> CmdResult {
    step(app, 1)
}

/// Opens the month picker on the shown month's year (the card shows it in place of the grid).
/// The card draws the month label as a control only where the picker fits, so without that
/// label the picker could not be drawn and the command only gives the notice.
fn choose_month(app: &mut App, _: CmdArgs) -> CmdResult {
    if drawn_or_notice(app, |c| c == CalHit::Label) {
        app.cal_view.open_picker(calendar_today());
    }
    Ok(())
}

fn today(app: &mut App, _: CmdArgs) -> CmdResult {
    if card_or_notice(app) {
        app.cal_view.go_today();
    }
    Ok(())
}

/// A click on the welcome screen while the month picker is open and not on the calendar card
/// (or on nothing): the picker closes and the click does nothing else. True when it was taken.
/// A picker open but not drawn closes without taking the click: the user cannot see what the
/// click would dismiss.
pub fn click_outside(app: &mut App, hit: Option<WelcomeHit>) -> bool {
    if !app.cal_view.picker_open() || matches!(hit, Some(WelcomeHit::Cal(_))) {
        return false;
    }
    let shown = picker_drawn(app);
    app.cal_view.close_picker();
    app.dirty = true;
    shown
}

/// A click on the calendar card: the title row's arrows, label and today control run their
/// commands (the label also closes the open picker); a day is picked; the picker's arrows and
/// months act on it; any other cell of the picker keeps it open.
pub fn click(app: &mut App, hit: CalHit) {
    let today = calendar_today();
    match hit {
        CalHit::PrevMonth => {
            app.run_command(PREV_MONTH, CmdArgs::None);
        }
        CalHit::NextMonth => {
            app.run_command(NEXT_MONTH, CmdArgs::None);
        }
        CalHit::Today => {
            app.run_command(TODAY, CmdArgs::None);
        }
        CalHit::Label if app.cal_view.picker_open() => app.cal_view.close_picker(),
        CalHit::Label => {
            app.run_command(CHOOSE_MONTH, CmdArgs::None);
        }
        CalHit::Day(d) => {
            app.cal_view.select(d, today);
        }
        CalHit::PrevYear => {
            app.cal_view.step_picker_year(-1);
        }
        CalHit::NextYear => {
            app.cal_view.step_picker_year(1);
        }
        CalHit::Month(m) => {
            app.cal_view.pick_month(m, today);
        }
        CalHit::Picker => {}
    }
    app.dirty = true;
}

/// Esc on the welcome screen with the month picker open closes it. True when it was taken; a
/// picker open but not drawn closes and leaves Esc to its usual work.
pub fn escape(app: &mut App) -> bool {
    if !app.cal_view.picker_open() {
        return false;
    }
    let shown = picker_drawn(app);
    app.cal_view.close_picker();
    app.dirty = true;
    shown
}

/// After a frame (the welcome screen drawn with its targets, or a file open in its place): a
/// month picker that is open but not on screen closes, so the session never keeps a picker
/// nobody sees.
pub fn sync_picker(app: &mut App) {
    if app.cal_view.picker_open() && !picker_drawn(app) {
        app.cal_view.close_picker();
    }
}
