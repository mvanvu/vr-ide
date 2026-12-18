//! Many terminals flooding at once: a quiet terminal beside them still echoes typed lines
//! within a frame budget, snapshots of the flooding ones stay short, and memory stays bounded
//! by their scrollback. Its own test binary so the RSS figures are this test's alone.
//!
//! Runner assumption (BASE-42): the default test floods a few terminals and asserts loose
//! bounds; the `#[ignore]` test floods more terminals than the host has cores and prints the
//! figures (`cargo test -p vr-term --test many_floods -- --ignored --nocapture`).

mod common;

use std::time::{Duration, Instant};

use common::*;
use vr_term::Terminal;

const T: Duration = Duration::from_secs(30);
const SCROLLBACK: usize = 2_000;
/// The default test's bound for an echo or a snapshot: far below a frozen terminal, loose enough
/// for a loaded runner; the figures are printed and the ignored tests keep the strict bounds.
const LOOSE: Duration = Duration::from_secs(2);

struct Stats {
    /// Typed line → its echo on the quiet terminal's snapshot, per round.
    echo: Vec<Duration>,
    /// The longest snapshot of any flooding terminal.
    snapshot_max: Duration,
    rss_growth_kb: u64,
}

fn flood(count: usize) -> Stats {
    let rss_before = rss_kb("VmRSS:");
    let floods: Vec<Terminal> = (0..count)
        .map(|_| {
            let mut o = opts("exec yes", 120, 40);
            o.scrollback = SCROLLBACK;
            spawn_opts(o).0
        })
        .collect();
    let (quiet, _wake) = spawn("while IFS= read -r l; do printf 'GOT:%s\\n' \"$l\"; done");
    // Every flood is running before the first round.
    for term in &floods {
        let deadline = Instant::now() + T;
        while !has_text(&term.snapshot(), "y") {
            assert!(Instant::now() < deadline, "a flood never started");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    std::thread::sleep(Duration::from_millis(300));

    let mut echo = Vec::new();
    let mut snapshot_max = Duration::ZERO;
    for round in 0..20 {
        let line = format!("k{round:02}");
        let typed = Instant::now();
        quiet.write(format!("{line}\r").as_bytes()).unwrap();
        let want = format!("GOT:{line}");
        let deadline = typed + T;
        // One frame: the quiet terminal and, as on a tab switch, one flooding terminal.
        let mut k = round;
        loop {
            if has_text(&quiet.snapshot(), &want) {
                echo.push(typed.elapsed());
                break;
            }
            assert!(Instant::now() < deadline, "{want} never showed");
            let s = Instant::now();
            floods[k % count].snapshot();
            snapshot_max = snapshot_max.max(s.elapsed());
            k += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let rss_peak = rss_kb("VmHWM:");
    for term in &floods {
        assert_eq!(
            term.status(),
            vr_term::TermStatus::Running,
            "a flood ended early"
        );
    }
    echo.sort();
    eprintln!(
        "{count} floods: echo median {:?}, max {:?}; longest flooding snapshot {snapshot_max:?}; \
         RSS before {rss_before} kB, peak {rss_peak} kB",
        echo[echo.len() / 2],
        echo[echo.len() - 1],
    );
    Stats {
        echo,
        snapshot_max,
        rss_growth_kb: rss_peak - rss_before,
    }
}

#[test]
fn a_quiet_terminal_stays_responsive_beside_many_floods_and_memory_stays_bounded() {
    let count = 6;
    let stats = flood(count);
    let echo_max = *stats.echo.last().unwrap();
    assert!(echo_max < LOOSE, "echo took {echo_max:?}");
    assert!(
        stats.snapshot_max < LOOSE,
        "snapshot took {:?}",
        stats.snapshot_max
    );
    // 2 000 lines x 120 cols of 24-byte cells is ~6 MB per terminal; allow the emulator's slack.
    let cap_kb = count as u64 * 16 * 1024;
    assert!(
        stats.rss_growth_kb < cap_kb,
        "memory grew by {} kB",
        stats.rss_growth_kb
    );
}

#[test]
#[ignore = "strict frame budget: run alone on a quiet host (QC / bench)"]
fn a_quiet_terminal_meets_the_strict_budget_beside_many_floods() {
    let stats = flood(6);
    let echo_max = *stats.echo.last().unwrap();
    assert!(
        echo_max < Duration::from_millis(500),
        "echo took {echo_max:?}"
    );
    assert!(
        stats.snapshot_max < Duration::from_millis(100),
        "snapshot took {:?}",
        stats.snapshot_max
    );
}

#[test]
#[ignore = "floods more terminals than the host has cores: run alone (QC / bench)"]
fn more_floods_than_cores() {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let stats = flood(cores + 4);
    let echo_max = *stats.echo.last().unwrap();
    assert!(
        echo_max < Duration::from_millis(100),
        "echo took {echo_max:?}"
    );
}
