//! Scaling of straight-alpha RGBA pixels: nearest from 200 %, bilinear below, the average of the
//! covered pixels when shrinking.

use std::sync::{Mutex, PoisonError};
use std::thread;

use crate::canvas::PixelRect;

/// Source pixels one thread reads before another one is worth starting.
const READS_PER_THREAD: u64 = 1 << 20;
const MAX_THREADS: usize = 8;
/// Drawn rows a thread takes at a time.
const BAND: usize = 16;

#[cfg(test)]
thread_local! {
    /// Pictures scaled by this thread, for tests that count the passes.
    pub(crate) static PASSES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The part `window` of a picture drawn at some size; `window` counts in drawn pixels.
#[derive(Debug)]
pub(crate) struct Scaled {
    pub window: PixelRect,
    /// Straight-alpha RGBA, row-major, `window` large.
    pub rgba: Vec<u8>,
}

impl Scaled {
    /// Scales the `source` large picture `rgba` to `size`. `window` lies inside `size`. A pixel
    /// depends only on its place in the drawn picture, so any window gives the same pixels.
    pub fn new(rgba: &[u8], source: (u32, u32), size: (u32, u32), window: PixelRect) -> Self {
        #[cfg(test)]
        PASSES.with(|passes| passes.set(passes.get() + 1));
        let columns: Vec<Span> = (window.x..window.right())
            .map(|x| Span::new(x, size.0, source.0))
            .collect();
        let rows: Vec<Span> = (window.y..window.bottom())
            .map(|y| Span::new(y, size.1, source.1))
            .collect();
        let mut out = vec![0; columns.len() * rows.len() * 4];
        if out.is_empty() {
            return Self { window, rgba: out };
        }
        let reads = |spans: &[Span]| spans.iter().map(|s| u64::from(s.count)).sum::<u64>();
        let threads = match reads(&columns).saturating_mul(reads(&rows)) / READS_PER_THREAD {
            0 => 1,
            wanted => thread::available_parallelism()
                .map_or(1, usize::from)
                .min(MAX_THREADS)
                .min(
                    usize::try_from(wanted)
                        .unwrap_or(usize::MAX)
                        .saturating_add(1),
                ),
        };
        let bands = Mutex::new(
            rows.chunks(BAND)
                .zip(out.chunks_mut(BAND * columns.len() * 4)),
        );
        let work = || {
            loop {
                let next = bands.lock().unwrap_or_else(PoisonError::into_inner).next();
                let Some((rows, out)) = next else {
                    break;
                };
                scale_rows(rgba, source.0, &columns, rows, out);
            }
        };
        thread::scope(|scope| {
            for _ in 1..threads {
                // This thread works too, so a thread that cannot start only costs time.
                let _ = thread::Builder::new().spawn_scoped(scope, work);
            }
            work();
        });
        Self { window, rgba: out }
    }

    /// Whether all pixels of `window` are here.
    pub fn covers(&self, window: PixelRect) -> bool {
        self.window.intersect(&window) == window
    }
}

/// Fills `out` with the drawn `rows`, `columns` wide. Colours are weighted by their alpha, so the
/// hidden colour of a transparent pixel never shows.
fn scale_rows(rgba: &[u8], width: u32, columns: &[Span], rows: &[Span], out: &mut [u8]) {
    let stride = width as usize * 4;
    let mut sums = vec![[0f64; 4]; columns.len()];
    for (ys, out) in rows.iter().zip(out.chunks_exact_mut(columns.len() * 4)) {
        sums.fill([0.0; 4]);
        for n in 0..ys.count {
            let row = &rgba[(ys.first + n) as usize * stride..][..stride];
            let weight = ys.weight(n);
            for (sum, xs) in sums.iter_mut().zip(columns) {
                add(sum, xs.sum(row), weight);
            }
        }
        for ((sum, xs), px) in sums.iter().zip(columns).zip(out.chunks_exact_mut(4)) {
            let alpha = sum[3];
            if alpha > 0.0 {
                for (px, channel) in px.iter_mut().zip(&sum[..3]) {
                    *px = (channel / alpha + 0.5) as u8;
                }
                px[3] = (alpha / (xs.total() * ys.total()) + 0.5) as u8;
            }
        }
    }
}

fn add(sum: &mut [f64; 4], part: [f64; 4], weight: f64) {
    for (sum, part) in sum.iter_mut().zip(part) {
        *sum += part * weight;
    }
}

/// The source pixels one drawn pixel reads along one axis: `count` from `first`, the first and
/// the last one weighted, those between counting 1.
#[derive(Debug)]
struct Span {
    first: u32,
    count: u32,
    head: f64,
    tail: f64,
}

impl Span {
    /// Drawn pixel `i` of `drawn`, over `source` pixels.
    fn new(i: u32, drawn: u32, source: u32) -> Self {
        // Products of two u32 fit a u64.
        let (i, d, s) = (u64::from(i), u64::from(drawn), u64::from(source));
        let one = |at: u64| Self {
            first: at as u32,
            count: 1,
            head: 1.0,
            tail: 0.0,
        };
        if d >= 2 * s {
            one(i * s / d)
        } else if d > s {
            let at = ((i as f64 + 0.5) * s as f64 / d as f64 - 0.5).max(0.0);
            let first = at as u64;
            if first + 1 >= s {
                return one(s - 1);
            }
            let part = at - first as f64;
            Self {
                count: 2,
                head: 1.0 - part,
                tail: part,
                ..one(first)
            }
        } else {
            // The covered span in units of 1/d source pixels.
            let (from, to) = (i * s, (i + 1) * s);
            let (first, last) = (from / d, (to - 1) / d);
            if first == last {
                return one(first);
            }
            Self {
                count: (last - first + 1) as u32,
                head: ((first + 1) * d - from) as f64 / d as f64,
                tail: (to - last * d) as f64 / d as f64,
                ..one(first)
            }
        }
    }

    /// The weight of the `n`th pixel.
    fn weight(&self, n: u32) -> f64 {
        if n == 0 {
            self.head
        } else if n + 1 == self.count {
            self.tail
        } else {
            1.0
        }
    }

    fn total(&self) -> f64 {
        self.head + self.tail + f64::from(self.count.saturating_sub(2))
    }

    /// The weighted sum of the span in a source row: colours times alpha, and alpha.
    fn sum(&self, row: &[u8]) -> [f64; 4] {
        let pixels = &row[self.first as usize * 4..][..self.count as usize * 4];
        let mut sum = [0.0; 4];
        add(&mut sum, premultiplied(&pixels[..4]), self.head);
        if self.count > 1 {
            let (between, last) = pixels[4..].split_at(pixels.len() - 8);
            for part in between.chunks(SUM_BYTES) {
                add(&mut sum, premultiplied(part), 1.0);
            }
            add(&mut sum, premultiplied(last), self.tail);
        }
        sum
    }
}

/// As many pixels as a u32 sum of `255 * 255` holds.
const SUM_BYTES: usize = 65_536 * 4;

/// The sum of at most [`SUM_BYTES`] of pixels.
fn premultiplied(pixels: &[u8]) -> [f64; 4] {
    let mut sum = [0u32; 4];
    for px in pixels.chunks_exact(4) {
        let alpha = u32::from(px[3]);
        sum[0] += u32::from(px[0]) * alpha;
        sum[1] += u32::from(px[1]) * alpha;
        sum[2] += u32::from(px[2]) * alpha;
        sum[3] += alpha;
    }
    sum.map(f64::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

    /// One row of pixels drawn `width` px wide.
    fn row(pixels: &[[u8; 4]], width: u32) -> Vec<[u8; 4]> {
        let source = (pixels.len() as u32, 1);
        let window = PixelRect::new(0, 0, width, 1);
        let scaled = Scaled::new(&pixels.concat(), source, (width, 1), window);
        scaled.rgba.chunks_exact(4).map(rgba).collect()
    }

    fn rgba(px: &[u8]) -> [u8; 4] {
        px.try_into().expect("four channels")
    }

    #[test]
    fn from_200_percent_every_pixel_is_a_sharp_square() {
        let (b, w) = (BLACK, WHITE);
        assert_eq!(row(&[b, w], 4), [b, b, w, w]);
        assert_eq!(row(&[b, w], 6), [b, b, b, w, w, w]);
    }

    #[test]
    fn under_200_percent_neighbours_are_mixed() {
        let grown = row(&[BLACK, WHITE], 3);
        assert_eq!(grown, [BLACK, [128, 128, 128, 255], WHITE]);
    }

    #[test]
    fn shrinking_averages_the_covered_pixels() {
        let half = row(&[BLACK, WHITE, WHITE, WHITE], 2);
        assert_eq!(half, [[128, 128, 128, 255], WHITE]);
        // Three into two: the middle pixel counts half on each side.
        let two = row(&[BLACK, WHITE, BLACK], 2);
        assert_eq!(two, [[85, 85, 85, 255]; 2]);
    }

    #[test]
    fn one_bright_pixel_in_twenty_averages_out_wherever_it_lies() {
        for bright in 0..20 {
            let mut line = [BLACK; 40];
            line[bright] = WHITE;
            line[bright + 20] = WHITE;
            // 255 / 20 = 12.75.
            assert_eq!(row(&line, 2), [[13, 13, 13, 255]; 2], "column {bright}");
            let column = Scaled::new(&line.concat(), (1, 40), (1, 2), PixelRect::new(0, 0, 1, 2));
            assert_eq!(column.rgba, [[13, 13, 13, 255]; 2].concat(), "row {bright}");
        }
    }

    #[test]
    fn a_transparent_pixel_lends_its_alpha_but_not_its_colour() {
        assert_eq!(
            row(&[[255, 0, 0, 255], [0, 255, 0, 0]], 1),
            [[255, 0, 0, 128]]
        );
        assert_eq!(row(&[[255, 0, 0, 0], [0, 255, 0, 0]], 1)[0][3], 0);
    }

    #[test]
    fn a_part_scaled_alone_equals_the_same_part_of_the_whole() {
        // Large enough for several threads.
        let (width, height) = (2000u32, 1500u32);
        let source: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).flat_map(move |x| [x as u8, y as u8, (x ^ y) as u8, 255]))
            .collect();
        let size = (301, 211);
        let part = |window| Scaled::new(&source, (width, height), size, window);
        let whole = part(PixelRect::new(0, 0, size.0, size.1));
        for y in [0, 15, 16, 100, 210] {
            let line = part(PixelRect::new(7, y, 200, 1));
            assert!(whole.covers(line.window) && !line.covers(whole.window));
            let from = (y as usize * size.0 as usize + 7) * 4;
            assert!(line.rgba == whole.rgba[from..from + 800], "row {y}");
        }
    }

    #[test]
    fn a_very_long_span_does_not_overflow() {
        assert_eq!(row(&vec![WHITE; 200_000], 1), [WHITE]);
    }

    #[test]
    fn spans_stay_in_the_source_at_any_size() {
        let sizes = [1, 2, 3, 7, 8, 9, 1000, 65_537, u32::MAX - 1, u32::MAX];
        for drawn in sizes {
            for source in sizes {
                for i in [0, drawn / 2, drawn - 1] {
                    let s = Span::new(i, drawn, source);
                    let end = u64::from(s.first) + u64::from(s.count);
                    assert!(
                        s.count > 0 && end <= u64::from(source) && s.total() > 0.0,
                        "{i} of {drawn} over {source}: {s:?}"
                    );
                }
            }
        }
    }
}
