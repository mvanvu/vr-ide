//! The snapshot carries what link detection needs from the emulator (D-WS2-4): OSC 8
//! hyperlinks as cell runs and which rows wrapped at the edge.

mod common;

use std::time::Duration;

use common::*;
use vr_term::{HyperlinkRun, LinkTarget, link_at};

const T: Duration = Duration::from_secs(10);

#[test]
fn osc8_hyperlinks_reach_the_snapshot_as_cell_runs() {
    let script = "printf 'go \\033]8;;https://example.com/doc\\033\\\\here\\033]8;;\\033\\\\ now'; \
                  sleep 30";
    let (term, wake) = spawn(script);
    let g = wait_for(&term, &wake, T, |g| g.row_text(0).contains("now"));
    assert_eq!(g.row_text(0), "go here now");
    assert_eq!(
        g.hyperlinks,
        vec![HyperlinkRun {
            row: 0,
            start: 3,
            end: 7,
            uri: "https://example.com/doc".into(),
        }]
    );
    let hit = link_at(&g, 0, 4).expect("link under 'here'");
    assert_eq!(
        hit.target,
        LinkTarget::Hyperlink("https://example.com/doc".into())
    );
    assert_eq!(link_at(&g, 0, 9), None);
}

#[test]
fn a_url_wrapped_at_the_edge_is_found_whole_from_any_row() {
    let url = "https://example.com/a/very/long/path/that/wraps";
    let script = format!("printf 'see {url} ok'; sleep 30");
    let (term, wake) = spawn_opts(opts(&script, 20, 6));
    let g = wait_for(&term, &wake, T, |g| {
        (0..g.rows).any(|r| g.row_text(r).contains("ok"))
    });
    assert_eq!(&g.wrapped[..2], &[true, true]);
    for (row, col) in [(0, 5), (1, 0), (2, 3)] {
        let hit = link_at(&g, row, col).expect("link");
        assert_eq!(
            hit.target,
            LinkTarget::Url(url.into()),
            "row {row} col {col}"
        );
    }
}

/// Hostile output through the real emulator: an OSC 8 URI over `MAX_LINK_LEN` leaves its text
/// on the screen and no hyperlink run in the snapshot.
#[test]
fn an_over_long_osc8_uri_reaches_the_snapshot_as_no_link() {
    let script = format!(
        "printf 'go \\033]8;;https://e.example/%s\\033\\\\here\\033]8;;\\033\\\\ now' \
         \"$(head -c {} /dev/zero | tr '\\0' a)\"; sleep 30",
        vr_term::MAX_LINK_LEN
    );
    let (term, wake) = spawn(&script);
    let g = wait_for(&term, &wake, T, |g| g.row_text(0).contains("now"));
    assert_eq!(g.row_text(0), "go here now");
    assert!(g.hyperlinks.is_empty(), "{:?}", g.hyperlinks.len());
    assert_eq!(link_at(&g, 0, 4), None);
}
