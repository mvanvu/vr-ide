//! Colours and text styles: one dark theme with neutral graphite surfaces and a single blue
//! accent. It paints its own background (`text` carries it and fills the whole frame first).

use ratatui::style::{Color, Style};
use vr_syntax::Capture;

mod ansi;
mod explorer;
mod palette;

pub use ansi::AnsiPalette;
pub use explorer::ExplorerKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub text: Style,
    pub gutter: Style,
    pub gutter_current: Style,
    pub selection: Style,
    /// Placeholder drawn for control characters.
    pub control: Style,
    pub tab_bar: Style,
    pub tab_active: Style,
    pub tab_inactive: Style,
    pub tab_modified: Style,
    pub tab_warning: Style,
    pub status: Style,
    pub info: Style,
    pub warning: Style,
    pub error: Style,
    pub dim: Style,
    /// Healthy level of a meter (the welcome screen's resource monitor); `warning` and `error`
    /// are the next two.
    pub ok: Style,
    /// Unfilled part of a meter (the welcome monitor): decoration only, the number beside it carries
    /// the reading.
    pub meter_track: Style,
    /// Dialogs and the palette.
    pub popup: Style,
    pub popup_border: Style,
    pub input: Style,
    pub button: Style,
    pub button_selected: Style,
    /// Selected palette row.
    pub list_selected: Style,
    /// The same row while its list has not the focus: neutral grey.
    pub list_idle: Style,
    /// Other matches of the find bar in the editor (the current one is selected).
    pub find_match: Style,
    /// Other occurrences of the word under the cursor: a background only, quieter than a find match.
    pub word_match: Style,
    /// The bracket beside the cursor and its partner: a reversed dim cell.
    pub bracket_match: Style,
    /// Indent guides, and the guide of the block holding the cursor (one step brighter).
    pub indent_guide: Style,
    pub indent_guide_active: Style,
    /// Matched characters in palette rows.
    pub matched: Style,
    /// Where the keys go: the tab marks of the document and terminal in use, and the welcome screen accent.
    pub focus: Style,
    /// A divider under the pointer or being dragged.
    pub sash: Style,
    /// The surface of the explorer and the terminal panel, a step darker than the editor.
    pub panel_bg: Color,
    /// Line number of the cursor line while the editor has the focus.
    pub gutter_active: Style,
    /// Style of each syntax class, indexed by `Capture as usize`; read through [`Theme::syntax`].
    captures: [Style; Capture::ALL.len()],
    /// Status bar badge while the integrated terminal has the keys (M5).
    pub mode_term: Style,
    /// Gutter marks of lines added / changed / removed against the git index (M7-4a).
    pub git_added: Style,
    pub git_modified: Style,
    pub git_deleted: Style,
    /// The inline blame after the cursor line: quieter than code.
    pub git_blame: Style,
    /// Explorer file names that git sees added, untracked or renamed / deleted or in conflict
    /// (X1): the `ok` and `error` hues fitted to the explorer (4.5:1) and to the selection of an
    /// unfocused cursor or selected row (3:1). Modified names use `warning`, ignored ones `dim`,
    /// which already meet both.
    pub git_name_ok: Style,
    pub git_name_error: Style,
    /// Colour of an explorer name by kind; read through [`Theme::explorer`].
    explorer_kinds: explorer::Table,
    /// Colour of the icon before an explorer file name by kind; read through
    /// [`Theme::explorer_icon`]. Each holds 3:1 on the panel, the editor and every selected-row
    /// background.
    explorer_icons: [Color; ExplorerKind::ALL.len()],
    /// Colours of programs in the integrated terminal; read through [`Theme::ansi_palette`].
    ansi: Option<AnsiPalette>,
    /// Default colours of the terminal panel (AC-10): the theme's own background, text and
    /// selection.
    pub terminal_fg: Color,
    pub terminal_bg: Color,
    /// Background of selected terminal text.
    pub terminal_selection: Color,
    /// Secondary text below `fg` and above `dim` in rank: picker notes, inactive tab folders.
    pub note: Style,
    /// Command marks in the terminal gutter (VS Code `terminalCommandDecoration.*`): a prompt
    /// whose command has not ended, one that ended with 0, one that failed. Each keeps 3:1 on
    /// `terminal_bg`.
    pub term_mark_default: Color,
    pub term_mark_success: Color,
    pub term_mark_error: Color,
    /// Backgrounds of added / removed lines in a diff (D8).
    pub diff_added_bg: Color,
    pub diff_removed_bg: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self::with_depth(ColorDepth::detect())
    }
}

impl Theme {
    /// The theme drawn at `depth`: true colour as designed, or the nearest xterm-256 tones.
    pub fn with_depth(depth: ColorDepth) -> Theme {
        palette::build(depth)
    }

