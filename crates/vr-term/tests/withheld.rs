//! Variables the caller withholds do not reach the child.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use vr_term::{Grid, SpawnExtras, Terminal};

const WAIT: Duration = Duration::from_secs(10);

/// Every row of the screen and of the whole history.
fn all_text(term: &Terminal) -> String {
    let mut text = String::new();
    term.scroll(isize::MAX);
    loop {
        let g: Grid = term.snapshot();
        text.push_str(&screen(&g));
        text.push('\n');
        if g.scroll_offset == 0 {
            break;
        }
        term.scroll(-(g.rows as isize));
    }
    text
}

fn wait_until(what: &str, ok: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ok() {
        assert!(Instant::now() < deadline, "waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn withheld_variables_do_not_reach_the_child() {
    let mut o = opts(
        "printf 'P=%s H=%s\\n' \"${PATH:+set}\" \"${HOME-unset}\"; sleep 30",
        60,
        8,
    );
    o.env.clear();
    let term = Terminal::spawn_with(
        o,
        SpawnExtras {
            env_remove: vec!["HOME".into()],
            hosts_programs: false,
            shell_integration: None,
        },
        Arc::new(|| {}),
    )
    .unwrap();
    wait_until("the output", || all_text(&term).contains("P=set H=unset"));
}
