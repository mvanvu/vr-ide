# FU-TDIV: bottom terminal panel top divider

## What changed (worktree .worktrees/term-divider)
- `crates/vr-ide/src/ui/layout.rs`: new `AppLayout.terminal_top` (1-row divider); `place_terminal` takes it from the panel's own rows (editor unchanged); none when the panel fills the editor area or has < 2 rows. `terminal` is now the tab bar + grid below it, so the PTY gets the remaining rows (spawn_size / fit read `terminal`).
- `crates/vr-ide/src/ui/terminal_view.rs` + `ui/mod.rs`: `render_top_divider` draws `─` with the same style as the right panel's `│` separator (theme.focus when the terminal has keys, else theme.dim: same per theme).
- `crates/vr-ide/src/commands/terminal.rs` (size/hit-test only, no key handling): divider is a drag handle like the right separator; `step_size` total rows includes the divider. `resize_to` is unchanged (bottom - mouse row = total panel rows).
- Tests: `terminal_tests.rs` (3 new: divider placement/glyph/PTY rows, no divider when filling, drag), adjusted min-row assertions in `terminal_tests.rs`, `terminal_right_tests.rs`. Snapshots regenerated once (7 .snap).
- Full-screen terminal / SSH view use their own layout (no divider, as the right panel has none); AI panel is a full-height column beside, unaffected. vr-window: no own divider drawing found (grep), nothing changed.

## Red first
`cargo test -p vr-ide --lib bottom_` before implementation: `bottom_panel_has_a_top_divider` FAILED (left 0, right 1), `bottom_divider_is_a_drag_handle` FAILED.

## Snapshot rows (bottom, render_terminal_panel)
- 80x24: before tab bar row directly under editor; after a `────…` row above ` 1 sh x  2 htop [0] x  + `; grid 80x9 -> 80x9 shown rows (panel total 10 = divider + 9; PTY 80x8 grid under tab bar), one blank grid row dropped.
- 120x40: same, `─` row added above the tab bar, last blank row dropped; status shows 80x9 only for the fake tab.
- Right position snapshots: unchanged (still `│`).

