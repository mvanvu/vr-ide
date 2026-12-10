# NGF6 Gate fix: remote_guard "left running past the bound" under load
- Files changed: crates/vr-ide/tests/remote_guard.rs (test harness only; no production code)
- Tests added: crates/vr-ide/tests/remote_guard.rs::remote_guard_skips_a_queued_test_thread
- Commands run + result (trimmed output): see `## Commands run`
- Deviations from the plan (with reason): the second whole-target run under load was stopped on the coordinator's order (USER-22: the next gate run verifies); one loaded green run instead of two.
- Out-of-scope issues noticed: the earlier gate symptom with product PTY thread names (r_test.log, `vr-remote-pty-c/o, vr-server-pty-r, vr-server-pty-w, vr-ide-remote-p`, before BUG-RPTY) did not show in any of my loaded runs (base_load_r1, fixed_load_r1, the 13 tests of fixed_load_r2); it is a different cause (BUG-RPTY changed that close path) and is not claimed fixed here.

## Progress
- 1. Read qc_r3.log: both reds name a *thread* whose comm is another test's name, truncated to 15 bytes
  (`remote_guard_re/3833457` during `remote_guard_mixed_window_explorer_actions`, `remote_guard_se/3907114`
  during `remote_guard_save_all_with_focus_on_other_place`). No `(context)` lines: those are printed only for
  server programs, and none ran. The named tests (`remote_guard_reports_*`, `remote_guard_session_*`) finished
  *after* the red test in the same log, i.e. they were waiting on `LOCK` while the red test ran.
- Hypothesis: 16 CPUs, 25 tests; libtest starts 16 test threads and spawns the next queued test's thread
  (named after the test) when one completes. Under load the libtest main thread spawns it late, inside the next
  test's first step; it is not in that step's `before`, it is kept by `keep_left`, and it stays alive (blocked on
  `LOCK`) past the bound -> reported. Not a product leftover.
- 2. Started base reproduction at 4021683: `under_load.sh 20` (20 CPU spinners + one fsync'ing dd, each under
  `timeout 1500`, killed when the command ends) around the whole remote_guard target, log
  `qa-artifacts/NGF6/base_load_r1.log`.
- 3. Base reproduced (base_load_r1.log, 705 s, 24/25): `remote_guard_sweep_every_slash_command` red,
  "/recent ... left running past the bound: remote_guard_un/105533" and "... remote_guard_un/105532": two
  consecutive tids whose comm is the 15-byte prefix of `remote_guard_unread_violations_stop_the_next_machine` and
  `remote_guard_unguarded_step_reports_the_other_mark_by_guard_and_tab`, both of which finished (ok) only after the
  red test. Hypothesis confirmed: the "leftovers" are libtest's own test threads of queued tests, blocked on
  `LOCK`, not product threads. Load script note: killing `timeout sh -c 'while :; do dd ...'` left one `dd`
  (run-heavy stopped it, reported as COST-39 leak of my load script); the script now runs each load process in
  its own session and kills the whole group.
- 4. Fix written in crates/vr-ide/tests/remote_guard.rs: `serial()` (LOCK + register the test thread's id in
  `TEST_THREADS` before waiting, removed in `Drop` before the guard releases LOCK); `threads()` leaves registered
  ids out (so `before`, `keep_left`, `seen_turn`, `wait_left`, `finish` all skip them); the 23 `lock(&LOCK)` in
  tests now `serial()`. New self-test `remote_guard_skips_a_queued_test_thread`. Red-proof mutation (drop the
  filter in `threads()`) running: `qa-artifacts/NGF6/red_mutation.log`; fixed copy `remote_guard.rs.fixed`.
- 5. Red proof: red_mutation.log (filter in `threads()` removed): `remote_guard_skips_a_queued_test_thread ...
  FAILED`, `["a test starts late: left running past the bound: remote_guard_qu/180950"]` (the simulated queued
  test thread, blocked on LOCK) in 21.03 s. Restored with `cp` from `remote_guard.rs.fixed`, `cmp` same; rustfmt
  applied to the changed file only. Running: green single, clippy, then 2 whole-target runs under the same load.

