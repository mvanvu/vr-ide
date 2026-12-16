//! The colours a program in the integrated terminal (M5) sees: the 16 ANSI colours and the
//! default foreground / background. The terminal panel takes the active IDE
//! theme's own background, text and selection; the theme's ANSI table is
//! fitted to that background (`readable`), so programs match the editor and stay legible.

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
    /// The theme's terminal palette: the theme has one; `None` (tests only) leaves
    /// programs' colours to the host terminal.
    pub fn ansi_palette(&self) -> Option<&AnsiPalette> {
        self.ansi.as_ref()
    }
}

impl AnsiPalette {
    /// The colour bold text draws in: the bright pair of a base colour (0–7); anything else
    /// stays as it is.
    pub fn bold_colour(&self, index: u8) -> Color {
        let i = usize::from(index);
        self.colors[if i < 8 { i + 8 } else { i.min(15) }]
    }
}

/// Lowest contrast an ANSI colour keeps against the panel background.
const ANSI_FLOOR: f64 = 4.5;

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
