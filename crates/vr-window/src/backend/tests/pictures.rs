//! The picture layer: what covers it, what it covers and what a change repaints.

use std::sync::Arc;

use ratatui::layout::Rect;

use super::*;
use crate::picture::{Picture, PlacedPicture};

const AREA: Rect = Rect::new(1, 1, 5, 3);
const LIGHT: Rgb = 0xaa_aaaa;
const DARK: Rgb = 0x55_5555;

/// A picture whose pixels are all `px`.
fn solid(width: u32, height: u32, px: [u8; 4]) -> Arc<Picture> {
    let rgba = px.repeat((width * height) as usize);
    Arc::new(Picture::new(width, height, rgba.into()).expect("a valid picture"))
}

/// An opaque picture telling its pixels apart: red counts columns, green rows.
fn ramp(width: u32, height: u32) -> Arc<Picture> {
    let rgba: Vec<u8> = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| [x as u8, y as u8, 7, 255]))
        .collect();
    Arc::new(Picture::new(width, height, rgba.into()).expect("a valid picture"))
}

/// `picture` at its own size in the top-left of `area`.
fn placed(picture: Arc<Picture>, area: Rect) -> PlacedPicture {
    PlacedPicture {
        area,
        offset: (0, 0),
        size: (picture.width(), picture.height()),
        checker: Some((LIGHT, DARK)),
        picture,
    }
}

/// `picture` stretched over all of [`AREA`].
fn filling(b: &PixelBackend, picture: Arc<Picture>) -> PlacedPicture {
    let area = pixels_of(b, AREA);
    PlacedPicture {
        size: (area.width, area.height),
        ..placed(picture, AREA)
    }
}

fn pixels_of(b: &PixelBackend, cells: Rect) -> PixelRect {
    let first = b.layout().cell_rect(cells.x, cells.y, cells.width);
    PixelRect {
        height: first.height * u32::from(cells.height),
        ..first
    }
}

fn write(b: &mut PixelBackend, cells: Rect, symbol: &str, bg: Color) {
    let cell = cell(symbol, Color::White, bg);
    b.draw(cells.positions().map(|at| (at.x, at.y, &cell)))
        .unwrap();
}

/// Text in every cell of the first rows, no cursor, no damage left.
fn text() -> PixelBackend {
    let mut b = backend(400, 200);
    fill_text(&mut b);
    b
}

fn fill_text(b: &mut PixelBackend) {
    b.hide_cursor().unwrap();
    write(b, Rect::new(0, 0, 10, 5), "M", Color::Rgb(0x20, 0x20, 0x20));
    b.flush().unwrap();
    b.take_damage();
}

/// Runs one step of the window and checks that the damage it leaves covers what it changed.
fn step(b: &mut PixelBackend, act: impl FnOnce(&mut PixelBackend)) -> Vec<PixelRect> {
    let before = b.canvas().clone();
    act(b);
    b.flush().unwrap();
    let damage = b.take_damage();
    for (x, y) in changed(&before, b.canvas()) {
        assert!(
            damage.iter().any(|r| r.contains(x, y)),
            "({x}, {y}) changed outside {damage:?}"
        );
    }
    damage
}

fn assert_inside(damage: &[PixelRect], area: PixelRect) {
    for r in damage {
        assert_eq!(r.intersect(&area), *r, "damage outside {area:?}");
    }
}

fn assert_same(b: &PixelBackend, want: &Canvas, what: &str) {
    let diff = changed(b.canvas(), want);
    assert!(diff.is_empty(), "{what}: {:?}", diff.first());
}

#[test]
fn a_picture_shows_its_pixels_over_the_cells_and_survives_their_repaint() {
    let mut b = text();
    let plain = b.canvas().clone();
    let picture = placed(ramp(23, 31), AREA);
    let damage = step(&mut b, |b| b.set_pictures(vec![picture]));
    let area = pixels_of(&b, AREA);
    assert_inside(&damage, area);
    for (x, y) in [(0, 0), (22, 0), (0, 30), (22, 30), (11, 17)] {
        assert_eq!(
            b.canvas().pixel(area.x + x, area.y + y),
            (x << 16) | (y << 8) | 7
        );
    }
    let drawn = PixelRect::new(area.x, area.y, 23, 31);
    assert!(
        changed(&plain, b.canvas())
            .iter()
            .all(|&(x, y)| drawn.contains(x, y))
    );

    let shown = b.canvas().clone();
    step(&mut b, |b| {
        write(b, AREA, "W", Color::Rgb(0x20, 0x20, 0x20))
    });
    assert!(
        changed(&shown, b.canvas())
            .iter()
            .all(|&(x, y)| !drawn.contains(x, y)),
        "a cell drawn again keeps the picture above it"
    );
}

