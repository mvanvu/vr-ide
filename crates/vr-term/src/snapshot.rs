//! Copies the emulator's screen into vr-term's own [`Grid`].

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::cell::{Cell as TermCell, Flags, Hyperlink};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as TermColor, CursorShape as TermShape, NamedColor};

use crate::hyperlink::MAX_LINK_LEN;
use crate::types::{
    Cell, CellFlags, Color, Cursor, CursorShape, Grid, HyperlinkRun, Modes, SelectionSpan,
};

/// The emulator's cells copied as they are: taken under the emulator lock, converted after it is
/// released so the reader is held up only for a plain copy.
pub(crate) struct Capture {
    raw: Vec<TermCell>,
    grid: Grid,
    /// The prompt number stamped on the line just above the view (see [`crate::marks`]).
    above: Option<u64>,
}

impl Capture {
    /// The view rows a prompt starts on, with its number: the first row stamped with a number
    /// the row above (in the history too) does not carry.
    pub(crate) fn prompt_rows(&self) -> Vec<(usize, u64)> {
        let cols = self.grid.cols.max(1);
        let mut out = Vec::new();
        let mut prev = self.above;
        for (r, row) in self.raw.chunks(cols).enumerate() {
            let seq = crate::marks::row_seq(row);
            if let Some(s) = seq
                && prev != Some(s)
            {
                out.push((r, s));
            }
            prev = seq;
        }
        out
    }

    pub(crate) fn into_grid(self, title: Option<String>) -> Grid {
        let mut grid = self.grid;
        grid.cells = self.raw.iter().map(cell).collect();
        let cols = grid.cols.max(1);
        grid.wrapped = self
            .raw
            .chunks(cols)
            .map(|row| {
                row.last()
                    .is_some_and(|c| c.flags.contains(Flags::WRAPLINE))
            })
            .collect();
        grid.hyperlinks = hyperlinks(&self.raw, cols);
        grid.title = title;
        grid
    }
}

/// Most URI bytes one snapshot compares and copies for cells whose link came from another
/// OSC 8 sequence than their left neighbour's; links past it are left out. A screen of
/// distinct long links then costs a bounded amount per frame, while a usual screen
/// (`ls --hyperlink`: one short link per name) stays far under it.
const HYPERLINK_BUDGET: usize = 256 * 1024;