    /// Style of a syntax class (M4). Foreground and modifiers only: it is drawn over the text
    /// background, the selection and find matches, which keep their own background.
    pub fn syntax(&self, capture: Capture) -> Style {
        self.captures[capture as usize]
    }

    /// Style of an explorer name of this kind (AC-F5): foreground only.
    pub fn explorer(&self, kind: ExplorerKind) -> Style {
        self.explorer_kinds[kind as usize]
    }

    /// Colour of the icon before the name of an explorer file of this kind.
    pub fn explorer_icon(&self, kind: ExplorerKind) -> Color {
        self.explorer_icons[kind as usize]
    }
}

/// The capture table from a style per class (`Other` is always plain text).
pub(crate) fn syntax_table(style: impl Fn(Capture) -> Style) -> [Style; Capture::ALL.len()] {
    let mut out = [Style::default(); Capture::ALL.len()];
    for c in Capture::ALL {
        if c != Capture::Other {
            out[c as usize] = style(c);
        }
    }
    out
}

/// How many colours the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorDepth {
    TrueColor,
    /// The xterm 256-colour palette.
    Indexed256,
}

/// Where the run's colour depth comes from: the native window (any colour) or the terminal
/// (`COLORTERM`, read once: the terminal does not change under us).
#[derive(Debug, Default)]
pub struct DepthSource {
    window: std::sync::atomic::AtomicBool,
    terminal: std::sync::OnceLock<ColorDepth>,
}

impl DepthSource {
    pub const fn new() -> Self {
        Self {
            window: std::sync::atomic::AtomicBool::new(false),
            terminal: std::sync::OnceLock::new(),
        }
    }

    /// `colorterm` gives `COLORTERM` the first time the terminal's depth is needed.
    pub fn get(&self, colorterm: impl FnOnce() -> Option<String>) -> ColorDepth {
        if self.window.load(std::sync::atomic::Ordering::SeqCst) {
            return ColorDepth::TrueColor;
        }
        *self
            .terminal
            .get_or_init(|| ColorDepth::from_colorterm(colorterm().as_deref()))
    }

    /// Whether the native window is drawing now.
    pub fn in_window(&self) -> bool {
        self.window.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// `true` while the native window draws; `false` when the app moves to the terminal.
    pub fn use_window(&self, window: bool) {
        self.window
            .store(window, std::sync::atomic::Ordering::SeqCst);
    }
}

static DEPTH: DepthSource = DepthSource::new();

impl ColorDepth {
    /// The window's true colour, or the terminal's depth.
    pub fn detect() -> ColorDepth {
        DEPTH.get(|| std::env::var("COLORTERM").ok())
    }

    /// The native window draws any colour, whatever `COLORTERM` the launcher had.
    pub fn use_true_color() {
        DEPTH.use_window(true);
    }

    /// Whether the native window is drawing (not the terminal UI).
    pub fn in_window() -> bool {
        DEPTH.in_window()
    }

    /// The window did not start: the terminal UI draws in the terminal's own depth.
    pub fn use_terminal_depth() {
        DEPTH.use_window(false);
    }

    pub fn from_colorterm(value: Option<&str>) -> ColorDepth {
        match value {
            Some(v) if v.eq_ignore_ascii_case("truecolor") || v.eq_ignore_ascii_case("24bit") => {
                ColorDepth::TrueColor
            }
            _ => ColorDepth::Indexed256,
        }
    }

