//! Pictures (images, video frames) drawn with real pixels inside a block of cells.

use std::fmt;
use std::sync::Arc;

use ratatui::layout::Rect;

use crate::backend::GridLayout;
use crate::canvas::{Canvas, PixelRect, blend};
use crate::palette::{Rgb, rgb};

/// Side of a checker square, in px at scale 1 (multiplied by the `line` of the font metrics).
const CHECKER_SIDE: u32 = 8;

/// Most source pixels read per axis for one drawn pixel, so that a huge picture shrunk to a few
/// pixels stays cheap; a longer span is sampled evenly.
const MAX_SAMPLES: usize = 8;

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

    /// The four channels of `count` pixels of row `y` from column `x`.
    fn run(&self, x: u32, y: u32, count: u32) -> &[u8] {
        let from = (y as usize * self.width as usize + x as usize) * 4;
        &self.rgba[from..from + count as usize * 4]
    }

    /// The colour and alpha at the crossing of a column's and a row's samples. Colours are
    /// weighted by their alpha, so the hidden colour of a transparent pixel never shows.
    fn sample(&self, xs: &Samples, ys: &Samples) -> (Rgb, u8) {
        if let (&[x], &[y]) = (xs.at(), ys.at()) {
            let px = self.run(x, y, 1);
            return (rgb(px[0], px[1], px[2]), px[3]);
        }
        let mut sum = [0f32; 3];
        let (mut alpha, mut total) = (0f32, 0f32);
        for (&y, wy) in ys.at().iter().zip(ys.weight) {
            for (&x, wx) in xs.at().iter().zip(xs.weight) {
                let px = self.run(x, y, 1);
                let weight = wx * wy;
                let a = weight * f32::from(px[3]);
                for (sum, &channel) in sum.iter_mut().zip(px) {
                    *sum += a * f32::from(channel);
                }
                alpha += a;
                total += weight;
            }
        }
        if alpha <= 0.0 {
            return (0, 0);
        }
        let [r, g, b] = sum.map(|c| (c / alpha + 0.5) as u8);
        (rgb(r, g, b), (alpha / total + 0.5) as u8)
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
        Arc::ptr_eq(&self.picture, &other.picture)
            && self.area == other.area
            && self.offset == other.offset
            && self.size == other.size
            && self.checker == other.checker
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

    /// Draws the part inside `clip`; `under` lies behind transparent pixels without a checker.
    /// A pixel depends only on its place in the picture, so any clip gives the same pixels.
    pub(crate) fn draw(&self, grid: &GridLayout, clip: PixelRect, under: Rgb, canvas: &mut Canvas) {
        let rect = self
            .visible(grid)
            .intersect(&clip)
            .intersect(&canvas.bounds());
        if rect.is_empty() {
            return;
        }
        let (left, top) = self.corner(grid);
        let dx = (i64::from(rect.x) - left) as u32;
        let dy = (i64::from(rect.y) - top) as u32;
        let side = CHECKER_SIDE * grid.cell.line.max(1);
        let behind = |x: u32, y: u32| match self.checker {
            None => under,
            Some((even, _)) if (x / side + y / side).is_multiple_of(2) => even,
            Some((_, odd)) => odd,
        };
        let picture = &*self.picture;
        if self.size == (picture.width, picture.height) {
            for y in 0..rect.height {
                let source = picture.run(dx, dy + y, rect.width).chunks_exact(4);
                let row = canvas.row_mut(rect.x, rect.y + y, rect.width);
                for ((x, px), dst) in (dx..dx + rect.width).zip(source).zip(row) {
                    let color = rgb(px[0], px[1], px[2]);
                    *dst = if px[3] == 255 {
                        color
                    } else {
                        blend(behind(x, dy + y), color, px[3])
                    };
                }
            }
            return;
        }
        let columns: Vec<Samples> = (dx..dx + rect.width)
            .map(|x| Samples::new(x, self.size.0, picture.width))
            .collect();
        for y in 0..rect.height {
            let ys = Samples::new(dy + y, self.size.1, picture.height);
            let row = canvas.row_mut(rect.x, rect.y + y, rect.width);
            for ((x, xs), dst) in (dx..dx + rect.width).zip(&columns).zip(row) {
                let (color, alpha) = picture.sample(xs, &ys);
                *dst = blend(behind(x, dy + y), color, alpha);
            }
        }
    }
}

/// The source pixels one drawn pixel reads along one axis, with their weights.
struct Samples {
    at: [u32; MAX_SAMPLES],
    weight: [f32; MAX_SAMPLES],
    len: usize,
}

