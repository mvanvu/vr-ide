# Dev B1b - fixes for review_B1 minors (AI scroll bar)

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a2891fe86d503d5bc (master merged, contains 892cf96).

## Changes
1. Latch: `AiSession.bar_latched: Cell<bool>` (ai/mod.rs), set in `ui/ai_view.rs::bar_rect` once history > 0 off the alt screen; the bar (and the PTY width in `ai::fit`) stays after scrollback drops to 0.
2. `cell_area` in ai/mod.rs: the selection drag and captured drag clamp to the grid without the bar column.
3. Bar-column events: only Down(Left)/wheel clear the selection; while `bar_drag`, any event other than Drag(Left) over a shown bar clears it.
`selecting` and `bar_drag` became `pub(crate)` for the tests.

## Evidence
- Red: 3 new tests failed (latch, clamp, other-buttons) before the code change.
- Green: `cargo test -p vr-ide --lib -- ai_view scroll_bar ai_selection_drag` -> 33 passed, 0 failed.
- Tests: ai_scroll_bar_stays_once_shown_when_the_scrollback_is_cleared, ai_selection_drag_never_reports_the_bar_column, ai_scroll_bar_ignores_other_buttons_and_never_sticks_on_a_missed_up (ui/tests/ai_view_tests.rs).

## Rule compliance
| Rule | Result |
|---|---|
| BASE | pass |
| COST | pass (light tests, guard via run-heavy.sh, nothing left running) |

Guard: fmt check clean, clippy `Finished` with no warnings (via run-heavy.sh).

BASE-25 ok: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
