# POLISH-vid two small findings of the video tab (N3, N4)

## Progress
- 01:51 started; read review_MP-4B.md "Quick pass 1" and 04_dev_MP-4B.md; files copied to qa-artifacts/POLISH-vid/before/

## Failure cases
- press on the x of the last terminal tab hides the panel, second press at +200 ms lands on cover or link: test media_video_tests.rs::the_second_press_of_a_double_click_that_uncovered_the_tab_starts_no_player (third case)
- the guard lasts past the double click: same test, press at DOUBLE_CLICK + 1 ms launches
- panel hidden: n-a in a test of its own: the rect is empty (ui/layout.rs sets `Rect::default()`), so nothing is counted; the other presses of the media tests run with a hidden panel
- quit command cancels the cover while its question is open: test ..::the_exit_ends_the_cover_and_deletes_the_copies_whatever_ended_the_loop
- the quit check passes because the job is gone: same test, the helper gives `None` then and `Some(false)` is asserted

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| guard for an uncovering press | app.rs `route_mouse`, media.rs `overlay_press` | one more condition in `overlay` |
| terminal tab without a real PTY | `grep -rn "fn fake_tab"` | `terminal_tests::fake_tab` |
| place of the tab's x | terminal_tab_drag_tests.rs | `ui::terminal_view::tab_bar` |
| read the worker's cancel flag | media.rs `testing` | new `testing::cancelled` there |
- 01:53 edits made, `rustfmt` on the three files, check started
- 01:56 check exit 0 (it waited for a heavy slot); notes written

## Changes
- `app.rs` `route_mouse`: a left press inside `layout.terminal` also sets `media.overlay_press`
- `media.rs`: field comment names the panel; test helper `testing::cancelled`
- `media_video_tests.rs`: third case "terminal" in the uncovered tab test; the quit question check reads the cancel flag instead of the count of ended covers
- Cost accepted (review N3): a press on the video within 400 ms of a press in the terminal panel is ignored

## Tests for the gate
Not run (batch mode); "red when" is reasoned from the code.
| Test | Proves | Red when |
|---|---|---|
| `the_second_press_of_a_double_click_that_uncovered_the_tab_starts_no_player`, case "terminal" | the second press after closing the last terminal starts nothing, a later one does | without `inside(self.layout.terminal)`: nothing sets the time, the tab was opened 60 s before the given `now`, so the press at +200 ms reaches `play` and `opening` is true |
| `the_exit_ends_the_cover_and_deletes_the_copies_whatever_ended_the_loop` | the open quit question leaves the cover's worker alone | the quit command cancels the worker: the flag is `Some(true)` at once; the job or tab dropped: `None` |

All times are given ones; the new check reads a flag, no time.

## Readers
`overlay_press`: one writer (`app.rs` `route_mouse`), one reader (`media.rs` `handle_mouse`, cover, link and SVG label). The label now also ignores a press within 400 ms of one in the panel.

## Final check
`run-heavy.sh cargo check -p vr-ide --all-targets`, `qa-artifacts/POLISH-vid/check.log`:
```
    Checking vr-ide v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 11.65s
rc=0
```
`cargo fmt --all --check`: `fmt=0`. Clippy (the other half of the guard) is not run per task in batch mode.

## Self-review
The diff against `qa-artifacts/POLISH-vid/before/` was read once. The panel rect is empty while hidden, so the other press routes are unchanged. The rect is the last frame's, which is what the user pressed on. One test comment was reworded before the check, since the panel is beside the video, not in front of it. No mutation or debug line was made.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | three named files; N3 and N4 only |
| BASE-2 | pass | no signature or behaviour contract changed; one test-only helper added |
| BASE-3 | pass | `## Tests for the gate`, reasoned (batch mode) |
| BASE-4 | pass | `## Final check` |
| BASE-5 | pass | check through `run-heavy.sh`; its background task ended |
| BASE-6 | pass | three short comments, no history |
| BASE-9 | pass | the change only takes launches away |
| BASE-11 | pass | no such command |
| BASE-14 | pass | background task, turn ended until its notice |
| BASE-15 | pass | nothing stopped |
| BASE-16 | pass | `## Reuse` |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | `## Progress` |
| BASE-23 | pass | `app.rs` `route_mouse` `overlay`: dialog, SSH form, picker, menu, palette, notice, terminal panel |
| BASE-24 | pass | no index or history command |
| BASE-25 | pass | `cargo fmt --all --check` exit 0; clippy left to the batch gate |
| BASE-32 | pass | D-MP-2 and D-MP-11 untouched |
| BASE-38 | pass | `rustfmt` on the three files only |
| BASE-42 | pass | given press times; the flag check uses no time |
| BASE-47 | pass | `## Readers` |
| BASE-51 | pass | no experiment; `before/` holds the files as they were |
| BASE-54 | pass | `qa-artifacts/POLISH-vid/` and the named target dir; one edit script in the session scratchpad |
| BASE-56 | pass | one condition, one small test helper |
| COST-1 | pass | one wrapped check |
| COST-3 | pass | no polling |
| COST-5 | pass | nothing left running |
| COST-8 | pass | reads and edits grouped |
| COST-16 | pass | `check.log`, tail read |
| COST-26 | pass | `-p vr-ide` only |
| COST-31 | pass | `## Failure cases`, `## Self-review` |
| COST-38 | pass | only the check, no test run |
| AC-6 | pass | cover, link and Enter still reach `play`; a click is ignored for at most 400 ms |
| AC-12 | pass | `shutdown` unchanged; the exit test keeps its end-of-cover checks |
| SEC-MP-9 | pass | `play` still only from a key or a press |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | added text names none |