impl Samples {
    /// Drawn pixel `i` of `drawn`, over `source` pixels: the nearest one from 200 %, two blended
    /// when growing less, and the covered span averaged when shrinking.
    fn new(i: u32, drawn: u32, source: u32) -> Self {
        let mut samples = Self {
            at: [0; MAX_SAMPLES],
            weight: [0.0; MAX_SAMPLES],
            len: 0,
        };
        // Products of two u32 fit a u64.
        let (i, d, s) = (u64::from(i), u64::from(drawn), u64::from(source));
        if d >= 2 * s {
            samples.push(i * s / d, 1.0);
        } else if d > s {
            let at = ((i as f64 + 0.5) * s as f64 / d as f64 - 0.5).clamp(0.0, (s - 1) as f64);
            let first = at as u64;
            let part = (at - first as f64) as f32;
            samples.push(first, 1.0 - part);
            samples.push((first + 1).min(s - 1), part);
        } else {
            // The span in units of 1/d source pixels.
            let (from, to) = (i * s, (i + 1) * s);
            let first = from / d;
            let count = (to - 1) / d - first + 1;
            let most = MAX_SAMPLES as u64;
            if count <= most {
                for at in first..first + count {
                    let covered = ((at + 1) * d).min(to) - (at * d).max(from);
                    samples.push(at, covered as f32 / d as f32);
                }
            } else {
                for n in 0..most {
                    samples.push(first + count * (2 * n + 1) / (2 * most), 1.0);
                }
            }
        }
        samples
    }

    fn push(&mut self, at: u64, weight: f32) {
        self.at[self.len] = at as u32;
        self.weight[self.len] = weight;
        self.len += 1;
    }

    fn at(&self) -> &[u32] {
        &self.at[..self.len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32, pixels: &[[u8; 4]]) -> Picture {
        Picture::new(width, height, pixels.concat().into()).expect("a valid picture")
    }

    /// One row of `picture` drawn `width` px wide.
    fn row(picture: &Picture, width: u32) -> Vec<(Rgb, u8)> {
        let ys = Samples::new(0, 1, 1);
        (0..width)
            .map(|x| picture.sample(&Samples::new(x, width, picture.width), &ys))
            .collect()
    }

    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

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

    #[test]
    fn from_200_percent_every_pixel_is_a_sharp_square() {
        let p = picture(2, 1, &[BLACK, WHITE]);
        let (b, w) = ((0, 255), (0xff_ffff, 255));
        assert_eq!(row(&p, 4), [b, b, w, w]);
        assert_eq!(row(&p, 6), [b, b, b, w, w, w]);
    }

    #[test]
    fn under_200_percent_neighbours_are_mixed() {
        let p = picture(2, 1, &[BLACK, WHITE]);
        let grown = row(&p, 3);
        assert_eq!(grown[0], (0, 255));
        assert_eq!(grown[2], (0xff_ffff, 255));
        assert!((0x7e..=0x81).contains(&(grown[1].0 & 0xff)), "{grown:x?}");
    }

    #[test]
    fn shrinking_averages_the_covered_pixels() {
        let p = picture(4, 1, &[BLACK, WHITE, WHITE, WHITE]);
        let half = row(&p, 2);
        assert!((0x7f..=0x80).contains(&(half[0].0 & 0xff)), "{half:x?}");
        assert_eq!(half[1], (0xff_ffff, 255));
        // Three into two: the middle pixel counts half on each side.
        let p = picture(3, 1, &[BLACK, WHITE, BLACK]);
        let two = row(&p, 2);
        assert!((0x54..=0x56).contains(&(two[0].0 & 0xff)), "{two:x?}");
        assert_eq!(two[0], two[1]);
    }

    #[test]
    fn a_transparent_pixel_lends_its_alpha_but_not_its_colour() {
        let p = picture(2, 1, &[[255, 0, 0, 255], [0, 255, 0, 0]]);
        assert_eq!(row(&p, 1), [(0xff_0000, 128)]);
        let p = picture(2, 1, &[[255, 0, 0, 0], [0, 255, 0, 0]]);
        assert_eq!(row(&p, 1)[0].1, 0);
    }

    #[test]
    fn samples_stay_in_the_source_and_few_at_any_size() {
        let sizes = [1, 2, 3, 7, 8, 9, 1000, 65_537, u32::MAX - 1, u32::MAX];
        for drawn in sizes {
            for source in sizes {
                for i in [0, drawn / 2, drawn - 1] {
                    let s = Samples::new(i, drawn, source);
                    assert!(!s.at().is_empty(), "{i} of {drawn} over {source}");
                    assert!(
                        s.at().iter().all(|&at| at < source),
                        "{i} of {drawn} over {source}: {:?}",
                        s.at()
                    );
                    let total: f32 = s.weight.iter().sum();
                    assert!(total > 0.0, "{i} of {drawn} over {source}");
                }
            }
        }
    }
}
