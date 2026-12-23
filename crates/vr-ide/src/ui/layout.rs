//! Screen split: the explorer on the left (when shown), tab bar, find box (while open:
//! its fields and its result list, [`place_find_box`]) and editor on the right, notice
//! lines (only while a notice is shown) and the status bar across the whole width.

use ratatui::layout::Rect;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AppLayout {
    pub explorer: Rect,
    pub tabs: Rect,
    /// The find box (fields and result list), between the tab bar and the editor.
    pub find_bar: Rect,
    pub editor: Rect,
    /// The terminal panel (M5) under the editor, or right of it (T19): its tab bar row, then
    /// the terminal grid. Empty while the panel is hidden.
    pub terminal: Rect,
    /// The one-column separator left of a panel on the right (its drag handle); empty while
    /// the panel is at the bottom or hidden.
    pub terminal_sep: Rect,
    /// The one-row divider above a panel at the bottom (its drag handle); empty while the panel
    /// is on the right, hidden, or fills the whole editor area.
    pub terminal_top: Rect,
    pub notice: Rect,
    pub status: Rect,
    /// Nothing to show in the editor part: it takes no cells ([`hide_editor`]).
    pub editor_hidden: bool,
}

impl AppLayout {
    /// The part of the tab row that is drawn and hit-tested: the tab bar belongs to the editor
    /// part, so with a panel on the right it ends at the gap. `tabs` itself stays as is for the
    /// drag maths.
    pub fn tabs_strip(&self) -> Rect {
        Rect {
            width: self.tabs.width.min(self.editor.width),
            ..self.tabs
        }
    }

    /// The cells the panel takes over a hidden editor part: its column from the first row.
    pub fn filled_terminal(&self) -> Rect {
        let height = self.notice.y - self.tabs.y;
        Rect::new(self.editor.x, self.tabs.y, self.editor.width, height)
    }
}

/// What the side column shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    None,
    Explorer,
}

/// Narrowest screen that still gets an explorer next to the editor.
pub const EXPLORER_MIN_SCREEN: u16 = 30;

/// Explorer width for a screen `width` columns wide (0 = no room).
pub fn explorer_width(width: u16) -> u16 {
    if width < EXPLORER_MIN_SCREEN {
        return 0;
    }
    (width / 4).clamp(16, 40).min(width / 2)
}

/// `notice_rows` is capped so the editor keeps at least a third of the screen; the side
/// column ([`explorer_width`]) is taken from the left of the tab bar and editor.
pub fn compute(area: Rect, notice_rows: u16, side: Side) -> AppLayout {
    let row = |y: u16, h: u16| Rect::new(area.x, y, area.width, h);
    if area.height < 3 {
        return AppLayout {
            editor: area,
            ..AppLayout::default()
        };
    }
    let notice_rows = notice_rows.min((area.height - 2) / 3);
    let status = row(area.y + area.height - 1, 1);
    let notice = row(status.y - notice_rows, notice_rows);
    let sw = match side {
        Side::None => 0,
        Side::Explorer => explorer_width(area.width).min(area.width / 2),
    };
    let explorer = Rect::new(area.x, area.y, sw, notice.y - area.y);
    let right = |y: u16, h: u16| Rect::new(area.x + sw, y, area.width - sw, h);
    let tabs = right(area.y, 1);
    let body = notice.y - (area.y + 1);
    let find_bar = right(area.y + 1, 0);
    let editor = right(area.y + 1, body);
    AppLayout {
        explorer,
        tabs,
        find_bar,
        editor,
        terminal: Rect::default(),
        terminal_sep: Rect::default(),
        terminal_top: Rect::default(),
        notice,
        status,
        editor_hidden: false,
    }
}

/// The editor part takes no cells; the panel (`panel`: shown) fills its column, else the side
/// column fills the screen. `tabs` and `editor` keep the column's width for the split maths.
pub fn hide_editor(layout: &mut AppLayout, screen_width: u16, panel: bool) {
    layout.editor_hidden = true;
    if panel {
        layout.terminal = layout.filled_terminal();
    } else {
        layout.explorer.width = screen_width;
    }
    layout.tabs.height = 0;
    layout.editor.y = layout.tabs.y;
    layout.editor.height = 0;
}

