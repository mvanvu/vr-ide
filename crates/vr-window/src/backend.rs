//! `PixelBackend`: a ratatui backend that paints cells into a [`Canvas`].
//!
//! Only the cells ratatui hands to `draw` are painted. The backend keeps its own copy of the grid
//! so it can repaint a cell after an overlay (cursor, IME preedit) moves away from it. Overlays
//! are painted in `flush`, which ratatui calls once per frame after positioning the cursor.

use std::io;

use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::{Cell, CellDiffOption};
use ratatui::layout::{Position, Rect, Size};
use ratatui::style::Modifier;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::canvas::{Canvas, PixelRect, blend};
use crate::card::{BORDER_ALPHA, Card, CardStyle, Geometry, Part};
use crate::font::{CellMetrics, FontConfig, FontError, FontSet, GlyphStyle};
use crate::palette::{Palette, Rgb};
use crate::picture::{Layer, PlacedPicture};

/// How the cursor is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Block,
    Bar,
    Underline,
    /// The block as an outline: the cursor of a window that is not focused.
    HollowBlock,
}

/// IME composing text, drawn underlined from a cell and not part of the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preedit {
    pub text: String,
    pub col: u16,
    pub row: u16,
    /// The IME's caret, in columns from `col`; `None`: the IME hides it (no cursor drawn).
    pub caret: Option<u16>,
}

/// Placement of the grid inside the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridLayout {
    pub cols: u16,
    pub rows: u16,
    /// Top-left pixel of cell (0, 0); the rest of the canvas is padding.
    pub origin_x: u32,
    pub origin_y: u32,
    pub cell: CellMetrics,
}

impl GridLayout {
    fn new(width: u32, height: u32, padding: u32, cell: CellMetrics) -> Self {
        // A window smaller than one cell still reports a 1x1 grid; painting clips to the canvas.
        let fit = |len: u32, step: u32| {
            (len.saturating_sub(padding.saturating_mul(2)) / step).clamp(1, u32::from(u16::MAX))
                as u16
        };
        Self {
            cols: fit(width, cell.width),
            rows: fit(height, cell.height),
            origin_x: padding,
            origin_y: padding,
            cell,
        }
    }

    /// The pixels of `span` cells starting at (col, row), clipped to the grid.
    #[must_use]
    pub fn cell_rect(&self, col: u16, row: u16, span: u16) -> PixelRect {
        let span = span.min(self.cols.saturating_sub(col));
        PixelRect::new(
            self.origin_x + u32::from(col) * self.cell.width,
            self.origin_y + u32::from(row) * self.cell.height,
            u32::from(span) * self.cell.width,
            self.cell.height,
        )
    }

    /// The cell under a pixel, `None` in the padding.
    #[must_use]
    pub fn cell_at(&self, x: u32, y: u32) -> Option<(u16, u16)> {
        let col = x.checked_sub(self.origin_x)? / self.cell.width;
        let row = y.checked_sub(self.origin_y)? / self.cell.height;
        (col < u32::from(self.cols) && row < u32::from(self.rows))
            .then_some((col as u16, row as u16))
    }
}

#[derive(Debug, Clone)]
struct Slot {
    cell: Cell,
    /// The right half of the wide cell to its left.
    covered: bool,
}

/// Largest padding accepted, in logical pixels.
const MAX_PADDING: u32 = 1000;

