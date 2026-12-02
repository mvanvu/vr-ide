# Review B1 - AI session scroll bar
Verdict: APPROVED (3 minor, non-blocking). Tests: `cargo test -p vr-ide --lib -- ai_view scroll_bar` 30 passed.

Files read: ai/mod.rs, ui/ai_view.rs, ui/mod.rs, ui/scrollbar.rs, ui/tests/ai_view_tests.rs (read); 4 snapshots (80x24 read, others skimmed); qa-artifacts tui-80x24 (read).

Checked OK: thumb geometry (history 0 -> no bar; len clamp 1..rows; scroll>history clamped; top at oldest, bottom at 0); scroll_at (travel 0 -> 0, rows 2, drag past ends clamped, row maps thumb middle, round trip consistent); height<2 or width<3 -> no bar; alt screen -> no bar, wheel/keys still go to program; bar column handled before program forwarding, so Down/wheel there never reach the program; captured/selecting drags are handled earlier so a release over the bar still reaches the program / finishes the copy; bar_drag cleared on Up or when the bar disappears; fit is a no-op when size equal, so no per-frame resize. ai/mod.rs changes are needed (PTY width, mouse state) and safe.

1. minor (uncertain) - ai/mod.rs:1817-1822 - width depends on `scrollback_len > 0`, which the program can change. A program that clears scrollback on SIGWINCH (CSI 3J) would hide the bar, widen the PTY, redraw, refill history and narrow again: possible resize flicker loop. Also each alt-screen enter/exit resizes by one column. Not reproduced with the fake claude. Fix if seen: latch the bar on per session once shown (until the session is replaced) so width never flips back.
2. minor - ai/mod.rs:2108-2120 - while a drag selection or a captured program drag runs, `clamp_cell(grid_area, ...)` can return the bar column (width-1), one past the last PTY/visible column; the selection head or reported column is off by one at the right edge. Fix: clamp to the grid_area narrowed by the bar width.
3. minor - ai/mod.rs:2194-2214 - a Down(Right/Middle) or Drag in the bar column clears `app.ai.selection`; harmless but a stray Drag from a missed Up keeps `bar_drag` until the next Up. Acceptable; optional: ignore non-left events without clearing the selection.

Design QA: compact one column, track `│` in popup_border, thumb `█` in ai_accent, both theme tokens (light Blue / dark Cyan, purple in Dracula) so light and dark follow the theme; 80x24 and 120x40 snapshots look right (thumb at the bottom while following, mid when scrolled back). Note popup_border contrast is validated against the popup bg, not the grid bg (low, not an issue in the shipped themes seen).

## Rule check B1
| Rule | Result |
|---|---|
| BASE | pass |
| COST | pass (one shared helper, no new deps) |
| REAL | pass (real --tui renders in qa-artifacts/B1) |
| COMPACT | pass (80x24 snapshot, 1 column) |
| USER-2 | pass |
