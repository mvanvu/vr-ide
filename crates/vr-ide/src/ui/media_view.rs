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

use super::dialog::wrap;
use super::tabs::truncate;
use crate::app::App;
use crate::commands::file::OPEN_AS_TEXT;
use crate::media::{self, Pixels, Placed};
use crate::theme::{ColorDepth, Theme, to_rgb};

type Rgb = (u8, u8, u8);

/// Between the parts of the info line.
const GAP: &str = " · ";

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
    // A single row is the info line's; a video also keeps the link's rows and a blank one.
    let below = if video {
        let link = wrap(app.t("media.play"), area.width).len();
        u16::try_from(link).unwrap_or(u16::MAX).saturating_add(2)
    } else {
        1
    };
    let picture = Rect {
        height: area.height.saturating_sub(below),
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
/// The label keeps its cells in a narrow window, whole parts of the rest are left out first.
fn info_line(buf: &mut Buffer, area: Rect, app: &mut App, i: usize, theme: &Theme) {
    let y = area.bottom() - 1;
    let mut x = area.x + 1;
    let room = usize::from(area.width - 1);
    let info = media::info(app, i);
    let first_frame = app.t("media.first_frame");
    app.media.text_at = Rect::default();
    if !media::svg_picture(app, i) {
        buf.set_stringn(x, y, fitted(&info, room, first_frame), room, theme.dim);
        return;
    }
    let width = |s: &str| Span::raw(s).width();
    let label = truncate(app.cmd_title(&OPEN_AS_TEXT), room);
    let free = room.saturating_sub(width(&label) + width(GAP));
    let info = fitted(&info, free, first_frame);
    if !info.is_empty() {
        (x, _) = buf.set_stringn(x, y, info + GAP, room, theme.dim);
    }
    let style = theme.focus.add_modifier(Modifier::UNDERLINED);
    buf.set_stringn(x, y, &label, room, style);
    app.media.text_at = Rect::new(x, y, width(&label) as u16, 1);
}

/// `info` without whole parts until it has at most `room` cells: the format goes first, then the
/// file size, the first-frame note, then the others from the front; the zoom goes last.
fn fitted(info: &str, room: usize, first_frame: &str) -> String {
    let format = |p: &&str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphabetic());
    let size = |p: &&str| {
        [" B", " KB", " MB", " GB", " TB"]
            .iter()
            .any(|unit| p.ends_with(unit))
    };
    let mut parts: Vec<&str> = info.split(GAP).collect();
    loop {
        let line = parts.join(GAP);
        if Span::raw(line.as_str()).width() <= room {
            return line;
        }
        let at = parts
            .iter()
            .position(format)
            .or_else(|| parts.iter().position(size))
            .or_else(|| parts.iter().position(|p| *p == first_frame))
            .or_else(|| parts.iter().position(|p| !p.ends_with('%')));
        parts.remove(at.unwrap_or(0));
        if parts.is_empty() {
            return String::new();
        }
    }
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

/// The text of a video's tab: the link one blank row below the cover; without a cover the name,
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
    let (playable, opening) =
        media::tab(app, i).map_or((false, false), |t| (t.playable(), t.opening()));
    let mut texts = Vec::new();
    if cover.is_none() {
        let name = app.docs[i]
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| super::safe_text::sanitize(&n.to_string_lossy()))
            .unwrap_or_default();
        texts.push((name, theme.text));
        texts.push((media::message(app, i), theme.dim));
        texts.retain(|(text, _)| !text.is_empty());
    }
    if opening {
        texts.push((app.t("media.opening").to_string(), theme.dim));
    } else if playable {
        let style = theme.focus.add_modifier(Modifier::UNDERLINED);
        texts.push((app.t("media.play").to_string(), style));
    }
    // The rows go to the last text first: with too few of them the link stays.
    let mut free = usize::from(area.height);
    let mut blocks = Vec::new();
    for (text, style) in texts.iter().rev() {
        let lines = fit_rows(text, area.width, free);
        free -= lines.len();
        blocks.push((lines, *style));
    }
    let used = area.height - free as u16;
    let mut top = match cover {
        Some(cover) => (cover.bottom() + 1).min(area.bottom() - used),
        None => area.y + free as u16 / 2,
    };
    let mut link = Rect::default();
    for (lines, style) in blocks.iter().rev() {
        link = draw_rows(buf, area, top, lines, *style);
        top += lines.len() as u16;
    }
    if playable && !opening {
        app.media.play_at = cover.into_iter().chain([link]).collect();
    }
}

/// `text` wrapped to `width` cells in at most `rows` lines; what has no row left ends the last
/// line in "…".
fn fit_rows(text: &str, width: u16, rows: usize) -> Vec<String> {
    if width == 0 || rows == 0 {
        return Vec::new();
    }
    let mut lines = wrap(text, width);
    if lines.len() > rows {
        let rest = lines.split_off(rows - 1).join(" ");
        lines.push(truncate(&rest, width.into()));
    }
    lines
}