/// The OSC 8 hyperlinks of `raw` (row-major, `cols` per row) as runs of neighbouring cells of
/// one row with the same URI. A URI over [`MAX_LINK_LEN`] is no link here. Cells written under
/// one OSC 8 sequence share its URI's buffer, so the same link is told by that address in
/// O(1); only a link from another sequence is compared and copied, within
/// [`HYPERLINK_BUDGET`].
fn hyperlinks(raw: &[TermCell], cols: usize) -> Vec<HyperlinkRun> {
    let mut runs: Vec<HyperlinkRun> = Vec::new();
    let mut prev: Option<Hyperlink> = None;
    let mut budget = HYPERLINK_BUDGET;
    for (i, c) in raw.iter().enumerate() {
        let Some(link) = c.hyperlink() else {
            continue;
        };
        // A prompt stamp is no link.
        if crate::marks::is_stamp(link.uri()) {
            continue;
        }
        let uri = link.uri();
        if uri.len() > MAX_LINK_LEN {
            continue;
        }
        let (row, col) = (i / cols, i % cols);
        let next_to = runs.last().is_some_and(|l| l.row == row && l.end == col);
        let same = prev.as_ref().is_some_and(|p| std::ptr::eq(p.uri(), uri));
        if let (true, true, Some(last)) = (next_to, same, runs.last_mut()) {
            last.end = col + 1;
            continue;
        }
        if uri.len() > budget {
            break;
        }
        budget -= uri.len();
        match runs.last_mut() {
            Some(last) if next_to && last.uri == uri => last.end = col + 1,
            _ => runs.push(HyperlinkRun {
                row,
                start: col,
                end: col + 1,
                uri: uri.to_string(),
            }),
        }
        prev = Some(link);
    }
    runs
}
pub(crate) fn capture<T: EventListener>(term: &Term<T>) -> Capture {
    let g = term.grid();
    let rows = g.screen_lines();
    let cols = g.columns();
    let history = g.history_size();
    let offset = g.display_offset();

    let mut raw = Vec::with_capacity(rows * cols);
    for r in 0..rows {
        let row = &g[Line(r as i32 - offset as i32)];
        raw.extend((0..cols).map(|c| row[Column(c)].clone()));
    }

    let content = term.renderable_content();
    let point = content.cursor.point;
    let row = point.line.0 + offset as i32;
    let shape = match content.cursor.shape {
        TermShape::Block | TermShape::Hidden => CursorShape::Block,
        TermShape::Underline => CursorShape::Underline,
        TermShape::Beam => CursorShape::Beam,
        TermShape::HollowBlock => CursorShape::HollowBlock,
    };
    let visible = content.cursor.shape != TermShape::Hidden && row >= 0 && (row as usize) < rows;
    let cursor = Cursor {
        row: row.max(0) as usize,
        col: point.column.0,
        shape,
        visible,
    };

    let selection = content
        .selection
        .and_then(|range| selection_span(range, &raw, rows, cols, offset));
    let grid = Grid {
        cols,
        rows,
        cells: Vec::new(),
        cursor,
        title: None,
        modes: modes(*term.mode()),
        scrollback_len: history,
        scroll_offset: offset,
        wrapped: Vec::new(),
        hyperlinks: Vec::new(),
        selection,
    };
    let above = (offset < history)
        .then(|| {
            let row = &g[Line(-(offset as i32) - 1)];
            crate::marks::row_seq((0..cols).map(|c| &row[Column(c)]))
        })
        .flatten();
    Capture { raw, grid, above }
}

/// The emulator's selection `range` in the view at `offset` lines into the history, whose
/// cells are `raw` (row-major, `cols` per row): cut off at the view's edges, and widened so a
/// wide character at either end is in it with both halves. `None` when it lies outside the view.
fn selection_span(
    range: SelectionRange,
    raw: &[TermCell],
    rows: usize,
    cols: usize,
    offset: usize,
) -> Option<SelectionSpan> {
    if rows == 0 || cols == 0 {
        return None;
    }
    let row = |line: Line| i64::from(line.0) + offset as i64;
    let (top, bottom) = (row(range.start.line), row(range.end.line));
    if bottom < 0 || top >= rows as i64 {
        return None;
    }
    let mut start = if top < 0 {
        (0, 0)
    } else {
        (top as usize, range.start.column.0.min(cols - 1))
    };
    let mut end = if bottom >= rows as i64 {
        (rows - 1, cols - 1)
    } else {
        (bottom as usize, range.end.column.0.min(cols - 1))
    };
    let flags = |(r, c): (usize, usize)| raw.get(r * cols + c).map(|cell| cell.flags);
    if start.1 > 0 && flags(start).is_some_and(|f| f.contains(Flags::WIDE_CHAR_SPACER)) {
        start.1 -= 1;
    }
    if end.1 + 1 < cols && flags(end).is_some_and(|f| f.contains(Flags::WIDE_CHAR)) {
        end.1 += 1;
    }
    Some(SelectionSpan { start, end })
}

pub(crate) fn modes(mode: TermMode) -> Modes {
    Modes {
        alt_screen: mode.contains(TermMode::ALT_SCREEN),
        mouse_reporting: mode.intersects(TermMode::MOUSE_MODE),
        mouse_drag: mode.contains(TermMode::MOUSE_DRAG),
        mouse_motion: mode.contains(TermMode::MOUSE_MOTION),
        sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
        bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
        app_cursor: mode.contains(TermMode::APP_CURSOR),
        app_keypad: mode.contains(TermMode::APP_KEYPAD),
    }
}

