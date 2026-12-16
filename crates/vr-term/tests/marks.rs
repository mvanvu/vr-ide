//! Shell integration marks (OSC 133) through a real PTY and the emulator: commands land on the
//! rows their prompts start on, follow those rows through the history and a reflow, go with
//! them, and cannot be forged by a program's own hyperlinks.

mod common;

use std::time::{Duration, Instant};

use common::*;
use vr_term::{CommandMark, CommandState, Terminal};

const T: Duration = Duration::from_secs(10);

/// A whole command: prompt `$ <cmd>`, `out` lines of output, then `D;<code>`.
fn command(cmd: &str, out: usize, code: i32) -> String {
    let mut s = format!("printf '\\033]133;A\\007$ \\033]133;B\\007{cmd}\\n\\033]133;C\\007'; ");
    for k in 0..out {
        s.push_str(&format!("echo {cmd}-out{k}; "));
    }
    s.push_str(&format!("printf '\\033]133;D;{code}\\007'; "));
    s
}

/// A prompt waiting for input.
const PROMPT: &str = "printf '\\033]133;A\\007$ \\033]133;B\\007'; ";

fn marks_when(
    term: &Terminal,
    wake: &Wake,
    pred: impl Fn(&vr_term::Grid, &[CommandMark]) -> bool,
) -> (vr_term::Grid, Vec<CommandMark>) {
    let deadline = Instant::now() + T;
    loop {
        let (g, m) = term.snapshot_marked();
        if pred(&g, &m) {
            return (g, m);
        }
        assert!(
            Instant::now() < deadline,
            "marks not as expected: {m:?}\n{}",
            screen(&g)
        );
        wake_or(wake, Duration::from_millis(50));
    }
}

/// Sleeps until the next output or `d`, whichever comes first.
fn wake_or(wake: &Wake, d: Duration) {
    wake.wait(wake.count(), d);
}

fn states(marks: &[CommandMark]) -> Vec<(usize, CommandState)> {
    marks.iter().map(|m| (m.row, m.state)).collect()
}

#[test]
fn marks_from_a_shell_become_commands_on_their_prompt_rows() {
    let script = format!(
        "{}{}printf '\\033]133;A\\007$ \\033]133;B\\007sleep\\n\\033]133;C\\007'; sleep 30",
        command("ok", 1, 0),
        command("bad", 1, 2)
    );
    let (term, wake) = spawn(&script);
    let (g, m) = marks_when(&term, &wake, |_, m| m.len() == 3);
    assert_eq!(
        states(&m),
        vec![
            (0, CommandState::Success),
            (2, CommandState::Failed(2)),
            (4, CommandState::Running),
        ],
        "\n{}",
        screen(&g)
    );
    // The sequences never reach the screen, and stamps are no links.
    assert_eq!(g.row_text(0), "$ ok");
    assert_eq!(g.row_text(1), "ok-out0");
    assert!(g.hyperlinks.is_empty(), "{:?}", g.hyperlinks);
    assert!(m[1].took.is_some() && m[2].took.is_none() && m[2].started.is_some());
    // An empty command line (D with no code, nothing ran) shows no mark.
    let script =
        format!("printf '\\033]133;A\\007$ \\033]133;B\\007\\n\\033]133;D\\007'; {PROMPT}sleep 30");
    let (term, wake) = spawn(&script);
    let (_, m) = marks_when(&term, &wake, |g, _| g.row_text(1) == "$");
    assert_eq!(states(&m), vec![(1, CommandState::Pending)]);
}

#[test]
fn a_mark_cut_across_reads_still_counts_and_leaves_no_trace() {
    let script = "printf '\\033]13'; sleep 0.3; printf '3;A\\007$ \\033]133;B\\007x\\n\\033]133;C\\033'; \
                  sleep 0.3; printf '\\\\\\033]133;D;7\\007'; sleep 30";
    let (term, wake) = spawn(script);
    let (g, m) = marks_when(&term, &wake, |_, m| {
        m.first()
            .is_some_and(|m| m.state == CommandState::Failed(7))
    });
    assert_eq!(states(&m), vec![(0, CommandState::Failed(7))]);
    assert_eq!(g.row_text(0), "$ x");
    assert_eq!(g.row_text(1), "");
}

