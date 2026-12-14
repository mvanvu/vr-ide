# GUARD-FLAKE remote_guard_children_wait_for_a_forked_child_to_exec fails under load

Worktree `.worktrees/guard-flake` (branch team/guard-flake, base 2b24769e). Side: be. Mode: bug (diagnose first).

## Progress
- start: read the test (crates/vr-ide/tests/remote_guard.rs:5518) and the guarded helpers `children_within`, `not_execed`, `exited` (same file, lines 367-465).
- earlier failure text found only in qa-artifacts/NGF3/whole-diag.log and red3.log (whole target, 24/1): case (a) `read after its exec`, left `""` (the forked child's pid is missing from the child list, or reported as exited), right `/bin/sleep 30`. The later merge-check failures (MERGE-S2-4, MERGE-S2-19c) kept no failure text.

- repro loop (qa-artifacts/GUARD-FLAKE/loop.sh, base binary copied to base-bin; load = 16 `yes > /dev/null` started by the script and killed by PID on exit, 16 cores): `remote_guard_children_wait_for_a_forked_child_to_exec` alone 30/30 pass; filter `remote_guard_children` (the test + the fail-closed sibling, parallel libtest threads) 80/80 pass. CPU load alone does not trigger it: the trigger is an older thread of the same process ending during the listing, which only a whole-target run supplies (earlier tests' threads).

## Diagnosis
Hypotheses for `left: ""` in case (a) (the pid the forked child sent is not in `children_within`'s list):
1. Bound too short (5 s for a 500 ms hold): would give the test binary's own command line, not `""` - rejected.
2. Child reported as exited (empty command line + `exited`): the child runs `sleep 30` - rejected.
3. The forking ("spawner") thread is missing from the `/proc/self/task` listing, so its `children` file is never read. Kernel `proc_task_readdir` walks threads by position: when an OLDER thread ends during the listing, `next_tid` of a released thread stops the walk, and the resumed `getdents` restarts by index in the shortened list, skipping the next live thread. The spawner is the newest thread, so it is the one skipped. Under a whole-target run the previous test's libtest thread (and earlier tests' server threads) end just as the next test starts; CPU load widens the window. Alone, nothing older ends - green.
4. The same position walk in a `children` file (`children_seq_start` restarts by index after each `read`): a sibling reaped between two reads skips the next child. Not the cause of case (a) (the spawner has one child), but the same defect class in the same helper.
5. A child whose starting thread ends moves to the first live thread's file (already read) during the scan: also missed. Same class.

Evidence for 3 (kernel 7.0.0-48, scratch probe outside the repo, `taskprobe2.c`: each round starts k threads that end after 0-400 us, then one newer live thread, then lists `/proc/self/task` once):
```
older_exiting=8 rounds=3000 missed_newest_live_thread=16
older_exiting=32 rounds=3000 missed_newest_live_thread=26
older_exiting=100 rounds=1000 missed_newest_live_thread=5
```
Control: the same probe with only NEWER threads ending (`taskprobe.c`): 0 misses in 60000 rounds.

Product code: not involved. The defect is in the guard's own helpers in crates/vr-ide/tests/remote_guard.rs (`children_within` and `threads`): a fail-open hole - a live thread or a live child of this process can be left out of the guard's view, so a step's spawned program or a left-running thread can go unreported. `threads()` uses the same listing (seen_turn / keep_left / wait_left).

Fix plan: read the whole listing (thread ids + every thread's children) again until two reads in a row agree. Every skip or move needs an entry that was in the earlier read and is gone from every later one (the thread that ended, the child that was reaped, the thread a child moved from), so two equal reads in a row miss nothing that lived through both. Still changing at the `ANSWER` bound: the union of every read (fail closed; threads filtered to those still present). The oracle of the flaky test is unchanged.

- red (new test against the unfixed helpers, ROUNDS 1500, qa-artifacts/GUARD-FLAKE/red-new.log), 3 runs, 3/3 FAILED:
```
3 of 1500 rounds: ["round 44: child listed true, thread listed false", "round 1094: ...thread listed false", "round 1472: ...thread listed false"]
2 of 1500 rounds: ["round 1178: child listed true, thread listed false", "round 1458: child listed false, thread listed true"]
5 of 1500 rounds: [... all "thread listed false"]
```
  Failure rate of the defect: ~0.2 % of reads with 8 older threads ending; `child listed false` is the original `left: ""`. ROUNDS raised to 5000 so the unfixed helpers fail with near certainty (expected ~11 misses per run).
- fix written (`Listing`, `listing`, `settled_listing`; `children_within` and `threads` use it), rustfmt on the one file.
- earlier session (before hand-off, same code but one line): green 3/3 (green.log), load loops 30/30 and 40/40, mutation back to the unfixed helpers red 3/3 (mutation.log, restored from backup/remote_guard.rs.fixed, cmp equal), guard exit 0 (guard.log); the whole-target run was cut by the hand-off (remote_guard.log shows only the compile).
- 08:15Z hand-off resumed: diff read against the plan above, matches (Listing/listing/settled_listing, children_within and threads use it, new test, oracle of the flaky test untouched). One change: the new test's `listed` line simplified to `.iter().any(..)` (no behaviour change); rustfmt --check clean. Rerunning green, load loops and the whole target on the final code.
- 08:47Z green 3/3 on the final code (green2.log: 16.9 s, 10.7 s, 9.7 s). Load loops (load2.log, 16 `yes`, machine load avg 27-37 on 16 cores and swap 7/7 GB from other work): flaky test alone 30/30; filter `remote_guard_child` 39/40 - run 7 failed case (a) `read after its exec` with left = this binary's own command line (the forked child still not exec'd at the 5 s bound), a different symptom from the original `""`. Diagnosing before going on.
- 08:48Z diagnostic: backup/remote_guard.rs.final copied; temporary DIAG lines (settle reads and time over 100 ms; child state at a hit ANSWER bound via `run_state`) built into diag-bin, file restored with cp (cmp equal). diag-loop.sh: same filter, 80 runs, 16 `yes`, `--nocapture`, DIAG lines kept (diag.log).
- 09:25Z hand-off resumed: diag.log was empty (the loop never ran a test before the hand-off); diag-bin removed. Hypotheses for left = own command line in case (a) at the 5 s bound:
  - H1 load: the forked child really did not exec within ~4.5 s after its 500 ms hold (swap full, I/O pressure 51 % at the time: COW faults of the 437 MB image and the exec reading `/bin/sleep` wait on I/O). Only "fix": a longer bound (proposal, not applied).
  - H2 guard defect (stale read): `children_within` decides on the last `cmdline` read, then checks the clock; a test thread stalled after that read (descheduled, or major faults on its own evicted text pages) passes the bound and reports a read taken long before the bound, though the child exec'd meanwhile.
  - Diagnostic DIAG2 (backup/remote_guard.rs.final2 copied, cmp equal with .final; built into diag2-bin; file restored by cp, cmp equal): per bound hit with a wait >= 1 s: listing time, time of the last read vs the clock check, read count, longest gap between reads, a fresh read after the bound, the child's run state / schedstat / major faults, this thread's schedstat / major faults, memory and I/O PSI; the spawner prints how long `spawn` (fork + hold + exec) took. Loop: diag-loop.sh diag2-bin `remote_guard_child` 80 runs, 16 `yes`, through run-heavy (diag2.log).
  - H3 guard defect (torn look, found by reading `not_execed` while the loop ran): `children_within` read `/proc/<pid>/cmdline` first and checked `/proc/<pid>/exe` after it. Exec swaps both at once; an exec between the two reads pairs the old command line (this binary's) with the new program file (`/bin/sleep`), so `not_execed` says "exec'd" and the child is reported with this binary's command line at once - exactly the case (a) text, with no bound involved. A second form of the same race: `std::fs::read` reads `cmdline` in several `read` calls (32, then 64 bytes...), and one spanning the exec returns a 32- or 64-byte prefix of this binary's command line. Under load the gap between the reads widens (preemption), which fits a load-only failure.
- 09:30Z red for H3 (new test `remote_guard_child_list_reads_an_exec_in_one_step`, 3000 rounds, each a forked `sleep 30` that execs after a 200-1700 us hold, read with `children_at`; no extra load), red-exec.log, 3/3 FAILED:
```
14 of 3000 rounds: ["round 239: /home/vu-dev/DEV/vr-ide/.ai-dev-", "round 385: /home/vu-dev/DEV/vr-ide/.ai-dev-", "round 514: <64-byte prefix>", "round 521: ...", "round 1706: <this binary's full command line>"]
14 of 3000 rounds: [... full command line and 32-byte prefixes]
21 of 3000 rounds: [... same two forms]
```
  Both forms seen: the full own command line (cmdline read before exec, exe read after) and 32/64-byte prefixes (cmdline read spanning the exec). Product code: not involved (test helper only).
- fix (H3): `not_execed(pid) -> (cmdline, waiting)` checks the program file first, then reads the command line; new `cmdline(pid)` reads it in one `read` call (the kernel serves one call from one memory image; a buffer that fills is read again doubled). Since exec only moves forward, a command line equal to this binary's read after an exe check is from before the exec, so the exe check saw this binary too. The case (a) oracle is unchanged. `held_sleep` / `end_held` / `argv_in` hoisted out of the flaky test (its closures `start` / `argv_of` / `end` now call them, same behaviour) so the new test shares them. rustfmt on the file; only this session's hunks changed.
- 09:31Z green for the new test 3/3 (green-exec.log: 17.8 s, 16.8 s, 16.6 s).
- 09:33Z green 3/3 of filter `remote_guard_child` (4 tests) on the final code (green3.log: 53.5 s, 50.9 s, 50.5 s; runs alongside the diag loop's 16 `yes`).
- 09:34Z guard exit 0 (guard2.log, `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`).
- 09:36Z mutations of the final code (backup/remote_guard.rs.final3; restored by cp, cmp equal), mutation2.log, new test red 2/2 for each: (1) `cmdline` back to `std::fs::read` (several calls, exe still checked first): 9 and 5 of 3000 rounds, 32/64-byte prefixes; (2) one-call read moved before the exe check: 7 and 20 of 3000, this binary's full command line. Each half of the fix is needed.
- 09:58Z diag2 loop result (diag2.log, diag2-bin = the code before the H3 fix + DIAG2 lines, 16 `yes`, load avg 25): 51 runs before run-heavy's 1800 s cap stopped the loop (51 runs x ~35 s; no test hung), 1 failure, run 19, case (a) `read after its exec`, left = this binary's full command line. Its DIAG2 lines: `spawn hold 500ms took 501.678407ms` (the forked child exec'd 1.7 ms after its hold) and no `DIAG2 bound` line in any of the 51 runs (none of the 5 s exec waits ran out). So the child list took the child for exec'd long before the bound, with this binary's command line: H3. H1 (slow exec under load) and H2 (stale read at the bound) are rejected by this evidence; no longer bound is proposed. (The run 19 block also shows the expected panic text of the `should_panic` fail-closed test, which passed.)
- Conclusion: a guard defect in the test helpers (crates/vr-ide/tests/remote_guard.rs `not_execed`), no product code involved. Direction: fail closed (a spawned program reported as this binary in this folder is a false violation, never a hidden one), so the guard flaked rather than missed anything.

## Failure cases
- An older thread ends while `/proc/self/task` is listed (the newest live thread is skipped): test remote_guard.rs::remote_guard_child_list_keeps_children_while_threads_end (`thread listed`).
- The forking thread is skipped, so its live child is missing from the child list (the original flake): same test (`child listed`), and remote_guard.rs::remote_guard_children_wait_for_a_forked_child_to_exec (oracle unchanged).
- A sibling child reaped between two reads of a `children` file skips a live child: covered by the same settle (the reaped pid is in the earlier read, gone from the later); no separate test - a reap at the exact read boundary cannot be placed from user space, and the settle is the same code path as the thread case.
- A child moves to an already read thread's file when its thread ends: same settle (the ended thread's id differs between reads); no separate test, same reason.
- The listing never settles (threads keep ending): the `ANSWER` bound returns every read merged (fail closed, threads still present only); n-a for a dedicated test - holding the kernel listing unstable for 5 s needs continuous thread churn of the test process itself and only shows the merge, which is plain set union.
- Time-based waits in tests (brief): the flaky test's waits are bounds of the guard under test (500 ms hold, 100 ms bound, 2 s hold) and are unchanged; the cause was not a time wait. The new test waits on channels (the forked child's pid, the go/release signals), never on time; the ender delays only spread the thread ends over the read.
- A fork->exec window where the guard can observe the child before exec (brief): the wait itself was in place before this task (cases a, b, c of the flaky test, unchanged). The flake under load was in it: an exec between the `cmdline` read and the `exe` check, or during a `cmdline` read in several calls, gave a settled look with this binary's command line - test remote_guard.rs::remote_guard_child_list_reads_an_exec_in_one_step (3000 execs at spread points of the read loop).
- A child that exits (or is reaped) between the `exe` check and the `cmdline` read: the empty command line makes it unsettled until `exited` says so, as before (case c path); the `exe` check failing counts as "not exec'd" (`_ => true`, read again), unchanged.
- A command line longer than the read buffer (64 KiB): `cmdline` reads it again with a doubled buffer, so it is never cut; n-a for a test - argv of the children under test is short, and the loop is plain doubling.
- An unlistable task folder or an unreadable `children` file of a live thread: still panics (remote_guard.rs::remote_guard_children_check_fails_closed_without_proc_children).

## Files changed
- crates/vr-ide/tests/remote_guard.rs (only file; product code untouched):
  - `Listing`, `listing`, `settled_listing` (new): the thread/children listing read until two reads agree (H3 of the first round: threads walked by position). `children_within` and `threads` use it.
  - `not_execed(pid) -> (Vec<u8>, bool)` (changed): `exe` checked before the command line; `cmdline(pid)` (new): one `read` call.
  - `children_within`: loops on `not_execed`'s look instead of a separate `cmdline` read.
  - `held_sleep`, `end_held`, `argv_in` (new, hoisted from the flaky test's closures; the flaky test calls them, its oracle untouched).
  - Tests added: `remote_guard_child_list_keeps_children_while_threads_end`, `remote_guard_child_list_reads_an_exec_in_one_step`.
- Team files: $TEAM_STATE/capabilities.md (GUARD-FLAKE line), these notes.

## Self-review
- Root causes, both in the guard's own helpers, both seen red before the fix: (1) the `/proc/self/task` walk skips the newest live thread when an older one ends (red-new.log, 3/3), giving the original `left: ""`; (2) the `cmdline`/`exe` look torn by an exec (red-exec.log, 3/3), giving `left: <this binary's command line>` under load - diag2.log shows the failing child exec'd 1.7 ms after its hold and no 5 s bound ran out, so it is not a bound or load problem.
- Oracle of `remote_guard_children_wait_for_a_forked_child_to_exec` unchanged: same three cases, same expected values, same bounds (500 ms hold / `ANSWER`, 2 s hold / 100 ms, 100 ms wait). No longer bound is proposed: the evidence rules out a slow exec.
- Fail-closed direction kept: an unreadable `exe` still counts as "not exec'd" (read again; reported as it stands at the bound); a listing that never settles returns the union; unreadable `children` of a live thread panics.
- `cmdline` allocates 64 KiB per look (one look per ms per unsettled child, at most the bound): fine for a test helper.
- Ordering argument checked against the kernel's behaviour by mutation: each half of the fix alone is red (mutation2.log).
- Not covered: a child that execs this same binary again (a re-exec of the test binary with the same command line) looks "not exec'd" until the bound - not a case the guard meets (the askpass re-exec carries other arguments), unchanged by this task.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| one-call `/proc/<pid>/cmdline` read, exec-safe look at a child | $TEAM_STATE/capabilities.md (`cmdline`, `remote_guard`), `grep -rn "proc/.*cmdline" crates --include=*.rs` | none: every other site uses `fs::read` (several calls); built `cmdline` + `not_execed` in remote_guard.rs, recorded in capabilities.md |
| a forked child that waits before its exec | the flaky test's own closures | hoisted to `held_sleep` / `end_held` / `argv_in`, shared by both tests |

## Out-of-scope issues noticed
- crates/vr-ide/tests/ssh_e2e.rs `/proc` sampler (lines ~470, 505, 536, 1913) reads `cmdline` with `fs::read` while it follows execs: the same torn read (32/64-byte prefix of an old command line) can show there.
- remote_guard.rs `askpass_image` reads `environ` with `fs::read` (several calls) after its `exe` check: a torn read across an exec is possible in principle; the askpass re-exec does not exec again, so not seen.
- One-shot `/proc/self/task` reads in other crates' tests (vr-term tests/leak.rs, vr-remote tests/session.rs, vr-syntax tests/highlight.rs) have the thread-walk gap (already in capabilities.md).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git -C .worktrees/guard-flake diff --stat`: only crates/vr-ide/tests/remote_guard.rs; product code untouched |
| BASE-3 | pass | red before each fix: red-new.log (thread walk, 3/3 FAILED), red-exec.log (torn exec look, 3/3 FAILED: 14, 14, 21 of 3000); mutation.log and mutation2.log red on the fixed code |
| BASE-4 | pass | logs in $TEAM_WS/qa-artifacts/GUARD-FLAKE: green3.log, green-exec.log, load3.log, guard2.log, remote_guard-whole.log, diag2.log |
| BASE-5 | pass | every cargo run through `$TEAM_BIN/run-heavy.sh` with CARGO_TARGET_DIR in qa-artifacts/GUARD-FLAKE |
| BASE-6 | pass | English doc comments in remote_guard.rs explain the kernel traps (exec swaps exe+cmdline forward; one `read` = one image), no history |
| BASE-14 | pass | diag and load loops ran as background tasks via run-heavy; no polling loop |
| BASE-15 | pass | load loops killed their own `yes` by pid on exit (`pgrep -x yes` = 0 after each) |
| BASE-16 | pass | ## Reuse table; capabilities.md GUARD-FLAKE line extended |
| BASE-19 | pass | ## Progress lines with `date -u` times through the task |
| BASE-24 | pass | no git add/stash/commit; `git status` shows only the test file modified and the untracked `dist` |
| BASE-25 | pass | guard2.log: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0 |
| BASE-37 | pass | the load failure replayed under 16 `yes` on the pre-fix code (load2.log run 7, diag2.log run 19) and the final code under the same load 25/25 (load3.log) |
| BASE-38 | pass | rustfmt only on crates/vr-ide/tests/remote_guard.rs; diff vs backup shows only this task's hunks |
| BASE-46 | pass | green3.log, load3.log, guard2.log and remote_guard-whole.log built from the final file (cmp equal with backup/remote_guard.rs.final3) |
| BASE-51 | pass | DIAG2 and both mutations made on copies (backup/remote_guard.rs.final2, .final3), restored by cp, `cmp` equal (mutation2.log ends `restored`) |
| BASE-54 | pass | all builds, binaries and logs in $TEAM_WS/qa-artifacts/GUARD-FLAKE; diag/base/fixed binaries removed |
| BASE-56 | pass | fix = reorder two reads + a one-call read helper; no new bound, no retry machinery |
| BASE-35 | pass | USER-13 and USER-21 rows below |
| COST-1 | pass | heavy runs via run-heavy.sh |
| COST-3 | pass | no polling; background tasks announced their end |
| COST-5 | pass | nothing left running: `pgrep -u $USER -x yes` = 0; loops ended |
| COST-8 | pass | edits batched per file with the Edit tool; reads batched |
| COST-9 | pass | same as COST-5 |
| COST-10 | pass | related set = the `remote_guard_child` filter (4 tests) + the whole remote_guard target once |
| COST-16 | pass | trimmed outputs in ## Progress; full logs in qa-artifacts |
| COST-23 | pass | loops bounded (80 / 25 runs, run-heavy 1800 s cap) and logged per run |
| COST-25 | pass | load generators capped at 16 `yes`, one loop at a time |
| COST-26 | pass | only the remote_guard target run, once whole |
| COST-31 | pass | ## Failure cases and ## Self-review filled |
| COST-39 | pass | no leaked processes (spawned `sleep 30` children killed and reaped by `end_held`; `yes` stopped) |
| USER-13 "vr-ide code is the primary decision maker; anything code can decide deterministically is decided by code." | pass | the exec/no-exec verdict is decided by the helper from kernel state read in a safe order; no manual judgement or retry-by-hand |
| USER-21 "tests, notes and test data never name the user's other projects/hosts/accounts; neutral placeholders only." | pass | new tests use `/bin/sleep 30` and the test binary's own command line only; notes name only this repo's paths |

n-a: BASE-2, BASE-9, BASE-23, BASE-26, BASE-39, BASE-47, BASE-53 (test helper only; no contract, API, entry path, schema or stored value changed) · BASE-7 (no commit in this task) · BASE-8, BASE-17, BASE-28 (no dependency change) · BASE-10, BASE-11, BASE-12, BASE-13, BASE-18, BASE-20, BASE-21, BASE-22, BASE-27, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-36, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-48, BASE-49, BASE-50, BASE-52, BASE-55 (no shared tree change, other repo, secrets, rename, removal, browser, container, deploy, fake, spec criterion, read-back state, verifier or e2e suite in this test-helper fix; no denied step) · COST-2, COST-4, COST-6, COST-7, COST-11, COST-12, COST-13, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-24, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-40 (developer task on one test file: no suite, audit, e2e, CI, goldens, images, merge, qc, sign-off, review, batch gate or cost report)

## Paused
- 17:53 paused by the user. Code committed 4ac9a7f (worktree guard-flake). Review APPROVED (review_GUARD-FLAKE.md). QC (sonnet) done: oracle diff unchanged (qc/oracle.diff), USER-21 0 hits, whole remote_guard 32/0/1 (qc/whole.log). Half done: load loop 20×16 on qc/bin stopped at pause with no result line. Next: fresh sonnet qc — load loop 20×16 (loop.sh on qc/bin) + one red replay (cmdline back to fs::read, cp+cmp) → verdict → merge into int.
