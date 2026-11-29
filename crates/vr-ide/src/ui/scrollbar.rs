//! A one-column vertical scroll bar for a terminal-like view: a track and a thumb showing the
//! visible rows' place in the scrollback. Shared geometry for drawing and for mouse hits.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::theme::Theme;

const TRACK: &str = "│";
const THUMB: &str = "█";

/// The thumb's first row and length in a bar `rows` tall, for a view `rows` lines tall that is
/// `scroll` lines back in `history` lines of scrollback (0 = at the bottom, following output).
pub fn thumb(rows: u16, history: usize, scroll: usize) -> (u16, u16) {
    let rows_n = usize::from(rows.max(1));
    let total = rows_n + history;
    let len = (rows_n * rows_n / total).clamp(1, rows_n);
    let travel = rows_n - len;
    let scroll = scroll.min(history);
    // scroll == history is the oldest line: the thumb sits at the top.
    let from_top = ((history - scroll) * travel)
        .checked_div(history)
        .unwrap_or(0);
    (from_top as u16, len as u16)
}

/// The scroll offset a press at `row` (0 = the bar's first row) of a `rows`-tall bar asks for:
/// the thumb's middle goes to that row.
pub fn scroll_at(rows: u16, history: usize, row: u16) -> usize {
    let rows_n = usize::from(rows.max(1));
    let len = thumb(rows, history, 0).1 as usize;
    let travel = rows_n - len;
    if travel == 0 {
        return 0;
    }
    let top = usize::from(row).saturating_sub(len / 2).min(travel);
    history - top * history / travel
}

pub fn render(buf: &mut Buffer, bar: Rect, history: usize, scroll: usize, theme: &Theme) {
    if bar.width == 0 || bar.height == 0 {
        return;
    }
    let (start, len) = thumb(bar.height, history, scroll);
    let track = theme.popup_border;
    let thumb_style = ratatui::style::Style::default().fg(theme.ai_accent());
    for i in 0..bar.height {
        let on = i >= start && i < start + len;
        let (sym, style) = if on {
            (THUMB, thumb_style)
        } else {
            (TRACK, track)
        };
        buf[(bar.x, bar.y + i)].set_symbol(sym).set_style(style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_sits_at_the_bottom_when_following_and_the_top_at_the_oldest_line() {
        assert_eq!(thumb(10, 10, 0), (5, 5));
        assert_eq!(thumb(10, 10, 10), (0, 5));
        let (_, len) = thumb(10, 100_000, 0);
        assert_eq!(len, 1);
    }

    #[test]
    fn a_press_maps_back_into_the_scrollback() {
        assert_eq!(scroll_at(10, 10, 0), 10);
        assert_eq!(scroll_at(10, 10, 9), 0);
        assert!(scroll_at(10, 10, 4) > 0 && scroll_at(10, 10, 4) < 10);
    }
}