#[test]
fn a_popup_opens_over_a_picture_and_closes_without_cards() {
    let mut b = text();
    let popup = Rect::new(2, 1, 3, 2);
    let bg = Color::Rgb(0x25, 0x25, 0x26);
    let mut plain = text();
    write(&mut plain, popup, "x", bg);
    let picture = filling(&b, solid(1, 1, [255, 0, 0, 255]));
    step(&mut b, |b| b.set_pictures(vec![picture.clone()]));
    let shown = b.canvas().clone();

    let damage = step(&mut b, |b| {
        write(b, popup, "x", bg);
        b.set_popups(vec![popup]);
        b.set_pictures(vec![picture.clone()]);
    });
    let over = pixels_of(&b, popup);
    assert_inside(&damage, over);
    for y in over.y..over.bottom() {
        for x in over.x..over.right() {
            assert_eq!(b.canvas().pixel(x, y), plain.canvas().pixel(x, y));
        }
    }

    // A new frame leaves the open popup alone.
    let open = b.canvas().clone();
    let next = filling(&b, solid(1, 1, [255, 0, 0, 255]));
    step(&mut b, |b| b.set_pictures(vec![next]));
    assert_same(&b, &open, "a frame under a popup");

    step(&mut b, |b| {
        write(b, popup, "M", Color::Rgb(0x20, 0x20, 0x20));
        b.set_popups(Vec::new());
    });
    assert_same(&b, &shown, "the closed popup");
}

#[test]
fn removing_a_picture_gives_back_the_text_of_unchanged_cells() {
    let mut b = text();
    let plain = b.canvas().clone();
    let picture = filling(&b, ramp(9, 9));
    step(&mut b, |b| b.set_pictures(vec![picture]));
    let area = pixels_of(&b, AREA);
    assert_eq!(
        changed(&plain, b.canvas()).len() as u32,
        area.width * area.height
    );
    let damage = step(&mut b, |b| b.set_pictures(Vec::new()));
    assert_same(&b, &plain, "the text is back");
    assert_inside(&damage, area);
}

#[test]
fn a_new_frame_with_the_same_geometry_replaces_the_old_one() {
    let mut b = text();
    let area = pixels_of(&b, AREA);
    let frame = |px| placed(solid(area.width, area.height, px), AREA);
    let first = frame([255, 0, 0, 255]);
    step(&mut b, |b| b.set_pictures(vec![first.clone()]));
    let damage = step(&mut b, |b| b.set_pictures(vec![first.clone()]));
    assert_eq!(damage, vec![], "the same picture costs nothing");
    let damage = step(&mut b, |b| b.set_pictures(vec![frame([0, 0, 255, 255])]));
    assert_inside(&damage, area);
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            assert_eq!(b.canvas().pixel(x, y), 0x00_00ff);
        }
    }
}

#[test]
fn a_moved_picture_restores_what_it_left() {
    let mut b = text();
    let mut want = text();
    let picture = placed(ramp(12, 12), AREA);
    let moved = PlacedPicture {
        offset: (17, 9),
        ..picture.clone()
    };
    want.set_pictures(vec![moved.clone()]);
    step(&mut b, |b| b.set_pictures(vec![picture]));
    let damage = step(&mut b, |b| b.set_pictures(vec![moved]));
    assert_same(&b, want.canvas(), "moved");
    assert_inside(&damage, pixels_of(&b, AREA));
}