/// Writes `lines` from row `top` on, each in the middle of `area`'s width, and gives the box
/// around the cells they took.
fn draw_rows(buf: &mut Buffer, area: Rect, top: u16, lines: &[String], style: Style) -> Rect {
    let mut taken = Rect::default();
    for (y, line) in (top..).zip(lines) {
        let used = Span::raw(line.as_str()).width().min(area.width.into()) as u16;
        let x = area.x + (area.width - used) / 2;
        buf.set_stringn(x, y, line, used.into(), style);
        let row = Rect::new(x, y, used, 1);
        taken = if taken.is_empty() {
            row
        } else {
            taken.union(row)
        };
    }
    taken
}

/// Writes `text`, wrapped, in the middle of `area`.
fn centred(buf: &mut Buffer, area: Rect, text: &str, style: Style) -> Rect {
    let lines = fit_rows(text, area.width, area.height.into());
    let top = area.y + (area.height - lines.len() as u16).div_ceil(2);
    draw_rows(buf, area, top, &lines, style)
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    use ratatui::{Terminal, backend::TestBackend};
    use vr_media::{Cover, Frame as Picture};

    use super::*;
    use crate::app::Focus;
    use crate::app_tests::test_app;
    use crate::i18n::Lang;
    use crate::media::testing::{cover_with, decode_with, image, settle, working};
    use crate::place_jobs;
    use crate::places::PlaceId;

    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"120\"/>\n";
    const MP4: &[u8] = b"\0\0\0\x20ftypisom\0\0\x02\0";

    fn theme() -> Theme {
        Theme::with_depth(ColorDepth::TrueColor)
    }

    fn opened(dir: &Path, name: &str, body: &[u8], lang: Lang) -> App {
        fs::write(dir.join(name), body).unwrap();
        let mut app = test_app(dir).0;
        app.explorer.visible = false;
        app.focus = Focus::Editor;
        app.settings.language = lang;
        let r = place_jobs::open_at(&mut app, PlaceId::LOCAL, dir.join(name), false);
        assert_eq!(r, Some(Ok(())));
        app
    }

    fn small_video(dir: &Path, own: (u32, u32), lang: Lang) -> App {
        let mut app = opened(dir, "a.mp4", MP4, lang);
        cover_with(&mut app, move |_, _| {
            Ok(Cover {
                frame: Some(Picture {
                    width: own.0,
                    height: own.1,
                    rgba: vec![255; own.0 as usize * own.1 as usize * 4].into(),
                    delay: Duration::ZERO,
                }),
                width: own.0,
                height: own.1,
                duration: Some(Duration::from_secs(83)),
            })
        });
        app
    }

    fn rows(buf: &Buffer) -> Vec<String> {
        (0..buf.area.height)
            .map(|y| {
                let mut row = String::new();
                let mut x = 0;
                while x < buf.area.width {
                    let s = buf[(x, y)].symbol();
                    row.push_str(s);
                    x += Span::raw(s).width().max(1) as u16;
                }
                row
            })
            .collect()
    }

    fn show(app: &mut App, w: u16, h: u16) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        for _ in 0..10 {
            t.draw(|f| crate::ui::render_with(f, app, &theme()))
                .unwrap();
            if !working(app, app.active) {
                return rows(t.backend().buffer());
            }
            settle(app, app.active);
        }
        panic!("every frame starts new work");
    }

    fn put(w: u16, h: u16, text: &str) -> (Vec<String>, Rect) {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let used = centred(&mut buf, area, text, Style::new());
        (rows(&buf), used)
    }

    fn words(rows: &[String]) -> Vec<&str> {
        rows.iter().flat_map(|r| r.split_whitespace()).collect()
    }

    #[test]
    fn long_messages_wrap_over_the_free_rows() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path()).0;
        for lang in [Lang::En, Lang::Vi] {
            app.settings.language = lang;
            for text in [
                app.t("media.not_connected"),
                app.t("media.outside"),
                app.t("media.play"),
            ] {
                for w in [80, 60, 40] {
                    let (screen, used) = put(w, 9, text);
                    assert_eq!(words(&screen), words(&[text.to_string()]), "{screen:?}");
                    let drawn: Vec<usize> =
                        (0..9).filter(|&y| !screen[y].trim().is_empty()).collect();
                    assert_eq!(usize::from(used.height), drawn.len(), "{used:?} {screen:?}");
                    assert_eq!(usize::from(used.y), drawn[0]);
                    // Centred over the rows, and each row over the width.
                    let below = 9 - used.bottom();
                    assert!(used.y.abs_diff(below) <= 1, "{used:?}");
                    for y in drawn {
                        let left = screen[y].len() - screen[y].trim_start().len();
                        assert!(left >= usize::from(used.x), "{used:?} {screen:?}");
                        let right = screen[y].len() - screen[y].trim_end().len();
                        assert!(left.abs_diff(right) <= 1, "{screen:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn long_words_break_and_wide_letters_stay_inside() {
        let path = format!("/srv/{}/a.png", "x".repeat(50));
        let (screen, used) = put(20, 9, &path);
        assert_eq!(screen.concat().replace(' ', ""), path);
        assert_eq!(used.height, 4);
        let wide = "漢字漢字漢字 漢字漢字漢字漢字";
        let (screen, used) = put(9, 9, wide);
        assert!(used.right() <= 9, "{used:?}");
        assert_eq!(
            screen.concat().replace(' ', ""),
            wide.replace(' ', ""),
            "{screen:?}"
        );
        let (screen, used) = put(10, 2, "one two three four five six seven");
        assert_eq!(used.height, 2);
        assert!(screen[1].trim_end().ends_with('…'), "{screen:?}");
        assert_eq!(screen[0].trim(), "one two");
    }

    #[test]
    fn tiny_areas_do_not_panic() {
        for (w, h) in [(0, 0), (0, 5), (5, 0), (1, 1), (1, 5), (30, 1)] {
            put(w, h, "漢字 and a long sentence");
            let dir = tempfile::tempdir().unwrap();
            for mut app in [
                opened(dir.path(), "a.svg", SVG.as_bytes(), Lang::Vi),
                small_video(dir.path(), (40, 20), Lang::En),
            ] {
                let mut t = Terminal::new(TestBackend::new(w.max(1), h.max(1))).unwrap();
                for _ in 0..3 {
                    t.draw(|f| render(f, Rect::new(0, 0, w, h), &mut app, &theme()))
                        .unwrap();
                    settle(&mut app, 0);
                }
            }
        }
    }

    #[test]
    fn a_narrow_info_line_drops_whole_parts() {
        for lang in [Lang::En, Lang::Vi] {
            let dir = tempfile::tempdir().unwrap();
            let mut app = opened(dir.path(), "a.svg", SVG.as_bytes(), lang);
            decode_with(&mut app, |_| Ok(image((200, 120), (200, 120), 1)));
            let wide = show(&mut app, 80, 24);
            let info = media::info(&app, 0);
            assert_eq!(info.split(" · ").count(), 4, "{info}");
            assert!(wide.iter().any(|r| r.contains(&info)), "{info} {wide:?}");
            let narrow = show(&mut app, 40, 12);
            let at = app.media.text_at;
            let line = &narrow[usize::from(at.y)];
            let label = app.cmd_title(&OPEN_AS_TEXT).to_string();
            assert!(line.contains(&label), "{line}");
            assert!(!line.contains('…'), "{line}");
            let info = media::info(&app, 0);
            let parts: Vec<&str> = info.split(" · ").collect();
            let shown: Vec<&str> = line.trim().split(" · ").filter(|p| *p != label).collect();
            assert!(shown.iter().all(|p| parts.contains(p)), "{line} / {info}");
            assert_eq!(shown.last(), parts.last(), "the zoom stays: {line}");
            assert!(shown.len() < parts.len(), "{line}");
            assert!(!shown.contains(&"TEST"), "{line}");
        }
    }

    #[test]
    fn an_info_line_drops_the_format_before_the_size() {
        let line = "200 × 120 · WebP · 410 B · 90 %";
        assert_eq!(fitted(line, 80, "first"), line);
        assert_eq!(fitted(line, 28, "first"), "200 × 120 · 410 B · 90 %");
        assert_eq!(fitted(line, 20, "first"), "200 × 120 · 90 %");
        assert_eq!(fitted(line, 10, "first"), "90 %");
        assert_eq!(fitted(line, 3, "first"), "");
        let video = "40 × 20 · 1:23 · 1.5 KB";
        assert_eq!(fitted(video, 18, "first"), "40 × 20 · 1:23");
        let still = "4 × 4 · GIF · 9 B · 90 % · first frame only";
        assert_eq!(
            fitted(still, 36, "first frame only"),
            "4 × 4 · 90 % · first frame only"
        );
        assert_eq!(fitted(still, 16, "first frame only"), "4 × 4 · 90 %");
    }

    #[test]
    fn the_link_stands_under_the_cover_and_the_block_is_centred() {
        for lang in [Lang::En, Lang::Vi] {
            for (w, h) in [(80, 24), (60, 24), (40, 12)] {
                for own in [(20, 8), (400, 400)] {
                    let dir = tempfile::tempdir().unwrap();
                    let mut app = small_video(dir.path(), own, lang);
                    let screen = show(&mut app, w, h);
                    let at = format!("{lang:?} {w}x{h} {own:?} {screen:?}");
                    let [cover, link] = app.media.play_at[..] else {
                        panic!("{at}");
                    };
                    let area = app.layout.editor;
                    assert_eq!(link.y, cover.bottom() + 1, "{at}");
                    let above = cover.y - area.y;
                    let below = area.bottom() - 1 - link.bottom();
                    assert!(above.abs_diff(below) <= 1, "{above} {below} {at}");
                    let link_rows = &screen[usize::from(link.y)..usize::from(link.bottom())];
                    let play = app.t("media.play").to_string();
                    assert_eq!(words(link_rows), words(&[play]), "{at}");
                }
            }
        }
    }
}
