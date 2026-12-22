//! The editor area: line-number gutter and text. Only the visible lines are read from the
//! rope, so frame time does not depend on file size (AC-18).
//!
//! Columns are display cells measured per grapheme cluster (combining marks take none,
//! CJK and emoji take two, tabs run to the next tab stop): `vr_core::display_col`.
//!
//! A line longer than [`LONG_LINE`] chars (minified code, a one-line data file) is never
//! measured from its start: there the view's `left` is a char offset and cells are counted
//! from it, so a keystroke on a 10 MB line costs as much as on a short one. Tab stops on such
//! a line are counted from `left`.

use std::borrow::Cow;

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;
use vr_core::ropey::{Rope, RopeSlice};
use vr_core::text::{next_grapheme_boundary, prev_grapheme_boundary};

use super::editor_marks as marks;
use crate::app::{App, Focus};
use crate::theme::Theme;

/// Lines with more chars than this are drawn from the scroll offset, not from their start.
pub const LONG_LINE: usize = 16 * 1024;

/// A grapheme cluster of a line and where it lands on screen.
pub struct Cell<'a> {
    /// Char offsets relative to the line start.
    pub start: usize,
    pub end: usize,
    /// Display column (from where the walk started) and width in cells.
    pub col: usize,
    pub width: usize,
    pub symbol: Cow<'a, str>,
}

/// Chars of `line` before its line break.
pub fn content_len(line: RopeSlice) -> usize {
    let mut n = line.len_chars();
    if n > 0 && line.char(n - 1) == '\n' {
        n -= 1;
    }
    if n > 0 && line.char(n - 1) == '\r' {
        n -= 1;
    }
    n
}

pub fn is_long(line: RopeSlice) -> bool {
    line.len_chars() > LONG_LINE
}

pub fn is_control(g: &str) -> bool {
    g.starts_with(char::is_control)
}

/// Cells a grapheme takes at display column `col` (the same widths as vr-core).
pub fn grapheme_cells(g: &str, col: usize, tab_width: usize) -> usize {
    if g == "\t" {
        let tw = tab_width.max(1);
        tw - col % tw
    } else {
        Span::raw(g).width()
    }
}

/// Start of the grapheme holding char `i` of `line` (the content end when past it).
pub fn grapheme_start(line: RopeSlice, i: usize) -> usize {
    let len = content_len(line);
    if i >= len {
        len
    } else {
        prev_grapheme_boundary(line, i + 1)
    }
}

/// Calls `f` for each grapheme of `line` from char `from` (a grapheme boundary) to the line
/// break, until it returns false. Columns count from `from`. Returns the column and char
/// offset after the last grapheme visited.
pub fn walk_from(
    line: RopeSlice,
    from: usize,
    tab_width: usize,
    mut f: impl FnMut(Cell) -> bool,
) -> (usize, usize) {
    let len = content_len(line);
    let (mut i, mut col) = (from.min(len), 0);
    while i < len {
        let j = next_grapheme_boundary(line, i).clamp(i + 1, len);
        let symbol: Cow<str> = line.slice(i..j).into();
        let width = grapheme_cells(&symbol, col, tab_width);
        let go_on = f(Cell {
            start: i,
            end: j,
            col,
            width,
            symbol,
        });
        col += width;
        i = j;
        if !go_on {
            break;
        }
    }
    (col, i)
}

/// [`walk_from`] the line start.
pub fn walk_line(line: RopeSlice, tab_width: usize, f: impl FnMut(Cell) -> bool) -> usize {
    walk_from(line, 0, tab_width, f).0
}

/// Char offset (relative to the line start) under screen column `x` of the text area, for a
/// view scrolled to `left`; past the end gives the content end.
pub fn char_at_screen_col(line: RopeSlice, left: usize, x: usize, tab_width: usize) -> usize {
    if !is_long(line) {
        return vr_core::text::char_at_display_col(line, left + x, tab_width);
    }
    let mut found = None;
    walk_from(line, grapheme_start(line, left), tab_width, |c| {
        if c.col + c.width > x {
            found = Some(c.start);
            false
        } else {
            true
        }
    });
    found.unwrap_or_else(|| content_len(line))
}

