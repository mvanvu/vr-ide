# FR-13 Flake under load: dialog_tests::replace_never_loses_a_concurrent_write and search_tests::partial_apply_cancel_reports_every_file_once
Mode: BUG (reproduce first). Worktree: .claude/worktrees/fr13 (branch fr13-task from f05be50).

## Progress
- step 1: notes created.
- step 2: read evidence qa-artifacts/R34/full.log:1387-1396. Failures were the *coverage/liveness* asserts, not the data oracle:
  - `search_tests.rs:1060` "worker did not reach 32" = fixed 20 s wall deadline in `wait_done` (worker fsyncs every file).
  - `dialog_tests.rs:621` "replace InPlace: both outcomes must occur (ok=0 refused=200)" — all 200 runs passed `assert_no_lost_write_swapping`; only the ok/refused coverage assert failed.
- step 3: wrote loaded repro script qa-artifacts/FR-13/loaded-loop.sh (8 CPU spinners + 2 `dd oflag=dsync` writers, both test modules at --test-threads 16, N iterations); building test binary.
- step 4: loaded loop BEFORE (modules only, 10 iterations, qa-artifacts/FR-13/loop-before.log): target tests 10/10 ok each (load too light to repro); but a THIRD race test failed once: `search_tests::project_replace_never_loses_a_concurrent_write` panicked at vr-core/src/testutil.rs:402 (the "lost write ... unaccounted" assert) — message not captured by the first grep; script now keeps the whole output of a failing iteration (fail-<tag>-<i>.out).
- step 5: edits drafted (originals copied to qa-artifacts/FR-13/): `wait_done` -> StallWatch; `race_enter_on` -> adaptive sweep span. Running loaded loop BEFORE with the whole lib suite (FILTER=) x4 to repro the targets.
- step 6: loaded loop BEFORE whole lib suite x4 (loop-before-full.log): targets 4/4 ok each. 2-3 other failures per run (blame_column/ssh sec_38/login/syntax) were my harness's cwd (ran from qa-artifacts, not the crate dir) — script fixed to cd into crates/vr-ide. Not product failures. Disk is NVMe ext4 (/tmp on same fs), so 4k dsync writers barely slow fsync; next loop uses 4 writers x 1M dsync blocks (before-io).
- note: `project_replace_never_loses_a_concurrent_write` already sizes its sweep from a timed unraced run (search_tests.rs, "Time one run without a writer and sweep over twice that"); the dialog fix uses the same idea, measured per run.
- step 7: loaded loop BEFORE IO-heavy (4 x 1M dsync writers, modules, x15, loop-before-io.log): targets 15/15 ok; sibling `project_replace_never_loses_a_concurrent_write` failed once on ITS coverage assert: "TempRename: both outcomes must occur (ok=0 refused=40)" (fail-before-io-14.out, search_tests.rs:696) — same class as the dialog failure; its data oracle passed every run. Next: CPU starvation repro, tests + 3 spinners pinned to CPU 0 (before-pin).
- step 8: REPRODUCED (before-pin: tests + 3 spinners pinned to CPU 0, modules, x3; loop-before-pin.log, fail-before-pin-*.out): iteration 1 failed 4 tests, all at dialog_tests.rs:621 with the R34 message — `replace InPlace: both outcomes must occur (ok=0 refused=200)`, and the siblings sharing `race_enter_on`: keep_mine InPlace ok=0 refused=200, save_as_own TempRename ok=0 refused=200, save_as_new TempRename ok=0 refused=200. No "lost write" panic in any run: the data oracle passed all 800 raced runs. Running partial_apply repro (search_tests:: pinned with 6 spinners).
- step 9: search_tests:: pinned with 6 spinners x2: no repro (partial_apply needs ~0.04 CPU-s alone; the 20 s deadline needs a ~500x slowdown). Added NICE: tests at nice 19 against 8 nice-0 spinners on CPU 0 (CFS weight ~1/550). REPRODUCED (loop-before-nice-partial.log): iteration 1 `search_tests.rs:1060:9: worker did not reach 32`; iterations 2-3 passed (whole test 44-47 s). Root cause: the fixed 20 s wall deadline in `wait_done` while the worker fsyncs 32 files; nothing hung.
- step 10: added the same per-run re-sizing to sibling `project_replace_never_loses_a_concurrent_write` (it failed its coverage assert in step 7). Building fixed binary.
- step 11: AFTER binary (vr_ide-after): after-pin (same config as the repro, x3) 3/3 iterations green, 60/60 each; after-nice-partial (x6, same config as the repro) 6/6 green (25-83 s each, i.e. past the old 20 s deadline without failing). Unloaded counts (--nocapture): before replace InPlace ok=1 refused=39, after ok=4 refused=36; 3.3-3.5 s both.
- step 12: red proof that the oracle still catches a lost write (BASE-51: vr-core/src/safe_replace.rs copied to qa-artifacts/FR-13/safe_replace.rs.orig, mutated, built into vr_ide-mutant*, then copied back + `cmp` -> "restored"):
  - mutant 1 (Ok(false) after swap deletes the swapped-out version and reports Replaced): survived — that branch needs a write between check and swap, too narrow for a 300 us writer; covered by the safe_replace seam unit tests, not by these racers. Not used as proof.
  - mutant 2 (freshness check skipped + mutant 1): unloaded `replace`, `keep_mine`, `project_replace` all FAILED "lost write: 1 writer version(s) were replaced by our bytes ..." (testutil.rs:321); loaded (pinned) `replace` x2 FAILED "lost write: 6 writer version(s) begun before the operation finished were replaced by our bytes and the operation reported success" (loop-mutant2-pin.log).
