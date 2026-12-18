//! A program that leaves the alternate screen as it exits (a full-screen program that quits on
//! ctrl+c) keeps its last screen in the view instead of the empty main screen it leaves behind.

mod common;

use std::time::Duration;

use common::*;
use vr_term::TermStatus;

const T: Duration = Duration::from_secs(10);

/// Draws on the alternate screen; on SIGINT leaves it, prints `$1` (may be empty) and exits.
fn full_screen(after: &str) -> String {
    format!(
        "trap 'printf \"\\033[?1049l{after}\"; exit 0' INT; stty -echo; \
         printf '\\033[?1049h\\033[2J\\033[HAPP SCREEN\\r\\n> prompt line'; \
         while :; do read x; done"
    )
}

#[test]
fn an_exit_on_leaving_the_alternate_screen_keeps_its_last_screen() {
    for (cols, rows) in [(80, 24), (120, 40), (40, 12)] {
        let (term, wake) = spawn_opts(opts(&full_screen(""), cols, rows));
        wait_for(&term, &wake, T, |g| {
            g.modes.alt_screen && has_text(g, "> prompt line")
        });
        term.write(b"\x03").unwrap();
        assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
        let grid = wait_for(&term, &wake, T, |g| !g.modes.alt_screen);
        assert_eq!(find_row(&grid, "APP SCREEN"), Some(0), "{}", screen(&grid));
        assert_eq!(
            find_row(&grid, "> prompt line"),
            Some(1),
            "{}",
            screen(&grid)
        );
        assert_eq!(
            (grid.cols, grid.rows),
            (usize::from(cols), usize::from(rows))
        );
        assert!(!grid.cursor.visible);
        // A smaller view after the exit (the exited line's row) still shows it.
        term.resize(cols, rows - 1).unwrap();
        let grid = term.snapshot();
        assert_eq!(grid.rows, usize::from(rows - 1));
        assert!(has_text(&grid, "> prompt line"), "{}", screen(&grid));
    }
}

#[test]
fn what_is_printed_after_leaving_shows_below_the_kept_screen() {
    let (term, wake) = spawn(&full_screen("bye\\r\\nsee you later"));
    wait_for(&term, &wake, T, |g| has_text(g, "> prompt line"));
    term.write(b"\x03").unwrap();
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    let grid = wait_for(&term, &wake, T, |g| has_text(g, "see you"));
    let (Some(kept), Some(bye), Some(later)) = (
        find_row(&grid, "> prompt line"),
        find_row(&grid, "bye"),
        find_row(&grid, "see you later"),
    ) else {
        panic!("{}", screen(&grid));
    };
    assert!(kept < bye && bye < later, "{}", screen(&grid));
}

/// A program a job-control shell ran (vim) left the alternate screen and the shell went on with
/// more commands: the old alternate screen is no longer the last thing shown.
#[test]
fn a_shell_going_on_after_its_child_left_shows_the_main_screen() {
    let (term, wake) = spawn(
        "set -m; \
         sh -c 'printf \"\\033[?1049h\\033[2J\\033[HVIM SCREEN\"; stty -echo; read x; \
                printf \"\\033[?1049l\"'; \
         stty -echo; printf 'PROMPT$ '; read a; printf 'MAIN %s\\r\\n$ ' \"$a\"; read b; exit 0",
    );
    wait_for(&term, &wake, T, |g| has_text(g, "VIM SCREEN"));
    term.write(b":q\r").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "PROMPT$"));
    term.write(b"ls\r").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "MAIN ls"));
    term.write(b"exit\r").unwrap();
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    let grid = wait_for(&term, &wake, T, |g| has_text(g, "MAIN ls"));
    assert!(!has_text(&grid, "VIM SCREEN"), "{}", screen(&grid));
}

