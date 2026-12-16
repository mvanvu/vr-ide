//! Panels drawn as cards: a rounded corner and a 1 px border around a block of cells, with a
//! small gap to the next card.
//!
//! The values are those of VS Code's card workbench (`workbench.css` of its agents window): a
//! 4 px gap between cards, an 8 px corner radius (`cornerRadius.large`) and a 1 px border that is
//! the foreground at 15 % alpha. A gap is one blank cell of the window's background; each card
//! facing it grows into that cell until [`GAP`] px are left, so the gap is the same on a cell
//! grid of any size. The corners and the border are pixels over the cells' own colours, so a
//! cell's text is not moved.

use crate::backend::GridLayout;
use crate::canvas::PixelRect;
use crate::palette::Rgb;

/// Gap between two cards, in px (one `line` of the font metrics is one px at scale 1).
pub const GAP: u32 = 4;
/// Corner radius of a card, in px.
pub const RADIUS: u32 = 8;
/// Border alpha: 15 % of 255.
pub const BORDER_ALPHA: u8 = 38;

/// The sides of a card that face a gap cell: the card grows into it. A side without a gap is
/// flush with what lies beyond it (the window's edge or a flat bar).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Gaps {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// A block of cells drawn as a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card {
    pub col: u16,
    pub row: u16,
    pub cols: u16,
    pub rows: u16,
    pub gaps: Gaps,
}

/// Colours the cards share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardStyle {
    /// Behind the gaps and outside the rounded corners.
    pub window: Rgb,
    /// The border's colour before its alpha ([`BORDER_ALPHA`]) is applied: the foreground.
    pub border: Rgb,
}

/// What a pixel of a card's outer rectangle is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// Cut off by a rounded corner: the window's background.
    Outside,
    /// The 1 px border.
    Border,
    /// In the part that grew into a gap cell: the colour of the nearest cell of the card.
    Fill,
    /// A pixel of the card's own cells, left as painted.
    Inside,
}

/// A card's pixels.
pub(crate) struct Geometry {
    /// The pixels of the card's own cells.
    pub cells: PixelRect,
    /// `cells` grown into the gap cells.
    pub outer: PixelRect,
    radius: u32,
    line: u32,
}

impl Geometry {
    pub fn new(card: &Card, grid: &GridLayout) -> Self {
        let m = grid.cell;
        let x = grid.origin_x + u32::from(card.col) * m.width;
        let y = grid.origin_y + u32::from(card.row) * m.height;
        let cells = PixelRect::new(
            x,
            y,
            u32::from(card.cols) * m.width,
            u32::from(card.rows) * m.height,
        );
        let line = m.line.max(1);
        // The card before a gap takes the odd pixel, so exactly GAP px stay between two cards.
        let share = |cell: u32, first: bool| {
            let free = cell.saturating_sub(GAP * line);
            if first { free - free / 2 } else { free / 2 }
        };
        let left = if card.gaps.left {
            share(m.width, false)
        } else {
            0
        };
        let right = if card.gaps.right {
            share(m.width, true)
        } else {
            0
        };
        let top = if card.gaps.top {
            share(m.height, false)
        } else {
            0
        };
        let bottom = if card.gaps.bottom {
            share(m.height, true)
        } else {
            0
        };
        let outer = PixelRect::new(
            cells.x.saturating_sub(left),
            cells.y.saturating_sub(top),
            cells.width + left + right,
            cells.height + top + bottom,
        );
        let radius = (RADIUS * line).min(outer.width / 2).min(outer.height / 2);
        Self {
            cells,
            outer,
            radius,
            line,
        }
    }

    /// What the pixel (x, y) is; `None` outside the outer rectangle.
    pub fn classify(&self, x: u32, y: u32) -> Option<Part> {
        let o = self.outer;
        if !o.contains(x, y) {
            return None;
        }
        let r = self.radius;
        let centre = |p: u32, from: u32, to: u32| {
            if p < from + r {
                Some(from + r)
            } else if p >= to.saturating_sub(r) {
                Some(to.saturating_sub(r))
            } else {
                None
            }
        };
        if let (Some(cx), Some(cy)) = (centre(x, o.x, o.right()), centre(y, o.y, o.bottom())) {
            // Doubled coordinates: the pixel's centre against the circle.
            let dx = (2 * i64::from(x) + 1 - 2 * i64::from(cx)).pow(2);
            let dy = (2 * i64::from(y) + 1 - 2 * i64::from(cy)).pow(2);
            let d2 = dx + dy;
            let outer = (2 * i64::from(r)).pow(2);
            let inner = (2 * i64::from(r.saturating_sub(self.line))).pow(2);
            if d2 > outer {
                return Some(Part::Outside);
            }
            if d2 > inner {
                return Some(Part::Border);
            }
        } else if x < o.x + self.line
            || x >= o.right().saturating_sub(self.line)
            || y < o.y + self.line
            || y >= o.bottom().saturating_sub(self.line)
        {
            return Some(Part::Border);
        }
        Some(if self.cells.contains(x, y) {
            Part::Inside
        } else {
            Part::Fill
        })
    }