- step 13: running before/after comparison on every `never_loses_a_concurrent` test pinned, x6 each (race-before / race-after).
- step 14: more loops: race-before/race-after (only the 8 `never_loses_a_concurrent` tests, pinned, x6 each) 6/6 green both; pin6-before/pin6-after (modules pinned, x6 each) 6/6 green both; nice-replace-before/after (replace test alone, nice 10 vs 4 spinners, x3) green both. CPU starvation slows the writer's sleeps as much as Enter, so it rarely empties the ok side; the R34 cause is Enter's fsync stalling while the (non-fsyncing) writer keeps its timing.
- step 15: deterministic root-cause experiment (BASE-51 copies: document.rs.orig, replace.rs.orig, dialog_tests.rs.fixed, search_tests.rs.fixed; all copied back, `cmp` -> ALL-RESTORED): a slow fsync injected (vr-core/src/document.rs +30 ms after the temp file's sync_all; vr-search/src/replace.rs +700 ms before sync_all), built with the ORIGINAL tests (vr_ide-slow-before) and the FIXED tests (vr_ide-slow-after). Running both (slow-fsync.log).
- step 16: slow-fsync result (slow-fsync.log): ORIGINAL tests -> `replace InPlace: both outcomes must occur (ok=0 refused=200)` (dialog_tests.rs:621) and `worker did not reach 32` (search_tests.rs:1060), i.e. both R34 messages, deterministically; FIXED tests -> both ok (replace InPlace ok=23 refused=57, TempRename ok=20 refused=60; partial_apply ok).
- step 17: related set `cargo test -p vr-ide --lib -- dialog_tests:: search_tests::` -> `test result: ok. 60 passed; 0 failed; ... finished in 2.88s` (related.log; 26 + 34 = every test of both files).
- step 18: whole run `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` -> exit 0; lib `test result: ok. 1349 passed; 0 failed; 7 ignored ... finished in 26.77s`; the other targets 0/3/4/4/0 passed, 0 failed (full.log).
- step 19: leader heads-up (R23 owns commands/{file,dialog}.rs, app.rs open_path/check_disk, place_jobs.rs, recovery.rs): no product change here, so no overlap.
- step 20: guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> exit 0 (guard.log: "Finished `dev` profile ... in 1m 24s").
- step 21: deleted the test binaries I copied into qa-artifacts/FR-13 (vr_ide-before/after/mutant/mutant2/slow-before/slow-after, about 400 MB each) plus iter.out and io-*.bin. Logs, the script and the .orig/.fixed copies are kept (1 MB). The original test files are kept as dialog_tests.rs.orig and search_tests.rs.orig.

## Result
- Root cause, both tests: **test timing only, no lost write.** In every loaded run, before and after the change, the data oracle `assert_no_lost_write_swapping` passed. The two failures were the tests' own liveness and coverage asserts:
  1. `dialog_tests::replace_never_loses_a_concurrent_write` (and the 3 siblings that share `race_enter_on`): an "ok" outcome needs the racing writer's first write to land after Enter has put our bytes in place. The writer offsets were a fixed 0-11.7 ms sweep, plus a 3 ms lead. The writer never fsyncs, but Enter fsyncs the temp file and its directory. When fsync stalls (other tests and builds on the same disk), Enter outlasts the whole sweep and all 200 runs are refused, which is correct and safe, so `ok=0 refused=200` trips the "both outcomes" assert. Shown deterministically with a 30 ms delay injected after the temp file's fsync (slow-fsync.log).
  2. `search_tests::partial_apply_cancel_reports_every_file_once`: `wait_done` had a fixed 20 s wall deadline while the replace worker fsyncs each of 32 files. On a stalled disk that takes more than 20 s ("worker did not reach 32"). Nothing hangs: the worker cannot pass 32, because batch 2 waits for a hold permit. Shown deterministically with 700 ms per file injected (slow-fsync.log).
- Fix (tests only; the oracle is untouched):
  - `crates/vr-ide/src/dialog_tests.rs` `race_enter_on`: the first sweep is unchanged (40 x 300 us). Each re-sweep (up to 5, as before) spans twice the slowest writer-start-to-Enter-end time measured so far, so it reaches past Enter however slow the disk is. Both outcomes are still required, and every run is still checked by `assert_no_lost_write_swapping` plus the "a refused write asks again" check.
  - `crates/vr-ide/src/search_tests.rs` `wait_done`: reuses `StallWatch` (STALL_LIMIT 20 s with no new file, ABSOLUTE_LIMIT 600 s), the same rule as `wait_search`. It also fails at once if the worker passes `done`, which is a new, stricter check. `check_results` and `(32, 48)` are unchanged.
  - `search_tests::project_replace_never_loses_a_concurrent_write` (sibling, failed its coverage assert once in my IO loop: "TempRename: both outcomes must occur (ok=0 refused=40)"): it was calibrated once from 3 unraced runs, with a single sweep. It now re-sweeps (up to 5 times) over twice the slowest raced run seen, until both outcomes occur. Every run is still checked.
- The oracle still catches a lost write (mutant 2: freshness check skipped): `replace`, `keep_mine` and `project_replace` all FAILED with "lost write ...", both unloaded and loaded.

## Before / after counts (loaded)
| Config | Before | After |
|---|---|---|
| slow fsync injected (deterministic), replace + partial_apply | 2/2 FAILED (both R34 messages) | 2/2 ok |
| tests + 3 spinners pinned to CPU 0 + 2 x 1M dsync writers, both modules (pin) | 1/3 iterations FAILED (4 race tests at dialog_tests.rs:621, `replace InPlace ok=0 refused=200`) | 0/3 |
| same, x6 more (pin6) | 0/6 | 0/6 |
| partial_apply at nice 19 vs 8 spinners on CPU 0 (nice-partial) | 1/3 FAILED "worker did not reach 32" | 0/6 (runs took 25-83 s) |
| 4 x 1M dsync writers + 8 spinners, modules x15 (before-io) | 1/15 (sibling project_replace coverage) | not rerun: covered by the slow-fsync and pin rows |
| whole lib x4 under load (before-full) | targets 4/4 ok | — |
| whole `cargo test -p vr-ide` once (run-heavy) | — | 1349 passed, 0 failed |

- Files changed: `crates/vr-ide/src/dialog_tests.rs`, `crates/vr-ide/src/search_tests.rs` (tests only; `git diff --stat`: 2 files, +83 -53). No product file changed, and no overlap with R22/R23/R26/R27/A2.
- Tests added: none new. The three race tests and `wait_done` were made deterministic, with the same oracle.
- Deviations: also fixed the sibling `project_replace_never_loses_a_concurrent_write`, which has the same flake class and was seen failing in my loaded loop. It is in `search_tests.rs`, already one of my two files.
- Out of scope noticed: (1) mutant 1 (deleting the swapped-out version on `proven == false`) survives the App-level racers because the window between check and swap is too narrow for a 300 us writer; the safe_replace seam unit tests cover it. (2) The racers' "ok" runs are mostly ones where the writer started after Enter returned; that was already true before this change.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| stall-based wait for an fsyncing worker | search_tests.rs (`StallWatch`, `wait_search`), capabilities.md | reused `StallWatch` / `STALL_LIMIT` / `ABSOLUTE_LIMIT` in `wait_done` |
| racing writer + oracle | capabilities.md line 45 (`vr_core::testutil`) | reused unchanged; added an FR-13 note to that line |
| sweep sized from a measured op time | `project_replace_never_loses_a_concurrent_write` (unraced calibration) | same idea, measured per raced run, applied to `race_enter_on` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: only crates/vr-ide/src/dialog_tests.rs, search_tests.rs; out-of-scope items in notes |
| BASE-3 | pass | reproduced first: loop-before-pin.log, loop-before-nice-partial.log, slow-fsync.log (original tests red with the R34 messages); then green |
| BASE-4 | pass | related.log (60 passed), full.log (1349 passed), guard.log (exit 0) quoted in steps 17-20 |
| BASE-5 | pass | whole run through run-heavy.sh (step 18); loops in background tasks that ended; nothing left running |
| BASE-6 | pass | comments in English explain why (dialog_tests.rs race_enter_on, search_tests.rs wait_done / project_replace), no bug history |
| BASE-7 | pass | no commit made |
| BASE-10 | pass | related = dialog_tests + search_tests; whole run only once, as the brief asks |
| BASE-11 | pass | no stash/checkout/reset; experiments undone with cp from copies |
| BASE-13 | pass | deleted only files I created in qa-artifacts/FR-13 (step 21) |
| BASE-14 | pass | builds and loops ran as background tasks; turn ended; no waiting loops |
| BASE-15 | pass | spinners/dd started and killed by the script's recorded pids (trap cleanup); no pkill/killall |
| BASE-16 | pass | ## Reuse table; capabilities.md line 45 extended |
| BASE-17 | pass | nothing installed; nothing written to $TEAM_TOOLS |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | this file created first, progress lines steps 1-21 |
| BASE-24 | pass | no git add/commit/stash/reset run |
| BASE-25 | pass | guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` ran last, exit 0 (guard.log) |
| BASE-32 | pass | D77 strict swapping rule kept: `assert_no_lost_write_swapping` unchanged and still called on every run |
| BASE-38 | pass | only `rustfmt --check` on the 2 changed files, then the guard's `cargo fmt --all --check` (check only) |
| BASE-49 | pass | taskset/nice/dd usage taken from known man-page flags; no --help probing |
| BASE-51 | pass | copies in qa-artifacts/FR-13 (*.orig, *.fixed); restored with cp + `cmp` -> "restored" / "ALL-RESTORED"; `git diff --quiet -- crates/vr-core crates/vr-search` |
| COST-1 | pass | whole run via run-heavy.sh; single-module loops run directly as light/loaded repro commands the brief asked for |
| COST-2 | pass | ran only the developer's tests (related, loaded loops, one whole run) |
| COST-3 | pass | no sleep/pgrep polling; background tasks notified on exit |
| COST-4 | pass | one whole run (run-heavy) at the end, as briefed; the loaded whole-lib loop was the repro the brief asked for |
| COST-8 | pass | edits batched per file; perl -pi for the script; no python heredocs |
| COST-9 | pass | nothing left running: every background task finished; loop script kills its spinners/dd on exit |
| COST-10 | pass | related set complete: `grep -rl` of the changed file names: only lib.rs mod lines; both modules ran (60 tests) |
| COST-13 | pass | script and logs in $TEAM_WS/qa-artifacts/FR-13/; nothing in /tmp or $TEAM_TOOLS written by me (tempfile dirs are the tests' own) |
| COST-16 | pass | full outputs in qa-artifacts/FR-13/*.log; only summary lines read |

- n-a: BASE-2 (no contract touched), BASE-8 (no dependency), BASE-9 (test-only change, no input boundary), BASE-12 (nothing written outside this repo), BASE-20 (nothing removed except the unused `sweep_offsets` import in one function; the helper itself is kept), BASE-21 (no secrets in output), BASE-22 (no new external names), BASE-23 (one entry path per test helper), BASE-26 (no rewrite), BASE-27 (no shared database), BASE-28 (no third-party code), BASE-29 (no browser), BASE-30 (no browser checks), BASE-31 (no containers), BASE-33 (no other system), BASE-34 (no blocked step), BASE-35 (no screen touched), BASE-36 (no app scope change), BASE-37 (not a running-app defect: a test flake), BASE-39 (no schema), BASE-40 (no outward writes), BASE-41 (no credentials), BASE-42 (no test parallelism, timeout or retry setting of a runner changed; waits are inside the tests), BASE-43 (no access rule), BASE-44 (no fake adapter), BASE-45 (no AC named), BASE-46 (no runtime evidence of a running app), BASE-47 (no computed value fixed), BASE-48 (no machine state reported), BASE-50 (developer, not verifier)
- n-a: COST-5 (no browser or server started), COST-6 (no UI sweep), COST-7 (no API or DOM read), COST-11 (no e2e), COST-12 (leader rule), COST-14 (no CI or deploy wait), COST-15 (no goldens), COST-17 (no images merged), COST-18 (no full run with environment failures), COST-19 (qc rule), COST-20 (qc re-check rule), COST-21 (qc rule), COST-22 (leader rule)
