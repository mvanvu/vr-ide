//! Cursor decorations in the editor: other occurrences of the word, the matching bracket and
//! the indent guide of the current block.

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use vr_core::Selection;

use super::*;
use crate::theme::ColorDepth;

const CODE: &str = "fn a() {\n    let foo = foo + bar;\n    foo\n}\n";

fn theme() -> Theme {
    Theme::with_depth(ColorDepth::TrueColor)
}

/// Draws the app and returns the buffer with the editor's text origin.
fn shot(app: &mut App, theme: &Theme) -> (Buffer, u16, u16) {
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|f| render_with(f, app, theme)).unwrap();
    let ed = app.layout.editor;
    let g = editor_view::gutter_width(app.active_doc().unwrap().buffer.text());
    (t.backend().buffer().clone(), ed.x + g, ed.y)
}

fn put_cursor(app: &mut App, at: usize) {
    app.docs[0].buffer.set_selection(Selection::point(at));
}

#[test]
fn other_whole_word_occurrences_get_a_background_but_not_the_cursor_word() {
    let th = theme();
    let (_d, _p, mut app, _) = app_with_file(CODE);
    // On the first `foo` of line 1 (line starts at char 9, the word at column 8).
    put_cursor(&mut app, 9 + 9);
    let (buf, x0, y0) = shot(&mut app, &th);
    let bg = |col: u16, line: u16| buf[(x0 + col, y0 + line)].bg;
    let word = th.word_match.bg.unwrap();
    assert_eq!(bg(14, 1), word, "second foo on the line");
    assert_eq!(bg(16, 1), word);
    assert_eq!(bg(4, 2), word, "foo on the next line");
    assert_ne!(bg(8, 1), word, "the word under the cursor");
    assert_ne!(bg(20, 1), word, "bar");
    assert_ne!(bg(7, 1), word, "a space");
}

#[test]
fn no_word_background_with_a_selection_or_several_cursors() {
    let th = theme();
    let (_d, _p, mut app, _) = app_with_file(CODE);
    app.docs[0].buffer.set_selection(Selection::single(18, 21));
    let (buf, x0, y0) = shot(&mut app, &th);
    assert_ne!(buf[(x0 + 4, y0 + 2)].bg, th.word_match.bg.unwrap());
    assert_eq!(buf[(x0 + 9, y0 + 1)].bg, th.selection.bg.unwrap());
}

#[test]
fn wide_chars_and_tabs_keep_the_highlight_on_their_cells() {
    let th = theme();
    let (_d, _p, mut app, _) = app_with_file("\t漢字 x 漢字\n");
    put_cursor(&mut app, 1);
    let (buf, x0, y0) = shot(&mut app, &th);
    let word = th.word_match.bg.unwrap();
    let lit: Vec<_> = (0..30)
        .filter(|&c| buf[(x0 + c, y0)].symbol() == "漢" && buf[(x0 + c, y0)].bg == word)
        .collect();
    assert_eq!(lit.len(), 1, "only the other 漢字: {lit:?}");
    assert_ne!(lit[0], 4, "not the one under the cursor");
}

#[test]
fn the_bracket_beside_the_cursor_and_its_partner_are_boxed() {
    let th = theme();
    let (_d, _p, mut app, _) = app_with_file(CODE);
    // Just after `(` of line 0 (`fn a(` is 5 chars).
    put_cursor(&mut app, 5);
    let (buf, x0, y0) = shot(&mut app, &th);
    let cell = |col: u16, line: u16| buf[(x0 + col, y0 + line)].bg;
    let boxed = th.bracket_match.bg.unwrap();
    assert_eq!(cell(4, 0), boxed);
    assert_eq!(cell(5, 0), boxed, "the partner `)`");
    assert_ne!(cell(7, 0), boxed, "an unrelated brace");
    // The brace pair across lines.
    put_cursor(&mut app, 7);
    let (buf, x0, y0) = shot(&mut app, &th);
    assert_eq!(buf[(x0 + 7, y0)].bg, boxed);
    assert_eq!(buf[(x0, y0 + 3)].bg, boxed);
}

#[test]
fn indent_guides_mark_stops_and_the_current_block_is_brighter() {
    let nested = "fn a() {\n    if x {\n        y;\n\n        z;\n    }\n}\n";
    let th = theme();
    let (_d, _p, mut app, _) = app_with_file(nested);
    // On `y`: the block of the `if` body, level 4.
    put_cursor(&mut app, 20 + 8);
    let (buf, x0, y0) = shot(&mut app, &th);
    let cell = |col: u16, line: u16| buf[(x0 + col, y0 + line)].clone();
    assert_eq!(cell(4, 2).symbol(), "│");
    assert_eq!(cell(8, 2).symbol(), "y", "text is never covered");
    assert_ne!(cell(0, 1).symbol(), "│", "no guide at column 0");
    assert_ne!(cell(0, 2).symbol(), "│", "no guide at column 0");
    assert_ne!(cell(4, 5).symbol(), "│", "no guide on the closing line");
    assert_eq!(cell(4, 2).fg, th.indent_guide_active.fg.unwrap());
    // A blank line inside the block keeps the guide running.
    assert_eq!(cell(4, 3).symbol(), "│", "blank line inside the block");
    assert_eq!(cell(4, 3).fg, th.indent_guide_active.fg.unwrap());
    assert_eq!(cell(4, 4).symbol(), "│");
    // On the last line nothing is current.
    put_cursor(&mut app, nested.len() - 2);
    let (buf, x0, y0) = shot(&mut app, &th);
    assert_eq!(buf[(x0 + 4, y0 + 2)].fg, th.indent_guide.fg.unwrap());
    assert_eq!(buf[(x0 + 4, y0 + 3)].fg, th.indent_guide.fg.unwrap());
}

#[test]
fn blank_line_guides_follow_display_columns_inside_a_selection() {
    // Line 1 is a tab and a space; the code line after it asks for a stop at column 4, which
    // is the space (char 1 of the line, not char 4).
    let text = "a {\n\t \n\t\tb\n";
    let th = theme();
    let (_d, _p, mut app, _) = app_with_file(text);
    put_cursor(&mut app, 0);
    let (buf, x0, y0) = shot(&mut app, &th);
    assert_eq!(buf[(x0 + 4, y0 + 1)].symbol(), "│", "guide on the stop");
    app.docs[0].buffer.set_selection(Selection::single(5, 6));
    let (buf, x0, y0) = shot(&mut app, &th);
    assert_ne!(
        buf[(x0 + 4, y0 + 1)].symbol(),
        "│",
        "selected cell keeps its look"
    );
    assert_eq!(buf[(x0 + 4, y0 + 1)].bg, th.selection.bg.unwrap());
}