    /// The pixels near the edge, where [`Geometry::classify`] says anything but `Inside`: a
    /// rectangle inside which a clip needs no look at the pixels.
    pub fn untouched(&self) -> PixelRect {
        let band = self.radius.max(self.line);
        let c = self.cells;
        PixelRect::new(
            c.x + band,
            c.y + band,
            c.width.saturating_sub(2 * band),
            c.height.saturating_sub(2 * band),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::CellMetrics;

    fn grid() -> GridLayout {
        GridLayout {
            cols: 40,
            rows: 20,
            origin_x: 0,
            origin_y: 0,
            cell: CellMetrics {
                width: 10,
                height: 20,
                baseline: 14,
                underline: 16,
                strike: 8,
                line: 1,
            },
        }
    }

    fn card(gaps: Gaps) -> Card {
        Card {
            col: 2,
            row: 1,
            cols: 10,
            rows: 5,
            gaps,
        }
    }

    #[test]
    fn a_card_grows_into_a_gap_cell_until_four_px_remain() {
        let both = Gaps {
            right: true,
            bottom: true,
            ..Gaps::default()
        };
        let g = Geometry::new(&card(both), &grid());
        // Cell 10 px wide: (10 - 4) / 2 = 3 px each side; 20 px high: 8 px.
        assert_eq!(g.cells, PixelRect::new(20, 20, 100, 100));
        assert_eq!(g.outer, PixelRect::new(20, 20, 103, 108));
        // The neighbouring card grows the same, so 4 px stay between them.
        let right = Card {
            col: 13,
            gaps: Gaps {
                left: true,
                ..Gaps::default()
            },
            ..card(Gaps::default())
        };
        let h = Geometry::new(&right, &grid());
        assert_eq!(h.outer.x - g.outer.right(), GAP);
    }

    #[test]
    fn an_odd_cell_still_leaves_exactly_four_px_between_two_cards() {
        let mut odd = grid();
        odd.cell.width = 11;
        odd.cell.height = 21;
        let before = Card {
            gaps: Gaps {
                right: true,
                bottom: true,
                ..Gaps::default()
            },
            ..card(Gaps::default())
        };
        let after_right = Card {
            col: 13,
            gaps: Gaps {
                left: true,
                ..Gaps::default()
            },
            ..card(Gaps::default())
        };
        let after_below = Card {
            row: 7,
            gaps: Gaps {
                top: true,
                ..Gaps::default()
            },
            ..card(Gaps::default())
        };
        let a = Geometry::new(&before, &odd);
        let r = Geometry::new(&after_right, &odd);
        let b = Geometry::new(&after_below, &odd);
        assert_eq!(r.outer.x - a.outer.right(), GAP);
        assert_eq!(b.outer.y - a.outer.bottom(), GAP);
    }

    #[test]
    fn a_flush_side_does_not_grow() {
        let g = Geometry::new(&card(Gaps::default()), &grid());
        assert_eq!(g.outer, g.cells);
    }

    #[test]
    fn corners_are_cut_by_an_eight_px_radius_and_the_edge_is_one_px() {
        let g = Geometry::new(&card(Gaps::default()), &grid());
        let o = g.outer;
        assert_eq!(g.classify(o.x, o.y), Some(Part::Outside));
        assert_eq!(
            g.classify(o.right() - 1, o.bottom() - 1),
            Some(Part::Outside)
        );
        // Straight edges: one px of border, then the card.
        assert_eq!(g.classify(o.x + 40, o.y), Some(Part::Border));
        assert_eq!(g.classify(o.x + 40, o.y + 1), Some(Part::Inside));
        assert_eq!(g.classify(o.x, o.y + 10), Some(Part::Border));
        assert_eq!(g.classify(o.x + 1, o.y + 10), Some(Part::Inside));
        // The arc: its middle pixel is on the border, the corner's far side is inside.
        assert_eq!(g.classify(o.x + 2, o.y + 2), Some(Part::Border));
        assert_eq!(g.classify(o.x + 8, o.y + 8), Some(Part::Inside));
        assert_eq!(g.classify(o.x - 1, o.y), None);
    }

    #[test]
    fn the_grown_part_is_filled_and_the_border_follows_the_outer_edge() {
        let g = Geometry::new(
            &card(Gaps {
                right: true,
                ..Gaps::default()
            }),
            &grid(),
        );
        let o = g.outer;
        assert_eq!(g.classify(o.right() - 2, o.y + 40), Some(Part::Fill));
        assert_eq!(g.classify(o.right() - 1, o.y + 40), Some(Part::Border));
        assert_eq!(
            g.classify(g.cells.right() - 1, o.y + 40),
            Some(Part::Inside)
        );
    }

    #[test]
    fn no_pixel_a_clip_inside_untouched_needs_to_look_at_is_special() {
        let g = Geometry::new(
            &card(Gaps {
                left: true,
                right: true,
                top: true,
                bottom: true,
            }),
            &grid(),
        );
        let u = g.untouched();
        for y in u.y..u.bottom() {
            for x in u.x..u.right() {
                assert_eq!(g.classify(x, y), Some(Part::Inside), "({x}, {y})");
            }
        }
    }
}
