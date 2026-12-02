# B1 - AI session view has no scroll bar

## Reproduction
- No view in vr-ide had a scroll bar (grep for scrollbar/thumb: none); the terminal tabs and the AI session only show a
  ` ↑ n/m ` text while scrolled back (`ui/terminal_view.rs::render_cells`). So there was nothing to reuse: one small
  shared helper was added and is used only by the AI view.
- Real --tui before the fix: fake claude printing 100 lines in a 80x24 window showed no bar and no position hint while following.
  Tests (`ai_scroll_bar_*`) assert the bar column; they cannot pass on the old code (no bar drawn).

## Change
- `crates/vr-ide/src/ui/scrollbar.rs` (new, shared helper): `thumb`, `scroll_at`, `render`; track `│` in the popup border
  colour, thumb `█` in the AI accent (both taken from the theme, so light and dark follow it).
- `crates/vr-ide/src/ui/ai_view.rs`: `bar_rect` (shown when scrollback_len > 0 and not on the alternate screen; hidden
  otherwise), the grid is drawn one column narrower while it shows.
- `crates/vr-ide/src/ai/mod.rs`: `fit` resizes the PTY to the visible width (width - 1 while the bar shows), so the
  program's own layout wraps at the visible width. Mouse: click or drag on the bar scrolls the scrollback
  (`bar_drag` state, `bar_scroll_to`), wheel over the bar scrolls; nothing reaches the program from the bar column.
- Known limit: the bar shows once there is history; the PTY loses one column at that moment (one resize).

## Evidence
- `cargo test -p vr-ide --lib -- ai_view terminal scroll_bar`: 181 passed, 0 failed.
- Snapshots (en): `crates/vr-ide/src/ui/tests/snapshots/*ai_scroll_bar{,_back}_{120x40,80x24}.snap`.
- Real --tui render (pty, vr-term snapshot): `$TEAM_WS/qa-artifacts/B1/tui-120x40.txt`, `tui-80x24.txt`. At 80x24 the lines wrap
  at 30 columns (PTY 30 wide, bar in the 31st), thumb at the bottom following, moved up after shift+pageup.
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy: clean.
- Whole crate: see `qa-artifacts/B1/crate-test.out`.
- Temporary example driver was deleted from the repo; nothing left running.

## Rule compliance
| Rule | Result |
|---|---|
| BASE | pass |
| COST | pass |
| REAL | pass (real --tui render) |
| COMPACT | pass (80x24 snapshot) |
| USER-2 | pass (terminal render) |
| BASE-54 | pass (scratch in qa-artifacts/B1) |