const EMPTY_SLOT: Slot = Slot {
    cell: Cell::EMPTY,
    covered: false,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct OverlayState {
    cursor: Option<(u16, u16, CursorShape)>,
    preedit: Option<Preedit>,
}

/// A ratatui backend drawing into an owned 0RGB [`Canvas`].
#[derive(Debug)]
pub struct PixelBackend {
    fonts: FontSet,
    palette: Palette,
    canvas: Canvas,
    /// Configured padding in logical pixels.
    padding: u32,
    layout: GridLayout,
    grid: Vec<Slot>,
    cursor: Position,
    cursor_visible: bool,
    cursor_blink_on: bool,
    cursor_shape: CursorShape,
    preedit: Option<Preedit>,
    /// Cells (col, row) the overlays were painted over, to restore when they move.
    overlay_cells: Vec<(u16, u16)>,
    overlay_painted: Option<OverlayState>,
    overlay_damaged: bool,
    /// Per grid row, the damaged pixel columns `[from, to)`.
    damage_rows: Vec<Option<(u32, u32)>>,
    damage_full: bool,
    cards: Vec<Card>,
    card_style: Option<CardStyle>,
    /// Cells of popups drawn over the cards: no card part or picture is painted on them.
    popups: Vec<Rect>,
    /// Pictures over the cells, the last one on top.
    pictures: Vec<Layer>,
}

impl PixelBackend {
    /// A backend over a `width` x `height` pixel canvas; the scale factor comes from the font
    /// config.
    #[must_use]
    pub fn new(fonts: FontSet, palette: Palette, width: u32, height: u32) -> Self {
        let layout = GridLayout::new(width, height, 0, fonts.metrics());
        let mut backend = Self {
            canvas: Canvas::new(width, height, palette.background),
            fonts,
            palette,
            padding: 0,
            layout,
            grid: Vec::new(),
            cursor: Position::ORIGIN,
            cursor_visible: true,
            cursor_blink_on: true,
            cursor_shape: CursorShape::Block,
            preedit: None,
            overlay_cells: Vec::new(),
            overlay_painted: None,
            overlay_damaged: false,
            damage_rows: Vec::new(),
            damage_full: true,
            cards: Vec::new(),
            card_style: None,
            popups: Vec::new(),
            pictures: Vec::new(),
        };
        backend.relayout(width, height);
        backend
    }

    #[must_use]
    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    #[must_use]
    pub fn layout(&self) -> GridLayout {
        self.layout
    }

    #[must_use]
    pub fn fonts(&self) -> &FontSet {
        &self.fonts
    }

    #[must_use]
    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Re-lays the grid for a new window size and scale factor. The grid is blank afterwards;
    /// ratatui's resize clears and redraws every cell.
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) -> Result<(), FontError> {
        let result = if (scale - self.fonts.config().scale).abs() <= f32::EPSILON {
            Ok(())
        } else {
            self.fonts.set_scale(scale)
        };
        self.relayout(width, height);
        result
    }

    /// Applies new font settings (reload); on error the old font stays.
    pub fn set_font_config(&mut self, config: &FontConfig) -> Result<(), FontError> {
        self.fonts.set_config(config)?;
        self.relayout(self.canvas.width(), self.canvas.height());
        Ok(())
    }

    /// Padding around the grid in logical pixels (multiplied by the scale factor).
    pub fn set_padding(&mut self, padding: u32) {
        self.padding = padding.min(MAX_PADDING);
        self.relayout(self.canvas.width(), self.canvas.height());
    }

    /// New theme colours; every cell is repainted.
    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
        self.canvas.fill(self.palette.background);
        self.repaint_grid();
    }

    pub fn set_cursor_shape(&mut self, shape: CursorShape) {
        self.cursor_shape = shape;
    }

    #[must_use]
    pub fn cursor_shape(&self) -> CursorShape {
        self.cursor_shape
    }

    /// The blink phase: `false` hides a visible cursor until it is `true` again.
    pub fn set_cursor_blink_on(&mut self, on: bool) {
        self.cursor_blink_on = on;
    }

    #[must_use]
    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    /// Where ratatui last put the cursor (shown or not); `Backend::get_cursor_position` needs
    /// `&mut self`.
    #[must_use]
    pub fn cursor_position(&self) -> Position {
        self.cursor
    }

    /// Shows IME composing text from a cell (`None` removes it). Takes effect on the next flush.
    pub fn set_preedit(&mut self, preedit: Option<Preedit>) {
        self.preedit = preedit.filter(|p| !p.text.is_empty());
    }

    /// Repaints the overlays now (ratatui's `flush` does the same).
    pub fn render_overlays(&mut self) {
        let preedit_cells = self.preedit_cells();
        // While composing the caret is the IME's, inside the preedit.
        let at = match &self.preedit {
            Some(p) => p
                .caret
                .map(|c| Position::new(p.col.saturating_add(c), p.row)),
            None => Some(self.cursor),
        };
        let shown = self.cursor_visible && self.cursor_blink_on;
        let cursor = at.filter(|_| shown).map(|at| {
            let raw = (
                at.x.min(self.layout.cols - 1),
                at.y.min(self.layout.rows - 1),
            );
            // On a preedit cell the cursor follows the preedit's cells, not the grid's.
            let on_preedit = preedit_cells
                .iter()
                .find(|(c, r, cell)| *r == raw.1 && (*c..*c + cell_width(cell)).contains(&raw.0));
            let (col, row) =
                on_preedit.map_or_else(|| self.lead_cell(raw.0, raw.1), |p| (p.0, p.1));
            (col, row, self.cursor_shape)
        });
        let wanted = OverlayState {
            cursor,
            preedit: self.preedit.clone(),
        };
        if !self.overlay_damaged && self.overlay_painted.as_ref() == Some(&wanted) {
            return;
        }
        for (col, row) in std::mem::take(&mut self.overlay_cells) {
            self.restore(col, row);
        }
        for (col, row, cell) in &preedit_cells {
            self.paint_layers(*col, *row, cell, None, false);
            for c in *col..(*col + cell_width(cell)).min(self.layout.cols) {
                self.overlay_cells.push((c, *row));
            }
        }
        if let Some((col, row, shape)) = wanted.cursor {
            let composing = preedit_cells
                .into_iter()
                .find(|(c, r, _)| (*c, *r) == (col, row));
            let on_grid = composing.is_none();
            let cell =
                composing.map_or_else(|| self.slot(col, row).cell.clone(), |(_, _, cell)| cell);
            self.paint_layers(col, row, &cell, Some(shape), on_grid);
            self.overlay_cells.push((col, row));
            if cell_width(&cell) == 2 && col + 1 < self.layout.cols {
                self.overlay_cells.push((col + 1, row));
            }
        }
        self.overlay_painted = Some(wanted);
        self.overlay_damaged = false;
    }

    /// The cells the preedit paints: its graphemes, underlined, in the colours of the cells
    /// below, plus a blank in the background colour for each half of a wide grid cell the
    /// preedit cuts at its ends, so no half glyph shows next to it.
    fn preedit_cells(&self) -> Vec<(u16, u16, Cell)> {
        let Some(p) = &self.preedit else {
            return Vec::new();
        };
        if p.row >= self.layout.rows || p.col >= self.layout.cols {
            return Vec::new();
        }
        let row = p.row;
        let blank = |slot: &Slot| {
            let mut cell = Cell::EMPTY;
            cell.bg = slot.cell.bg;
            cell
        };
        let mut cells = Vec::new();
        if p.col > 0 && self.slot(p.col, row).covered {
            cells.push((p.col - 1, row, blank(self.slot(p.col - 1, row))));
        }
        let mut col = p.col;
        for grapheme in p.text.graphemes(true) {
            if col >= self.layout.cols {
                break;
            }
            let under = &self.slot(col, row).cell;
            let mut cell = Cell::EMPTY;
            cell.set_symbol(grapheme);
            cell.fg = under.fg;
            cell.bg = under.bg;
            cell.modifier = Modifier::UNDERLINED;
            let width = cell_width(&cell);
            cells.push((col, row, cell));
            col += width;
        }
        if col < self.layout.cols && self.slot(col, row).covered {
            cells.push((col, row, blank(self.slot(col, row))));
        }
        cells
    }

    /// The damaged areas since the last call, for presenting only those; one rect per grid row
    /// (or the whole canvas after a resize / clear).
    pub fn take_damage(&mut self) -> Vec<PixelRect> {
        let rows = std::mem::replace(&mut self.damage_rows, vec![None; self.layout.rows as usize]);
        if std::mem::take(&mut self.damage_full) {
            return vec![self.canvas.bounds()];
        }
        rows.iter()
            .enumerate()
            .filter_map(|(row, span)| {
                let (from, to) = (*span)?;
                let y = self.layout.origin_y + row as u32 * self.layout.cell.height;
                // The last row also owns the leftover pixels below it (see `paint`).
                let height = if row + 1 == self.layout.rows as usize {
                    self.canvas.height().saturating_sub(y)
                } else {
                    self.layout.cell.height
                };
                Some(PixelRect::new(from, y, to - from, height))
                    .map(|r| r.intersect(&self.canvas.bounds()))
                    .filter(|r| !r.is_empty())
            })
            .collect()
    }

    fn relayout(&mut self, width: u32, height: u32) {
        let padding = (self.padding as f32 * self.fonts.config().scale).round() as u32;
        let old = self.layout;
        self.layout = GridLayout::new(width, height, padding, self.fonts.metrics());
        self.canvas = Canvas::new(width, height, self.palette.background);
        self.damage_rows = vec![None; self.layout.rows as usize];
        if (old.cols, old.rows) == (self.layout.cols, self.layout.rows) && !self.grid.is_empty() {
            // ratatui redraws only when the grid size changes, so the backend repaints what it
            // holds at the new metrics.
            self.repaint_grid();
        } else {
            self.grid = vec![EMPTY_SLOT; self.layout.cols as usize * self.layout.rows as usize];
            self.wiped();
        }
    }

    /// The canvas holds the background only. Nobody redraws the blank cells after this, so the
    /// pictures over them are painted again here.
    fn wiped(&mut self) {
        self.damage_full = true;
        self.reset_overlays();
        if !self.pictures.is_empty() {
            self.repaint_grid();
        }
    }

    /// Overlays were wiped together with the pixels under them.
    fn reset_overlays(&mut self) {
        self.overlay_cells.clear();
        self.overlay_painted = None;
    }

    fn repaint_grid(&mut self) {
        for row in 0..self.layout.rows {
            for col in 0..self.layout.cols {
                if !self.slot(col, row).covered {
                    let cell = self.slot(col, row).cell.clone();
                    self.paint(col, row, &cell, None);
                }
            }
        }
        self.damage_full = true;
        self.reset_overlays();
    }

    fn index(&self, col: u16, row: u16) -> usize {
        row as usize * self.layout.cols as usize + col as usize
    }

    fn slot(&self, col: u16, row: u16) -> &Slot {
        &self.grid[self.index(col, row)]
    }

    /// The cell whose pixels cover (col, row): its wide left neighbour when covered.
    fn lead_cell(&self, col: u16, row: u16) -> (u16, u16) {
        let col = col.min(self.layout.cols - 1);
        let row = row.min(self.layout.rows - 1);
        if col > 0 && self.slot(col, row).covered {
            (col - 1, row)
        } else {
            (col, row)
        }
    }

    /// Repaints a cell from the grid copy.
    fn restore(&mut self, col: u16, row: u16) {
        if col >= self.layout.cols || row >= self.layout.rows {
            return;
        }
        let (col, row) = self.lead_cell(col, row);
        let cell = self.slot(col, row).cell.clone();
        self.paint(col, row, &cell, None);
        // A narrow cell over a former wide cell's right half: that half was never repainted.
        if cell_width(&cell) == 1 && col + 1 < self.layout.cols && self.slot(col + 1, row).covered {
            let cover = self.slot(col + 1, row).cell.clone();
            self.paint(col + 1, row, &cover, None);
        }
    }

    /// Stores and paints one cell ratatui reports as changed.
    fn put(&mut self, col: u16, row: u16, cell: &Cell) {
        if col >= self.layout.cols || row >= self.layout.rows {
            return;
        }
        let width = cell_width(cell);
        let index = self.index(col, row);
        let was_wide = !self.grid[index].covered && cell_width(&self.grid[index].cell) == 2;
        self.grid[index] = Slot {
            cell: cell.clone(),
            covered: false,
        };
        if width == 2 && col + 1 < self.layout.cols {
            let mut cover = Cell::EMPTY;
            cover.bg = cell.bg;
            self.grid[index + 1] = Slot {
                cell: cover,
                covered: true,
            };
        } else if was_wide && col + 1 < self.layout.cols && self.grid[index + 1].covered {
            // The right half is no longer covered; ratatui does not resend an unchanged blank.
            self.grid[index + 1].covered = false;
            let cover = self.grid[index + 1].cell.clone();
            self.paint(col + 1, row, &cover, None);
        }
        self.paint(col, row, cell, None);
        self.repaint_meeting_neighbours(col, row, width);
        self.repaint_card_neighbours(col, row);
        if self
            .overlay_cells
            .iter()
            .any(|&(c, r)| r == row && (c == col || ((width == 2 || was_wide) && c == col + 1)))
        {
            self.overlay_damaged = true;
        }
    }

    /// Paints a cell and the pictures over it.
    fn paint(&mut self, col: u16, row: u16, cell: &Cell, cursor: Option<CursorShape>) {
        self.paint_layers(col, row, cell, cursor, true);
    }

    /// Paints a cell: background, glyph, decorations, the pictures over them if `pictures` (the
    /// IME preedit lies above them), and a cursor if asked.
    fn paint_layers(
        &mut self,
        col: u16,
        row: u16,
        cell: &Cell,
        cursor: Option<CursorShape>,
        pictures: bool,
    ) {
        let width = cell_width(cell);
        let rect = self.layout.cell_rect(col, row, width);
        if rect.is_empty() {
            return;
        }
        let shown = rect.intersect(&self.canvas.bounds());
        // The cell without its cursor, for the card parts, which keep their colour under it.
        let settled = cursor.filter(|_| !self.cards.is_empty()).map(|_| {
            self.paint_layers(col, row, cell, None, pictures);
            self.canvas.copy_of(shown)
        });
        let m = self.layout.cell;
        let modifier = cell.modifier;
        let mut fg = self.palette.fg(cell.fg);
        let mut bg = self.palette.bg(cell.bg);
        if modifier.contains(Modifier::REVERSED) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if modifier.contains(Modifier::DIM) {
            fg = blend(bg, fg, 140);
        }
        self.fill_leftover(col + width, row, rect, bg);
        let cursor_color = self.palette.cursor.unwrap_or(fg);
        let cell_bg = bg;
        if cursor == Some(CursorShape::Block) {
            (fg, bg) = (bg, cursor_color);
        }
        self.canvas.fill_rect(rect, bg);
        if cursor.is_none()
            && let Some(meet) = meet_color(cell)
        {
            self.fill_toward(col, row, rect, meet);
        }
        let symbol = cell.symbol();
        if let Some(line) = divider_line(symbol, rect, m.line)
            && !modifier.contains(Modifier::HIDDEN)
        {
            self.canvas.fill_rect(line, fg);
        } else if !modifier.contains(Modifier::HIDDEN) && !symbol.is_empty() && symbol != " " {
            let style = GlyphStyle {
                bold: modifier.contains(Modifier::BOLD),
                italic: modifier.contains(Modifier::ITALIC),
            };
            let (ox, oy) = (rect.x as i32, rect.y as i32);
            for image in self.fonts.glyph_in(symbol, style, width) {
                self.canvas.draw_glyph(image, ox, oy, rect, fg);
            }
        }
        let line = |offset: i32| {
            PixelRect::new(
                rect.x,
                (rect.y as i32 + offset).max(0) as u32,
                rect.width,
                m.line,
            )
            .intersect(&rect)
        };
        if modifier.contains(Modifier::UNDERLINED) {
            let color = self.palette.resolve_or(cell.underline_color, fg);
            self.canvas.fill_rect(line(m.underline), color);
        }
        if modifier.contains(Modifier::CROSSED_OUT) {
            self.canvas.fill_rect(line(m.strike), fg);
        }
        if pictures && cursor != Some(CursorShape::Block) {
            self.draw_pictures(col, row, width, cell_bg);
        }
        match cursor {
            Some(CursorShape::Bar) => {
                let bar = PixelRect::new(rect.x, rect.y, (m.line * 2).min(rect.width), rect.height);
                self.canvas.fill_rect(bar, cursor_color);
            }
            Some(CursorShape::Underline) => {
                let h = (m.line * 2).min(rect.height);
                let bar = PixelRect::new(rect.x, rect.bottom() - h, rect.width, h);
                self.canvas.fill_rect(bar, cursor_color);
            }
            Some(CursorShape::HollowBlock) => {
                let t = m.line.max(1);
                let (w, h) = (t.min(rect.width), t.min(rect.height));
                for edge in [
                    PixelRect::new(rect.x, rect.y, rect.width, h),
                    PixelRect::new(rect.x, rect.bottom() - h, rect.width, h),
                    PixelRect::new(rect.x, rect.y, w, rect.height),
                    PixelRect::new(rect.right() - w, rect.y, w, rect.height),
                ] {
                    self.canvas.fill_rect(edge, cursor_color);
                }
            }
            Some(CursorShape::Block) | None => {}
        }
        // Last, so the cursor and the text decorations stay inside the card's border.
        self.decorate(shown, settled.as_deref());
        self.damage(row, rect);
    }

    /// Draws `cards` (rounded, bordered blocks of cells) in `style`; none removes them. A change
    /// repaints the whole grid.
    pub fn set_cards(&mut self, cards: Vec<Card>, style: CardStyle) {
        if self.cards == cards && self.card_style == Some(style) {
            return;
        }
        self.cards = cards;
        self.card_style = Some(style);
        self.repaint_grid();
    }

    /// The cells of the popups drawn over the panels (palette, menus, dialogs): no card part or
    /// picture is painted on them. A change repaints the cells that were or are now under one.
    pub fn set_popups(&mut self, popups: Vec<Rect>) {
        if self.popups == popups {
            return;
        }
        let old = std::mem::replace(&mut self.popups, popups);
        if self.cards.is_empty() && self.pictures.is_empty() {
            return;
        }
        let grid = Rect::new(0, 0, self.layout.cols, self.layout.rows);
        let cells = old
            .iter()
            .chain(&self.popups)
            .flat_map(|rect| rect.intersection(grid).positions())
            .collect();
        self.repaint_cells(cells);
    }

    /// Draws `pictures` with real pixels over the cells, the last one on top: below popups,
    /// card borders, gaps, the cursor and the IME preedit. Only the cells a changed picture
    /// covered or covers are repainted.
    pub fn set_pictures(&mut self, pictures: Vec<PlacedPicture>) {
        let (old, new) = (&self.pictures, &pictures);
        let same = |(a, b): &(&Layer, &PlacedPicture)| a.placed.same(b);
        let head = old.iter().zip(new).take_while(same).count();
        if head == old.len() && head == new.len() {
            return;
        }
        let tail = old[head..]
            .iter()
            .rev()
            .zip(new[head..].iter().rev())
            .take_while(same)
            .count();
        let cells = old[head..old.len() - tail]
            .iter()
            .map(|layer| &layer.placed)
            .chain(&new[head..new.len() - tail])
            .flat_map(|p| p.cells(&self.layout).positions())
            .filter(|&at| self.shows_pictures(at))
            .collect();
        let mut old = std::mem::take(&mut self.pictures);
        self.pictures = pictures
            .into_iter()
            .map(|placed| Layer::new(placed, &mut old))
            .collect();
        self.repaint_cells(cells);
    }

    /// Whether a picture may cover the cell: not under a popup, and not in a gap next to a card.
    fn shows_pictures(&self, at: Position) -> bool {
        if self.popups.iter().any(|popup| popup.contains(at)) {
            return false;
        }
        let mut in_gap = false;
        for card in &self.cards {
            if Rect::new(card.col, card.row, card.cols, card.rows).contains(at) {
                return true;
            }
            let near = |p: u16, first: u16, count: u16, before: bool, after: bool| {
                let end = u32::from(first) + u32::from(count) + u32::from(after);
                p >= first.saturating_sub(u16::from(before)) && u32::from(p) < end
            };
            let gaps = card.gaps;
            in_gap |= near(at.x, card.col, card.cols, gaps.left, gaps.right)
                && near(at.y, card.row, card.rows, gaps.top, gaps.bottom);
        }
        !in_gap
    }

    /// Draws the pictures over the `width` cells from (col, row); `under` is their background.
    fn draw_pictures(&mut self, col: u16, row: u16, width: u16, under: Rgb) {
        if self.pictures.is_empty() {
            return;
        }
        for col in col..(col + width).min(self.layout.cols) {
            if !self.shows_pictures(Position::new(col, row)) {
                continue;
            }
            let clip = self.layout.cell_rect(col, row, 1);
            for layer in &mut self.pictures {
                layer.draw(&self.layout, clip, under, &mut self.canvas);
            }
        }
    }

    /// Repaints each of `cells` once, a wide cell for either half.
    fn repaint_cells(&mut self, cells: Vec<Position>) {
        let mut leads: Vec<(u16, u16)> = cells
            .into_iter()
            .map(|at| self.lead_cell(at.x, at.y))
            .collect();
        leads.sort_unstable_by_key(|&(col, row)| (row, col));
        leads.dedup();
        for (col, row) in leads {
            let cell = self.slot(col, row).cell.clone();
            self.paint(col, row, &cell, None);
            if self.overlay_cells.contains(&(col, row)) {
                self.overlay_damaged = true;
            }
        }
    }

    /// The pixels of the popups' cells inside `clip`.
    fn popup_pixels(&self, clip: PixelRect) -> Vec<PixelRect> {
        let m = self.layout.cell;
        self.popups
            .iter()
            .map(|r| {
                PixelRect::new(
                    self.layout.origin_x + u32::from(r.x) * m.width,
                    self.layout.origin_y + u32::from(r.y) * m.height,
                    u32::from(r.width) * m.width,
                    u32::from(r.height) * m.height,
                )
                .intersect(&clip)
            })
            .filter(|r| !r.is_empty())
            .collect()
    }

    /// Paints the cards' corners, borders and the parts grown into gap cells, inside `clip`.
    /// `settled` holds the pixels of `clip` as they are without the cursor now painted there.
    fn decorate(&mut self, clip: PixelRect, settled: Option<&[Rgb]>) {
        let Some(style) = self.card_style else {
            return;
        };
        let popups = self.popup_pixels(clip);
        for i in 0..self.cards.len() {
            let card = self.cards[i];
            let g = Geometry::new(&card, &self.layout);
            let area = g.outer.intersect(&clip);
            let calm = g.untouched();
            if area.is_empty()
                || (clip.x >= calm.x
                    && clip.right() <= calm.right()
                    && clip.y >= calm.y
                    && clip.bottom() <= calm.bottom())
            {
                continue;
            }
            for y in area.y..area.bottom() {
                for x in area.x..area.right() {
                    if popups.iter().any(|p| p.contains(x, y)) {
                        continue;
                    }
                    let Some(part) = g.classify(x, y) else {
                        continue;
                    };
                    let color = match part {
                        Part::Inside => continue,
                        _ if let Some(settled) = settled => {
                            settled[((y - clip.y) * clip.width + (x - clip.x)) as usize]
                        }
                        Part::Outside => style.window,
                        Part::Fill => self.card_cell_bg(&card, x, y),
                        Part::Border => {
                            let base = if g.cells.contains(x, y) {
                                self.canvas.pixel(x, y)
                            } else {
                                self.card_cell_bg(&card, x, y)
                            };
                            blend(base, style.border, BORDER_ALPHA)
                        }
                    };
                    self.canvas.fill_rect(PixelRect::new(x, y, 1, 1), color);
                }
            }
        }
    }

    /// The background of the card's cell nearest to the pixel (x, y).
    fn card_cell_bg(&self, card: &Card, x: u32, y: u32) -> Rgb {
        let m = self.layout.cell;
        let near = |p: u32, origin: u32, step: u32, first: u16, count: u16| {
            let i = (p.saturating_sub(origin) / step) as u16;
            i.clamp(first, first + count.saturating_sub(1))
        };
        let col = near(x, self.layout.origin_x, m.width, card.col, card.cols);
        let row = near(y, self.layout.origin_y, m.height, card.row, card.rows);
        let (col, row) = self.lead_cell(col, row);
        let cell = &self.slot(col, row).cell;
        let bg = self.palette.bg(cell.bg);
        if cell.modifier.contains(Modifier::REVERSED) {
            self.palette.fg(cell.fg)
        } else {
            bg
        }
    }

    /// Repaints the cells around a card's edge cell just painted: what they show of the card
    /// (the part grown into the gap) is that cell's colour.
    fn repaint_card_neighbours(&mut self, col: u16, row: u16) {
        let (cols, rows) = (i32::from(self.layout.cols), i32::from(self.layout.rows));
        for i in 0..self.cards.len() {
            let card = self.cards[i];
            let (c0, r0) = (i32::from(card.col), i32::from(card.row));
            let (c1, r1) = (c0 + i32::from(card.cols), r0 + i32::from(card.rows));
            let (c, r) = (i32::from(col), i32::from(row));
            let edge = c >= c0
                && c < c1
                && r >= r0
                && r < r1
                && (c == c0 || c == c1 - 1 || r == r0 || r == r1 - 1);
            if !edge {
                continue;
            }
            for dr in -1..=1 {
                for dc in -1..=1 {
                    let (nc, nr) = (c + dc, r + dr);
                    let outside = nc < c0 || nc >= c1 || nr < r0 || nr >= r1;
                    if outside && nc >= 0 && nr >= 0 && nc < cols && nr < rows {
                        let (nc, nr) = (nc as u16, nr as u16);
                        if !self.slot(nc, nr).covered {
                            let cell = self.slot(nc, nr).cell.clone();
                            self.paint(nc, nr, &cell, None);
                        }
                    }
                }
            }
        }
    }

    /// The parts of a meeting line cell (`meet_color`) that face a neighbour whose background is
    /// `meet`, painted in it: the half toward a side neighbour, the quarter toward a diagonal
    /// one. The line glyph is drawn over them, so a filled area reaches the line's middle.
    fn fill_toward(&mut self, col: u16, row: u16, rect: PixelRect, meet: ratatui::style::Color) {
        let faces = |dc: i32, dr: i32| {
            let (c, r) = (i32::from(col) + dc, i32::from(row) + dr);
            if c < 0
                || r < 0
                || c >= i32::from(self.layout.cols)
                || r >= i32::from(self.layout.rows)
            {
                return false;
            }
            let (c, r) = self.lead_cell(c as u16, r as u16);
            self.slot(c, r).cell.bg == meet
        };
        let (hw, hh) = (rect.width / 2, rect.height / 2);
        let (left, top) = (rect.x, rect.y);
        let (mid_x, mid_y) = (rect.x + hw, rect.y + hh);
        let (rw, bh) = (rect.width - hw, rect.height - hh);
        let parts = [
            ((-1, 0), PixelRect::new(left, top, hw, rect.height)),
            ((1, 0), PixelRect::new(mid_x, top, rw, rect.height)),
            ((0, -1), PixelRect::new(left, top, rect.width, hh)),
            ((0, 1), PixelRect::new(left, mid_y, rect.width, bh)),
            ((-1, -1), PixelRect::new(left, top, hw, hh)),
            ((1, -1), PixelRect::new(mid_x, top, rw, hh)),
            ((-1, 1), PixelRect::new(left, mid_y, hw, bh)),
            ((1, 1), PixelRect::new(mid_x, mid_y, rw, bh)),
        ];
        let facing: Vec<bool> = parts.iter().map(|&((dc, dr), _)| faces(dc, dr)).collect();
        let rgb = self.palette.bg(meet);
        for ((_, part), on) in parts.into_iter().zip(facing) {
            if on {
                self.canvas.fill_rect(part, rgb);
            }
        }
    }

    /// Repaints the meeting line cells around a cell just painted: what they fill depends on
    /// their neighbours' backgrounds.
    fn repaint_meeting_neighbours(&mut self, col: u16, row: u16, width: u16) {
        for dr in -1..=1i32 {
            for dc in -1..=i32::from(width) {
                if dr == 0 && (0..i32::from(width)).contains(&dc) {
                    continue;
                }
                let (c, r) = (i32::from(col) + dc, i32::from(row) + dr);
                if c < 0
                    || r < 0
                    || c >= i32::from(self.layout.cols)
                    || r >= i32::from(self.layout.rows)
                {
                    continue;
                }
                let (c, r) = (c as u16, r as u16);
                let slot = self.slot(c, r);
                if slot.covered || meet_color(&slot.cell).is_none() {
                    continue;
                }
                let cell = slot.cell.clone();
                self.paint(c, r, &cell, None);
                if self.overlay_cells.contains(&(c, r)) {
                    self.overlay_damaged = true;
                }
            }
        }
    }

    /// The pixels between the last whole cell and the padding (a window size that is not a
    /// multiple of the cell) take the background of the last column's and last row's cells, so
    /// a status bar or a panel reaches the window's edge instead of leaving a strip.
    fn fill_leftover(&mut self, end_col: u16, row: u16, rect: PixelRect, bg: Rgb) {
        let right_edge = self.canvas.width().saturating_sub(self.layout.origin_x);
        let bottom_edge = self.canvas.height().saturating_sub(self.layout.origin_y);
        let below = if row + 1 >= self.layout.rows {
            bottom_edge.saturating_sub(rect.bottom())
        } else {
            0
        };
        if below > 0 {
            let strip = PixelRect::new(rect.x, rect.bottom(), rect.width, below);
            self.canvas.fill_rect(strip, bg);
        }
        if end_col >= self.layout.cols && right_edge > rect.right() {
            let strip = PixelRect::new(
                rect.right(),
                rect.y,
                right_edge - rect.right(),
                rect.height + below,
            );
            self.canvas.fill_rect(strip, bg);
            self.damage(row, strip);
        }
    }

    fn damage(&mut self, row: u16, rect: PixelRect) {
        if let Some(span) = self.damage_rows.get_mut(row as usize) {
            *span = Some(match *span {
                Some((from, to)) => (from.min(rect.x), to.max(rect.right())),
                None => (rect.x, rect.right()),
            });
        }
    }

    fn clear_cells(&mut self, from: usize, to: usize) {
        let cols = self.layout.cols as usize;
        for i in from..to.min(self.grid.len()) {
            self.put((i % cols) as u16, (i / cols) as u16, &Cell::EMPTY);
        }
    }
}

