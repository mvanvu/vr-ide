//! The screen a program leaves behind when it leaves the alternate screen as it exits.
//!
//! Full-screen programs (vim, less, htop) draw on the alternate screen and switch back to
//! the main screen as they quit, so once they are gone the view would show only the main
//! screen, which for a program started in its own terminal is empty. The reader therefore copies
//! the alternate screen just before a sequence that leaves it, and the snapshot of an exited
//! program shows that copy, with whatever the program printed on the main screen afterwards
//! below it, unless a program the terminal's program ran left it and the terminal's program went
//! on in the main screen (see [`Left::holds`]).

use crate::types::{Cell, Cursor, Grid};

/// Longest `ESC [ ?` parameter list looked at; anything longer is no mode reset we track.
const MAX_PARAMS: usize = 32;

/// The alternate screen as it was just before the program left it.
#[derive(Clone)]
pub(crate) struct Left {
    pub grid: Grid,
    /// The main screen's cursor line just after leaving, counted from the top of the history.
    pub line: usize,
    /// The history's length just after leaving.
    pub history: usize,
    /// The columns when it was left: a width change re-wraps the main screen and moves `line`.
    pub cols: usize,
    /// The terminal's own program (its process group held the terminal) left the screen, not a
    /// program it ran (vim in a shell): that program is the one that exits, so keys sent to it
    /// while it shuts down change nothing.
    pub root: bool,
    /// Keys were sent to the program after it left.
    pub input: bool,
    /// The view, fixed when the width changed after the exit (rows of [`content`]).
    pub frozen: Option<Grid>,
}