## Cause
Not a product leftover and not a short bound: the harness counted libtest's own threads. Every test takes `LOCK`,
but libtest still runs up to `nproc` (16) test threads at once and starts the thread of a queued test (25 tests >
16) only when another test ends, i.e. just after that test released `LOCK`. The new thread is named after its test
(comm = first 15 bytes, `remote_guard_un`, `remote_guard_re`, `remote_guard_se`), and blocks on `LOCK` until the
running test ends. Without load libtest spawns it before the next test's first step takes its `before` snapshot;
under load (load average ~24 on 16 CPUs) the libtest main thread runs late and the spawn lands inside a step whose
window is remote at its end. `keep_left` then keeps the new tid as "that window's", and the next step's
`wait_left` waits `ANSWER` (5 s) for a thread that cannot end before the running test does -> "left running past
the bound: remote_guard_xx/<tid>". The reported names always belong to tests that finished after the red one, and
in base_load_r1.log the two tids are consecutive (two queued test threads spawned back to back).

## Fix (test harness only, crates/vr-ide/tests/remote_guard.rs)
- `serial()` replaces `lock(&LOCK)` in every test: it records the calling test thread's id (`/proc/thread-self`)
  in `TEST_THREADS` before it waits for `LOCK`; `Serial::drop` removes it before the guard field releases `LOCK`
  (Drop runs before field drops), also on unwind.
