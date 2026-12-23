//! Selection lives in the emulator: it follows its text through new output and the history,
//! reads wrapped lines and wide characters as the emulator stores them, and shows in the
//! snapshot as the cells of the view it covers.

mod common;

use std::time::{Duration, Instant};

use common::*;
use vr_term::{Grid, SelectionKind, SelectionSpan, Terminal};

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
fn a_held_selection_stays_while_the_program_redraws_its_lines() {
    let (term, wake) = spawn(REDRAWS);
    wait_for(&term, &wake, T, |g| has_text(g, "answer"));
    term.select_start(SelectionKind::Simple, 0, 5);
    term.select_to(1, 1);
    term.write(b"one\n").unwrap();
    let g = wait_for(&term, &wake, T, |g| has_text(g, "one two"));
    let span = |start, end| Some(SelectionSpan { start, end });
    assert_eq!(g.selection, span((0, 5), (1, 1)));
    assert_eq!(term.selection_text().as_deref(), Some("wo\nan"));

    term.write(b"ten\n").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "ten two"));
    assert_eq!(term.select_end(1, 5).as_deref(), Some("wo\nanswer"));
    assert_eq!(
        term.snapshot().selection,
        span((0, 5), (1, 5)),
        "the release may move the end"
    );

    // A selection by words comes back by words.
    term.select_start(SelectionKind::Word, 0, 5);
    term.write(b"six\n").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "six two"));
    assert_eq!(term.select_end(0, 5).as_deref(), Some("two"));

    // Let go, it is the program's to drop again.
    let releases: [fn(&Terminal); 2] = [|t| drop(t.select_end(1, 5)), Terminal::select_release];
    for release in releases {
        term.select_start(SelectionKind::Simple, 0, 5);
        term.select_to(1, 5);
        release(&term);
        assert!(term.selection_text().is_some());
        term.write(b"end\n").unwrap();
        let g = wait_for(&term, &wake, T, |g| has_text(g, "end two"));
        assert_eq!(g.selection, None);
        term.write(b"six\n").unwrap();
        wait_for(&term, &wake, T, |g| has_text(g, "six two"));
    }
}

/// Fills five rows, the last two a live region; for each line it reads it erases the region,
/// prints a finished line and draws the region again, so everything above moves up a row.
const LIVE: &str = r"stty -echo; printf 'first\r\nold\r\nanswer\r\nspinner 0\r\nstatus'; n=0
    while read w; do n=$((n+1))
    printf '\033[?2026h\r\033[2K\033[1A\033[2K\rdone %s\r\nspinner %s\r\nstatus\033[?2026l' $n $n; done";

/// Lets [`LIVE`] draw frame `n` and returns the view with it.
fn frame(term: &Terminal, wake: &Wake, n: usize) -> Grid {
    term.write(b"\n").unwrap();
    let spinner = format!("spinner {n}");
    wait_for(term, wake, T, |g| g.row_text(3) == spinner)
}

/// The text under the highlight of a view.
fn highlighted(g: &Grid) -> Option<String> {
    let SelectionSpan { start, end } = g.selection?;
    let rows = (start.0..=end.0).map(|r| {
        let from = if r == start.0 { start.1 } else { 0 };
        let to = if r == end.0 { end.1 + 1 } else { g.cols };
        let row = (from..to).filter_map(|c| g.cell(r, c)).map(|c| &*c.ch);
        row.collect::<String>().trim_end().to_string()
    });
    Some(rows.collect::<Vec<_>>().join("\n"))
}

#[test]
fn a_drag_over_a_live_region_that_scrolls_copies_what_is_highlighted() {
    for scrollback in [1000, 2] {
        let mut o = opts(LIVE, 40, 5);
        o.scrollback = scrollback;
        let (term, wake) = spawn_opts(o);
        wait_for(&term, &wake, T, |g| has_text(g, "spinner 0"));
        let mut n = 0;
        // Press and pointer; the text at the release two frames later. The last two press or
        // stand on a finished line, which moves up.
        let cases = [
            (SelectionKind::Simple, (3, 0), (3, 6), "spinner"),
            (SelectionKind::Simple, (3, 6), (3, 0), "spinner"),
            (SelectionKind::Word, (3, 2), (3, 2), "spinner"),
            (SelectionKind::Line, (3, 2), (4, 2), "spinner {n}\nstatus"),
            (
                SelectionKind::Simple,
                (2, 0),
                (3, 6),
                "{2}\ndone {m}\ndone {n}\nspinner",
            ),
            (
                SelectionKind::Simple,
                (3, 6),
                (2, 0),
                "{2}\ndone {m}\ndone {n}\nspinner",
            ),
        ];
        for (kind, press, pointer, want) in cases {
            let above = term.snapshot().row_text(2);
            term.select_start(kind, press.0, press.1);
            if pointer != press {
                term.select_to(pointer.0, pointer.1);
            }
            frame(&term, &wake, n + 1);
            let shown = highlighted(&frame(&term, &wake, n + 2));
            n += 2;
            let want = want
                .replace("{2}", &above)
                .replace("{m}", &(n - 1).to_string())
                .replace("{n}", &n.to_string());
            let copied = term.select_end(pointer.0, pointer.1);
            let case = format!("history {scrollback}: {kind:?} {press:?} to {pointer:?}");
            assert_eq!(copied.as_deref(), Some(&*want), "{case}");
            assert_eq!(copied, shown, "{case}");
        }
    }
}