/// Takes the find box's field rows from the top of the editor, before the terminal panel
/// takes its rows (D275: the panel shrinks rather than the fields, as with the old find
/// bar). The fields never take the last row of the editor column.
pub fn place_find_box(layout: &mut AppLayout, rows: u16) {
    let ed = layout.editor;
    let rows = rows.min(ed.height.saturating_sub(1));
    layout.find_bar = Rect::new(ed.x, ed.y, ed.width, rows);
    layout.editor.y += rows;
    layout.editor.height -= rows;
}

/// After the terminal panel took its rows: the box grows by its list's `rows` from the top
/// of the editor, which keeps at least one row.
pub fn grow_find_box(layout: &mut AppLayout, rows: u16) {
    let rows = rows.min(layout.editor.height.saturating_sub(1));
    layout.find_bar.height += rows;
    layout.editor.y += rows;
    layout.editor.height -= rows;
}

/// Fewest rows the terminal panel gets (tab bar included) when the screen has them.
pub const TERMINAL_MIN_ROWS: u16 = 5;

/// Editor rows kept above a tall panel when the screen has room for both.
pub const EDITOR_MIN_ROWS: u16 = 3;

/// Takes the terminal panel from the bottom of the editor: `percent` of the screen height, at
/// least [`TERMINAL_MIN_ROWS`], at most the editor minus [`EDITOR_MIN_ROWS`] (a tiny screen shows only the panel).
/// The panel sits beside the side column, like VS Code's panel under its editor groups.
pub fn place_terminal(layout: &mut AppLayout, screen_height: u16, percent: u16) {
    let ed = layout.editor;
    let want = (u32::from(screen_height) * u32::from(percent) + 50) / 100;
    let mut rows = (want as u16).max(TERMINAL_MIN_ROWS).min(ed.height);
    if ed.height >= TERMINAL_MIN_ROWS + EDITOR_MIN_ROWS {
        rows = rows.min(ed.height - EDITOR_MIN_ROWS);
    }
    let top = ed.y + ed.height - rows;
    // The divider is one of the panel's rows, unless the panel fills the whole area.
    let divider = u16::from(rows >= 2 && rows < ed.height);
    layout.terminal_top = Rect::new(ed.x, top, ed.width, divider);
    layout.terminal = Rect::new(ed.x, top + divider, ed.width, rows - divider);
    layout.editor.height -= rows;
}

/// Narrowest editor column (the screen right of the explorer) that gets the panel on the
/// right; a narrower one shows it at the bottom (D227).
pub const TERMINAL_RIGHT_MIN_COLUMNS: u16 = 60;

/// Fewest columns of a panel on the right.
pub const TERMINAL_MIN_COLS: u16 = 20;

/// Editor columns kept left of a wide panel on the right.
pub const EDITOR_MIN_COLS: u16 = 20;

/// An editor column `width` cells wide has room for the panel on the right.
pub fn right_fits(width: u16) -> bool {
    width >= TERMINAL_RIGHT_MIN_COLUMNS
}

/// Takes the terminal panel and its separator from the right of the editor, from the tab
/// bar's row (its own tab bar lines up with the editor tabs) to the editor's last row: `percent` of the editor column's width, at least [`TERMINAL_MIN_COLS`], leaving the
/// editor at least [`EDITOR_MIN_COLS`]. `exact` (a drag) replaces the percent with a column
/// count. Call it only when [`right_fits`] the editor width.
pub fn place_terminal_right(layout: &mut AppLayout, percent: u16, exact: Option<u16>) {
    let ed = layout.editor;
    let cols = match exact {
        Some(c) => c
            .max(TERMINAL_MIN_COLS)
            .min(ed.width.saturating_sub(EDITOR_MIN_COLS + 1)),
        None => right_cols(ed.width, percent),
    };
    // A screen too short for a tab bar has no row above the editor to take.
    let top = if layout.tabs.height > 0 {
        layout.tabs.y
    } else {
        ed.y
    };
    let height = ed.y + ed.height - top;
    layout.terminal = Rect::new(ed.x + ed.width - cols, top, cols, height);
    layout.terminal_sep = Rect::new(layout.terminal.x - 1, top, 1, height);
    layout.editor.width -= cols + 1;
}

