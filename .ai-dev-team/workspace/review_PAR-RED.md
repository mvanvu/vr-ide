# Review PAR-RED (commit cbe549cf, branch team/par-red)

## Findings

[minor] crates/vr-ide/src/commands/cleanup.rs:1368 — nothing deterministic pins the order in `finish` (and the `drop(held)` added in `begin`)
Scenario: someone later swaps the order to `send(last)` then `drop(held)`. The new `poll` drops the worker as soon as `last` arrives, so a pass started right after it (a rescan, or Clean all's second run) can find the lock still held and show `Busy`. The new test's pass bodies take no lock, so they never exercise this. Only the existing Clean-all tests (1628/1746) would catch it, and only some of the time under load.
Fix: add a test that runs the real `scan_pass` through `spawn` with a category whose `scan` blocks on a gate. Release the gate, and on `ScanDone` assert that `lock::RunLock::try_take(dir)` is `Some` while that thread is still parked after `finish`. Or note the invariant on `poll`'s `last` branch as a contract that every last-message send must keep.

[minor] crates/vr-ide/src/ssh/tests.rs:637 — `list_lock_free` duplicates `cleanup/tests.rs::eventually` (BASE-16)
Scenario: the same 2 s polling loop now exists twice, as private test helpers in two modules. The two can drift apart in timeout or step.
Fix: move `eventually` to a shared `#[cfg(test)] pub(crate)` helper and write `list_lock_free` as `eventually(|| flock(..).is_ok())`.

[minor] crates/vr-ide/src/ssh/tests.rs:914 — the CLOEXEC proof has a 1.3 s margin
Scenario: if `OFlags::CLOEXEC` is removed, `/bin/sleep 3` keeps the lock until about fork+3.3 s, and `list_lock_free` gives up 2 s after it starts. The mutant is caught only when the test thread reaches `list_lock_free` within about 1.3 s of the fork. Under a 32-thread run a stall that long is rare but possible, and the test would then pass a non-CLOEXEC descriptor.
Fix: use `sleep 6` (the test takes about 3 s longer), or kill the child once the assertion is done.

No blocker or major.

## Oracle check (leader rule)
- The cleanup assertions at 858, 1165, 1628 and 1746 are unchanged. The fix is in the product. red1 shows them failing with `Failed("")` or a missed settle, and green1 to green3 show them passing.
- New cleanup test: it is red on the old `poll` in every run, not by chance. Part 1 keeps the thread parked until `drop(go)` and waits for it to end, so the old code always reaches `Failed("")`. Part 2 sends `r` while the old pass is still busy, so the old code always ignores it. Part 3 still checks that a pass ending without a last message gives `Failed("")`. `thread_ended` returns at once under the new code because the worker is already gone. It still catches a regression that keeps the worker and later sends `Failed("")`.
- `list_lock_free` with a 2 s wait still catches each defect class:
  - In-process leak, fd never dropped: an flock on a separate open file is refused indefinitely. Still caught.
  - Leak after a panic, fd kept by unwinding into a static or `mem::forget`: refused indefinitely. Still caught.
  - Non-CLOEXEC fd: the new test's program runs for 3 s and holds the lock longer than the 2 s wait. Caught, within the margin above.
  - Not covered: a lock released by some other thread within 2 s of the return. That is not a defect class `with_lock` can have, because it holds the fd on the stack.
  - No caller negates `list_lock_free` (lines 703, 740, 886, 891, 900, 920 all assert it is free), so no "still held" assertion got weaker.
- The new ssh test does prove CLOEXEC: the child is forked inside `with_lock`, after it opened the lock and while it holds it, and the program keeps running after exec. red1 at :907 shows the window is real.

## Concurrency verification (cleanup.rs)
- Every message that ends a pass is sent last. `begin`'s four sends are each followed by `return None`, and the callers `return`. Both passes end through `finish`. So no message is lost when `poll` drops `rx` after `last`.
- Nothing is held after the pass. Every path drops the lock and log before sending `last`. The only things left after `finish` are `Ctx`, `ToolEnv`, `Throttle`, `cats` and `tx`, and none of them has a Drop that does I/O or blocks. `Supervised` is scoped inside `clean`.
- No double run. A new pass gets a new stop flag, and the run lock is free before `last`. `poll` sets `view.worker = None` before `apply`, so a pass that `apply` starts is not overwritten.
- `Failed("")` is still raised when `ended && !last`. `ended` is read before draining.
- `shutdown_within` behaves as before, because phase is already `Done` once `RunDone` has been applied.
- The `finishing` path is unchanged.
- Each detached thread only returns.

## Files read
- git diff master cbe549cf (5 files)
- crates/vr-ide/src/commands/cleanup.rs: 180-250, 600-700, 860-1110, 1200-1510
- crates/vr-ide/src/cleanup/lock.rs: 1-70
- crates/vr-ide/src/cleanup/log.rs: open
- crates/vr-ide/src/supervise/watchdog.rs: 55-110
- crates/vr-ide/src/session_tests.rs: 555-620
- crates/vr-ide/src/ssh/tests.rs: 615-745, 870-925
- crates/vr-ide/src/ssh/recent.rs: with_lock
- crates/vr-ide/src/cleanup/tests.rs: eventually
- $TEAM_WS/04_dev_PAR-RED.md
- $TEAM_WS/qa-artifacts/PAR-RED/red1.log and green1.log to green3.log (searched with grep)

## Rule check PAR-RED
| Rule | Status | Evidence |
|---|---|---|
| Correctness and concurrency (cleanup.rs) | pass | see "Concurrency verification"; minor 1 |
| Oracles not loosened | pass | see "Oracle check"; minor 3 (margin) |
| New test proves the defect (red→green) | pass | red1:2163 `not "ended"` Failed(""); green1-3 ok; ssh red1:2232 |
| BASE-3 reproduce first | pass | red1 before fix, both new tests red for the named reason |
| BASE-16 reuse | fail (minor) | finding 2: `list_lock_free` duplicates `eventually` |
| COST-31 failure cases | pass | shared statics n-a is correct (product race); fork-before-exec and join ordering each have a test |
| USER-21 | pass | diff adds no host, account, project or company name (tempdirs, /bin/sleep, /bin/true only) |

APPROVED PAR-RED (3 minor: finish-order not pinned by a deterministic test; list_lock_free duplicates eventually; CLOEXEC proof margin 1.3 s)

## Round 1 (diff cbe549cf..1ddf4dd7)

### Round 0 minors
- Finish order: resolved. `finish(held, log, send)` runs the send after both drops. `cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go` tries `try_take` inside the send, and a flock on a second open file in the same process is refused while the first is held. So the test fails every time if the send is moved first (r1_red :2837, Some(false)). Not pinned: `begin`'s `drop(held)` before the log-open `Failed`. I accept that: with the new wait, a swap there would only delay the next pass and could not make it Busy.
- Duplicate wait: resolved. There is one `session_tests::eventually`, used by `cleanup/tests.rs` and `list_lock_free`. The step went from 10 ms to 20 ms, which does not change what the test catches.
- CLOEXEC margin: resolved. With `/bin/sleep 6`, a descriptor that is not close-on-exec stays held until about fork+6.3 s. The test now catches it whenever `list_lock_free` starts within about 4.3 s of the fork.

### New product change (lock.rs `take_within`, `begin`)
- A real holder still gives Busy. `take_within` gives up after `RUN_LOCK_WAIT` (1 s) and `begin` sends `Busy`. `cleanup_view_waits_for_another_pass_holding_the_run_lock` is unchanged. Its `settle` allows 10 s, which covers the 1 s, and it passes in r1_green1 to r1_green3.
- Stop and quit stay within the bound. `ctx.stop` is checked on every 10 ms step. The view's Drop, Esc (the scan moved to `finishing`), `s` and `shutdown_within` all set it, so a pass waiting for the lock returns within about 10 ms. Quit then reads `Busy` as the run's summary, which is accurate because the lock was held.
- The UI thread never blocks. `begin` is called only from `scan_pass` and `run_pass`, and both run on the thread that `spawn` creates. The only wait on the UI thread is `shutdown_within`, which was already bounded.
- No second pass starts during the wait: the worker is kept, `busy()` is true, so `r` is ignored and `confirmed` returns. Clean all's second run gets a free lock because the release now happens before the last message.
- Errors are handled. An open or flock error ends the wait with `Failed`, as before. Each try is a non-blocking flock, so a hung holder cannot stall the wait.

### New tests
- `cleanup_view_a_pass_right_after_another_waits_out_a_forked_childs_lock_copy` holds a real copy of the lock in a forked child, paused for 200 ms. With the single `try_take` it is red at :2805 with Some(Busy), the qc symptom. That is reliable because the scan reaches `begin` well before 200 ms. Green needs the child to exec within 1 s.
- `the_run_lock_wait_ends_at_its_bound_or_at_stop_and_takes_a_lock_let_go` is red without the wait (:1753). If Stop were ignored it would fail on the 2 s assertion, because the lock is held for 30 s.
- `cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go`: see above.
- r1_green1 to r1_green3: all three new tests, the Busy test and the CLOEXEC test pass in every run, and cleanup and ssh::tests have no failures. The remaining failures are in remote_*, explorer, syntax, shim and ssh_tests, which do not go through the changed code.

### Finding
[minor] crates/vr-ide/src/cleanup/tests.rs:1751 — the lock-wait test hangs, rather than fails, if `take_within` ignores `wait`
Scenario: a regression that drops the `Instant::now() >= until` check, with `stop` false and `first` held, makes `take_within(.., 100 ms, ..)` loop forever. The test never reports and CI stalls until the job times out.
Fix: call that first `take_within` on a scoped thread and assert the result arrives within 2 s with `recv_timeout`. Or hold `first` from a thread that drops it after 5 s, so a missing bound fails the elapsed assertion instead of hanging.

### Files read (round 1)
- git diff cbe549cf 1ddf4dd7 (6 files)
- commands/cleanup_tests.rs: settle at 397, 1150-1176
- grep for callers of `begin`, `take_within` and `try_take`
- $TEAM_WS/04_dev_PAR-RED.md "## Round 1"
- r1_red.log and r1_green1.log to r1_green3.log (searched with grep)

### Rule check PAR-RED (round 1)
| Rule | Status | Evidence |
|---|---|---|
| Correctness and concurrency (cleanup.rs, lock.rs) | pass | see "New product change" |
| Oracles not loosened | pass | Busy test unchanged; round-0 rescan assertion unchanged; CLOEXEC margin wider |
| New tests prove the defect | pass | r1_red: 3 red for the named reason (:2805, :1753, :2837); r1_green1-3 green |
| BASE-16 reuse | pass | one shared `eventually` |
| BASE-51 | pass | mutations made from copies of the files, restored with cp and checked identical with cmp (notes) |
| COST-31 | pass | "New states (round 1)" covers Stop, quit, a real holder, a second request, a hung holder and errors |
| USER-21 | pass | no names added; commit author is the repo one, and the message does not mention AI |

APPROVED PAR-RED (1 minor: the lock-wait test hangs instead of failing if the bound is dropped)

## Round 2 (diff 1ddf4dd7..3ffbd353, test code only)

### (a) Round-1 minor: resolved
- `first` now lives in a plain holder thread. It lets go when part 3 tells it to, or after 5 s at the latest.
- If the bound is dropped, part 1 takes the lock at about 5 s and fails `is_none` at :1760. r2_red shows this, and the whole filtered run finished in 5.01 s.
- If Stop is ignored, part 2 fails the same way within about 5 s.
- If the test panics, the sender drops while unwinding, so `recv_timeout` returns at once and the holder lets go.
- I agree with the developer that a scoped thread with `recv_timeout` would still hang, because `thread::scope` joins its threads before it returns or unwinds.
- In a correct run the holder's 5 s limit is far past the 100 ms and 2 s bounds of parts 1 and 2, so it is never reached.

### (b) qc finding: `take_run_lock` accepted, no oracle loosened
- At both call sites, the take in `copy_in_a_child` and the take after Enter at :1177, the lock is the test's own setup, not what the test asserts.
- What each test checks is unchanged. In `cleanup_view_waits_for_another_pass_holding_the_run_lock`, the test holds the lock while it answers, so the run's `begin` still waits 1 s and gets Busy. It still asserts Listed, the "another cleanup is running" notice, and that nothing was cleaned.
- A pass that leaks the lock still fails `take_run_lock` after 2 s, with a message that names the case.
- The only thing hidden is a lock released within 2 s. For the pass's own lock, `cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go` already pins that it is released before the last message.
- `OnceCell` keeps the lock from the one successful try, and `eventually` stops at the first true.

### (c) Wait inside the send-time check: accepted in writing
`finish` calls `send` on the same thread and is blocked inside it for the whole `eventually` wait. So nothing `finish` does after the send can free the lock during the check.
- Only two things can free it: a release before the send (correct code), or a copy in a child another test forked, which ends at that child's exec.
- The send-first mutant keeps `held` alive for the whole 2 s, so it is red every time. r2_red :2855 shows left Some(false), right Some(true).
- The wait only removes the false red caused by another test's fork copy, which is the defect class qc saw. It does not hide any order defect in `finish`.

### Evidence
- r2_red: the two changed checks are red under their mutants.
- r2_green1 to r2_green6: every test touched this round, and every test that uses `take_run_lock`, passes in all six runs.
- The cleanup::tests timing failures in r2_green1 to r2_green3 (`a_child_past_the_deadline_…`, `a_real_200k_tree_…`) are in tests this task did not change. The code under them is also unchanged, and they passed when rerun alone. Whether they matter for the D-CI-4 gate is the leader's call.

### Findings
None.

### Files read (round 2)
- git diff 1ddf4dd7 3ffbd353 (2 files)
- $TEAM_WS/04_dev_PAR-RED.md "## Round 2"
- r2_red.log and r2_green1.log to r2_green6.log (searched with grep)

### Rule check PAR-RED (round 2)
| Rule | Status | Evidence |
|---|---|---|
| Correctness and concurrency | pass | no product change this round |
| Oracles not loosened | pass | (b) and (c) above; send-first mutant still red at :2855 |
| New or changed tests prove the defect | pass | r2_red: :1760 within 5.01 s, :2855; r2_green1-6 green for the touched tests |
| BASE-16 reuse | pass | `session_tests::eventually` reused |
| USER-21 | pass | the diff adds no names |

APPROVED PAR-RED (no open findings)