## Test output
- `cargo test -p vr-ide --lib -- terminal ai_tests layout mouse`: `test result: ok. 275 passed; 0 failed; 4 ignored`
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy: Finished, rc=0.
- Nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to divider layout/render/hit-test |
| BASE-2 | n-a | not exercised by this layout change |
| BASE-3 | pass | bottom_ tests failed before the change (see Red first) |
| BASE-4 | pass | test and guard output above |
| BASE-5 | pass | all cargo through run-heavy.sh |
| BASE-6 | n-a | not exercised by this layout change |
| BASE-7 | n-a | not exercised by this layout change |
| BASE-8 | n-a | not exercised by this layout change |
| BASE-9 | n-a | not exercised by this layout change |
| BASE-10 | n-a | not exercised by this layout change |
| BASE-11 | pass | no checkout/restore/stash/reset used |
| BASE-12 | n-a | not exercised by this layout change |
| BASE-13 | n-a | not exercised by this layout change |
| BASE-14 | n-a | not exercised by this layout change |
| BASE-15 | n-a | not exercised by this layout change |
| BASE-16 | n-a | not exercised by this layout change |
| BASE-17 | n-a | not exercised by this layout change |
| BASE-18 | n-a | not exercised by this layout change |
| BASE-19 | n-a | not exercised by this layout change |
| BASE-20 | n-a | not exercised by this layout change |
| BASE-21 | n-a | not exercised by this layout change |
| BASE-22 | n-a | not exercised by this layout change |
| BASE-23 | pass | bottom at all heights (80x24,120x40,40x12 tests), right/full-screen/AI unchanged, one draw path for all themes |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard rc=0 via run-heavy |
| BASE-26 | n-a | not exercised by this layout change |
| BASE-27 | n-a | not exercised by this layout change |
| BASE-28 | n-a | not exercised by this layout change |
| BASE-29 | n-a | not exercised by this layout change |
| BASE-30 | n-a | not exercised by this layout change |
| BASE-31 | n-a | not exercised by this layout change |
| BASE-32 | n-a | not exercised by this layout change |
| BASE-33 | n-a | not exercised by this layout change |
| BASE-34 | n-a | not exercised by this layout change |
| BASE-35 | n-a | not exercised by this layout change |
| BASE-36 | n-a | not exercised by this layout change |
| BASE-37 | n-a | not exercised by this layout change |
| BASE-38 | n-a | not exercised by this layout change |
| BASE-39 | n-a | not exercised by this layout change |
| BASE-40 | n-a | not exercised by this layout change |
| BASE-41 | n-a | not exercised by this layout change |
| BASE-42 | n-a | not exercised by this layout change |
| BASE-43 | n-a | not exercised by this layout change |
| BASE-44 | n-a | not exercised by this layout change |
| BASE-45 | n-a | not exercised by this layout change |
| BASE-46 | n-a | not exercised by this layout change |
| BASE-47 | pass | step_size total, resize_to, hit-test and PTY size updated; tests cover them |
| BASE-48 | n-a | not exercised by this layout change |
| BASE-49 | n-a | not exercised by this layout change |
| BASE-50 | n-a | not exercised by this layout change |
| BASE-51 | n-a | not exercised by this layout change |
| BASE-52 | n-a | not exercised by this layout change |
| BASE-53 | n-a | not exercised by this layout change |
| BASE-54 | n-a | not exercised by this layout change |
| BASE-55 | n-a | not exercised by this layout change |
| COST-1 | n-a | not exercised by this layout change |
| COST-2 | n-a | not exercised by this layout change |
| COST-3 | n-a | not exercised by this layout change |
| COST-4 | n-a | not exercised by this layout change |
| COST-5 | n-a | not exercised by this layout change |
| COST-6 | n-a | not exercised by this layout change |
| COST-7 | n-a | not exercised by this layout change |
| COST-8 | n-a | not exercised by this layout change |
| COST-9 | n-a | not exercised by this layout change |
| COST-10 | n-a | not exercised by this layout change |
| COST-11 | n-a | not exercised by this layout change |
| COST-12 | n-a | not exercised by this layout change |
| COST-13 | n-a | not exercised by this layout change |
| COST-14 | n-a | not exercised by this layout change |
| COST-15 | n-a | not exercised by this layout change |
| COST-16 | n-a | not exercised by this layout change |
| COST-17 | n-a | not exercised by this layout change |
| COST-18 | n-a | not exercised by this layout change |
| COST-19 | n-a | not exercised by this layout change |
| COST-20 | n-a | not exercised by this layout change |
| COST-21 | n-a | not exercised by this layout change |
| COST-22 | n-a | not exercised by this layout change |
| COST-23 | n-a | not exercised by this layout change |
| COST-24 | n-a | not exercised by this layout change |
| COST-25 | n-a | not exercised by this layout change |
| COST-26 | n-a | not exercised by this layout change |
| COST-27 | n-a | not exercised by this layout change |
| COST-28 | n-a | not exercised by this layout change |
| COST-29 | n-a | not exercised by this layout change |
| COST-30 | n-a | not exercised by this layout change |
| COST-31 | n-a | not exercised by this layout change |
| COST-32 | n-a | not exercised by this layout change |
| COST-33 | n-a | not exercised by this layout change |
| COST-34 | n-a | not exercised by this layout change |
| COST-35 | n-a | not exercised by this layout change |
| COST-36 | n-a | not exercised by this layout change |
| COST-37 | pass | cargo only through run-heavy.sh |
| COST-38 | n-a | not exercised by this layout change |
| COST-39 | n-a | not exercised by this layout change |

## Merge
DONE merge: crates/vr-ide/src/terminal_tests.rs (kept both sides: master's ctrl_shift_c tests and the divider tests; no master test needed a row adjustment).