#[test]
fn the_last_picture_is_on_top_also_after_a_reorder() {
    let mut b = text();
    let red = filling(&b, solid(1, 1, [255, 0, 0, 255]));
    let blue = filling(&b, solid(1, 1, [0, 0, 255, 255]));
    let at = pixels_of(&b, AREA);
    step(&mut b, |b| b.set_pictures(vec![red.clone(), blue.clone()]));
    assert_eq!(b.canvas().pixel(at.x, at.y), 0x00_00ff);
    step(&mut b, |b| b.set_pictures(vec![blue, red.clone()]));
    assert_eq!(b.canvas().pixel(at.x, at.y), RED);
    let damage = step(&mut b, |b| b.set_pictures(vec![red]));
    assert!(!damage.is_empty());
    assert_eq!(b.canvas().pixel(at.x, at.y), RED);
}

#[test]
fn the_cursor_and_the_preedit_stay_above_a_picture() {
    let green = Palette {
        cursor: Some(0x00_ff00),
        ..palette()
    };
    let mut plain = text();
    plain.set_palette(green.clone());
    let mut b = text();
    b.set_palette(green);
    let picture = filling(&b, solid(1, 1, [255, 0, 0, 255]));
    step(&mut b, |b| b.set_pictures(vec![picture.clone()]));
    let shown = b.canvas().clone();
    let same_in = |b: &PixelBackend, plain: &PixelBackend, cells: Rect, what: &str| {
        let r = pixels_of(b, cells);
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let want = plain.canvas().pixel(x, y);
                assert_eq!(b.canvas().pixel(x, y), want, "{what} at ({x}, {y})");
            }
        }
    };

    let cursor = Rect::new(2, 2, 1, 1);
    let at = pixels_of(&b, cursor);
    for backend in [&mut b, &mut plain] {
        backend.show_cursor().unwrap();
        backend.set_cursor_position((cursor.x, cursor.y)).unwrap();
    }
    step(&mut b, |_| {});
    plain.flush().unwrap();
    same_in(&b, &plain, cursor, "block cursor");
    step(&mut b, |b| b.set_cursor_shape(CursorShape::Bar));
    assert_eq!(b.canvas().pixel(at.x, at.y), 0x00_ff00);
    assert_eq!(b.canvas().pixel(at.right() - 1, at.y), RED);
    // The next frame is drawn over the cursor, which comes back in the same step.
    let next = filling(&b, solid(1, 1, [0, 0, 255, 255]));
    step(&mut b, |b| b.set_pictures(vec![next]));
    assert_eq!(b.canvas().pixel(at.x, at.y), 0x00_ff00);
    assert_eq!(b.canvas().pixel(at.right() - 1, at.y), 0x00_00ff);
    step(&mut b, |b| b.set_pictures(vec![picture]));

    let preedit = Preedit {
        text: "việt".into(),
        col: 2,
        row: 2,
        caret: Some(1),
    };
    for backend in [&mut b, &mut plain] {
        backend.set_cursor_shape(CursorShape::Bar);
        backend.set_preedit(Some(preedit.clone()));
    }
    step(&mut b, |_| {});
    plain.flush().unwrap();
    same_in(&b, &plain, Rect::new(2, 2, 4, 1), "preedit");

    step(&mut b, |b| {
        b.set_preedit(None);
        b.hide_cursor().unwrap();
    });
    assert_same(&b, &shown, "the picture is whole again");
}