impl Palette {
    fn resolve_or(&self, color: ratatui::style::Color, default: Rgb) -> Rgb {
        if color == ratatui::style::Color::Reset {
            default
        } else {
            self.fg(color)
        }
    }
}

/// The glyphs of a divider under the pointer or being dragged, drawn as a line instead of from
/// the font: [`HOT_LINES`] line thicknesses thick (VS Code's 4 px sash), centred across the cell
/// and spanning it along its length. At rest the divider cell is blank (the gap between panels).
/// vr-ide draws them where the window shows its cells (`vr_ide::divider`, checked equal at
/// compile time).
pub const DIVIDER_V_HOT: char = '\u{2590}';
pub const DIVIDER_H_HOT: char = '\u{2584}';

/// Thickness of a hot divider in line thicknesses: the 4 px of VS Code's sash.
pub const HOT_LINES: u32 = 4;

/// The line a divider glyph draws inside `cell` (`line` px is one thickness); `None` for any
/// other symbol.
fn divider_line(symbol: &str, cell: PixelRect, line: u32) -> Option<PixelRect> {
    let mut chars = symbol.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let vertical = match c {
        DIVIDER_V_HOT => true,
        DIVIDER_H_HOT => false,
        _ => return None,
    };
    let thick = line.max(1) * HOT_LINES;
    Some(if vertical {
        let w = thick.min(cell.width);
        PixelRect::new(cell.x + (cell.width - w) / 2, cell.y, w, cell.height)
    } else {
        let h = thick.min(cell.height);
        PixelRect::new(cell.x, cell.y + (cell.height - h) / 2, cell.width, h)
    })
}