/// A program that hosts others (ssh): a remote vim leaving the alternate screen, then keys and
/// more output (the remote shell going on) mean the main screen shows after the exit.
#[test]
fn a_host_program_going_on_after_a_leave_shows_the_main_screen() {
    let script = "stty -echo; printf '\\033[?1049h\\033[2J\\033[HREMOTE VIM'; read q; \
                  printf '\\033[?1049lremote$ '; read a; printf 'LS %s\\r\\nremote$ ' \"$a\"; \
                  read b; printf 'logout\\r\\n'; exit 0";
    for (hosts_programs, kept) in [(true, false), (false, true)] {
        let (term, wake) = spawn_extras(
            opts(script, 80, 24),
            vr_term::SpawnExtras {
                hosts_programs,
                ..vr_term::SpawnExtras::default()
            },
        );
        wait_for(&term, &wake, T, |g| has_text(g, "REMOTE VIM"));
        term.write(b":q\r").unwrap();
        wait_for(&term, &wake, T, |g| has_text(g, "remote$"));
        term.write(b"ls\r").unwrap();
        wait_for(&term, &wake, T, |g| has_text(g, "LS ls"));
        term.write(b"exit\r").unwrap();
        assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
        let grid = wait_for(&term, &wake, T, |g| has_text(g, "logout"));
        assert_eq!(
            has_text(&grid, "REMOTE VIM"),
            kept,
            "hosts_programs {hosts_programs}:\n{}",
            screen(&grid)
        );
    }
}

/// Keys sent while the program is still exiting (a third ctrl+c, a held ctrl+c repeating) after
/// it left the alternate screen keep the screen, even when its terminal echoes them again.
#[test]
fn keys_sent_while_the_program_exits_keep_its_screen() {
    let (term, wake) = spawn(
        "trap 'trap \"\" INT; stty echo; printf \"\\033[?1049l\"; sleep 0.5; exit 0' INT; \
         printf '\\033[?1049h\\033[2J\\033[HAPP SCREEN\\r\\n> prompt line'; \
         stty -echo; while :; do read x; done",
    );
    wait_for(&term, &wake, T, |g| has_text(g, "> prompt line"));
    term.write(b"\x03").unwrap();
    wait_for(&term, &wake, T, |g| !g.modes.alt_screen);
    assert_eq!(term.status(), TermStatus::Running, "still exiting");
    term.write(b"\x03").unwrap();
    term.write(b"\x03").unwrap();
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    let grid = wait_for(&term, &wake, T, |g| has_text(g, "APP SCREEN"));
    assert!(has_text(&grid, "> prompt line"), "{}", screen(&grid));
}

/// With the history at its cap, lines printed after leaving push old lines out without the
/// history growing; the view still shows every one of them, in order.
#[test]
fn a_full_history_still_shows_what_came_after_leaving() {
    let script = format!("seq 1 40; {}", full_screen("bye\\r\\nafter"));
    let (term, wake) = spawn_opts(vr_term::SpawnOptions {
        scrollback: 5,
        ..opts(&script, 80, 24)
    });
    wait_for(&term, &wake, T, |g| has_text(g, "> prompt line"));
    term.write(b"\x03").unwrap();
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    let grid = wait_for(&term, &wake, T, |g| {
        !g.modes.alt_screen && has_text(g, "after")
    });
    let (Some(bye), Some(after)) = (find_row(&grid, "bye"), find_row(&grid, "after")) else {
        panic!("{}", screen(&grid));
    };
    assert_eq!(bye + 1, after, "{}", screen(&grid));
}