#[test]
fn extreme_geometry_is_clipped_and_draws_nothing_outside() {
    let mut b = text();
    let plain = b.canvas().clone();
    let l = b.layout();
    let (last_col, last_row) = (l.cols - 1, l.rows - 1);
    let big = (u32::MAX, u32::MAX);
    // Area, offset, size, and whether anything is visible.
    let cases = [
        (AREA, (-15, -5), (40, 40), true),
        (AREA, (0, 0), big, true),
        (AREA, (i32::MIN, i32::MIN), big, true),
        (AREA, (i32::MAX, i32::MAX), big, false),
        (AREA, (i32::MIN, 0), (10, 10), false),
        (AREA, (-40, -40), (40, 40), false),
        (AREA, (0, 0), (0, 0), false),
        (AREA, (0, 0), (0, 10), false),
        (AREA, (3, 3), (1, 1), true),
        (
            Rect::new(last_col, last_row, 50, 50),
            (0, 0),
            (900, 900),
            true,
        ),
        (Rect::new(1, 1, 0, 3), (0, 0), (10, 10), false),
        (Rect::new(1000, 1000, 5, 5), (0, 0), (10, 10), false),
        (Rect::new(1000, 1000, 5, 5), (-99_999, -99_999), big, false),
        (
            Rect::new(u16::MAX, u16::MAX, 9, 9),
            (i32::MIN, 0),
            big,
            false,
        ),
        (Rect::new(0, 0, u16::MAX, u16::MAX), (0, 0), big, true),
    ];
    for picture in [
        solid(1, 1, [255, 0, 0, 255]),
        solid(300, 2, [255, 0, 0, 255]),
    ] {
        for (area, offset, size, visible) in cases {
            let what = format!("{area:?} {offset:?} {size:?}");
            let case = PlacedPicture {
                offset,
                size,
                ..placed(picture.clone(), area)
            };
            step(&mut b, |b| b.set_pictures(vec![case]));
            let diff = changed(&plain, b.canvas());
            assert_eq!(!diff.is_empty(), visible, "{what}");
            for (x, y) in diff {
                let (col, row) = l.cell_at(x, y).expect("inside the grid");
                assert!(area.contains((col, row).into()), "{what}: ({x}, {y})");
            }
            step(&mut b, |b| b.set_pictures(Vec::new()));
            assert_same(&b, &plain, &what);
        }
    }

    // A window smaller than one cell.
    let mut tiny = backend(3, 3);
    tiny.set_pictures(vec![placed(solid(20, 20, [255, 0, 0, 255]), AREA)]);
    tiny.set_pictures(vec![placed(
        solid(20, 20, [255, 0, 0, 255]),
        Rect::new(0, 0, 1, 1),
    )]);
    assert!(tiny.canvas().pixels().iter().all(|&p| p == RED));
}

#[test]
fn transparent_pixels_show_the_checker_or_the_cells_background() {
    let mut b = text();
    write(&mut b, AREA, "M", Color::Rgb(255, 0, 0));
    let area = pixels_of(&b, AREA);
    let side = 8 * b.layout().cell.line.max(1);
    let half = [255, 255, 255, 128];
    // Stretched, and at its own size.
    for picture in [solid(1, 1, half), solid(area.width, area.height, half)] {
        let mut picture = filling(&b, picture);
        step(&mut b, |b| b.set_pictures(vec![picture.clone()]));
        let px = |b: &PixelBackend, x, y| b.canvas().pixel(area.x + x, area.y + y);
        let on = |under| blend(under, 0xff_ffff, 128);
        assert_eq!(px(&b, 0, 0), on(LIGHT));
        assert_eq!(px(&b, side - 1, side - 1), on(LIGHT));
        assert_eq!(px(&b, side, 0), on(DARK));
        assert_eq!(px(&b, 0, side), on(DARK));
        assert_eq!(px(&b, side, side), on(LIGHT));

        picture.checker = None;
        step(&mut b, |b| b.set_pictures(vec![picture]));
        for y in 0..area.height {
            for x in 0..area.width {
                assert_eq!(px(&b, x, y), on(RED), "no text shows through");
            }
        }
    }
}

#[test]
fn card_borders_corners_and_gaps_stay_above_a_picture() {
    let plain = two_cards();
    let mut b = two_cards();
    b.hide_cursor().unwrap();
    // Over both cards and the gap column between them.
    let area = Rect::new(0, 0, 6, 5);
    let r = pixels_of(&b, area);
    let picture = PlacedPicture {
        size: (r.width, r.height),
        ..placed(solid(1, 1, [255, 0, 0, 255]), area)
    };
    step(&mut b, |b| b.set_pictures(vec![picture]));
    let px = |x, y| b.canvas().pixel(x, y);
    let mid_y = r.y + r.height / 2;
    assert_eq!(px(r.x, r.y), WINDOW, "the corner stays cut away");
    assert_eq!(px(r.x, mid_y), blend(RED, 0xcc_cccc, BORDER_ALPHA));
    assert_eq!(px(r.x + 1, mid_y), RED);
    let gap = pixels_of(&b, Rect::new(2, 0, 1, 5));
    for y in gap.y..gap.bottom() {
        for x in gap.x..gap.right() {
            assert_eq!(px(x, y), plain.canvas().pixel(x, y), "gap at ({x}, {y})");
        }
    }
}