/// The meet colour of a box-drawing line cell: its underline colour when it is not underlined.
/// A cell says with it that a filled area (cells with that background) lies beside the line,
/// and the parts of the cell facing that area take its colour (`PixelBackend::fill_toward`),
/// so the fill reaches the line instead of stopping half a cell short of it. A terminal draws
/// no underline without the modifier, so there the hint shows nothing.
fn meet_color(cell: &Cell) -> Option<ratatui::style::Color> {
    let mut chars = cell.symbol().chars();
    let c = chars.next()?;
    let line = chars.next().is_none() && ('\u{2500}'..='\u{257F}').contains(&c);
    (line
        && cell.underline_color != ratatui::style::Color::Reset
        && !cell.modifier.contains(Modifier::UNDERLINED))
    .then_some(cell.underline_color)
}

/// Cells a symbol occupies, as ratatui counts them (1 or 2).
pub fn cell_width(cell: &Cell) -> u16 {
    let width = match cell.diff_option {
        CellDiffOption::ForcedWidth(n) => usize::from(n.get()),
        _ => cell.symbol().width(),
    };
    width.clamp(1, 2) as u16
}

impl Backend for PixelBackend {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        for (col, row, cell) in content {
            if cell.diff_option != CellDiffOption::Skip {
                self.put(col, row, cell);
            }
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.cursor_visible = false;
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.cursor_visible = true;
        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.cursor = position.into();
        Ok(())
    }

    fn clear(&mut self) -> io::Result<()> {
        self.canvas.fill(self.palette.background);
        self.grid.fill(EMPTY_SLOT);
        self.wiped();
        Ok(())
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        let cols = self.layout.cols as usize;
        let (col, row) = (
            usize::from(self.cursor.x).min(cols - 1),
            usize::from(self.cursor.y).min(self.layout.rows as usize - 1),
        );
        let at = row * cols + col;
        match clear_type {
            ClearType::All => return self.clear(),
            ClearType::AfterCursor => self.clear_cells(at, self.grid.len()),
            ClearType::BeforeCursor => self.clear_cells(0, at + 1),
            ClearType::CurrentLine => self.clear_cells(row * cols, (row + 1) * cols),
            ClearType::UntilNewLine => self.clear_cells(at, (row + 1) * cols),
        }
        Ok(())
    }

    fn size(&self) -> io::Result<Size> {
        Ok(Size::new(self.layout.cols, self.layout.rows))
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        let px = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        Ok(WindowSize {
            columns_rows: Size::new(self.layout.cols, self.layout.rows),
            pixels: Size::new(px(self.canvas.width()), px(self.canvas.height())),
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.render_overlays();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
