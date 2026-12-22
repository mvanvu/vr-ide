//! Pictures (images, video frames) drawn with real pixels inside a block of cells.

use std::fmt;
use std::sync::Arc;

use ratatui::layout::Rect;

use crate::backend::GridLayout;
use crate::canvas::{Canvas, PixelRect, blend};
use crate::palette::{Rgb, rgb};
use crate::scale::Scaled;

/// Side of a checker square, in px at scale 1 (multiplied by the `line` of the font metrics).
const CHECKER_SIDE: u32 = 8;

/// Straight-alpha RGBA, row-major. `rgba.len() == width * height * 4`.
pub struct Picture {
    width: u32,
    height: u32,
    rgba: Arc<[u8]>,
}

impl Picture {
    /// `None` when a side is zero or `rgba` does not hold exactly `width * height` pixels.
    #[must_use]
    pub fn new(width: u32, height: u32, rgba: Arc<[u8]>) -> Option<Self> {
        let bytes = u64::from(width)
            .checked_mul(u64::from(height))?
            .checked_mul(4)?;
        (bytes > 0 && u64::try_from(rgba.len()) == Ok(bytes)).then_some(Self {
            width,
            height,
            rgba,
        })
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// A picture and where it is drawn.
#[derive(Debug, Clone)]
pub struct PlacedPicture {
    pub picture: Arc<Picture>,
    /// Cells; the picture is clipped to it.
    pub area: Rect,
    /// Device px of the drawn picture's top-left from the area's top-left.
    pub offset: (i32, i32),
    /// Drawn size in device px.
    pub size: (u32, u32),
    /// Squares behind transparent pixels; `None`: the cells' background.
    pub checker: Option<(Rgb, Rgb)>,
}

impl PlacedPicture {
    /// The same picture (by pointer) at the same place: it draws the same pixels.
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.same_scaling(other)
            && self.area == other.area
            && self.offset == other.offset
            && self.checker == other.checker
    }

    fn same_scaling(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.picture, &other.picture) && self.size == other.size
    }

    /// The canvas position of the drawn picture's top-left; it may be far outside the canvas.
    fn corner(&self, grid: &GridLayout) -> (i64, i64) {
        let at = |origin: u32, cell: u16, step: u32, offset: i32| {
            i64::from(origin) + i64::from(cell) * i64::from(step) + i64::from(offset)
        };
        (
            at(grid.origin_x, self.area.x, grid.cell.width, self.offset.0),
            at(grid.origin_y, self.area.y, grid.cell.height, self.offset.1),
        )
    }

    /// The part of the drawn picture inside its area and the grid.
    fn visible(&self, grid: &GridLayout) -> PixelRect {
        let area = self
            .area
            .intersection(Rect::new(0, 0, grid.cols, grid.rows));
        if area.is_empty() {
            return PixelRect::default();
        }
        let top_row = grid.cell_rect(area.x, area.y, area.width);
        let bottom = top_row.y + u32::from(area.height) * grid.cell.height;
        let (left, top) = self.corner(grid);
        let span = |start: i64, len: u32, from: u32, to: u32| {
            let (from, to) = (i64::from(from), i64::from(to));
            let end = (start + i64::from(len)).clamp(from, to);
            let start = start.clamp(from, to);
            (start as u32, (end - start) as u32)
        };
        let (x, width) = span(left, self.size.0, top_row.x, top_row.right());
        let (y, height) = span(top, self.size.1, top_row.y, bottom);
        PixelRect::new(x, y, width, height)
    }

    /// The cells the drawn picture touches.
    pub(crate) fn cells(&self, grid: &GridLayout) -> Rect {
        let v = self.visible(grid);
        if v.is_empty() {
            return Rect::ZERO;
        }
        let first = |p: u32, origin: u32, step: u32| ((p - origin) / step) as u16;
        let col = first(v.x, grid.origin_x, grid.cell.width);
        let row = first(v.y, grid.origin_y, grid.cell.height);
        let last_col = first(v.right() - 1, grid.origin_x, grid.cell.width);
        let last_row = first(v.bottom() - 1, grid.origin_y, grid.cell.height);
        Rect::new(col, row, last_col - col + 1, last_row - row + 1)
    }
}