- `threads()` leaves out the registered ids. Every thread comparison (`Sweep::new` threads, step `before`,
  `seen_turn`, `keep_left`, `wait_left`'s `now`, `finish`, the spare-host diffs) goes through `threads()`, so a
  queued test thread is never a window's, whether it registers before the step's window closes or only during the
  next `wait_left` poll (then it drops out of the kept set at the first poll after it registers).
- Exclusion is by registration, not by name: a product thread cannot register (only test bodies call `serial()`),
  and a registered id belongs to a live thread, so no tid reuse can hide a product thread. ANSWER stays 5 s.
- 6. green_single.log, clippy.log, build.log, fixed_load_r1.log done; fixed_load_r2.log stopped after 13 tests
  (all ok, none FAILED) on the coordinator's order (USER-22). Nothing of mine left running; scratch copies removed
  after `cmp`.

## Commands run
All cargo commands through run-heavy, one at a time, `CARGO_TARGET_DIR=qa-artifacts/NOAI/target`; logs in
`qa-artifacts/NGF6/`.
- base_load_r1.log (base 4021683, whole target, `under_load.sh 20`): `test result: FAILED. 24 passed; 1 failed;
  ... finished in 705.76s`; `/recent ... left running past the bound: remote_guard_un/105533` and `.../105532`.
- red_mutation.log (fix + new test, filter in `threads()` removed): `test remote_guard_skips_a_queued_test_thread
  ... FAILED`, `["a test starts late: left running past the bound: remote_guard_qu/180950"]`. Restored with `cp`,
  `cmp` same.
- green_single.log (final): `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 25 filtered out;
  finished in 8.17s`.
- clippy.log `cargo clippy -p vr-ide --all-targets -- -D warnings`: `Finished dev profile ... in 39.97s`, exit 0,
  no warnings.
- fixed_load_r1.log (final, whole target, same load as the base run): `test result: ok. 26 passed; 0 failed;
  0 ignored; 0 measured; 0 filtered out; finished in 696.46s`, `exit=0`.
- fixed_load_r2.log (same, second run): stopped by me after 13 tests ok, 0 FAILED (USER-22 order).
- `rustfmt --edition 2024 --check crates/vr-ide/tests/remote_guard.rs`: clean.
- Load generator: base run's script left one `dd` in fsync (run-heavy stopped it, base_load_r1.log); the script
  now runs each load process in its own session, kills the groups and waits (at most 60 s) until they are gone;
  checked with a 2 s run (no `dd`, no spinner left). After the stop: `ps` shows no spinner, `dd`, test binary or
  `under_load.sh`; `io.bin` removed.

## Failure cases
- Session/link threads kept alive by Arc clones: n-a as the cause here: every reported leftover in the three red
  runs (qc_r3 x2, base_load_r1 x2) is a libtest test thread (comm = a queued test's name, the test finished later);
  the product oracle is unchanged and fixed_load_r1 under the same load reports no product thread.
- Server ladder timing (HUP, TERM 1 s, KILL 5 s, sweep 6 s) vs the 5 s bound on path B: not observed in any loaded
  run; no `(context) a server program still running` line anywhere; ANSWER stays 5 s (not loosened).
- Thread names reused: exclusion is by registered tid, never by name: test
  remote_guard.rs::remote_guard_skips_a_queued_test_thread row "leaves a thread named like a test"
  (`remote_guard_fake`, never calls `serial()`) is still reported "after the fake: left running past the bound:
  remote_guard_fa".
- Tid reuse hiding a product thread: n-a: an id is in `TEST_THREADS` only while its thread runs `serial()` or holds
  the `Serial` (removed in `Drop`, also on unwind), so the id cannot be reused meanwhile.
- A queued test thread that appears before it registers (slow start): test
  remote_guard.rs::remote_guard_skips_a_queued_test_thread row "a test starts late" (registers 400 ms later); it
  drops out of the kept set at the first `wait_left` poll after it registers (red_mutation.log shows exactly this
  row red without the filter).
- Harness reading /proc before reaping: n-a for threads (a thread's task folder goes away at its exit); children
  keep `exited()` (zombie = ended), unchanged.
- Time bounds under load: fixed_load_r1 26/26 under the load that made base_load_r1 red; ANSWER and
  THREADS_SETTLE unchanged.
- A test panicking while it holds `LOCK`: `Serial::drop` runs on unwind, the id is removed before `LOCK` is
  released (poisoning already tolerated by `lock`).

## Self-review
- Scope: only crates/vr-ide/tests/remote_guard.rs (`git diff --stat -- crates`: 1 file). No production code, no
  goldens, oracle bound untouched.
- Can the filter hide a real leftover? Only threads that called `serial()` are skipped; those are libtest's test
  threads (each test body calls it first). A product thread spawned unnamed from the current test thread inherits
  the test's comm but not its tid, so it is still judged (the fake row proves a test-like name is reported).
- Could the test thread currently running be counted? It is registered and was already in `before`; skipping it
  changes nothing.
- The new self-test's queued threads block on `LOCK` until the test drops its `Serial`; the test drops the
  machine and host first, then the guard, then joins them (nothing of it outlives the test, LIFE).
- NGF3's notes said parallel-test races are n-a because of `LOCK`; that missed libtest starting queued test threads
  mid-test. This is the gap fixed here.
- LIFE pack: the fix is harness-only; fixed_load_r1 proves no window leaves a program or thread past the bound under load; the self-test joins its own threads.
- Comments say why (libtest's queueing) without bug history. USER-21: test data uses only generic thread names.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | red: base_load_r1.log (real) and red_mutation.log (new test, filter removed); green: green_single.log, fixed_load_r1.log 26/26 |
| BASE-11 | pass | no checkout/restore/stash/switch; no commit |
| BASE-14 | pass | long runs in background through run-heavy; no sleep loop in my commands |
| BASE-15 | pass | stopped only my own task (TaskStop bssrydpfe); load processes killed by their own pgids in under_load.sh; no pkill/killall |
| BASE-38 | pass | rustfmt only on crates/vr-ide/tests/remote_guard.rs |
| BASE-51 | pass | copy `remote_guard.rs.fixed` before the mutation; restored with `cp`, `cmp` same; copies removed after |
| BASE-54 | pass | logs/scripts only in qa-artifacts/NGF6, target qa-artifacts/NOAI/target; own scratch (copies, io.bin) removed |
| COST-5 | pass | nothing left running: `ps` shows no spinner, dd, test binary or load script after the stop |
| COST-26 | pass | related set only: the remote_guard target (brief) and the new test; no full suite |
| USER-13 "vr-ide code is the primary decision maker. Every decision that code can make deterministically (...) is made by vr-ide code, not left to the model or to the user. ..." | pass | the harness tells test threads from window threads by registration in code; no model or user step |
| USER-20 "Rust builds never run in parallel ... heavy_slots stays 1 (one compiler process at a time machine-wide for this project)" | pass | every cargo command through run-heavy, one after another in one chain |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company. Examples use neutral placeholders: example.com, host.example, id_example, user@example.com, project-a." | pass | new test data: thread names `remote_guard_queued`, `remote_guard_fake`; notes name no other project |
| USER-22 "build and test run once per batch, never per task; fix tasks write code and tests without their own build/test runs, red proofs or repeated verification runs; the next gate run verifies them." | pass | on receipt the running second load run was stopped; no further runs; the next gate run verifies |
n-a: BASE-1, BASE-2 (test-only change, no contract) · BASE-7 (no commit; the leader commits)

## Quick pass 1
Reviewer minor: in `remote_guard_skips_a_queued_test_thread` the queued-thread spawn error was dropped (`t.ok()`), so the "a test starts" and "a test starts late" cases could pass with no queued thread. Now `lock(&queued).push(t.expect("spawn a queued test thread"))`: a failed spawn fails the test. Test-only; no behaviour change. Not built or run (batch rule); gate command: `cargo test -p vr-ide --test remote_guard -- --exact remote_guard_skips_a_queued_test_thread`.