    /// `0xRRGGBB` as a true colour, or its nearest xterm-256 index.
    pub fn color(self, rgb: u32) -> Color {
        let (r, g, b) = ((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        match self {
            ColorDepth::TrueColor => Color::Rgb(r, g, b),
            ColorDepth::Indexed256 => Color::Indexed(nearest_256(r, g, b)),
        }
    }
}

/// Component levels of the xterm 6x6x6 colour cube.
const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// RGB of an xterm-256 index in 16..=255 (the first 16 depend on the user's terminal theme).
pub(crate) fn indexed_rgb(i: u8) -> (u8, u8, u8) {
    if i >= 232 {
        let v = 8 + 10 * (i - 232);
        (v, v, v)
    } else {
        let n = usize::from(i.saturating_sub(16));
        (LEVELS[n / 36], LEVELS[n / 6 % 6], LEVELS[n % 6])
    }
}

/// RGB of a theme colour; terminal-defined colours (named, reset) have no known RGB.
pub(crate) fn to_rgb(c: Color) -> Option<(u8, u8, u8)> {
    match c {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        Color::Indexed(i) if i >= 16 => Some(indexed_rgb(i)),
        _ => None,
    }
}

/// WCAG relative luminance.
pub(crate) fn luminance((r, g, b): (u8, u8, u8)) -> f64 {
    let f = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
}

/// WCAG contrast ratio between two colours.
pub(crate) fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Nearest of the 6x6x6 cube and the grey ramp (indices 16..=255; the first 16 are left alone
/// because terminals let users redefine them).
fn nearest_256(r: u8, g: u8, b: u8) -> u8 {
    let dist = |a: (u8, u8, u8)| {
        let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).pow(2);
        d(a.0, r) + d(a.1, g) + d(a.2, b)
    };
    let level = |v: u8| {
        (0..6)
            .min_by_key(|&i| (i32::from(LEVELS[i]) - i32::from(v)).abs())
            .unwrap_or(0)
    };
    let (ci, cj, ck) = (level(r), level(g), level(b));
    let cube = (16 + 36 * ci + 6 * cj + ck) as u8;
    let cube_d = dist((LEVELS[ci], LEVELS[cj], LEVELS[ck]));
    let avg = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    let gi = (0..24u16)
        .min_by_key(|&i| (8 + 10 * i as i32 - avg as i32).abs())
        .unwrap_or(0);
    let gv = (8 + 10 * gi) as u8;
    if dist((gv, gv, gv)) < cube_d {
        (232 + gi) as u8
    } else {
        cube
    }
}

/// `rgb` as a colour that reads at `min` contrast on every surface in `on`: the palette value in
/// true colour, otherwise the nearest 256-colour index that does (the best-contrast index when
/// none does).
fn fit(depth: ColorDepth, rgb: u32, on: &[Color], min: f64) -> Color {
    let floors: Vec<(Color, f64)> = on.iter().map(|&c| (c, min)).collect();
    fit_floors(depth, rgb, &floors)
}

/// Floors of a syntax colour (M4): 4.5:1 on the editor background, 3:1 under the selection and
/// on a find match, where it stays drawn.
pub(crate) fn syntax_floors(bg: Color, selection: Color, found: Color) -> [(Color, f64); 3] {
    [(bg, 4.5), (selection, 3.0), (found, 3.0)]
}

/// [`fit`] with a floor per surface. The worst margin (ratio / floor) decides when no index
/// meets every floor.
pub(crate) fn fit_floors(depth: ColorDepth, rgb: u32, floors: &[(Color, f64)]) -> Color {
    if depth == ColorDepth::TrueColor {
        return depth.color(rgb);
    }
    let want = ((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    let surfaces: Vec<_> = floors
        .iter()
        .filter_map(|&(c, min)| to_rgb(c).map(|s| (s, min)))
        .collect();
    let worst = |i: u8| {
        surfaces
            .iter()
            .map(|&(s, min)| contrast(indexed_rgb(i), s) / min)
            .fold(f64::MAX, f64::min)
    };
    let min = 1.0;
    let dist = |i: u8| {
        let (r, g, b) = indexed_rgb(i);
        let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).pow(2);
        d(r, want.0) + d(g, want.1) + d(b, want.2)
    };
    let best = (16..=255u8)
        .filter(|&i| worst(i) >= min)
        .min_by_key(|&i| dist(i))
        .or_else(|| (16..=255u8).max_by(|&a, &b| worst(a).total_cmp(&worst(b))));
    Color::Indexed(best.unwrap_or(231))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Modifier;

    const BOTH: [ColorDepth; 2] = [ColorDepth::TrueColor, ColorDepth::Indexed256];

    /// The window draws true colour; the terminal UI it falls back to draws in the terminal's
    /// depth, read from `COLORTERM` once.
    #[test]
    fn a_window_draws_true_colour_and_its_terminal_fallback_the_terminal_depth() {
        let s = DepthSource::new();
        s.use_window(true);
        assert_eq!(s.get(|| None), ColorDepth::TrueColor, "window");
        s.use_window(false);
        assert_eq!(
            s.get(|| None),
            ColorDepth::Indexed256,
            "256-colour terminal"
        );
        assert_eq!(
            s.get(|| Some("truecolor".into())),
            ColorDepth::Indexed256,
            "read once"
        );

        let s = DepthSource::new();
        assert_eq!(s.get(|| Some("24bit".into())), ColorDepth::TrueColor);
    }

    fn rgb(c: Color) -> (u8, u8, u8) {
        to_rgb(c).unwrap_or_else(|| panic!("no rgb for {c:?}"))
    }

    fn ratio(a: Color, b: Color) -> f64 {
        contrast(rgb(a), rgb(b))
    }

    fn styles(t: &Theme) -> Vec<Style> {
        vec![
            t.text,
            t.gutter,
            t.gutter_current,
            t.selection,
            t.control,
            t.tab_bar,
            t.tab_active,
            t.tab_inactive,
            t.tab_modified,
            t.tab_warning,
            t.status,
            t.info,
            t.warning,
            t.error,
            t.dim,
            t.meter_track,
            t.popup,
            t.popup_border,
            t.input,
            t.button,
            t.button_selected,
            t.list_selected,
            t.find_match,
            t.word_match,
            t.bracket_match,
            t.indent_guide,
            t.indent_guide_active,
            t.matched,
            t.focus,
            t.sash,
            t.gutter_active,
            t.mode_term,
            t.note,
        ]
    }

    #[test]
    fn colorterm_decides_the_depth() {
        let d = ColorDepth::from_colorterm;
        assert_eq!(d(Some("truecolor")), ColorDepth::TrueColor);
        assert_eq!(d(Some("TrueColor")), ColorDepth::TrueColor);
        assert_eq!(d(Some("24bit")), ColorDepth::TrueColor);
        assert_eq!(d(Some("yes")), ColorDepth::Indexed256);
        assert_eq!(d(None), ColorDepth::Indexed256);
    }

    #[test]
    fn the_theme_paints_graphite_surfaces_and_one_blue_accent_in_true_colour() {
        let t = Theme::with_depth(ColorDepth::TrueColor);
        let c = |v: u32| Some(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
        assert_eq!(t.text.bg, c(0x1f1f1f));
        assert_eq!(t.text.fg, c(0xd0d4da));
        assert_eq!(t.tab_bar.bg, c(0x181818));
        assert_eq!(t.status.bg, c(0x181818));
        assert_eq!(t.popup.bg, c(0x262a31));
        assert_eq!(t.selection.bg, c(0x2c4462));
        let accent = c(0x5a9be6);
        for s in [
            t.info,
            t.popup_border,
            t.focus,
            t.gutter_active,
            t.git_modified,
        ] {
            assert_eq!(s.fg, accent);
        }
        assert_eq!(t.tab_active.fg, accent);
        assert_eq!(t.button_selected.bg, accent);
    }

    #[test]
    fn without_true_colour_only_indexed_colours_are_used() {
        let t = Theme::with_depth(ColorDepth::Indexed256);
        for s in styles(&t) {
            for c in [s.fg, s.bg].into_iter().flatten() {
                assert!(matches!(c, Color::Indexed(16..=255)), "{c:?}");
            }
        }
        // Pure cube corners and greys map exactly.
        assert_eq!(nearest_256(255, 255, 255), 231);
        assert_eq!(nearest_256(0, 0, 0), 16);
        assert_eq!(nearest_256(255, 0, 0), 196);
        // A middle cube level (135) and the table that pins the cube levels.
        assert_eq!(nearest_256(135, 95, 215), 98);
        assert_eq!(indexed_rgb(98), (135, 95, 215));
        assert_eq!(indexed_rgb(244), (128, 128, 128));
    }

    #[test]
    fn notice_levels_and_roles_are_distinct() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            assert_ne!(t.warning.fg, t.error.fg);
            assert_ne!(t.warning.fg, t.info.fg);
            assert_ne!(t.error.fg, t.info.fg);
            assert_ne!(t.ok.fg, t.error.fg);
            assert_ne!(t.selection.bg, t.list_selected.bg);
            assert_ne!(t.focus.fg, t.dim.fg);
        }
    }

    /// Every foreground-on-background pair the UI draws, with its floor: body text 4.5:1,
    /// dim and gutter text 3:1.
    fn pairs(t: &Theme) -> Vec<(&'static str, Color, Color, f64)> {
        let fg = |s: Style| s.fg.unwrap();
        let bg = |s: Style| s.bg.unwrap();
        let editor = bg(t.text);
        let mut v = vec![];
        for (name, surface) in [
            ("text/editor", editor),
            ("text/selection", bg(t.selection)),
            ("text/find_match", bg(t.find_match)),
            ("text/word_match", bg(t.word_match)),
            ("text/list_selected", bg(t.list_selected)),
            ("text/list_idle", bg(t.list_idle)),
            ("text/explorer_panel", t.panel_bg),
            ("text/popup", bg(t.popup)),
            ("text/bar", bg(t.status)),
        ] {
            v.push((name, fg(t.text), surface, 4.5));
        }
        v.push(("input", fg(t.input), bg(t.input), 4.5));
        v.push(("status", fg(t.status), bg(t.status), 4.5));
        v.push(("tab_active", fg(t.tab_active), bg(t.tab_active), 4.5));
        v.push(("tab_inactive", fg(t.tab_inactive), bg(t.tab_inactive), 4.5));
        for (name, s) in [
            ("info", t.info),
            ("warning", t.warning),
            ("error", t.error),
            ("ok", t.ok),
            ("tab_modified", t.tab_modified),
            ("tab_warning", t.tab_warning),
        ] {
            v.push((name, fg(s), editor, 4.5));
            v.push((name, fg(s), bg(t.tab_bar), 4.5));
        }
        v.push(("error/popup", fg(t.error), bg(t.popup), 4.5));
        v.push(("error/status", fg(t.error), bg(t.status), 4.5));
        for (name, s) in [("control", t.control), ("warning", t.warning)] {
            for surface in [bg(t.selection), bg(t.find_match)] {
                v.push((name, fg(s), surface, 4.5));
            }
        }
        for surface in [editor, bg(t.selection), bg(t.list_selected), bg(t.popup)] {
            v.push(("matched", fg(t.matched), surface, 4.5));
        }
        v.push(("button", fg(t.button), bg(t.popup), 4.5));
        v.push((
            "button_selected",
            fg(t.button_selected),
            bg(t.button_selected),
            4.5,
        ));
        v.push(("focus", fg(t.focus), editor, 4.5));
        // Not text: the sash must be seen on both surfaces it touches (3:1).
        // The explorer and terminal panel sit on the panel surface: its git tints, kind colours and
        // dim text keep the floors there.
        for (name, s) in [
            ("git_name_ok", t.git_name_ok),
            ("git_name_error", t.git_name_error),
        ] {
            v.push((name, fg(s), t.panel_bg, 4.5));
        }
        v.push(("dim/panel", fg(t.dim), t.panel_bg, 3.0));
        for (name, s) in [
            ("git_added/panel", t.git_added),
            ("git_modified/panel", t.git_modified),
            ("git_deleted/panel", t.git_deleted),
        ] {
            v.push((name, fg(s), t.panel_bg, 3.0));
        }
        for surface in [editor, bg(t.tab_bar), t.panel_bg] {
            v.push(("sash", fg(t.sash), surface, 3.0));
        }
        v.push(("gutter_active", fg(t.gutter_active), editor, 4.5));
        v.push(("mode_term", fg(t.mode_term), bg(t.mode_term), 4.5));
        for surface in [editor, bg(t.tab_bar), bg(t.popup)] {
            v.push(("note", fg(t.note), surface, 4.5));
        }
        v.push(("popup_border", fg(t.popup_border), bg(t.popup), 4.5));
        for (name, surface) in [
            ("dim/editor", editor),
            ("dim/selection", bg(t.selection)),
            ("dim/list_selected", bg(t.list_selected)),
            ("dim/list_idle", bg(t.list_idle)),
            ("dim/popup", bg(t.popup)),
            ("dim/status", bg(t.status)),
            ("dim/tab_bar", bg(t.tab_bar)),
        ] {
            v.push((name, fg(t.dim), surface, 3.0));
        }
        v.push(("gutter", fg(t.gutter), editor, 3.0));
        v.push((
            "bracket_match",
            fg(t.bracket_match),
            bg(t.bracket_match),
            4.5,
        ));
        v.push(("bracket_match/box", bg(t.bracket_match), editor, 3.0));
        for surface in [editor] {
            v.push(("indent_guide", fg(t.indent_guide), surface, 3.0));
            v.push((
                "indent_guide_active",
                fg(t.indent_guide_active),
                surface,
                4.5,
            ));
        }
        v.push(("gutter_current", fg(t.gutter_current), editor, 3.0));
        // Gutter marks are thin bars: non-text contrast (3:1), like the line numbers.
        for (name, s) in [
            ("git_added", t.git_added),
            ("git_modified", t.git_modified),
            ("git_deleted", t.git_deleted),
            ("git_blame", t.git_blame),
        ] {
            v.push((name, fg(s), editor, 3.0));
        }
        v
    }

    #[test]
    fn contrast_meets_the_floor_in_both_depths() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            for (name, f, b, floor) in pairs(&t) {
                assert!(
                    ratio(f, b) >= floor,
                    "{depth:?} {name}: {f:?} on {b:?} is {:.2}",
                    ratio(f, b)
                );
            }
        }
    }