/// A placed picture and its visible part at the drawn size, so that painting its cells again
/// only copies and blends.
#[derive(Debug)]
pub(crate) struct Layer {
    pub placed: PlacedPicture,
    /// Made by the first paint that needs it; never for a picture drawn at its own size.
    pub scaled: Option<Scaled>,
}

impl Layer {
    /// `placed`, with the scaled pixels of an `old` layer that shows the same picture as large.
    pub fn new(placed: PlacedPicture, old: &mut [Self]) -> Self {
        let scaled = old
            .iter_mut()
            .filter(|layer| layer.scaled.is_some() && layer.placed.same_scaling(&placed))
            .max_by_key(|layer| layer.placed.same(&placed))
            .and_then(|layer| layer.scaled.take());
        Self { placed, scaled }
    }

    /// Draws the part inside `clip`; `under` lies behind transparent pixels without a checker.
    pub fn draw(&mut self, grid: &GridLayout, clip: PixelRect, under: Rgb, canvas: &mut Canvas) {
        let placed = &self.placed;
        let visible = placed.visible(grid).intersect(&canvas.bounds());
        let rect = visible.intersect(&clip);
        if rect.is_empty() {
            return;
        }
        let (left, top) = placed.corner(grid);
        // From the canvas to the drawn picture; what is visible lies inside it.
        let drawn = |r: PixelRect| {
            let from = |p: u32, origin: i64| (i64::from(p) - origin) as u32;
            PixelRect::new(from(r.x, left), from(r.y, top), r.width, r.height)
        };
        let picture = &*placed.picture;
        let (pixels, held) = if placed.size == (picture.width, picture.height) {
            let whole = PixelRect::new(0, 0, picture.width, picture.height);
            (&*picture.rgba, whole)
        } else {
            let window = drawn(visible);
            let scaled = match self.scaled.take() {
                Some(scaled) if scaled.covers(window) => scaled,
                _ => Scaled::new(
                    &picture.rgba,
                    (picture.width, picture.height),
                    placed.size,
                    window,
                ),
            };
            let scaled = self.scaled.insert(scaled);
            (&*scaled.rgba, scaled.window)
        };
        let side = CHECKER_SIDE * grid.cell.line.max(1);
        let behind = |x: u32, y: u32| match placed.checker {
            None => under,
            Some((even, _)) if (x / side + y / side).is_multiple_of(2) => even,
            Some((_, odd)) => odd,
        };
        let at = drawn(rect);
        for (y, canvas_y) in (at.y..at.bottom()).zip(rect.y..) {
            let from = ((y - held.y) as usize * held.width as usize + (at.x - held.x) as usize) * 4;
            let source = pixels[from..][..at.width as usize * 4].as_chunks::<4>().0;
            let row = canvas.row_mut(rect.x, canvas_y, rect.width);
            for ((x, px), dst) in (at.x..at.right()).zip(source).zip(row) {
                let color = rgb(px[0], px[1], px[2]);
                *dst = if px[3] == 255 {
                    color
                } else {
                    blend(behind(x, y), color, px[3])
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_needs_exactly_its_pixels() {
        let bytes = |n: usize| -> Arc<[u8]> { vec![0; n].into() };
        assert!(Picture::new(2, 3, bytes(24)).is_some());
        assert!(Picture::new(2, 3, bytes(23)).is_none());
        assert!(Picture::new(2, 3, bytes(25)).is_none());
        assert!(Picture::new(0, 0, bytes(0)).is_none());
        assert!(Picture::new(0, 5, bytes(0)).is_none());
        assert!(Picture::new(u32::MAX, u32::MAX, bytes(4)).is_none());
        // 2^31 * 2^31 * 4 wraps to 0 in 64 bits.
        assert!(Picture::new(1 << 31, 1 << 31, bytes(0)).is_none());
    }
}
