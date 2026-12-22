//! A media tab in the editor area: the picture in the middle, one dim info line on the last row,
//! or one plain line while there is no picture. The window draws the pixels over blank cells
//! ([`crate::media::Placed`]); a terminal gets half blocks.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Span;
use vr_media::Kind;

use super::tabs::truncate;
use crate::app::App;
use crate::media::{self, Pixels, Placed};
use crate::theme::{ColorDepth, Theme, to_rgb};

type Rgb = (u8, u8, u8);

/// Samples per axis for one half block of a shrunk picture.
const SAMPLES: u32 = 4;

/// The two quiet colours behind transparent pixels.
fn checker(theme: &Theme) -> Option<(Rgb, Rgb)> {
    Some((to_rgb(theme.text.bg?)?, to_rgb(theme.panel_bg)?))
}

pub fn render(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    if area.is_empty() {
        return;
    }
    let i = app.active;
    // A single row is the info line's.
    let picture = Rect {
        height: area.height - 1,
        ..area
    };
    let (w, h) = media::cell_px(app);
    let px = (u32::from(picture.width) * w, u32::from(picture.height) * h);
    media::ensure(app, i, px);
    let buf = frame.buffer_mut();
    let room = usize::from(area.width - 1);
    let text = truncate(&media::info(app, i), room);
    buf.set_stringn(area.x + 1, area.bottom() - 1, text, room, theme.dim);
    if picture.is_empty() {
        return;
    }
    if media::tab(app, i).is_some_and(|t| t.kind == Kind::Video) {
        return video(buf, picture, app, i, theme);
    }
    let Some((pixels, offset, size)) = media::placement(app, i) else {
        return centred(buf, picture, &media::message(app, i), theme.dim);
    };
    if media::in_window(app) {
        app.media.placed = Some(Placed {
            pixels,
            area: picture,
            offset,
            size,
            checker: checker(theme),
        });
        return;
    }
    half_blocks(buf, picture, &pixels, offset, size, theme);
}

/// A video's tab: its name (its size is in the info line).
fn video(buf: &mut Buffer, area: Rect, app: &App, i: usize, theme: &Theme) {
    let name = app.docs[i]
        .path
        .as_deref()
        .and_then(|p| p.file_name())
        .map(|n| super::safe_text::sanitize(&n.to_string_lossy()))
        .unwrap_or_default();
    centred(buf, area, &name, theme.text);
}

fn centred(buf: &mut Buffer, area: Rect, text: &str, style: Style) {
    let room = usize::from(area.width);
    let text = truncate(text, room);
    let used = Span::raw(text.as_str()).width().min(room) as u16;
    let x = area.x + (area.width - used) / 2;
    buf.set_stringn(x, area.y + area.height / 2, text, room, style);
}

/// The picture in cells of two half blocks each, in the theme's colour depth.
fn half_blocks(
    buf: &mut Buffer,
    area: Rect,
    pixels: &Pixels,
    offset: (i32, i32),
    size: (u32, u32),
    theme: &Theme,
) {
    let back = theme.text.bg.unwrap_or(Color::Reset);
    let depth = if matches!(back, Color::Rgb(..)) {
        ColorDepth::TrueColor
    } else {
        ColorDepth::Indexed256
    };
    let (one, other) = checker(theme).unwrap_or_default();
    for y in 0..area.height {
        for x in 0..area.width {
            let square = if (x / 2 + y) % 2 == 0 { one } else { other };
            let half = |n: i32| {
                let dx = i32::from(x).checked_sub(offset.0)?;
                let dy = (i32::from(y) * 2 + n).checked_sub(offset.1)?;
                let (dx, dy) = (u32::try_from(dx).ok()?, u32::try_from(dy).ok()?);
                if dx >= size.0 || dy >= size.1 {
                    return None;
                }
                let (r, g, b) = sample(pixels, (dx, dy), size, square);
                Some(depth.color((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)))
            };
            let (top, bottom) = (half(0), half(1));
            // The half outside the picture is the cell's background, never its foreground:
            // `Reset` there is the text's colour.
            let (symbol, fg, bg) = match (top, bottom) {
                (None, None) => continue,
                (None, Some(b)) => ("▄", b, back),
                (Some(t), b) => ("▀", t, b.unwrap_or(back)),
            };
            buf[(area.x + x, area.y + y)]
                .set_symbol(symbol)
                .set_style(Style::new().fg(fg).bg(bg));
        }
    }
}

/// The colour of drawn pixel `at` of a picture drawn at `size`, over `back`: the average of a few
/// source pixels when it is shrunk, the nearest one else.
fn sample(p: &Pixels, at: (u32, u32), size: (u32, u32), back: Rgb) -> Rgb {
    let axis = |at: u32, drawn: u32, own: u32| {
        let k = f64::from(own) / f64::from(drawn);
        let n = (k.ceil() as u32).clamp(1, SAMPLES);
        (0..n).map(move |s| {
            let pos = (f64::from(at) + (f64::from(s) + 0.5) / f64::from(n)) * k;
            (pos as u32).min(own - 1)
        })
    };
    let (mut sum, mut alpha, mut count) = ([0u32; 3], 0u32, 0u32);
    for sy in axis(at.1, size.1, p.height) {
        for sx in axis(at.0, size.0, p.width) {
            let o = (sy as usize * p.width as usize + sx as usize) * 4;
            let Some(px) = p.rgba.get(o..o + 4) else {
                continue;
            };
            let a = u32::from(px[3]);
            for (s, c) in sum.iter_mut().zip(px) {
                *s += u32::from(*c) * a;
            }
            alpha += a;
            count += 1;
        }
    }
    let full = count.max(1) * 255;
    let mix = |s: u32, b: u8| ((s + u32::from(b) * (full - alpha) + full / 2) / full) as u8;
    (
        mix(sum[0], back.0),
        mix(sum[1], back.1),
        mix(sum[2], back.2),
    )
}
