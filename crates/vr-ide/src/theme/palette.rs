//! The one theme: neutral graphite surfaces, a single calm blue accent, muted status colours
//! and low-saturation syntax. Every foreground is fitted to the surfaces it is drawn on, so the
//! 256-colour fallback keeps the contrast floors of the true-colour design.

use ratatui::style::{Color, Modifier, Style};

use vr_syntax::Capture;

use super::{ColorDepth, Theme, fit, fit_floors, syntax_floors, syntax_table};

/// A surface: the true-colour value and a hand-picked xterm-256 index for the fallback.
type Surface = (u32, u8);

/// The editor: VS Code Dark Modern `editor.background`.
const BG: Surface = (0x1f1f1f, 234);
/// Tab bar, status bar, explorer and terminal panel: Dark Modern `sideBar.background`,
/// `panel.background`, `statusBar.background` and `editorGroupHeader.tabsBackground`.
const BAR: Surface = (0x181818, 233);
/// A divider under the pointer or dragged: Dark Modern `focusBorder`, which `sash.hoverBorder`
/// takes by default.
const SASH: Surface = (0x0078d4, 32);
/// Popups, dialogs and the active tab.
const RAISED: Surface = (0x262a31, 235);
const INPUT: Surface = (0x1b1d22, 233);
/// Selected text and terminal selection.
const SELECTION: Surface = (0x2c4462, 24);
/// Selected list row.
const PICKED: Surface = (0x34506f, 25);
/// Selected list row while its list has not the focus: neutral grey (VS Code
/// `list.inactiveSelectionBackground`).
const IDLE: Surface = (0x37373d, 237);
const FOUND: Surface = (0x4a3d1c, 58);
/// Other occurrences of the word under the cursor: a step above the editor surface.
const WORD: Surface = (0x2b3039, 236);
const DIFF_ADDED: Surface = (0x1f3526, 22);
const DIFF_REMOVED: Surface = (0x3b2225, 52);

const TEXT: u32 = 0xd0d4da;
const DIM: u32 = 0x9aa1ab;
const GUTTER: u32 = 0x6f7681;
/// Indent guides: 3:1 on the editor; the active guide uses `DIM`.
const GUIDE: u32 = 0x6f7681;
const METER_TRACK: u32 = 0x3a3f47;
const NOTE: u32 = 0xaab1bb;
const ACCENT: u32 = 0x5a9be6;
const OK: u32 = 0x6fae73;
const WARNING: u32 = 0xd9aa5a;
const ERROR: u32 = 0xe07a7b;
const MATCHED: u32 = 0xecc87a;
const TERM: u32 = 0x9aa1ab;
/// Terminal command marks, VS Code's dark `terminalCommandDecoration.successBackground` and
/// `.errorBackground` (terminalColorRegistry.ts).
const MARK_SUCCESS: u32 = 0x1b81a8;
const MARK_ERROR: u32 = 0xf14c4c;
/// VS Code's dark `terminalCommandDecoration.defaultBackground` `#ffffff40`: white at this alpha
/// over the terminal background.
const MARK_DEFAULT_ALPHA: u8 = 0x40;
/// Non-text contrast floor of the marks (WCAG 1.4.11).
const MARK_FLOOR: f64 = 3.0;

/// Terminal colours with clear accents (the VS Code Dark+ terminal values): black, red, green,
/// yellow, blue, magenta, cyan, white, then the bright eight. `ansi::palette` moves only the
/// ones that read below 4.5:1 on the terminal background.
pub(super) const ANSI: [u32; 16] = [
    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, //
    0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xe5e5e5,
];

/// Syntax colours, at most six hues: soft blue keywords, green strings, orange numbers, teal
/// types, a warm near-text for functions and dim comments.
fn syntax_colour(c: Capture) -> (u32, Modifier) {
    let none = Modifier::empty();
    match c {
        Capture::Keyword | Capture::Tag => (0x7fb0ec, none),
        Capture::VariableBuiltin => (0x7fb0ec, Modifier::ITALIC),
        Capture::String => (0x8fbf8f, none),
        Capture::Comment => (DIM, Modifier::ITALIC),
        Capture::Function => (0xe0d2b8, none),
        Capture::Type | Capture::Property => (0x7fb5b0, none),
        Capture::Attribute => (0x7fb5b0, Modifier::ITALIC),
        Capture::Number | Capture::Constant => (0xd9a066, none),
        Capture::Operator | Capture::Punctuation => (0xa8afba, none),
        Capture::Escape => (0xd9a066, Modifier::BOLD),
        Capture::Other => (TEXT, none),
    }
}

/// `over` drawn at `alpha` (0-255) over `under`.
fn blend(over: u32, alpha: u8, under: u32) -> u32 {
    let a = u32::from(alpha);
    [16, 8, 0].iter().fold(0, |out, shift| {
        let (o, u) = (over >> shift & 0xff, under >> shift & 0xff);
        out | ((o * a + u * (255 - a) + 127) / 255) << shift
    })
}

/// The default mark: white at VS Code's alpha over `bg`, the alpha raised until the mark keeps
/// [`MARK_FLOOR`] on `bg`.
fn mark_default(bg: u32) -> u32 {
    let rgb = |c: u32| ((c >> 16) as u8, (c >> 8) as u8, c as u8);
    (MARK_DEFAULT_ALPHA..=u8::MAX)
        .map(|a| blend(0xffffff, a, bg))
        .find(|&c| super::contrast(rgb(c), rgb(bg)) >= MARK_FLOOR)
        .unwrap_or(0xffffff)
}

