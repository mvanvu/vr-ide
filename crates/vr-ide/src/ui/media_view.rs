//! A media tab in the editor area: the picture in the middle, one dim info line on the last row,
//! or one plain line while there is no picture. A video has the link to the desktop's player below
//! its cover. The window draws the pixels over blank cells ([`crate::media::Placed`]); a terminal
//! gets half blocks.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use vr_media::Kind;

use super::tabs::truncate;
use crate::app::App;
use crate::commands::file::OPEN_AS_TEXT;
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
    let video = media::tab(app, i).is_some_and(|t| t.kind == Kind::Video);
    app.media.play_at.clear();
    // A single row is the info line's; a video's link has the row above it, below a blank one.
    let picture = Rect {
        height: area.height.saturating_sub(if video { 3 } else { 1 }),
        ..area
    };
    let (w, h) = media::cell_px(app);
    // A video loads without room for its cover too: its text says how that went.
    let tall = picture.height.max(u16::from(video));
    let px = (u32::from(picture.width) * w, u32::from(tall) * h);
    media::ensure(app, i, px);
    let buf = frame.buffer_mut();
    info_line(buf, area, app, i, theme);
    let placed = media::placement(app, i).filter(|_| !picture.is_empty());
    if video {
        let rows = Rect {
            height: area.height - 1,
            ..area
        };
        let cover = placed
            .as_ref()
            .map(|(_, offset, size)| cells(picture, *offset, *size, (w, h)));
        video_lines(buf, rows, cover, app, i, theme);
    }
    let Some((pixels, offset, size)) = placed else {
        if !video && !picture.is_empty() {
            centred(buf, picture, &media::message(app, i), theme.dim);
        }
        return;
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

/// The last row of `area`: what is known of the file, then an SVG's label that opens its text.
/// The label keeps its cells in a narrow window, the rest is cut first.
fn info_line(buf: &mut Buffer, area: Rect, app: &mut App, i: usize, theme: &Theme) {
    const GAP: &str = " · ";
    let y = area.bottom() - 1;
    let mut x = area.x + 1;
    let room = usize::from(area.width - 1);
    let info = media::info(app, i);
    app.media.text_at = Rect::default();
    if !media::svg_picture(app, i) {
        buf.set_stringn(x, y, truncate(&info, room), room, theme.dim);
        return;
    }
    let width = |s: &str| Span::raw(s).width();
    let label = truncate(app.cmd_title(&OPEN_AS_TEXT), room);
    let info = truncate(&info, room.saturating_sub(width(&label) + width(GAP)));
    if !info.is_empty() {
        (x, _) = buf.set_stringn(x, y, info + GAP, room, theme.dim);
    }
    let style = theme.focus.add_modifier(Modifier::UNDERLINED);
    buf.set_stringn(x, y, &label, room, style);
    app.media.text_at = Rect::new(x, y, width(&label) as u16, 1);
}

/// The cells of `area` a picture drawn at `offset` with `size` (device pixels) touches, in cells
/// of `cell` device pixels.
fn cells(area: Rect, offset: (i32, i32), size: (u32, u32), cell: (u32, u32)) -> Rect {
    let axis = |at: u16, room: u16, off: i32, len: u32, cell: u32| {
        let from = off.max(0) as u32;
        let first = (from / cell).min(room.into());
        let end = (from + len).div_ceil(cell).min(room.into());
        (at + first as u16, (end - first) as u16)
    };
    let (x, width) = axis(area.x, area.width, offset.0, size.0, cell.0);
    let (y, height) = axis(area.y, area.height, offset.1, size.1, cell.1);
    Rect::new(x, y, width, height)
}

/// The text of a video's tab: the link in the last row below the cover; without a cover the name,
/// what there is to say and the link, in the middle. Notes where a click opens the player.
fn video_lines(
    buf: &mut Buffer,
    area: Rect,
    cover: Option<Rect>,
    app: &mut App,
    i: usize,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }
    let row = |y: u16| Rect {
        y,
        height: 1,
        ..area
    };
    let (playable, opening) =
        media::tab(app, i).map_or((false, false), |t| (t.playable(), t.opening()));
    let mut lines = Vec::new();
    if cover.is_none() {
        let name = app.docs[i]
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| super::safe_text::sanitize(&n.to_string_lossy()))
            .unwrap_or_default();
        lines.push((name, theme.text));
        lines.push((media::message(app, i), theme.dim));
        lines.retain(|(text, _)| !text.is_empty());
    }
    if opening {
        lines.push((app.t("media.opening").to_string(), theme.dim));
    } else if playable {
        let style = theme.focus.add_modifier(Modifier::UNDERLINED);
        lines.push((app.t("media.play").to_string(), style));
    }
    // With too few rows the last lines stay: the link is one of them.
    let rows = usize::from(area.height);
    let lines = &lines[lines.len().saturating_sub(rows)..];
    let free = area.height - lines.len() as u16;
    let top = area.y + if cover.is_some() { free } else { free / 2 };
    let mut link = Rect::default();
    for (y, (text, style)) in (top..).zip(lines) {
        link = centred(buf, row(y), text, *style);
    }
    if playable && !opening {
        app.media.play_at = cover.into_iter().chain([link]).collect();
    }
}

/// Writes `text` in the middle of `area` and gives the cells it took.
fn centred(buf: &mut Buffer, area: Rect, text: &str, style: Style) -> Rect {
    let room = usize::from(area.width);
    let text = truncate(text, room);
    let used = Span::raw(text.as_str()).width().min(room) as u16;
    let x = area.x + (area.width - used) / 2;
    let y = area.y + area.height / 2;
    buf.set_stringn(x, y, text, room, style);
    Rect::new(x, y, used, 1)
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