/// Horizontal scroll for a long line: the new `left` (a char offset) that shows `head`
/// within `text_w` cells, and the cursor's column from it. Walks at most one screen of
/// graphemes.
fn follow_long(
    line: RopeSlice,
    left: usize,
    head: usize,
    text_w: usize,
    tw: usize,
) -> (usize, usize) {
    let start = grapheme_start(line, left);
    if head < start || text_w == 0 {
        return (head, 0);
    }
    let x_from = |from: usize| {
        let mut x = None;
        let (end_col, end) = walk_from(line, from, tw, |c| {
            if c.start >= head {
                x = Some(c.col);
                return false;
            }
            c.col + c.width < text_w
        });
        x.or((end == head).then_some(end_col))
    };
    if let Some(x) = x_from(start).filter(|&x| x < text_w) {
        return (start, x);
    }
    // Off to the right: put the cursor in the last column.
    let mut s = head;
    let mut cells = 0;
    while s > 0 {
        let p = prev_grapheme_boundary(line, s);
        let g: Cow<str> = line.slice(p..s).into();
        let w = if g == "\t" {
            tw.max(1)
        } else {
            grapheme_cells(&g, 0, tw)
        };
        if cells + w >= text_w {
            break;
        }
        cells += w;
        s = p;
    }
    let x = x_from(s).unwrap_or(0).min(text_w - 1);
    (s, x)
}

/// Git gutter marks (M7-4a), drawn in the gutter's last column (the space after the line
/// number), so files outside git keep the same layout: a bar for added / changed lines, a
/// low or high bar where lines were removed below / above.
pub const MARK_CHANGE: &str = "▎";
pub const MARK_DELETED_BELOW: &str = "▁";
pub const MARK_DELETED_ABOVE: &str = "▔";