fn cell(c: &TermCell) -> Cell {
    let f = c.flags;
    let wide_spacer = f.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
    let ch = if wide_spacer {
        String::new()
    } else {
        let mut s = String::from(c.c);
        if let Some(marks) = c.zerowidth() {
            s.extend(marks);
        }
        s
    };
    Cell {
        ch,
        fg: color(c.fg),
        bg: color(c.bg),
        flags: CellFlags {
            bold: f.contains(Flags::BOLD),
            italic: f.contains(Flags::ITALIC),
            underline: f.intersects(Flags::ALL_UNDERLINES),
            inverse: f.contains(Flags::INVERSE),
            dim: f.contains(Flags::DIM),
            hidden: f.contains(Flags::HIDDEN),
            strikeout: f.contains(Flags::STRIKEOUT),
            wide: f.contains(Flags::WIDE_CHAR),
            wide_spacer,
        },
    }
}

fn color(c: TermColor) -> Color {
    match c {
        TermColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        TermColor::Indexed(i) => Color::Indexed(i),
        TermColor::Named(n) => {
            let n = n as usize;
            if n < 16 {
                Color::Indexed(n as u8)
            } else if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&n) {
                // Dim variants are the base colour; the DIM flag carries the dimming.
                Color::Indexed((n - NamedColor::DimBlack as usize) as u8)
            } else {
                Color::Default
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked(uri: &Hyperlink) -> TermCell {
        let mut c = TermCell::default();
        c.set_hyperlink(Some(uri.clone()));
        c
    }

    fn link(uri: &str) -> Hyperlink {
        Hyperlink::new(None::<String>, uri.to_string())
    }

    #[test]
    fn neighbouring_cells_of_one_link_make_one_run_per_row() {
        let a = link("https://a.example/x");
        let again = link("https://a.example/x");
        let b = link("https://b.example/");
        let raw = vec![
            linked(&a),
            linked(&a),
            linked(&again),
            linked(&b),
            TermCell::default(),
            linked(&a),
            linked(&a),
            TermCell::default(),
        ];
        let runs = hyperlinks(&raw, 4);
        let got: Vec<(usize, usize, usize, &str)> = runs
            .iter()
            .map(|r| (r.row, r.start, r.end, r.uri.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, 0, 3, "https://a.example/x"),
                (0, 3, 4, "https://b.example/"),
                (1, 1, 3, "https://a.example/x"),
            ]
        );
    }

    /// Hostile output: an OSC 8 URI of any length reaches the emulator; over the cap it is no
    /// link, so nothing compares or copies it on every frame.
    #[test]
    fn an_over_long_uri_gives_no_run() {
        let long = link(&format!("https://e.example/{}", "a".repeat(MAX_LINK_LEN)));
        let raw: Vec<TermCell> = (0..8).map(|_| linked(&long)).collect();
        assert!(hyperlinks(&raw, 4).is_empty());
        let at_cap = link(&"b".repeat(MAX_LINK_LEN));
        assert_eq!(hyperlinks(&[linked(&at_cap)], 4).len(), 1);
    }

    /// Every cell its own long link (one OSC 8 per character): the URI bytes compared and
    /// copied per snapshot stay within the budget.
    #[test]
    fn distinct_long_links_stay_within_the_budget() {
        let raw: Vec<TermCell> = (0..400)
            .map(|i| linked(&link(&format!("{i:04}{}", "u".repeat(MAX_LINK_LEN - 4)))))
            .collect();
        let runs = hyperlinks(&raw, 40);
        let bytes: usize = runs.iter().map(|r| r.uri.len()).sum();
        assert!(bytes <= HYPERLINK_BUDGET, "{bytes}");
        assert!(!runs.is_empty() && runs.len() < 400, "{}", runs.len());
    }
}