#[test]
fn marks_and_screen_switches_in_one_read_are_both_applied_in_order() {
    // A full-screen program run from the prompt, all in one write.
    let script = "printf '\\033]133;A\\007$ \\033]133;B\\007vi\\n\\033]133;C\\007\\033[?1049hFULL\\033]133;D;0\\007\\033[?1049l'; \
                  sleep 30";
    let (term, wake) = spawn(script);
    let (g, m) = marks_when(&term, &wake, |_, m| {
        m.first().is_some_and(|m| m.state == CommandState::Success)
    });
    assert_eq!(states(&m), vec![(0, CommandState::Success)]);
    assert_eq!(g.row_text(0), "$ vi");
}

#[test]
fn a_command_follows_its_prompt_into_the_history_and_through_a_reflow() {
    // The prompt line wraps at 20 columns; 10 lines of output push it into the history.
    let long = "a-command-line-longer-than-the-view";
    let script = format!("{}{PROMPT}sleep 30", command(long, 10, 1));
    let (term, wake) = spawn_opts(opts(&script, 20, 6));
    let (_, m) = marks_when(&term, &wake, |g, m| {
        has_text(g, "view-out9") && !m.is_empty()
    });
    // Only the waiting prompt is on the view now.
    assert_eq!(states(&m), vec![(5, CommandState::Pending)]);
    term.scroll(100);
    let (g, m) = term.snapshot_marked();
    let row = find_row(&g, "$ a-command").expect("prompt in the history");
    assert_eq!(
        states(&m)[0],
        (row, CommandState::Failed(1)),
        "\n{}",
        screen(&g)
    );
    // The wrapped second row of the prompt carries the same number: one mark, not two.
    assert!(m.iter().all(|m| m.row != row + 1));
    // Wider: the prompt re-wraps onto one row, its mark goes with it.
    term.resize(60, 6).unwrap();
    term.scroll(100);
    let (g, m) = marks_when(&term, &wake, |g, _| g.cols == 60);
    let row = find_row(&g, "$ a-command").expect("prompt after reflow");
    assert_eq!(g.row_text(row), format!("$ {long}"));
    assert!(
        m.iter()
            .any(|m| m.row == row && m.state == CommandState::Failed(1)),
        "{m:?}\n{}",
        screen(&g)
    );
    // Narrower again: still on the prompt's first row.
    term.resize(12, 6).unwrap();
    term.scroll(100);
    let (g, m) = marks_when(&term, &wake, |g, _| g.cols == 12);
    let row = find_row(&g, "$ a-comman").expect("prompt after the second reflow");
    assert!(
        m.iter()
            .any(|m| m.row == row && m.state == CommandState::Failed(1)),
        "{m:?}\n{}",
        screen(&g)
    );
}

#[test]
fn a_command_is_gone_with_its_lines() {
    // Clear the screen and the history (what `clear` sends): no row keeps a mark.
    let script = format!(
        "{}sleep 0.3; printf '\\033[H\\033[2J\\033[3Jafter'; sleep 30",
        command("x", 1, 0)
    );
    let (term, wake) = spawn(&script);
    marks_when(&term, &wake, |_, m| m.len() == 1);
    let (g, m) = marks_when(&term, &wake, |g, _| g.row_text(0) == "after");
    assert!(m.is_empty(), "{m:?}\n{}", screen(&g));
    term.scroll(100);
    assert!(term.snapshot_marked().1.is_empty());
}