/// The program the terminal runs left the alternate screen itself: its screen stays however
/// long its shutdown takes and whatever keys arrive meanwhile.
#[test]
fn a_slow_exit_after_keys_keeps_the_screen() {
    // The shutdown lasts until the test has sent every key: it waits for `done`, not a clock.
    let dir = tempfile::tempdir().unwrap();
    let done = dir.path().join("done");
    let (term, wake) = spawn(&format!(
        "trap 'trap \"\" INT; stty echo; printf \"\\033[?1049l\"; \
         while [ ! -e \"{}\" ]; do sleep 0.05; done; exit 0' INT; \
         printf '\\033[?1049h\\033[2J\\033[HAPP SCREEN\\r\\n> prompt line'; \
         stty -echo; while :; do read x; done",
        done.display()
    ));
    wait_for(&term, &wake, T, |g| has_text(g, "> prompt line"));
    term.write(b"\x03").unwrap();
    wait_for(&term, &wake, T, |g| !g.modes.alt_screen);
    term.write(b"\x03").unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    term.write(b"\x03").unwrap();
    std::fs::write(&done, "").unwrap();
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    let grid = wait_for(&term, &wake, T, |g| has_text(g, "APP SCREEN"));
    assert!(has_text(&grid, "> prompt line"), "{}", screen(&grid));
}

/// A program a job-control shell ran (vim) left the alternate screen and the shell went on:
/// the shell's own exit right after shows the main screen, not vim's last screen.
#[test]
fn a_shell_exiting_right_after_its_child_left_shows_the_main_screen() {
    let (term, wake) = spawn(
        "set -m; \
         sh -c 'printf \"\\033[?1049h\\033[2J\\033[HVIM SCREEN\"; stty -echo; read x; \
                printf \"\\033[?1049l\"'; \
         stty -echo; printf 'PROMPT$ '; read cmd; printf 'ran %s\\r\\n' \"$cmd\"; exit 0",
    );
    wait_for(&term, &wake, T, |g| has_text(g, "VIM SCREEN"));
    term.write(b":q\r").unwrap();
    wait_for(&term, &wake, T, |g| has_text(g, "PROMPT$"));
    term.write(b"exit\r").unwrap();
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    let grid = wait_for(&term, &wake, T, |g| has_text(g, "ran exit"));
    assert!(!has_text(&grid, "VIM SCREEN"), "{}", screen(&grid));
}

/// A width change after the exit re-wraps the main screen; the view keeps the kept screen and
/// exactly the lines printed after leaving, in order.
#[test]
fn a_width_change_after_the_exit_keeps_the_view_in_order() {
    let script = format!("printf '%0150d\\n' 0; {}", full_screen("bye\\r\\nafter"));
    let (term, wake) = spawn(&script);
    wait_for(&term, &wake, T, |g| has_text(g, "> prompt line"));
    term.write(b"\x03").unwrap();
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    wait_for(&term, &wake, T, |g| has_text(g, "after"));
    for cols in [40, 120] {
        term.resize(cols, 24).unwrap();
        let grid = term.snapshot();
        let rows: Vec<String> = (0..grid.rows).map(|r| grid.row_text(r)).collect();
        let text: Vec<&str> = rows
            .iter()
            .map(String::as_str)
            .filter(|r| !r.is_empty())
            .collect();
        assert_eq!(
            text,
            ["APP SCREEN", "> prompt line", "bye", "after"],
            "{cols} cols:\n{}",
            screen(&grid)
        );
    }
}

/// Scrolling back an exited view moves into the real history.
#[test]
fn a_scrolled_back_view_shows_the_history() {
    let (term, wake) = spawn(&format!("seq 1 100; {}", full_screen("")));
    wait_for(&term, &wake, T, |g| has_text(g, "> prompt line"));
    term.write(b"\x03").unwrap();
    assert_eq!(term.wait_exit(T), TermStatus::Exited(0));
    wait_for(&term, &wake, T, |g| {
        has_text(g, "> prompt line") && !g.modes.alt_screen
    });
    term.scroll(200);
    let grid = term.snapshot();
    assert!(grid.scroll_offset > 0);
    assert_eq!(grid.row_text(0), "1", "{}", screen(&grid));
    term.scroll_to_bottom();
    assert!(has_text(&term.snapshot(), "APP SCREEN"));
}