#[test]
fn every_order_of_the_calls_ends_in_the_same_pixels() {
    let run = |order: [usize; 4]| {
        let mut b = backend(400, 200);
        b.hide_cursor().unwrap();
        let picture = filling(&b, ramp(20, 20));
        let cards = two_cards().cards;
        for call in order {
            match call {
                0 => {
                    write(&mut b, Rect::new(0, 0, 6, 5), "M", CARD_BG);
                    write(&mut b, POPUP, "x", Color::Rgb(0x25, 0x25, 0x26));
                }
                1 => b.set_cards(cards.clone(), card_style()),
                2 => b.set_popups(vec![POPUP]),
                _ => b.set_pictures(vec![picture.clone()]),
            }
        }
        b.flush().unwrap();
        b.canvas().clone()
    };
    let want = run([0, 1, 2, 3]);
    for i in 0..256usize {
        let order = [i & 3, (i >> 2) & 3, (i >> 4) & 3, i >> 6];
        if (0..4).all(|call| order.contains(&call)) {
            assert!(changed(&run(order), &want).is_empty(), "{order:?}");
        }
    }
}

#[test]
fn a_picture_stays_through_resize_scale_palette_and_clear() {
    let mut b = text();
    let picture = placed(ramp(40, 40), AREA);
    b.set_pictures(vec![picture.clone()]);

    // Nothing sets the pictures again: an unchanged list is a no-op for the caller too.
    let mut want = backend(400, 200);
    want.hide_cursor().unwrap();
    want.set_pictures(vec![picture.clone()]);
    b.clear().unwrap();
    assert_same(&b, want.canvas(), "cleared");

    let double = FontConfig {
        scale: 2.0,
        ..TWELVE_PT
    };
    let mut want = PixelBackend::new(fonts(&double), palette(), 500, 260);
    b.resize(500, 260, 2.0).unwrap();
    for backend in [&mut b, &mut want] {
        fill_text(backend);
        backend.set_pictures(vec![picture.clone()]);
    }
    assert_same(&b, want.canvas(), "resized");

    let mut other = palette();
    other.background = 0x40_1000;
    b.set_palette(other.clone());
    let mut want = PixelBackend::new(fonts(&double), other, 500, 260);
    fill_text(&mut want);
    want.set_pictures(vec![picture]);
    assert_same(&b, want.canvas(), "new palette");
}

#[test]
fn a_resize_to_another_grid_repaints_a_picture_over_blank_cells() {
    let picture = placed(ramp(40, 40), AREA);
    let mut b = backend(400, 200);
    b.set_pictures(vec![picture.clone()]);
    b.resize(500, 260, 1.0).unwrap();
    let mut want = backend(500, 260);
    want.set_pictures(vec![picture]);
    assert_same(&b, want.canvas(), "resized, nothing redrawn");
}

#[test]
fn a_placed_picture_is_scaled_once_however_often_it_is_painted() {
    let passes = || crate::scale::PASSES.with(std::cell::Cell::get);
    let mut b = text();
    let picture = filling(&b, ramp(200, 150));
    let start = passes();
    b.set_pictures(vec![picture.clone()]);
    assert_eq!(passes() - start, 1);

    b.clear().unwrap();
    b.resize(500, 260, 1.0).unwrap();
    fill_text(&mut b);
    b.set_cards(two_cards().cards, card_style());
    b.set_popups(vec![POPUP]);
    b.set_popups(Vec::new());
    b.set_palette(palette());
    b.set_pictures(vec![picture.clone()]);
    // Another place, order or checker shows the same scaled pixels.
    let moved = PlacedPicture {
        area: Rect::new(3, 2, AREA.width, AREA.height),
        checker: None,
        ..picture.clone()
    };
    let other = placed(solid(1, 1, [255, 0, 0, 255]), AREA);
    b.set_pictures(vec![other, moved.clone()]);
    // A smaller part of it is there already.
    b.resize(60, 60, 1.0).unwrap();
    b.resize(500, 260, 1.0).unwrap();
    assert_eq!(passes() - start, 1, "the same picture at the same size");
    let mut want = backend(500, 260);
    want.set_cards(two_cards().cards, card_style());
    want.set_pictures(vec![
        placed(solid(1, 1, [255, 0, 0, 255]), AREA),
        moved.clone(),
    ]);
    assert_same(&b, want.canvas(), "painted from the kept pixels");

    let start = passes();
    let larger = PlacedPicture {
        size: (picture.size.0 + 1, picture.size.1),
        ..picture.clone()
    };
    b.set_pictures(vec![larger]);
    assert_eq!(passes() - start, 1, "a new size");
    b.set_pictures(vec![filling(&b, ramp(200, 150))]);
    assert_eq!(passes() - start, 2, "a new picture");
}