#[test]
fn a_click_selects_nothing_when_output_moves_or_redraws_its_line_before_the_release() {
    let (term, wake) = spawn_opts(opts(LIVE, 40, 5));
    wait_for(&term, &wake, T, |g| has_text(g, "spinner 0"));
    // On the live region, which is drawn again, and on a finished line, which only moves.
    for (n, row) in [(1, 3), (2, 1)] {
        term.select_start(SelectionKind::Simple, row, 2);
        let g = frame(&term, &wake, n);
        assert_eq!(g.selection, None);
        assert_eq!(term.select_end(row, 2), None, "a click on row {row}");
        assert_eq!(term.snapshot().selection, None);
    }
}

/// Output that comes after the last frame the user saw: the release copies the text that was
/// highlighted, not what stands under the pointer by then.
#[test]
fn a_release_where_the_pointer_was_copies_the_highlighted_text_after_a_scroll() {
    let script = "stty -echo; printf 'a\\nb\\nc\\nd\\n'; read x; printf 'e\\nf\\n'; sleep 20";
    let (term, wake) = spawn_opts(opts(script, 40, 5));
    wait_for(&term, &wake, T, |g| g.row_text(3) == "d");
    term.select_start(SelectionKind::Simple, 2, 0);
    term.select_to(3, 0);
    let shown = highlighted(&term.snapshot());
    assert_eq!(shown.as_deref(), Some("c\nd"));
    term.write(b"\n").unwrap();
    let g = wait_for(&term, &wake, T, |g| has_text(g, "f"));
    assert_eq!(highlighted(&g), shown);
    assert_eq!(term.select_end(3, 0), shown);
}

/// The program changes the highlighted text after the last frame the user saw, by drawing its
/// lines again or by writing over them: the release copies the text of that frame, and the
/// highlight goes, as it would cover the new one.
#[test]
fn a_release_copies_the_text_shown_last_not_what_the_program_wrote_since() {
    let over = "stty -echo; printf 'load 0'; read x; printf '\\rload 1'; sleep 20";
    let cases = [
        (LIVE, (3, 0), (3, 8), "spinner 0", "spinner 1"),
        (over, (0, 0), (0, 5), "load 0", "load 1"),
    ];
    for (script, press, pointer, shown, now) in cases {
        let (term, wake) = spawn_opts(opts(script, 40, 5));
        wait_for(&term, &wake, T, |g| has_text(g, shown));
        term.select_start(SelectionKind::Simple, press.0, press.1);
        term.select_to(pointer.0, pointer.1);
        assert_eq!(highlighted(&term.snapshot()).as_deref(), Some(shown));
        term.write(b"\n").unwrap();
        let deadline = Instant::now() + T;
        while term.selection_text().as_deref() != Some(now) {
            assert!(Instant::now() < deadline, "no {now:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        let copied = term.select_end(pointer.0, pointer.1);
        assert_eq!(copied.as_deref(), Some(shown));
        assert_eq!(term.snapshot().selection, None);
        assert_eq!(term.selection_text(), None);
    }
}

#[test]
fn a_release_after_a_resize_copies_the_text_shown_last() {
    for (cols, rows) in [(10, 5), (40, 4)] {
        let script = "printf 'alpha beta'; sleep 20";
        let (term, wake) = spawn_opts(opts(script, 40, 5));
        wait_for(&term, &wake, T, |g| has_text(g, "alpha beta"));
        term.select_start(SelectionKind::Simple, 0, 0);
        term.select_to(0, 9);
        assert_eq!(highlighted(&term.snapshot()).as_deref(), Some("alpha beta"));
        term.resize(cols, rows).unwrap();
        assert_eq!(term.select_end(0, 9).as_deref(), Some("alpha beta"));
    }
}

#[test]
fn a_held_selection_the_program_drops_after_a_new_height_stays_lost() {
    let (term, wake) = spawn_opts(opts(LIVE, 40, 5));
    wait_for(&term, &wake, T, |g| has_text(g, "spinner 0"));
    term.select_start(SelectionKind::Simple, 3, 0);
    term.select_to(3, 6);
    term.resize(40, 4).unwrap();
    assert_eq!(term.selection_text().as_deref(), Some("spinner"), "moved");
    term.write(b"\n").unwrap();
    let g = wait_for(&term, &wake, T, |g| has_text(g, "spinner 1"));
    assert_eq!(g.selection, None);
    assert_eq!(term.select_end(2, 6), None);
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