impl Left {
    /// The copy still shows the last screen of an exited program whose main screen (at the
    /// bottom of its view) is `main`, in a history of at most `cap` lines: the program that
    /// left was the terminal's own or no key reached the terminal since, and `line` still finds
    /// the rows written after leaving (or the view was fixed before a width change).
    pub fn holds(&self, main: &Grid, cap: usize) -> bool {
        if self.input && !self.root {
            return false;
        }
        if self.frozen.is_some() {
            return true;
        }
        // `line` finds the rows written after leaving only while every line that scrolled up
        // since then grew the history: not at its cap, where old lines drop out instead, nor
        // after it was cleared. Without a history (cap 0) nothing drops out of it; only output
        // that scrolls the screen after leaving would be missed.
        let counted =
            cap == 0 || (main.scrollback_len < cap && main.scrollback_len >= self.history);
        counted && main.cols == self.cols
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// `bytes[start..end]` is a private mode set (`enter`) or reset naming the alternate screen.
    Switch {
        start: usize,
        end: usize,
        enter: bool,
    },
    /// `bytes[start..]` may be the beginning of one; hold it until more output comes.
    Partial(usize),
    None,
}

/// The first private mode set or reset (`ESC [ ? Pm h` / `l`) naming 1049, 1047 or 47 in `bytes`.
pub(crate) fn find_switch(bytes: &[u8]) -> Found {
    let mut from = 0;
    while let Some(i) = bytes[from..]
        .iter()
        .position(|&b| b == 0x1b)
        .map(|i| from + i)
    {
        from = i + 1;
        let rest = &bytes[i + 1..];
        match rest {
            [] | [b'['] => return Found::Partial(i),
            [b'[', b'?', ..] => {}
            _ => continue,
        }
        let params = &rest[2..];
        let len = params
            .iter()
            .take(MAX_PARAMS + 1)
            .position(|&b| !(b.is_ascii_digit() || b == b';'));
        let Some(len) = len else {
            if params.len() <= MAX_PARAMS {
                return Found::Partial(i);
            }
            continue;
        };
        if matches!(params[len], b'h' | b'l')
            && params[..len]
                .split(|&b| b == b';')
                .any(|p| matches!(p, b"1049" | b"1047" | b"47"))
        {
            return Found::Switch {
                start: i,
                end: i + 3 + len + 1,
                enter: params[len] == b'h',
            };
        }
    }
    Found::None
}

fn blank() -> Cell {
    Cell {
        ch: " ".into(),
        ..Cell::default()
    }
}

fn used_rows(g: &Grid) -> usize {
    (0..g.rows)
        .rev()
        .find(|&r| !g.row_text(r).is_empty())
        .map_or(0, |r| r + 1)
}

fn push_row(cells: &mut Vec<Cell>, src: &Grid, row: usize, cols: usize) {
    for c in 0..cols {
        let cell = src.cell(row, c).cloned().unwrap_or_else(blank);
        // A wide character whose right half is cut off would draw past the edge.
        let cut = c + 1 == cols && cell.flags.wide;
        cells.push(if cut { blank() } else { cell });
    }
}

/// The rows that stand for the program's last screen, given `main` (its main screen at the
/// bottom of its history, at the width it was left at): the kept screen's rows that hold
/// text, then the main-screen rows written after leaving. `None` when the kept screen holds
/// no text or what came after leaving fills the screen (the main screen then shows as it is).
pub(crate) fn content(left: &Left, main: &Grid) -> Option<Grid> {
    let start = left.line.saturating_sub(main.scrollback_len);
    let after = match (0..main.rows).rev().find(|&r| !main.row_text(r).is_empty()) {
        Some(last) if last >= start => start..last + 1,
        _ => start..start,
    };
    let kept = used_rows(&left.grid);
    if kept == 0 || after.len() >= main.rows {
        return None;
    }
    let cols = main.cols;
    let rows = kept + after.len();
    let mut cells = Vec::with_capacity(rows * cols);
    for r in 0..kept {
        push_row(&mut cells, &left.grid, r, cols);
    }
    for r in after {
        push_row(&mut cells, main, r, cols);
    }
    Some(Grid {
        cells,
        rows,
        cols,
        ..Grid::default()
    })
}

/// `content` in `main`'s size, cursor hidden: its bottom rows when they do not all fit (the
/// kept screen loses rows at its top), blank rows below when they leave room, each row cut or
/// padded to the width.
fn fit(content: &Grid, main: Grid) -> Grid {
    let cols = main.cols;
    let mut cells = Vec::with_capacity(main.rows * cols);
    for r in content.rows.saturating_sub(main.rows)..content.rows {
        push_row(&mut cells, content, r, cols);
    }
    cells.resize_with(main.rows * cols, blank);
    Grid {
        cells,
        // `main`'s wraps and links belong to rows this view no longer shows.
        wrapped: Vec::new(),
        hyperlinks: Vec::new(),
        // The emulator's selection is on the main screen, which this view does not show.
        selection: None,
        cursor: Cursor {
            visible: false,
            ..main.cursor
        },
        ..main
    }
}

/// `main` (an exited program's main screen at the bottom of its history) showing the
/// program's last screen ([`content`], or the view fixed before a width change) in its place;
/// `main` as it is when there is none.
pub(crate) fn compose(left: &Left, main: Grid) -> Grid {
    let built;
    let shown = match &left.frozen {
        Some(frozen) => Some(frozen),
        None => {
            built = content(left, &main);
            built.as_ref()
        }
    };
    match shown {
        Some(c) => fit(c, main),
        None => main,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_resets_that_leave_the_alternate_screen() {
        let b = b"ab\x1b[?1049lcd";
        assert_eq!(
            find_switch(b),
            Found::Switch {
                start: 2,
                end: 10,
                enter: false
            }
        );
        assert_eq!(&b[2..10], b"\x1b[?1049l");
        assert_eq!(
            find_switch(b"\x1b[?25l\x1b[?1006;47l"),
            Found::Switch {
                start: 6,
                end: 17,
                enter: false
            }
        );
        assert_eq!(
            find_switch(b"\x1b[?1047l"),
            Found::Switch {
                start: 0,
                end: 8,
                enter: false
            }
        );
        assert_eq!(
            find_switch(b"x\x1b[?1049h"),
            Found::Switch {
                start: 1,
                end: 9,
                enter: true
            }
        );
    }

    #[test]
    fn other_sequences_are_not_a_leave() {
        for b in [
            &b"\x1b[1049l"[..],
            b"\x1b[?10490l",
            b"\x1b[?25l text \x1b]0;t\x07",
            b"plain",
        ] {
            assert_eq!(find_switch(b), Found::None, "{b:?}");
        }
    }

    #[test]
    fn an_unfinished_sequence_at_the_end_is_held() {
        assert_eq!(find_switch(b"ab\x1b"), Found::Partial(2));
        assert_eq!(find_switch(b"ab\x1b["), Found::Partial(2));
        assert_eq!(find_switch(b"ab\x1b[?"), Found::Partial(2));
        assert_eq!(find_switch(b"ab\x1b[?10"), Found::Partial(2));
        assert_eq!(find_switch(b"\x1b[?25l\x1b[?1049;"), Found::Partial(6));
        let long = [&b"\x1b[?"[..], &[b'1'; MAX_PARAMS + 1]].concat();
        assert_eq!(find_switch(&long), Found::None);
    }

    fn grid(rows: usize, cols: usize, text: &[&str]) -> Grid {
        let mut cells = vec![blank(); rows * cols];
        for (r, line) in text.iter().enumerate() {
            for (c, ch) in line.chars().enumerate() {
                cells[r * cols + c].ch = ch.to_string();
            }
        }
        Grid {
            rows,
            cols,
            cells,
            ..Grid::default()
        }
    }

    fn kept(grid: Grid, line: usize) -> Left {
        Left {
            grid,
            line,
            history: 0,
            cols: 4,
            root: true,
            input: false,
            frozen: None,
        }
    }

    fn rows(g: &Grid) -> Vec<String> {
        (0..g.rows).map(|r| g.row_text(r)).collect()
    }

    #[test]
    fn compose_keeps_the_bottom_of_a_full_screen_that_no_longer_fits() {
        let left = kept(grid(4, 6, &["a", "b", "c", "d"]), 0);
        let out = compose(&left, grid(3, 4, &[]));
        assert_eq!(rows(&out), ["b", "c", "d"]);
        assert_eq!((out.rows, out.cols, out.cells.len()), (3, 4, 12));
        assert!(!out.cursor.visible);
    }

    #[test]
    fn compose_puts_later_main_rows_below_and_gives_way_when_they_fill_the_screen() {
        let left = kept(grid(4, 4, &["a", "b"]), 11);
        let mut main = grid(4, 4, &["old", "bye"]);
        main.scrollback_len = 10;
        assert_eq!(rows(&compose(&left, main.clone())), ["a", "b", "bye", ""]);
        let main = grid(2, 4, &["x", "y"]);
        let left = Left { line: 0, ..left };
        assert_eq!(rows(&compose(&left, main)), ["x", "y"]);
        let empty = kept(grid(4, 4, &[]), 0);
        assert_eq!(rows(&compose(&empty, grid(2, 4, &["m"]))), ["m", ""]);
    }

    #[test]
    fn compose_drops_a_wide_character_cut_at_the_edge() {
        let mut g = grid(1, 4, &["abcd"]);
        g.cells[2].ch = "字".into();
        g.cells[2].flags.wide = true;
        g.cells[3].ch = String::new();
        g.cells[3].flags.wide_spacer = true;
        let out = compose(&kept(g, 0), grid(1, 3, &[]));
        assert_eq!(rows(&out), ["ab"]);
    }

    #[test]
    fn holds_unless_keys_reached_a_program_that_went_on_or_the_history_lost_count() {
        let mut left = kept(grid(2, 4, &["a"]), 0);
        let main = grid(2, 4, &[]);
        assert!(left.holds(&main, 100), "no keys");
        left.input = true;
        assert!(left.holds(&main, 100), "keys to the terminal's own program");
        left.root = false;
        assert!(!left.holds(&main, 100), "keys after a program it ran left");
        left.input = false;
        assert!(left.holds(&main, 100), "a program it ran left, no keys");
        let mut full = main.clone();
        full.scrollback_len = 100;
        assert!(!left.holds(&full, 100), "history at its cap");
        left.history = 5;
        full.scrollback_len = 3;
        assert!(!left.holds(&full, 100), "history cleared since");
        assert!(left.holds(&main, 0), "no history kept at all");
        assert!(!left.holds(&grid(2, 6, &[]), 100), "another width");
        left.frozen = Some(grid(1, 4, &["a"]));
        assert!(
            left.holds(&grid(2, 6, &[]), 100),
            "fixed before the width changed"
        );
    }

    #[test]
    fn a_fixed_view_is_cut_or_padded_to_the_size() {
        let mut left = kept(grid(2, 4, &[]), 0);
        left.frozen = Some(grid(3, 4, &["abcd", "e", "f"]));
        assert_eq!(rows(&compose(&left, grid(2, 2, &[]))), ["e", "f"]);
        assert_eq!(
            rows(&compose(&left, grid(4, 6, &[]))),
            ["abcd", "e", "f", ""]
        );
    }
}