    /// Explorer names share the text colour; only generated and hidden rows are dim (hidden
    /// italic), and the dim tone reads on the explorer and selection backgrounds.
    #[test]
    fn explorer_kinds_share_the_text_colour_and_the_dim_ones_read() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let (bg, sel) = (t.text.bg.unwrap(), t.selection.bg.unwrap());
            for k in ExplorerKind::ALL {
                let s = t.explorer(k);
                let dim = matches!(k, ExplorerKind::Generated | ExplorerKind::Hidden);
                if dim {
                    assert_eq!(s.fg, t.dim.fg, "{depth:?} {k:?}");
                    assert!(ratio(s.fg.unwrap(), bg) >= 4.5, "{depth:?} {k:?} on bg");
                    assert!(ratio(s.fg.unwrap(), sel) >= 3.0, "{depth:?} {k:?} on sel");
                } else {
                    assert_eq!(s.fg, t.text.fg, "{depth:?} {k:?}");
                }
                assert_eq!(
                    s.add_modifier.contains(Modifier::ITALIC),
                    k == ExplorerKind::Hidden,
                    "{k:?}"
                );
            }
        }
    }

    #[test]
    fn explorer_ssh_section_colours_read_on_the_explorer_background() {
        // State glyphs and status lines of the SSH section (`ok`, `warning`, `error`) are text on
        // the explorer background; the cursor row drops the glyph colour, so only `bg` counts.
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let bg = t.text.bg.unwrap();
            for (name, s, floor) in [
                ("ok", t.ok, 4.5),
                ("warning", t.warning, 4.5),
                ("error", t.error, 4.5),
                ("dim", t.dim, 3.0),
                ("text", t.text, 4.5),
            ] {
                let f = s.fg.unwrap();
                assert!(
                    ratio(f, bg) >= floor,
                    "{depth:?} {name} on the explorer: {:.2}",
                    ratio(f, bg)
                );
            }
        }
    }

    #[test]
    fn explorer_git_tints_read_on_the_explorer_and_under_the_selection() {
        // File names tinted by git status (X1) are names: 4.5:1 on the explorer, 3:1 on the
        // selection of an unfocused cursor or selected row; the dim badge 3:1 on both.
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let (bg, sel) = (t.text.bg.unwrap(), t.selection.bg.unwrap());
            for (name, s, floor) in [
                ("git_name_ok", t.git_name_ok, 4.5),
                ("warning", t.warning, 4.5),
                ("git_name_error", t.git_name_error, 4.5),
                ("dim", t.dim, 3.0),
            ] {
                let f = s.fg.unwrap();
                assert!(ratio(f, bg) >= floor, "{depth:?} {name} on the explorer");
                assert!(ratio(f, sel) >= 3.0, "{depth:?} {name} on the selection");
            }
        }
    }

    /// Icon tones are marks (3:1) on the panel, the editor and every selected-row background:
    /// the accent of a focused list and the grey of an idle one.
    #[test]
    fn explorer_icon_tones_hold_3_to_1_on_every_row_background() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let surfaces = [
                ("panel", t.panel_bg),
                ("editor", t.text.bg.unwrap()),
                ("selection", t.selection.bg.unwrap()),
                ("accent", t.list_selected.bg.unwrap()),
                ("grey", t.list_idle.bg.unwrap()),
            ];
            for k in ExplorerKind::ALL {
                let tone = t.explorer_icon(k);
                for (name, bg) in surfaces {
                    assert!(
                        ratio(tone, bg) >= 3.0,
                        "{depth:?} {k:?} on {name}: {:.2}",
                        ratio(tone, bg)
                    );
                }
            }
            let hues: std::collections::HashSet<_> = ExplorerKind::ALL
                .iter()
                .map(|k| format!("{:?}", t.explorer_icon(*k)))
                .collect();
            assert!(hues.len() >= 6, "{depth:?}: {} tones", hues.len());
        }
    }

    #[test]
    fn surfaces_and_roles_stay_distinguishable_in_both_depths() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let bg = t.text.bg.unwrap();
            for (name, s) in [
                ("bar", t.tab_bar.bg.unwrap()),
                ("popup", t.popup.bg.unwrap()),
                ("selection", t.selection.bg.unwrap()),
                ("list_selected", t.list_selected.bg.unwrap()),
            ] {
                assert!(ratio(s, bg) >= 1.05, "{depth:?} {name} vs bg");
            }
            assert!(ratio(t.popup.bg.unwrap(), t.tab_bar.bg.unwrap()) >= 1.1);
            assert!(ratio(t.input.bg.unwrap(), t.popup.bg.unwrap()) >= 1.05);
            // The palette input and the selected row sit next to each other.
            let (input, picked) = (t.input.bg.unwrap(), t.list_selected.bg.unwrap());
            assert!(
                ratio(input, picked) >= 1.6,
                "{depth:?} {:.2}",
                ratio(input, picked)
            );
            assert_ne!(t.selection.bg, t.list_selected.bg);
        }
    }

    /// The terminal's command marks keep the 3:1 non-text floor on the terminal background in
    /// both depths, stay three different colours, and in true colour are VS Code's dark
    /// `terminalCommandDecoration` success / error values.
    #[test]
    fn terminal_command_marks_keep_the_non_text_floor() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let marks = [t.term_mark_default, t.term_mark_success, t.term_mark_error];
            for c in marks {
                let r = ratio(c, t.terminal_bg);
                assert!(r >= 3.0, "{depth:?} {c:?} {r:.2}");
            }
            let distinct: std::collections::HashSet<_> = marks.iter().collect();
            assert_eq!(distinct.len(), 3, "{depth:?} {marks:?}");
        }
        let t = Theme::with_depth(ColorDepth::TrueColor);
        assert_eq!(t.term_mark_success, Color::Rgb(0x1b, 0x81, 0xa8));
        assert_eq!(t.term_mark_error, Color::Rgb(0xf1, 0x4c, 0x4c));
        // White over the background, lifted from VS Code's 25 % only as far as the floor needs.
        assert!(ratio(t.term_mark_default, t.terminal_bg) < 3.2);
    }

    /// The panel takes the theme's own background, text and selection; the text reads on the
    /// background and the 16 ANSI colours read on it.
    #[test]
    fn terminal_panel_follows_the_theme() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let p = t.ansi_palette().expect("terminal palette");
            assert_eq!((p.bg, p.fg), (t.terminal_bg, t.terminal_fg));
            assert_eq!(Some(t.terminal_selection), t.selection.bg);
            assert_eq!(t.terminal_bg, t.panel_bg);
            assert_eq!(Some(t.terminal_bg), t.tab_bar.bg);
            assert_eq!(Some(t.terminal_fg), t.text.fg);
            let (fg, bg) = (rgb(t.terminal_fg), rgb(t.terminal_bg));
            assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}");
            let sel = rgb(t.terminal_selection);
            assert!(contrast(sel, bg) >= 1.1, "selection {sel:?} on {bg:?}");
            assert!(contrast(fg, sel) >= 3.0, "text on selection");
            for i in 0..8 {
                assert_ne!(p.colors[i], p.colors[i + 8], "ANSI {i} and its bright one");
            }
            for (i, c) in p.colors.iter().enumerate().skip(1) {
                assert!(ratio(*c, p.bg) >= 4.5, "ANSI {i} {c:?} on {:?}", p.bg);
            }
            // True colour keeps all 16 apart; the 256-colour cube may merge a bright tone
            // with its normal one.
            let distinct: std::collections::HashSet<_> = p.colors.iter().collect();
            let all = matches!(p.colors[0], Color::Rgb(..));
            assert!(
                distinct.len() >= if all { 16 } else { 12 },
                "{:?}",
                p.colors
            );
        }
    }

    /// Only the colours that fail 4.5:1 on the terminal background differ from the VS Code
    /// Dark+ terminal values; the others are drawn as given. Bold takes the bright pair.
    #[test]
    fn ansi_colours_keep_their_values_unless_they_fail_contrast() {
        let t = Theme::with_depth(ColorDepth::TrueColor);
        let p = t.ansi_palette().unwrap();
        let bg = rgb(p.bg);
        let mut kept = 0;
        for (i, want) in super::palette::ANSI.iter().enumerate() {
            let given = (want >> 16 & 0xff, want >> 8 & 0xff, want & 0xff);
            let given = (given.0 as u8, given.1 as u8, given.2 as u8);
            if contrast(given, bg) >= 4.5 && i != 15 {
                assert_eq!(rgb(p.colors[i]), given, "ANSI {i} is fitted but passes");
                kept += 1;
            }
        }
        assert!(kept >= 10, "only {kept} colours kept their value");
        for i in 0..8u8 {
            assert_eq!(p.bold_colour(i), p.colors[usize::from(i) + 8]);
        }
        assert_eq!(p.bold_colour(9), p.colors[9]);
    }

    /// Colour 0 keeps its black (exempt from the 4.5:1 floor, as in VS Code) and is clearly darker
    /// than bright black; the other colours keep their hue and stay about as saturated as the
    /// values they are lifted from, so a lifted red stays red and not salmon.
    #[test]
    fn lifted_ansi_colours_stay_saturated_and_black_stays_apart() {
        {
            let t = Theme::with_depth(ColorDepth::TrueColor);
            let p = t.ansi_palette().unwrap();
            assert_eq!(rgb(p.colors[0]), (0, 0, 0));
            assert!(
                contrast(rgb(p.colors[8]), rgb(p.colors[0])) >= 3.0,
                "black and bright black: {:?} {:?}",
                p.colors[0],
                p.colors[8]
            );
            for i in (1..7).chain(9..15) {
                let want = super::palette::ANSI[i];
                let (h0, s0, _) = super::ansi::to_hsl(want);
                let c = rgb(p.colors[i]);
                let (h, s, _) = super::ansi::to_hsl(
                    u32::from(c.0) << 16 | u32::from(c.1) << 8 | u32::from(c.2),
                );
                assert!((h - h0).abs() < 0.02, "ANSI {i} hue {h0:.3} -> {h:.3}");
                assert!(s >= s0 * 0.85, "ANSI {i} saturation {s0:.2} -> {s:.2}");
            }
        }
    }

    /// The TERM badge is told apart from the bar.
    #[test]
    fn the_term_badge_has_its_own_colours() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let badges = [t.mode_term];
            for (i, a) in badges.iter().enumerate() {
                assert!(a.bg.is_some() && a.fg.is_some(), "{a:?}");
                assert_ne!(a.fg, a.bg);
                assert_ne!(a.bg, t.status.bg, "{depth:?} badge {i} vs the bar");
                for b in &badges[i + 1..] {
                    assert_ne!(a.bg, b.bg, "{depth:?}");
                }
            }
        }
    }

    /// Syntax classes that paint a colour of their own (`Other` keeps the text colour).
    fn coloured_captures() -> impl Iterator<Item = Capture> {
        Capture::ALL.into_iter().filter(|&c| c != Capture::Other)
    }

    #[test]
    fn the_main_capture_classes_are_coloured_apart() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            let fg = |c| t.syntax(c).fg;
            for c in coloured_captures() {
                assert!(fg(c).is_some(), "{depth:?}: {c:?} has no colour");
            }
            assert_ne!(fg(Capture::Keyword), fg(Capture::String), "{depth:?}");
            assert_ne!(fg(Capture::Keyword), fg(Capture::Comment), "{depth:?}");
            assert_ne!(fg(Capture::String), fg(Capture::Comment), "{depth:?}");
            assert_ne!(fg(Capture::Function), fg(Capture::Keyword), "{depth:?}");
            // None of them is the plain text colour, or the class would not show (Property:
            // json keys, CSS properties).
            for c in [
                Capture::Keyword,
                Capture::String,
                Capture::Comment,
                Capture::Property,
            ] {
                assert_ne!(fg(c), t.text.fg, "{depth:?} {c:?}");
            }
            // Other keeps the text style: unknown captures stay plain.
            assert_eq!(t.syntax(Capture::Other), Style::default(), "{depth:?}");
            assert!(
                t.syntax(Capture::Comment)
                    .add_modifier
                    .contains(Modifier::ITALIC)
            );
        }
    }

    /// Syntax uses at most six hues in true colour: no more than six distinct colours across
    /// the classes beyond the neutral punctuation tone.
    #[test]
    fn syntax_stays_within_six_hues() {
        let t = Theme::with_depth(ColorDepth::TrueColor);
        let mut hues: Vec<_> = coloured_captures().map(|c| t.syntax(c).fg).collect();
        hues.sort_by_key(|c| format!("{c:?}"));
        hues.dedup();
        assert!(hues.len() <= 7, "{hues:?}");
    }

    /// Syntax colours read on the editor (4.5:1) and stay readable under the selection and a
    /// find match (3:1), in both colour depths.
    #[test]
    fn syntax_colours_meet_the_floor_on_editor_selection_and_find_match() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            for c in coloured_captures() {
                let fg = t.syntax(c).fg.unwrap();
                for (surface, bg, floor) in [
                    ("editor", t.text.bg.unwrap(), 4.5),
                    ("selection", t.selection.bg.unwrap(), 3.0),
                    ("find_match", t.find_match.bg.unwrap(), 3.0),
                    ("word_match", t.word_match.bg.unwrap(), 3.0),
                ] {
                    assert!(
                        ratio(fg, bg) >= floor,
                        "{depth:?} {c:?} on {surface}: {fg:?} on {bg:?} is {:.2}",
                        ratio(fg, bg)
                    );
                }
                if depth == ColorDepth::Indexed256 {
                    assert!(matches!(fg, Color::Indexed(16..=255)), "{c:?}");
                }
            }
        }
    }

    fn spread(c: Color) -> i32 {
        let (r, g, b) = rgb(c);
        let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
        r.max(g).max(b) - r.min(g).min(b)
    }

    fn blue_dominant(c: Color) -> bool {
        let (r, g, b) = rgb(c);
        b >= r.saturating_add(30) && b >= g.saturating_add(30)
    }

    /// In 256-colour mode text, dim text and the surfaces stay neutral grey, and the selection and
    /// the accent stay blue: the contrast fitting must not drift hues (D-UI3-2).
    #[test]
    fn the_256_colour_palette_keeps_neutral_greys_and_a_blue_accent() {
        let t = Theme::with_depth(ColorDepth::Indexed256);
        let neutral = [
            ("text fg", t.text.fg),
            ("text bg", t.text.bg),
            ("dim", t.dim.fg),
            ("tab_inactive", t.tab_inactive.fg),
            ("bar", t.tab_bar.bg),
            ("popup", t.popup.bg),
            ("input", t.input.bg),
            ("tab_active bg", t.tab_active.bg),
        ];
        for (name, c) in neutral {
            let c = c.unwrap();
            assert!(
                spread(c) <= 20,
                "{name} drifted from grey: {c:?} {:?}",
                rgb(c)
            );
        }
        let blue = [
            ("selection", t.selection.bg),
            ("list_selected", t.list_selected.bg),
            ("accent", t.info.fg),
            ("button_selected", t.button_selected.bg),
        ];
        for (name, c) in blue {
            let c = c.unwrap();
            assert!(blue_dominant(c), "{name} is not blue: {c:?} {:?}", rgb(c));
        }
    }

    /// The status bar badges use the one accent or neutral tones, never a second hue.
    #[test]
    fn mode_badges_use_the_accent_or_neutral_tones_only() {
        for depth in BOTH {
            let t = Theme::with_depth(depth);
            for (name, s) in [("term", t.mode_term)] {
                let bg = s.bg.unwrap();
                assert!(
                    spread(bg) <= 20 || blue_dominant(bg),
                    "{depth:?} {name} badge {bg:?} {:?}",
                    rgb(bg)
                );
            }
        }
    }
}