/// The mark of each of the `rows` lines from `top`: symbol and kind. A change mark wins over
/// a deletion mark on the same line; a deletion is shown under the line above it, else over
/// the line after it.
pub fn mark_rows(
    changes: &[vr_git::LineChange],
    top: usize,
    rows: usize,
) -> Vec<Option<(&'static str, vr_git::ChangeKind)>> {
    use vr_git::ChangeKind;
    let mut out = vec![None; rows];
    type Row = Option<(&'static str, ChangeKind)>;
    fn put(out: &mut [Row], top: usize, line: usize, mark: (&'static str, ChangeKind), wins: bool) {
        if let Some(slot) = line.checked_sub(top).and_then(|r| out.get_mut(r))
            && (wins || slot.is_none())
        {
            *slot = Some(mark);
        }
    }
    for c in changes.iter().filter(|c| c.kind != ChangeKind::Deleted) {
        let (start, len) = (c.start as usize, c.len as usize);
        for line in start.max(top)..(start + len).min(top + rows) {
            put(&mut out, top, line, (MARK_CHANGE, c.kind), true);
        }
    }
    let changed = |out: &[Row], line: usize| {
        line.checked_sub(top)
            .and_then(|r| out.get(r).copied().flatten())
            .is_some_and(|(s, _)| s == MARK_CHANGE)
    };
    for c in changes.iter().filter(|c| c.kind == ChangeKind::Deleted) {
        let start = c.start as usize;
        let mark = if start > 0 && !changed(&out, start - 1) {
            Some((start - 1, MARK_DELETED_BELOW))
        } else if !changed(&out, start) {
            Some((start, MARK_DELETED_ABOVE))
        } else {
            None
        };
        if let Some((line, sym)) = mark {
            put(&mut out, top, line, (sym, ChangeKind::Deleted), false);
        }
    }
    out
}

/// Line-number column plus one space; at least three digits so the text does not shift
/// for small files.
pub fn gutter_width(rope: &Rope) -> u16 {
    let digits = rope.len_lines().max(1).ilog10() as u16 + 1;
    digits.max(3) + 1
}

/// Editor-strip terminal `k` in the editor area (S6-b): its grid at the area's size, the cursor
/// while it has the keys, its selection; links open URLs only (SEC-S2-24).
fn render_terminal(frame: &mut Frame, area: Rect, app: &mut App, k: usize, theme: &Theme) {
    use crate::commands::terminal as term;
    let slot = term::Slot::Editor(k);
    term::fit_slot(app, slot, area);
    term::snapshot_slot(app, slot);
    let close = app.key_hint("file.close");
    let cursor = super::terminal_view::render_tab_grid(
        frame.buffer_mut(),
        area,
        app.terminal.tab(slot),
        Some((&app.links, crate::links::Pane::Ssh)),
        &close,
        app.lang(),
        theme,
    );
    if let Some(pos) = cursor
        && term::editor_has_keys(app)
    {
        frame.set_cursor_position(pos);
    }
}

pub fn render(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if let Some(k) = crate::commands::terminal::shown_editor(app) {
        render_terminal(frame, area, app, k, theme);
        return;
    }
    if app.docs.is_empty() {
        if super::welcome::visible(app) {
            app.welcome_hits = super::welcome::render(frame.buffer_mut(), area, app, theme);
        }
        return;
    }
    if crate::media::is(app, app.active) {
        return super::media_view::render(frame, area, app, theme);
    }
    crate::git::sync_annotations(app);
    let active = app.active;
    let doc = &app.docs[active];
    let rope = doc.buffer.text();
    let tw = doc.buffer.options().tab_width.max(1);
    let gutter = gutter_width(rope).min(area.width);
    // The blame column (FR-27) sits left of the line numbers when it is on and fits.
    let blame_w = crate::git::blame_width(app, area.width, gutter);
    let text_w = usize::from(area.width - gutter - blame_w);
    let rows = usize::from(area.height);
    let ranges: Vec<(usize, usize)> = doc
        .buffer
        .selection()
        .ranges()
        .iter()
        .map(|r| (r.from(), r.to()))
        .collect();
    let head = doc.buffer.selection().primary().head;
    let head_line = rope.char_to_line(head);
    let head_slice = rope.line(head_line);
    let head_in_line = head - rope.line_to_char(head_line);
    let last_line = rope.len_lines().saturating_sub(1);

    let view = &mut app.views[active];
    if view.follow_cursor {
        if head_line < view.top {
            view.top = head_line;
        } else if head_line >= view.top + rows {
            view.top = head_line + 1 - rows;
        }
        view.follow_cursor = false;
    }
    // Horizontal scrolling has no other driver than the cursor, so it always follows it
    // (this also re-fits the view after a resize).
    let cursor_x = if is_long(head_slice) {
        let (left, x) = follow_long(head_slice, view.left, head_in_line, text_w, tw);
        view.left = left;
        x
    } else {
        let head_col = vr_core::display_col(head_slice, head_in_line, tw);
        if head_col < view.left {
            view.left = head_col;
        } else if text_w > 0 && head_col >= view.left + text_w {
            view.left = head_col + 1 - text_w;
        }
        head_col - view.left
    };
    view.top = view.top.min(last_line);
    let (top, left) = (view.top, view.left);

    let buf = frame.buffer_mut();
    let gx = area.x + blame_w;
    let x0 = gx + gutter;
    let selected = |abs: usize| ranges.iter().any(|&(f, t)| abs >= f && abs < t);
    // Cursor decorations apply to a lone caret only (no selection, no extra cursors).
    let caret = ranges.len() == 1 && ranges[0].0 == ranges[0].1;
    let word: Option<((usize, usize), Vec<char>)> = (caret && !is_long(head_slice))
        .then(|| marks::word_at(rope, head))
        .flatten()
        .map(|(s, e)| ((s, e), rope.slice(s..e).chars().collect()));
    // The diff tab (`crate::changes`) leads each line with its `+`/`-`/space column: indent
    // guides and the bracket box would sit one cell off its code, so it has neither.
    let on_diff = app
        .views
        .get(active)
        .is_some_and(|v| v.title == Some(crate::changes::DIFF_TITLE));
    let bracket = (caret && !on_diff)
        .then(|| marks::matching_bracket(rope, head))
        .flatten();
    let block = if on_diff {
        None
    } else {
        marks::current_block(rope, head_line, tw)
    };
    let mut blank_next = marks::NextIndent::default();
    // Find bar matches (sorted, non-overlapping): a binary search per drawn cell.
    let matches: &[(usize, usize)] = if app.find.open {
        &app.find.matches
    } else {
        &[]
    };
    let in_match = |abs: usize| {
        let i = matches.partition_point(|&(_, e)| e <= abs);
        matches.get(i).is_some_and(|&(s, _)| s <= abs)
    };
    let spans = visible_spans(app, active, top, left, rows, text_w);
    let marks = doc
        .path
        .as_deref()
        .and_then(|p| app.git.shown_marks(p))
        .map(|c| mark_rows(c, top, rows))
        .unwrap_or_default();
    // Already sanitized (SEC-15) and only for the cursor line once the cursor rests.
    let blame = crate::git::inline_text(app).filter(|_| gutter > 1);
    let labels = if blame_w > 0 {
        crate::git::blame_labels(app, top, rows, blame_w)
    } else {
        Vec::new()
    };
    // The kind of each line of the diff tab (`crate::changes`), for its line backgrounds.
    let diff_kinds = app
        .changes
        .diff
        .as_ref()
        .filter(|_| on_diff)
        .map(|d| d.kinds.as_slice());
    for row in 0..rows {
        let ln = top + row;
        if ln > last_line {
            break;
        }
        let y = area.y + row as u16;
        let num_style = if ln == head_line && app.focus == Focus::Editor && app.dialog.is_none() {
            theme.gutter_active
        } else if ln == head_line {
            theme.gutter_current
        } else {
            theme.gutter
        };
        let num = format!("{:>w$} ", ln + 1, w = usize::from(gutter.saturating_sub(1)));
        if let Some(label) = labels.get(row) {
            // Sanitized when the blame arrived (SEC-15).
            buf.set_stringn(area.x, y, label, usize::from(blame_w), theme.git_blame);
        }
        let base = match diff_kinds.map(|k| k.get(ln).copied().flatten()) {
            None => theme.text,
            Some(Some(vr_git::DiffKind::Added)) => theme.text.bg(theme.diff_added_bg),
            Some(Some(vr_git::DiffKind::Removed)) => theme.text.bg(theme.diff_removed_bg),
            Some(Some(vr_git::DiffKind::Context)) => theme.text,
            // Line 0 (the header), hunk headers and no-newline marks.
            Some(_) => theme.text.patch(theme.dim),
        };
        if base != theme.text {
            buf.set_style(Rect::new(x0, y, text_w as u16, 1), base);
        }
        buf.set_stringn(gx, y, num, usize::from(gutter), num_style);
        if let Some(Some((sym, kind))) = marks.get(row)
            && gutter > 1
        {
            let style = match kind {
                vr_git::ChangeKind::Added => theme.git_added,
                vr_git::ChangeKind::Modified => theme.git_modified,
                vr_git::ChangeKind::Deleted => theme.git_deleted,
            };
            buf.set_stringn(gx + gutter - 1, y, sym, 1, style);
        }

        let line = rope.line(ln);
        let line_start = rope.line_to_char(ln);
        let occurrences = match &word {
            Some((_, w)) => marks::word_ranges(line, w),
            None => Vec::new(),
        };
        // Guides sit on the indent stops inside the leading whitespace of a code line.
        let indent = if is_long(line) || on_diff {
            None
        } else {
            marks::indent_cols(line, tw)
        };
        let lead = line
            .chars()
            .take(marks::MAX_INDENT_CHARS + 1)
            .take_while(|&ch| ch == ' ' || ch == '\t')
            .count();
        // Short lines: `left` is a display column; long lines start drawing at char `left`.
        let (from, skip) = if is_long(line) {
            (grapheme_start(line, left), 0)
        } else {
            (0, left)
        };
        let put = |buf: &mut Buffer, col: usize, sym: &str, w: usize, style: Style| {
            let x = x0 + (col - skip) as u16;
            buf.set_stringn(x, y, sym, w, style);
        };
        // Byte offset of each cell, for the syntax spans (bytes of the document).
        let mut at = if spans.is_empty() {
            0
        } else {
            rope.char_to_byte(line_start + from)
        };
        let mut k = spans.partition_point(|(r, _)| r.end <= at);
        let (end_col, end) = walk_from(line, from, tw, |c| {
            let byte = at;
            at += c.symbol.len();
            if c.col + c.width <= skip && c.width > 0 || c.col < skip && c.width == 0 {
                return true;
            }
            if c.col >= skip + text_w {
                return false;
            }
            let (sel, found) = (
                selected(line_start + c.start),
                in_match(line_start + c.start),
            );
            let abs = line_start + c.start;
            let other = !sel
                && !found
                && occurrences.iter().any(|&(s, e)| {
                    c.start >= s
                        && c.start < e
                        && line_start + s != word.as_ref().map_or(0, |w| w.0.0)
                });
            let bracket_cell = bracket.is_some_and(|(a, b)| abs == a || abs == b);
            let guide = indent.is_some_and(|ind| {
                c.start < lead && c.col > 0 && c.col % tw == 0 && c.col < ind && c.width > 0
            });
            let plain = if sel {
                theme.selection
            } else if found {
                base.patch(theme.find_match)
            } else if other {
                base.patch(theme.word_match)
            } else {
                base
            };
            while spans.get(k).is_some_and(|(r, _)| r.end <= byte) {
                k += 1;
            }
            let capture = spans
                .get(k)
                .filter(|(r, _)| r.start <= byte)
                .map(|&(_, cap)| cap);
            // Syntax colours stay under the selection and find matches; only the background says which one it is.
            let style = match capture {
                Some(cap) => {
                    // On the row's own background (a diff's added / removed lines).
                    let code = base.patch(theme.syntax(cap));
                    if sel {
                        code.patch(theme.selection)
                    } else if found {
                        code.patch(theme.find_match)
                    } else if other {
                        code.patch(theme.word_match)
                    } else {
                        code
                    }
                }
                None => plain,
            };
            let style = if bracket_cell {
                style.patch(theme.bracket_match)
            } else {
                style
            };
            let guide_style = if block.is_some_and(|b| b.guide_at(ln, c.col)) {
                theme.indent_guide_active
            } else {
                theme.indent_guide
            };
            let clipped = c.col < skip || c.col + c.width > skip + text_w;
            if clipped || c.symbol == "\t" {
                // Tabs and wide chars cut by the view edge show as blank cells.
                for col in c.col.max(skip)..(c.col + c.width).min(skip + text_w) {
                    if guide && col == c.col {
                        put(buf, col, "│", 1, style.patch(guide_style));
                    } else {
                        put(buf, col, " ", 1, style);
                    }
                }
            } else if is_control(&c.symbol) {
                put(buf, c.col, "?", 1, theme.control.patch(plain));
            } else if guide {
                put(buf, c.col, "│", 1, style.patch(guide_style));
            } else if c.width > 0 {
                put(buf, c.col, &c.symbol, c.width, style);
            }
            true
        });
        // A blank line carries the guides of the next code line so a block reads as one run.
        if indent.is_none() && !is_long(line) && !on_diff {
            let next = blank_next.at(rope, ln, tw);
            for col in (tw..next).step_by(tw) {
                if col < skip
                    || col >= skip + text_w
                    || marks::char_at_col(line, col, tw).is_some_and(|i| selected(line_start + i))
                {
                    continue;
                }
                let style = if block.is_some_and(|b| b.guide_at(ln, col)) {
                    theme.indent_guide_active
                } else {
                    theme.indent_guide
                };
                put(buf, col, "│", 1, base.patch(style));
            }
        }
        // A selection running over the line break shows one selected cell after the text.
        let content = content_len(line);
        let brk = line_start + content;
        let has_break = content < line.len_chars();
        if has_break
            && end == content
            && selected(brk)
            && end_col >= skip
            && end_col < skip + text_w
        {
            put(buf, end_col, " ", 1, theme.selection);
        }
        // Inline blame: two cells after the end of the cursor line, cut at the edge; only
        // when the whole line is on screen (never over code).
        if ln == head_line
            && let Some(text) = &blame
            && !is_long(line)
            && end == content
            && end_col >= skip
        {
            let x = end_col - skip + 2;
            if x < text_w {
                let room = text_w - x;
                buf.set_stringn(x0 + x as u16, y, text, room, theme.git_blame);
            }
        }
    }

    if app.focus == Focus::Editor
        && app.dialog.is_none()
        && head_line >= top
        && head_line < top + rows
        && cursor_x < text_w.max(1)
    {
        let x = x0 + cursor_x as u16;
        let y = area.y + (head_line - top) as u16;
        frame.set_cursor_position((x, y));
    }
}

/// The window of a long line whose spans are fetched: graphemes are at most a few chars per
/// cell, so this covers the screen without reading the rest of a 10 MB line.
const LONG_LINE_SPAN_CHARS: usize = 64;

/// Above this many bytes between the first and the last visible char (long lines in view), the
/// spans are fetched per row instead of for the whole window.
const SPAN_WINDOW_BYTES: usize = 256 * 1024;

/// Syntax spans of the visible part of document `i` (sorted, bytes of the document); empty for
/// plain text. Only the drawn rows are asked for, so cost follows the screen, not the file.
fn visible_spans(
    app: &App,
    i: usize,
    top: usize,
    left: usize,
    rows: usize,
    text_w: usize,
) -> Vec<(std::ops::Range<usize>, vr_syntax::Capture)> {
    if app.syntax.language(i).is_none() {
        return Vec::new();
    }
    let rope = app.docs[i].buffer.text();
    let last = rope.len_lines().saturating_sub(1);
    let segments: Vec<std::ops::Range<usize>> = (top..=(top + rows).min(last))
        .take(rows)
        .map(|ln| {
            let line = rope.line(ln);
            let start = rope.line_to_char(ln);
            let len = content_len(line);
            let (from, to) = if is_long(line) {
                let from = grapheme_start(line, left);
                (from, (from + text_w * 4 + LONG_LINE_SPAN_CHARS).min(len))
            } else {
                (0, len)
            };
            rope.char_to_byte(start + from)..rope.char_to_byte(start + to)
        })
        .collect();
    let (Some(first), Some(end)) = (segments.first(), segments.last()) else {
        return Vec::new();
    };
    if end.end - first.start <= SPAN_WINDOW_BYTES {
        return app.syntax.spans(i, first.start..end.end);
    }
    segments
        .into_iter()
        .flat_map(|seg| app.syntax.spans(i, seg))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cells the renderer draws sit at vr-core's columns (motions, Tab and rendering
    /// agree), and a screen column maps back to vr-core's char.
    #[test]
    fn columns_match_vr_core() {
        for text in [
            "a\tb\t\tc\n",
            "Tie\u{302}\u{301}ng Việt\n",
            "漢字x👨‍👩‍👧🇻🇳\r\n",
            "nul\u{0}bel\u{7}x\tz",
            "\u{1b}[31m\tred",
        ] {
            let rope = Rope::from_str(text);
            let line = rope.line(0);
            for tw in [1, 4, 8] {
                walk_line(line, tw, |c| {
                    assert_eq!(
                        c.col,
                        vr_core::display_col(line, c.start, tw),
                        "col of {} in {text:?} (tab {tw})",
                        c.start
                    );
                    true
                });
                for x in 0..40 {
                    assert_eq!(
                        char_at_screen_col(line, 0, x, tw),
                        vr_core::text::char_at_display_col(line, x, tw),
                        "char at col {x} in {text:?} (tab {tw})"
                    );
                }
            }
        }
    }

    #[test]
    fn long_line_follow_and_hit_test() {
        let line_text = "ab漢\t".repeat(LONG_LINE);
        let rope = Rope::from_str(&line_text);
        let line = rope.line(0);
        assert!(is_long(line));
        let len = content_len(line);
        // Cursor at the end: the view starts less than a screen before it.
        let (left, x) = follow_long(line, 0, len, 40, 4);
        assert!(left < len && len - left <= 40 && x < 40, "{left} {x}");
        assert_eq!(char_at_screen_col(line, left, x, 4), len);
        // Moving back inside the view keeps it; before it scrolls to the cursor.
        let (l2, x2) = follow_long(line, left, len - 1, 40, 4);
        assert_eq!(l2, left);
        assert!(x2 < x);
        assert_eq!(follow_long(line, left, 5, 40, 4), (5, 0));
        assert_eq!(char_at_screen_col(line, 5, 0, 4), 5);
    }
}
