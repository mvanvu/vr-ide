//! Selection lives in the emulator: it follows its text through new output and the history,
//! reads wrapped lines and wide characters as the emulator stores them, and shows in the
//! snapshot as the cells of the view it covers.

mod common;

use std::time::Duration;

use common::*;
use vr_term::{SelectionKind, SelectionSpan};

const T: Duration = Duration::from_secs(10);

#[test]
fn a_simple_selection_holds_both_ends_whichever_way_it_goes() {
    let (term, wake) = spawn("printf 'alpha beta'; sleep 30");
    wait_for(&term, &wake, T, |g| g.row_text(0) == "alpha beta");

    // A press alone selects nothing.
    term.select_start(SelectionKind::Simple, 0, 0);
    assert_eq!(term.selection_text(), None);
    assert_eq!(term.snapshot().selection, None);

    term.select_to(0, 4);
    assert_eq!(term.selection_text().as_deref(), Some("alpha"));
    assert_eq!(
        term.snapshot().selection,
        Some(SelectionSpan {
            start: (0, 0),
            end: (0, 4)
        })
    );
    // Back on the first cell: nothing again.
    term.select_to(0, 0);
    assert_eq!(term.selection_text(), None);

    // Dragged to the left: both the press cell and the pointer cell are in it.
    term.select_start(SelectionKind::Simple, 0, 9);
    term.select_to(0, 6);
    assert_eq!(term.selection_text().as_deref(), Some("beta"));

    term.clear_selection();
    assert_eq!(term.selection_text(), None);
    assert_eq!(term.snapshot().selection, None);
}

#[test]
fn word_and_line_selection() {
    let (term, wake) = spawn("printf 'alpha beta-gamma delta\\nsecond line'; sleep 30");
    wait_for(&term, &wake, T, |g| g.row_text(1) == "second line");

    term.select_start(SelectionKind::Word, 0, 8);
    assert_eq!(term.selection_text().as_deref(), Some("beta-gamma"));
    // Dragged on, it grows by whole words.
    term.select_to(0, 18);
    assert_eq!(term.selection_text().as_deref(), Some("beta-gamma delta"));

    term.select_start(SelectionKind::Line, 1, 3);
    assert_eq!(term.selection_text().as_deref(), Some("second line"));
    let span = term.snapshot().selection.expect("line selection shown");
    assert_eq!(span.start, (1, 0));
    assert_eq!(span.end.0, 1);
}

#[test]
fn a_wrapped_line_is_copied_without_a_newline() {
    let (term, wake) = spawn_opts(opts("printf 'abcdefghijKLMNO'; sleep 30", 10, 4));
    wait_for(&term, &wake, T, |g| g.row_text(1) == "KLMNO");
    term.select_start(SelectionKind::Simple, 0, 0);
    term.select_to(1, 4);
    assert_eq!(term.selection_text().as_deref(), Some("abcdefghijKLMNO"));
    // A triple click on either row takes the whole wrapped line.
    term.select_start(SelectionKind::Line, 1, 0);
    assert_eq!(term.selection_text().as_deref(), Some("abcdefghijKLMNO"));
}

#[test]
fn wide_characters_are_copied_whole() {
    let (term, wake) = spawn("printf 'a\\344\\270\\255\\346\\226\\207b'; sleep 30");
    let g = wait_for(&term, &wake, T, |g| g.row_text(0) == "a中文b");
    assert!(g.cell(0, 1).unwrap().flags.wide);
    // From the right half of the first wide character to the left half of the second.
    term.select_start(SelectionKind::Simple, 0, 2);
    term.select_to(0, 3);
    assert_eq!(term.selection_text().as_deref(), Some("中文"));
    assert_eq!(
        term.snapshot().selection,
        Some(SelectionSpan {
            start: (0, 1),
            end: (0, 4)
        })
    );
}

