# POLISH-tests media tests share one set of helpers
Progress: started 2026-12-22 14:12; done 14:16.

- Files changed: crates/vr-ide/src/media_tests.rs, crates/vr-ide/src/media_svg_tests.rs
- Tests added: none (clean-up, no behaviour change)
- Commands run + result:
  - `rustfmt --edition 2024` on both files
  - `run-heavy.sh cargo check -p vr-ide --all-targets` (target MP-4B/target-dev): exit 0, `Finished dev profile ... in 9.46s`, no warning
  - `cargo fmt --all --check`: exit 0, no output
- Helpers now shared (`pub(crate)` in media_tests.rs): quiet, draw_in, draw, show_in (new, `show` calls it), show, screen, by_len, listed_row, session_window.
- Kept apart: `restarted` in media_svg_tests.rs is a thin wrapper over `session_window` (zero Enter delays and a fake decoder, which the media tests must not get).
- Differences and how they were settled:
  - svg `draw_in` drew with `Theme::default()` (depth from COLORTERM); it now passes a TrueColor theme as media_tests does. No svg test reads a colour.
  - `listed_row` takes (app, place, path) instead of a `Fx`; the svg caller shows the explorer itself. Its wait message prints the path, not the name.
  - `find_row` stays in the svg file: another test uses it without waiting.
- Deviations from the plan: none
- Out-of-scope issues noticed: none

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| media test helpers | `grep -nwE` for the eight names in both files | reused the media_tests.rs originals |

## Failure cases
- n-a: no behaviour change, test-only clean-up. The risk is a changed assertion or lost test: `#[test]` counts unchanged (50 and 44); in the diff the only assert lines that moved are those of the removed duplicate helpers and the `listed_row` message.

## Tests for the gate
The existing tests of `media_tests` and `media_svg_tests`; none run here (batch mode).

## Self-review
Diffed both files against copies taken before the edit: helper visibility, call sites and imports only; no expected value or test name changed. Uses of every removed helper searched; the compiler confirms. Comments are English, no history.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the two files edited |
| BASE-3 | n-a | no behaviour change |
| BASE-4 | pass | check output trimmed above |
| BASE-5 | pass | cargo check through run-heavy.sh |
| BASE-6 | pass | English comments, at most 3 lines |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | no waiting loop |
| BASE-16 | pass | Reuse table |
| BASE-18 | pass | no sub-agents |
| BASE-19 | n-a | notes written once at the end, the task took four minutes; times from `date` |
| BASE-20 | pass | all uses grepped before removal |
| BASE-24 | pass | no index or history command |
| BASE-25 | pass | fmt check exit 0; clippy left to the gate |
| BASE-27 | pass | session helpers still take temporary folders |
| BASE-38 | pass | rustfmt on the two files only |
| BASE-54 | pass | logs and copies in qa-artifacts/POLISH-tests; named target dir |
| BASE-56 | pass | one wrapper only |
| COST-1 | pass | wrapped, one build copy |
| COST-3 | pass | no polling |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched calls |
| COST-16 | pass | check log in a file |
| COST-31 | pass | Self-review section |
| COST-38 | pass | check only |