#[test]
fn a_program_cannot_forge_a_stamp() {
    // An OSC 8 link whose URI is a stamp: the NUL never reaches the emulator, so it is an
    // ordinary link and no command.
    let script =
        "printf 'go \\033]8;;\\000vr-ide-command:0\\033\\\\X\\033]8;;\\033\\\\ end'; sleep 30";
    let (term, wake) = spawn(script);
    let (g, m) = marks_when(&term, &wake, |g, _| g.row_text(0).ends_with("end"));
    assert!(m.is_empty(), "{m:?}");
    assert_eq!(g.hyperlinks.len(), 1, "{:?}", g.hyperlinks);
    assert!(!g.hyperlinks[0].uri.contains('\0'));
}

#[test]
fn jumps_go_from_command_to_command_like_vs_code() {
    let mut script = String::new();
    for k in 0..4 {
        script.push_str(&command(&format!("cmd{k}"), 8, 0));
    }
    script.push_str(PROMPT);
    script.push_str("read x; sleep 30");
    let (term, wake) = spawn_opts(opts(&script, 30, 6));
    marks_when(&term, &wake, |g, m| {
        has_text(g, "cmd3-out7") && m.last().is_some_and(|m| m.state == CommandState::Pending)
    });
    let current = |term: &Terminal| {
        let (g, m) = term.snapshot_marked();
        let c: Vec<_> = m.iter().filter(|m| m.current).collect();
        assert!(c.len() <= 1);
        c.first().map(|m| (m.row, g.row_text(m.row)))
    };
    // From the bottom: the last command, a quarter of the view (6 / 4 = 1 row) from the top.
    assert!(term.scroll_to_command(true) > 0);
    assert_eq!(current(&term), Some((1, "$ cmd3".into())));
    term.scroll_to_command(true);
    assert_eq!(current(&term), Some((1, "$ cmd2".into())));
    term.scroll_to_command(false);
    assert_eq!(current(&term), Some((1, "$ cmd3".into())));
    // Past the last command: the bottom, no target.
    assert_eq!(term.scroll_to_command(false), 0);
    assert_eq!(current(&term), None);
    // Past the first: the top of the history; then down finds the first command on screen.
    for _ in 0..5 {
        term.scroll_to_command(true);
    }
    let top = term.scroll(0);
    assert!(top > 0);
    assert_eq!(current(&term), None);
    assert_eq!(
        term.scroll_to_command(false),
        top,
        "on screen: the view stays"
    );
    assert_eq!(current(&term), Some((0, "$ cmd0".into())));
    // Scrolled by hand to the bottom part: up goes from the view's top line.
    term.scroll_to_bottom();
    term.scroll(3);
    term.scroll_to_command(true);
    assert_eq!(current(&term).map(|c| c.1), Some("$ cmd3".into()));
    // Input ends the highlight.
    term.write(b"\n").unwrap();
    assert_eq!(current(&term), None);
    // The waiting prompt ran nothing: never a target.
    term.scroll_to_bottom();
    term.scroll_to_command(false);
    assert_eq!(current(&term), None);
}

/// A flood of marks (200 000 commands) streams through, snapshots stay quick, and every
/// command row on the final view has its mark.
#[test]
fn a_flood_of_marks_streams_through() {
    let script = "yes \"$(printf '\\033]133;A\\007p\\033]133;C\\007\\033]133;D;0\\007')\" | head -n 200000; \
                  printf 'END'; sleep 30";
    let (term, wake) = spawn_opts(opts(script, 40, 10));
    let t0 = Instant::now();
    let mut worst = Duration::ZERO;
    let g = loop {
        let s = Instant::now();
        let (g, _) = term.snapshot_marked();
        worst = worst.max(s.elapsed());
        if has_text(&g, "END") {
            break g;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "flood did not finish"
        );
        wake_or(&wake, Duration::from_millis(20));
    };
    let (_, m) = term.snapshot_marked();
    let rows = (0..g.rows).filter(|&r| g.row_text(r) == "p").count();
    assert!(rows >= 8, "\n{}", screen(&g));
    assert_eq!(m.len(), rows, "{m:?}");
    assert!(m.iter().all(|m| m.state == CommandState::Success));
    assert!(worst < Duration::from_secs(2), "worst snapshot {worst:?}");
}