#[test]
fn selection_follows_its_text_when_output_scrolls() {
    let script = "printf 'top\\nkeep me\\n'; read x; i=0; \
                  while [ $i -lt 12 ]; do echo more$i; i=$((i+1)); done; sleep 30";
    let (term, wake) = spawn_opts(opts(script, 40, 5));
    let g = wait_for(&term, &wake, T, |g| has_text(g, "keep me"));
    let row = find_row(&g, "keep me").unwrap();
    term.select_start(SelectionKind::Simple, row, 0);
    term.select_to(row, 6);
    assert_eq!(term.selection_text().as_deref(), Some("keep me"));

    term.write(b"go\n").unwrap();
    let g = wait_for(&term, &wake, T, |g| has_text(g, "more11"));
    assert!(!has_text(&g, "keep me"), "scrolled out of the view");
    assert_eq!(g.selection, None, "nothing of it in the view");
    assert_eq!(term.selection_text().as_deref(), Some("keep me"));

    // Back in the history: the highlight is on the same text, not a row off.
    term.scroll(100);
    let g = term.snapshot();
    let row = find_row(&g, "keep me").expect("in the history");
    assert_eq!(
        g.selection,
        Some(SelectionSpan {
            start: (row, 0),
            end: (row, 6)
        })
    );
    assert_eq!(term.selection_text().as_deref(), Some("keep me"));
}

/// Draws two lines, then draws them again on the same rows for each word it reads, erasing
/// them first, as a spinner does.
const REDRAWS: &str = r"printf 'zero two\r\nanswer\r\n'; stty -echo
    while read w; do printf '\033[H\033[2K%s two\r\n\033[2Kanswer\r\n' $w; done";

#[test]
fn a_drag_goes_on_after_the_program_redrew_the_selected_lines() {
    let (term, wake) = spawn(REDRAWS);
    wait_for(&term, &wake, T, |g| has_text(g, "answer"));
    term.select_start(SelectionKind::Simple, 0, 5);
    term.select_to(1, 1);
    term.write(b"one\n").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "one two"));
    assert_eq!(term.selection_text(), None, "the redraw drops it");

    assert_eq!(term.select_end(1, 5).as_deref(), Some("wo\nanswer"));
    assert_eq!(
        term.snapshot().selection,
        Some(SelectionSpan {
            start: (0, 5),
            end: (1, 5)
        })
    );

    // A selection by words comes back by words.
    term.select_start(SelectionKind::Word, 0, 5);
    term.write(b"six\n").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "six two"));
    assert_eq!(term.select_end(0, 5).as_deref(), Some("two"));
}

#[test]
fn a_lost_selection_starts_again_on_its_line_after_output_scrolled() {
    let script = "printf 'a\\nb\\nkeep me\\n'; read x; printf 'c\\nd\\ne\\n'; \
                  printf '\\033[1;1H\\033[2Kkept it\\033[5;1Hready'; sleep 20";
    let (term, wake) = spawn_opts(opts(script, 40, 5));
    wait_for(&term, &wake, T, |g| g.row_text(2) == "keep me");
    term.select_start(SelectionKind::Simple, 2, 0);
    term.select_to(3, 3);
    term.write(b"\n").unwrap();
    let g = wait_for(&term, &wake, T, |g| has_text(g, "ready"));
    assert_eq!(g.row_text(0), "kept it", "{}", screen(&g));
    assert_eq!(term.selection_text(), None);
    // The press was on the line just above the view now.
    assert_eq!(term.select_end(0, 3).as_deref(), Some("keep me\nkept"));
}

#[test]
fn a_lost_selection_stays_lost_after_a_clear_a_new_width_or_another_screen() {
    let (term, wake) = spawn(REDRAWS);
    wait_for(&term, &wake, T, |g| has_text(g, "answer"));
    term.select_start(SelectionKind::Simple, 0, 0);
    term.clear_selection();
    assert_eq!(term.select_end(1, 5), None, "cleared");

    term.select_start(SelectionKind::Simple, 0, 0);
    term.select_to(1, 1);
    term.resize(60, 24).unwrap();
    assert_eq!(term.select_end(1, 5), None, "another width");

    let (term, wake) = spawn("printf 'main'; read x; printf '\\033[?1049h\\033[Hother'; sleep 20");
    wait_for(&term, &wake, T, |g| has_text(g, "main"));
    term.select_start(SelectionKind::Simple, 0, 0);
    term.write(b"\n").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "other"));
    assert_eq!(term.select_end(0, 3), None, "another screen");
}