#[test]
fn the_kept_pixels_are_those_visible_at_any_size() {
    let mut b = text();
    let area = pixels_of(&b, AREA);
    for size in [(area.width * 3, area.height * 3), (u32::MAX, u32::MAX)] {
        let huge = PlacedPicture {
            offset: (-40, -40),
            size,
            ..placed(ramp(20, 20), AREA)
        };
        b.set_pictures(vec![huge]);
        let kept = b.pictures[0].scaled.as_ref().expect("scaled").rgba.len();
        assert_eq!(kept as u32, area.width * area.height * 4);
    }
    // At its own size the picture itself is copied.
    b.set_pictures(vec![placed(ramp(20, 20), AREA)]);
    assert!(b.pictures[0].scaled.is_none());
}

#[test]
fn a_card_border_over_a_picture_keeps_its_colour_next_to_the_cursor() {
    let mut b = two_cards();
    b.hide_cursor().unwrap();
    let area = Rect::new(0, 0, 2, 5);
    let r = pixels_of(&b, area);
    let picture = PlacedPicture {
        size: (r.width, r.height),
        ..placed(ramp(11, 13), area)
    };
    step(&mut b, |b| b.set_pictures(vec![picture]));
    let plain = b.canvas().clone();
    // The left edge, and the bottom edge with its corner.
    for at in [(0, 2), (0, 4), (1, 4)] {
        let cell = b.layout().cell_rect(at.0, at.1, 1);
        b.show_cursor().unwrap();
        b.set_cursor_position(at).unwrap();
        for shape in [
            CursorShape::Block,
            CursorShape::Bar,
            CursorShape::Underline,
            CursorShape::HollowBlock,
        ] {
            step(&mut b, |b| b.set_cursor_shape(shape));
            let diff = changed(&plain, b.canvas());
            assert!(!diff.is_empty(), "{shape:?} at {at:?} is drawn");
            assert!(diff.iter().all(|&(x, y)| cell.contains(x, y)));
            for x in cell.x..cell.right() {
                let y = r.bottom() - 1;
                if at.1 == 4 {
                    let want = plain.pixel(x, y);
                    assert_eq!(b.canvas().pixel(x, y), want, "{shape:?} at {at:?}, x {x}");
                }
            }
            for y in cell.y..cell.bottom() {
                if at.0 == 0 {
                    let want = plain.pixel(r.x, y);
                    assert_eq!(b.canvas().pixel(r.x, y), want, "{shape:?} at {at:?}, y {y}");
                }
            }
        }
        step(&mut b, |b| b.hide_cursor().unwrap());
        assert_same(&b, &plain, "the cursor is gone");
    }
}

#[test]
fn a_wide_cell_half_under_a_picture_keeps_its_other_half() {
    let mut b = text();
    let wide = cell("中", Color::White, Color::Rgb(0x20, 0x20, 0x20));
    b.draw([(0, 1, &wide)].into_iter()).unwrap();
    b.take_damage();
    let plain = b.canvas().clone();
    let picture = filling(&b, solid(1, 1, [255, 0, 0, 255]));
    step(&mut b, |b| b.set_pictures(vec![picture]));
    let area = pixels_of(&b, AREA);
    let diff = changed(&plain, b.canvas());
    assert_eq!(diff.len() as u32, area.width * area.height);
    assert!(diff.iter().all(|&(x, y)| area.contains(x, y)));
    step(&mut b, |b| b.set_pictures(Vec::new()));
    assert_same(&b, &plain, "both halves are back");
}
