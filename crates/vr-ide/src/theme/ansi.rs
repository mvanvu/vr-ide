//! The colours a program in the integrated terminal (M5) sees: the 16 ANSI colours and the
//! default foreground / background. Both panels (terminal and AI, AC-10) take the active IDE
//! theme's own background, text and selection; each theme brings an ANSI table that is
//! fitted to that background (`readable`), so programs match the editor and stay legible in
//! light and dark themes alike.

use ratatui::style::Color;

use super::{ColorDepth, Theme, contrast, to_rgb};

/// ANSI colours 0–15 plus the terminal's default foreground and background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnsiPalette {
    pub fg: Color,
    pub bg: Color,
    /// black, red, green, yellow, blue, magenta, cyan, white, then the bright eight.
    pub colors: [Color; 16],
}

impl Theme {
    /// The theme's terminal palette: every built-in theme has one; `None` (tests only) leaves
    /// programs' colours to the host terminal.
    pub fn ansi_palette(&self) -> Option<&AnsiPalette> {
        self.ansi.as_ref()
    }
}

/// ANSI table of `dark`: tones for a dark panel; checked against the window's dark palette in the tests.
pub(super) const NEUTRAL_ANSI: [u32; 16] = [
    0x767676, 0xff5f5f, 0x5fd75f, 0xd7d75f, 0x5f87ff, 0xd75fd7, 0x5fd7d7, 0xd0d0d0, //
    0x8a8a8a, 0xff8787, 0x87ff87, 0xffff87, 0x87afff, 0xff87ff, 0x87ffff, 0xffffff,
];

/// ANSI table of `light` for the window's white background (3:1 or more on it): the same hues in
/// darker tones, each bright one a visibly different step from its normal one; the greys run
/// black, bright black, white, bright white from dark to light.
pub(super) const LIGHT_ANSI: [u32; 16] = [
    0x3a3a3a, 0xaf0000, 0x005f00, 0x875f00, 0x0000d7, 0x870087, 0x005f87, 0x808080, //
    0x6c6c6c, 0xd70000, 0x008700, 0xaf8700, 0x005fff, 0xd700d7, 0x0087af, 0x949494,
];

/// Lowest contrast an ANSI colour keeps against the panel background.
const ANSI_FLOOR: f64 = 3.0;

/// `rgb` mixed toward `toward` just far enough that, at `depth`, it reads at `ANSI_FLOOR` on `bg`
/// and is not `apart_from` (a bright colour must not snap onto its normal one).
fn readable(
    depth: ColorDepth,
    rgb: u32,
    toward: (u8, u8, u8),
    bg: (u8, u8, u8),
    apart_from: Option<Color>,
) -> Color {
    let part = |v: u32, to: u8, t: u32| (v * (20 - t) + u32::from(to) * t) / 20;
    for t in 0..=20 {
        let mixed = part(rgb >> 16 & 0xff, toward.0, t) << 16
            | part(rgb >> 8 & 0xff, toward.1, t) << 8
            | part(rgb & 0xff, toward.2, t);
        let c = depth.color(mixed);
        if Some(c) != apart_from && to_rgb(c).is_some_and(|c| contrast(c, bg) >= ANSI_FLOOR) {
            return c;
        }
    }
    depth.color(u32::from(toward.0) << 16 | u32::from(toward.1) << 8 | u32::from(toward.2))
}

/// Builds a palette: `fg` / `bg` are the panel's default colours (already fitted to the depth);
/// each ANSI colour is converted for the depth and moved toward `fg` until it reads on `bg`.
pub(super) fn palette(depth: ColorDepth, fg: Color, bg: Color, table: &[u32; 16]) -> AnsiPalette {
    let colors = match (to_rgb(fg), to_rgb(bg)) {
        (Some(toward), Some(under)) => {
            let mut out = table.map(|rgb| readable(depth, rgb, toward, under, None));
            for i in 8..16 {
                out[i] = readable(depth, table[i], toward, under, Some(out[i - 8]));
            }
            out
        }
        _ => table.map(|rgb| depth.color(rgb)),
    };
    AnsiPalette { fg, bg, colors }
}

/// SynthWave '84 tones from the theme's own palette.
pub(super) const SYNTHWAVE_ANSI: [u32; 16] = [
    0x5a4a82, 0xff6e7f, 0x72f1b8, 0xffe66d, 0x82aaff, 0xff7edb, 0x2de2e6, 0xe0d6f0, //
    0x8068b0, 0xff8a96, 0x9cf6cf, 0xfff09a, 0xa9c4ff, 0xffa3e6, 0x7ef0f2, 0xffffff,
];

/// The published Dracula terminal colours.
pub(super) const DRACULA_ANSI: [u32; 16] = [
    0x44475a, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2, //
    0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
];