/// Panel columns for an editor column `width` wide (at least [`TERMINAL_RIGHT_MIN_COLUMNS`]).
pub fn right_cols(width: u16, percent: u16) -> u16 {
    let want = (u32::from(width) * u32::from(percent) + 50) / 100;
    let max = width.saturating_sub(EDITOR_MIN_COLS + 1);
    (want as u16).max(TERMINAL_MIN_COLS).min(max)
}

/// A panel drawn as a card: its cells and the sides that face a gap cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardRect {
    pub rect: Rect,
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// The cards of a layout (D-UX4-27): the explorer without its last column (the gap to the editor
/// part), the editor part (tab bar, find box, editor) and the terminal panel. The gaps are the
/// blank cells between them: the explorer's last column, the panel's separator column (right) or
/// divider row (bottom). The editor part spans the editor's columns (the tab bar is drawn that wide, see `ui::render`). Empty areas make no card.
pub fn cards(layout: &AppLayout) -> Vec<CardRect> {
    let mut out = Vec::new();
    let ex = layout.explorer;
    if ex.width > 1 && ex.height > 0 {
        // Alone on the screen it has no gap to leave.
        let gap = !(layout.editor_hidden && layout.terminal.width == 0);
        let rect = Rect::new(ex.x, ex.y, ex.width - u16::from(gap), ex.height);
        out.push(CardRect {
            rect,
            left: false,
            right: gap,
            top: false,
            bottom: false,
        });
    }
    let (tabs, ed) = (layout.tabs, layout.editor);
    if ed.width > 0 && ed.y + ed.height > tabs.y {
        let rect = Rect::new(tabs.x, tabs.y, ed.width, ed.y + ed.height - tabs.y);
        out.push(CardRect {
            rect,
            left: ex.width > 1,
            right: layout.terminal_sep.width > 0,
            top: false,
            bottom: layout.terminal_top.height > 0,
        });
    }
    let t = layout.terminal;
    if t.width > 0 && t.height > 0 {
        out.push(CardRect {
            rect: t,
            left: layout.terminal_sep.width > 0 || ex.width > 1,
            right: false,
            top: layout.terminal_top.height > 0,
            bottom: false,
        });
    }
    out
}

#[cfg(test)]
mod card_tests {
    use super::*;

    fn card(rect: Rect, l: bool, r: bool, t: bool, b: bool) -> CardRect {
        CardRect {
            rect,
            left: l,
            right: r,
            top: t,
            bottom: b,
        }
    }

    /// Explorer and a bottom panel: three cards, the gaps are the explorer's last column and the
    /// divider row.
    #[test]
    fn explorer_editor_and_bottom_panel_are_three_cards_around_their_gap_cells() {
        let mut l = compute(Rect::new(0, 0, 100, 30), 0, Side::Explorer);
        place_find_box(&mut l, 0);
        place_terminal(&mut l, 30, 30);
        let sw = explorer_width(100);
        let cards = cards(&l);
        assert_eq!(cards.len(), 3);
        assert_eq!(
            cards[0],
            card(Rect::new(0, 0, sw - 1, 29), false, true, false, false)
        );
        let ed_bottom = l.editor.y + l.editor.height;
        assert_eq!(
            cards[1],
            card(
                Rect::new(sw, 0, 100 - sw, ed_bottom),
                true,
                false,
                false,
                true
            )
        );
        assert_eq!(cards[2], card(l.terminal, true, false, true, false));
        assert_eq!(
            l.terminal_top.y, ed_bottom,
            "the gap row lies between the cards"
        );
    }

    /// A panel on the right: the editor part and the panel face each other across the separator.
    #[test]
    fn a_right_panel_faces_the_editor_across_the_separator() {
        let mut l = compute(Rect::new(0, 0, 120, 40), 0, Side::None);
        place_terminal_right(&mut l, 40, None);
        let cards = cards(&l);
        assert_eq!(cards.len(), 2);
        assert_eq!(
            cards[0],
            card(Rect::new(0, 0, 71, 39), false, true, false, false)
        );
        assert_eq!(cards[1], card(l.terminal, true, false, false, false));
        assert_eq!(l.terminal_sep.x, cards[0].rect.right());
    }

    #[test]
    fn no_explorer_and_no_panel_is_one_flush_card() {
        let l = compute(Rect::new(0, 0, 80, 24), 0, Side::None);
        let cards = cards(&l);
        assert_eq!(
            cards,
            vec![card(Rect::new(0, 0, 80, 23), false, false, false, false)]
        );
    }
}
