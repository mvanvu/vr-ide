# Review FR-13: flake under load in the data-safety tests

Scope: `git -C .claude/worktrees/fr13 show HEAD` (9ed95d3). Notes: 04_dev_FR-13.md. Logs: qa-artifacts/FR-13/.

Oracle strength: unchanged. The lost-write oracle (`assert_no_lost_write_swapping`, `assert_exchange_proofs_known`), the "asks again" check, the "both outcomes" assert and `check_results` are the same code and still run on every raced run. The first sweep of `race_enter_on` and of `project_replace_*` uses the same offsets as before. `wait_done` is stricter than before: it now fails at once on overshoot.

## Defect classes (test-oracle rule)
| Class | Still caught? | Why |
|---|---|---|
| Lost write | yes | `assert_no_lost_write_swapping` is unchanged and runs on every run (dialog_tests.rs:617, search_tests.rs:695). First sweep is identical, so the dense race window near offset 0 is still sampled. Mutant 2 (freshness check skipped) was built with the new tests and FAILED "lost write: 6 writer version(s) ..." (fail-mutant2-pin-1.out, loop-mutant2-pin.log). |
| Refused write that does not ask again | yes | `asks_again` is asserted on every refused run (dialog_tests.rs:622-627). In project_replace, every refused run still asserts a non-empty reason and a notice. |
| Both outcomes exercised | yes, same strength as before | The assert at dialog_tests.rs:631 and search_tests.rs:709 is unchanged. Always-refuse bug: no-writer runs at wide offsets still refuse, so ok=0 and the test fails. Never-refuse bug: offset 0 still races, so refused=0, and the lost-write oracle also fires. Note (pre-existing, not a finding): an "ok" run can be one where `stop()` ran before the writer's first write, so zero versions were written. The wider sweeps make such runs more likely, but the old fine sweep already got its "ok" this way (unloaded ok=1 at the last offset). |
| Every file reported exactly once | yes | `check_results` and `(32, 48)` are unchanged (search_tests.rs:1166). |
| No overshoot past `done` | yes, stricter | Before: an overshoot only showed up as a 20 s timeout. Now `assert!(now < done)` fails at once. `j.done` only grows, once per file (commands/search.rs:1646), and stays at 32 while the hold has no permit. So the assert can fire only on a real hold-bypass defect. |

## Boundedness
- Adaptive sweep: at most `5 * STEPS` = 200 runs per mode, the same cap as before. `RacingWriter::start_after` does not block (testutil.rs:82-122), so `slowest` measures lead + Enter, not the offset. The offset never feeds back into the next step, so there is no doubling loop. Each run lasts at most max(Enter, offset), with offset ≤ ~1.95 × slowest. A hang inside Enter would hang the old test too, because Enter is synchronous with no wait. `project_replace` has the same cap (5 × 40) and its waits go through `wait_search` (StallWatch).
- 600 s ceiling: it cannot hide a hang. StallWatch fails after 20 s without a new high-water mark of `job.done`. Progress is bounded by 32 (anything above that hits the overshoot assert), so there are at most 32 progress events. A hung worker fails at 20 s. Only a worker that keeps making progress but takes up to 20 s per file can run to the ceiling.

## Product code
None changed. The commit touches only `crates/vr-ide/src/dialog_tests.rs` and `crates/vr-ide/src/search_tests.rs`. Both are `#[cfg(test)]` modules (lib.rs:56-57, 78-79). `git diff HEAD~1 HEAD -- crates/vr-core crates/vr-search` is empty, and the worktree is clean, so the injected fsync delay and the mutants were restored (BASE-51).

## Run
`run-heavy.sh cargo test -p vr-ide --lib -- dialog_tests search_tests` → `test result: ok. 60 passed; 0 failed ... finished in 10.17s`.

## Findings
[minor] crates/vr-ide/src/search_tests.rs:1071 — the `wait_done` stall message says "search did not finish"
Scenario: a held-apply worker stalls before 32 → the panic reads "search did not finish" from StallWatch, not the old "worker did not reach 32". This only affects diagnosis.
Fix: optional. Pass a label to StallWatch, or check `watch` behind an assert that has its own message.

## Files read
- crates/vr-ide/src/dialog_tests.rs — read (race_enter_on in full)
- crates/vr-ide/src/search_tests.rs — read (project_replace, StallWatch, wait_search, held_apply, wait_done, check_results, partial_apply, shutdown_joins)
- Followed contracts: crates/vr-core/src/testutil.rs (start_after, stop, timed, OpRun, sweep_offsets), crates/vr-ide/src/commands/search.rs:1237-1262, 1618-1658 (done accounting)

## Rule check FR-13
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the 2 test files are in the commit |
| BASE-3 | pass | slow-fsync.log: the original tests fail with both R34 messages; loop-before-pin.log, loop-before-nice-partial.log |
| BASE-4 | pass | related.log (60 passed), full.log (1349 passed), guard.log; my rerun: 60 passed |
| BASE-6 | pass | the comments explain why (fsync stalls, stall rule) and carry no bug history |
| BASE-16 | pass | reuses StallWatch/STALL_LIMIT/ABSOLUTE_LIMIT and the testutil racer; no new helper |
| BASE-32 | pass | the strict `_swapping` rule is unchanged and still called on every run |
| BASE-42 | pass | no runner setting changed; the in-test ceiling reuses the existing 600 s constant |
| BASE-50 | pass | reviewer: no edits; one targeted test command through run-heavy.sh |
| BASE-51 | pass | `git diff` on vr-core/vr-search is empty and the worktree is clean; .orig copies are in qa-artifacts |
| BASE-15 | pass | the loop script kills its own recorded pids; no pkill |

APPROVED
