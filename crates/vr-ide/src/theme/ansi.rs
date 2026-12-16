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

/// Lowest contrast an ANSI colour keeps against the panel background. Colour 0 (black) is
/// exempt: programs use it as a background, and it must stay apart from bright black.
const ANSI_FLOOR: f64 = 4.5;

/// Hue, saturation and lightness (each 0–1, hue in turns) of `rgb`.
pub(super) fn to_hsl(rgb: u32) -> (f64, f64, f64) {
    let [r, g, b] = [rgb >> 16 & 0xff, rgb >> 8 & 0xff, rgb & 0xff].map(|v| f64::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

/// The colour with hue `h`, saturation `s` and lightness `l`, as 0xRRGGBB.
fn from_hsl(h: f64, s: f64, l: f64) -> u32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h * 6.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h * 6.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    byte(r) << 16 | byte(g) << 8 | byte(b)
}

/// `rgb` made just light enough, keeping its hue and saturation, that at `depth` it reads at
/// `ANSI_FLOOR` on `bg` and is not `apart_from` (a bright colour must not snap onto its normal
/// one). A colour that already passes is returned as it is.
fn readable(depth: ColorDepth, rgb: u32, bg: (u8, u8, u8), apart_from: Option<Color>) -> Color {
    let (h, s, l) = to_hsl(rgb);
    for step in 0..=50 {
        let lifted = l + (1.0 - l) * f64::from(step) / 50.0;
        let c = depth.color(if step == 0 {
            rgb
        } else {
            from_hsl(h, s, lifted)
        });
        if Some(c) != apart_from && to_rgb(c).is_some_and(|c| contrast(c, bg) >= ANSI_FLOOR) {
            return c;
        }
    }
    depth.color(0xff_ffff)
}

/// Builds a palette: `fg` / `bg` are the panel's default colours (already fitted to the depth);
/// each ANSI colour is converted for the depth and lightened until it reads on `bg`.
pub(super) fn palette(depth: ColorDepth, fg: Color, bg: Color, table: &[u32; 16]) -> AnsiPalette {
    let colors = match to_rgb(bg) {
        Some(under) => {
            let mut out = table.map(|rgb| readable(depth, rgb, under, None));
            out[0] = depth.color(table[0]);
            for i in 8..16 {
                out[i] = readable(depth, table[i], under, Some(out[i - 8]));
            }
            out
        }
        None => table.map(|rgb| depth.color(rgb)),
    };
    AnsiPalette { fg, bg, colors }
}
