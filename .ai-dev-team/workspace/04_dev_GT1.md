# GT1 gate red: changes_tests::ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer
Base f72360f3, worktree .worktrees/gt1 (team/gt1). Mode: bug fix (reproduce first).

## Progress
- notes started; reproduction run started (qa-artifacts/GT1/repro.log)
- root cause found by reading (see Cause); waiting for the reproduction run before editing the test

## Cause
`place_jobs::drain` (crates/vr-ide/src/place_jobs.rs:304-322, module doc line 6) holds every place-job answer while a dialog, the palette or the folder picker is open (`busy`): applying it then would replace what the modal shows. The test opened the palette and then waited for `pending == 0` with the palette still open, so the new-folder answer could never be applied: the wait ran to the 60 s `WAIT` and panicked. The product does what its module contract says; the test waited on a condition that cannot hold. The sibling test passed because it types Right in the editor (no modal).
Consequence for R1-1: a new-folder answer never lands *under* the palette. The real route is: answer arrives while the palette is open (held), Esc restores `prev_focus = Changes` on the still-shown list, then the held answer is applied, `created()` -> `take_side_column` hides the list and moves `focus` Changes -> Explorer (keys moved, so `created` does not set the focus itself).
- reproduced (repro.log): `panicked at crates/vr-ide/src/git_tests.rs:182:9: timed out waiting for the new folder`, 1 failed, 60.75s, EXIT=101
- test fixed; rustfmt on changes_tests.rs only; one cargo check + 3 runs of the one test

## What changed
- `crates/vr-ide/src/changes_tests.rs::ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer`, first half only. The test now follows what the product does: after `heal`, it waits (real time, `git_tests::WAIT`) until the worker has answered (`place_jobs::answered`), ticks once, and asserts the answer is held under the palette (`pending == 1`, list still shown, focus Palette). Then Esc (palette closed), wait for `pending == 0`, folder made, list hidden, focus Explorer, stray `k`/`r` keep and revert nothing, focus still Explorer. Second half unchanged.
- Product unchanged: the defect was in the test (it waited for an answer that `drain` holds while the palette is open, by the module's contract). No commands/explorer.rs, changes.rs or app.rs change.
- No timeout raised. Oracles kept as strong: focus Explorer after Esc, k/r act on nothing on the hidden list; second half untouched. One assertion added (the answer is held while the palette is open).

## Red proof (by reading, against f72360f3 product code)
Without `take_side_column`'s `focus Changes -> Explorer`: after Esc, focus = Changes (prev_focus); `created()` sees keys moved (Esc was input), so it does not set the focus; focus stays Changes on a hidden list -> `assert_eq!(app.focus, Focus::Explorer)` fails. The test therefore still guards R1-1's retarget on the route that can really happen.

## Green evidence
- check.log: `cargo check --workspace --all-targets` -> `Finished dev profile ... in 43.73s`, EXIT=0, 0 warnings
- green1.log: `test ...ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer ... ok` 1 passed, 1.16s
- green2.log: ok, 1.99s
- green3.log: ok, 1.12s

## Out of scope noticed
- The palette `prev_focus` retarget in `take_side_column` (crates/vr-ide/src/commands/explorer.rs:1833-1839) is not reached by a place-job answer (held while the palette is open, place_jobs.rs:309). It is a harmless guard; left in place (EASE-4 defence in depth). Leader may decide whether to keep it.

## Failure cases
- late SSH new-folder answer while the palette (opened from the list) is open, then Esc: test changes_tests.rs::ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer (first half)
- late SSH new-folder answer while the list has the keys and its cursor moved: same test, second half (unchanged)
- app background / sign-out / double submit / growing queues / server API / files: n-a (test-only change)

## Self-review
- Test waits on a condition that really arrives (worker answer, then apply after Esc); 1-2 s per run, 3/3 green.
- EASE-4 and D-UX4-16 intact: product unchanged; the test still asserts list hidden + Explorer focus + no k/r effect.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | one test in changes_tests.rs changed |
| BASE-3 | pass | reproduced red (repro.log); red proof by reading above |
| BASE-6 | pass | comments describe behaviour |
| BASE-14 | pass | runs as background tasks, read once |
| BASE-19 | pass | notes started before the edit |
| BASE-24 | pass | no git add/commit |
| BASE-37 | pass | reproduced first through the exact test |
| BASE-38 | pass | rustfmt on changes_tests.rs only |
| BASE-51 | pass | pre-edit copy kept in qa-artifacts/GT1 during the work, removed after; no mutation made |
| BASE-54 | pass | target + logs under qa-artifacts/GT1 |
| BASE-56 | pass | minimal test change, no product change |
| COST-1 | pass | cargo via run-heavy.sh |
| COST-5 | pass | nothing left running |
| COST-8 | pass | one Edit pass |
| USER-20 | pass | one cargo check + the one test (1 repro + 3 green), as the leader's exception allows |

n-a: other BASE / COST rules (no dependency, secret, schema, UI, deploy or e2e change)

## Files
- crates/vr-ide/src/changes_tests.rs