pub(super) fn build(depth: ColorDepth) -> Theme {
    let surface = |s: Surface| match depth {
        ColorDepth::TrueColor => depth.color(s.0),
        ColorDepth::Indexed256 => Color::Indexed(s.1),
    };
    let (bg, bar, raised) = (surface(BG), surface(BAR), surface(RAISED));
    let sash = surface(SASH);
    let (input, selection) = (surface(INPUT), surface(SELECTION));
    let (picked, found, idle) = (surface(PICKED), surface(FOUND), surface(IDLE));
    let fit = |rgb, on: &[Color], min| fit(depth, rgb, on, min);
    let fg = fit(
        TEXT,
        &[bg, bar, raised, input, selection, picked, idle, found],
        4.5,
    );
    // The terminal paints the panel surface (the sidebar's and the status bar's), the editor's text and selection.
    let (tfg, tbg, tsel) = (fg, bar, selection);
    let dim = fit(DIM, &[bg, bar, raised, selection, picked, idle], 3.0);
    let muted = fit(DIM, &[bg, bar, raised], 4.5);
    let gutter = fit(GUTTER, &[bg], 3.0);
    let word = surface(WORD);
    let guide = fit(GUIDE, &[bg], 3.0);
    let guide_active = fit(DIM, &[bg], 4.5);
    let dim_cell = fit(DIM, &[bg, word], 4.5);
    let base = [bg, bar, raised];
    let accent = fit(ACCENT, &base, 4.5);
    let warning = fit(WARNING, &[bg, bar, raised, selection, idle, found], 4.5);
    let error = fit(ERROR, &base, 4.5);
    let ok = fit(OK, &base, 4.5);
    let matched = fit(MATCHED, &[bg, raised, selection, picked], 4.5);
    let bold = Modifier::BOLD;
    let badge = |rgb| {
        Style::default()
            .bg(fit(rgb, &base, 4.5))
            .fg(bg)
            .add_modifier(bold)
    };
    let floors = syntax_floors(bg, selection, found);
    let captures = syntax_table(|c| {
        let (rgb, modifier) = syntax_colour(c);
        Style::default()
            .fg(fit_floors(depth, rgb, &floors))
            .add_modifier(modifier)
    });
    Theme {
        text: Style::default().bg(bg).fg(fg),
        gutter: Style::default().fg(gutter),
        gutter_current: Style::default().fg(dim),
        gutter_active: Style::default().fg(accent).add_modifier(bold),
        selection: Style::default().bg(selection),
        find_match: Style::default().bg(found),
        word_match: Style::default().bg(word),
        bracket_match: Style::default().bg(dim_cell).fg(bg),
        indent_guide: Style::default().fg(guide),
        indent_guide_active: Style::default().fg(guide_active),
        control: Style::default().fg(warning),
        tab_bar: Style::default().bg(bar),
        tab_active: Style::default().bg(raised).fg(accent).add_modifier(bold),
        tab_inactive: Style::default().bg(bar).fg(muted),
        tab_modified: Style::default().fg(warning),
        tab_warning: Style::default().fg(error),
        status: Style::default().bg(bar).fg(fg),
        info: Style::default().fg(accent),
        warning: Style::default().fg(warning),
        error: Style::default().fg(error).add_modifier(bold),
        dim: Style::default().fg(dim),
        ok: Style::default().fg(ok),
        meter_track: Style::default().fg(depth.color(METER_TRACK)),
        popup: Style::default().bg(raised).fg(fg),
        popup_border: Style::default().fg(accent),
        input: Style::default().bg(input).fg(fg),
        button: Style::default().fg(muted),
        button_selected: Style::default().bg(accent).fg(bg).add_modifier(bold),
        list_selected: Style::default().bg(picked).fg(fg),
        list_idle: Style::default().bg(idle).fg(fg),
        matched: Style::default().fg(matched).add_modifier(bold),
        focus: Style::default().fg(accent).add_modifier(bold),
        sash: Style::default().fg(sash),
        panel_bg: bar,
        mode_term: badge(TERM),
        captures,
        git_added: Style::default().fg(ok),
        git_modified: Style::default().fg(accent),
        git_deleted: Style::default().fg(error),
        git_blame: Style::default().fg(dim).add_modifier(Modifier::ITALIC),
        git_name_ok: Style::default().fg(fit_floors(
            depth,
            OK,
            &[(bg, 4.5), (selection, 3.0), (idle, 3.0)],
        )),
        git_name_error: Style::default().fg(fit_floors(
            depth,
            ERROR,
            &[(bg, 4.5), (selection, 3.0), (idle, 3.0)],
        )),
        explorer_kinds: super::explorer::quiet(Style::default().fg(fg), dim),
        explorer_icons: super::explorer::icon_tones(
            |rgb| {
                fit_floors(
                    depth,
                    rgb,
                    &[
                        (bar, 3.0),
                        (bg, 3.0),
                        (picked, 3.0),
                        (idle, 3.0),
                        (selection, 3.0),
                    ],
                )
            },
            dim,
        ),
        terminal_fg: tfg,
        terminal_bg: tbg,
        terminal_selection: tsel,
        note: Style::default().fg(fit(NOTE, &base, 4.5)),
        diff_added_bg: surface(DIFF_ADDED),
        diff_removed_bg: surface(DIFF_REMOVED),
        term_mark_default: fit(mark_default(BAR.0), &[tbg], MARK_FLOOR),
        term_mark_success: fit(MARK_SUCCESS, &[tbg], MARK_FLOOR),
        term_mark_error: fit(MARK_ERROR, &[tbg], MARK_FLOOR),
        ansi: Some(super::ansi::palette(depth, tfg, tbg, &ANSI)),
    }
}
