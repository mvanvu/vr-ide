# Review NGF6 — remote_guard skips queued libtest test threads (16c4f02)

## Findings

[minor] crates/vr-ide/tests/remote_guard.rs:4163 — self-test rows "a test starts" / "a test starts late" pass vacuously if the thread cannot be spawned
Scenario: `Builder::spawn` returns `Err` (thread limit reached under load) → `lock(&queued).extend(t.ok())` drops the error, no queued thread exists, and the `!has(&first, running)` / `!has(&next, running)` asserts pass without testing anything. The "fake" row fails closed (its `after` assert needs the report), so only the two skip rows are affected. No product effect; spawn failure is unlikely.
Fix: `.expect("spawn a queued test thread")`, or `assert_eq!(lock(&queued).len(), 2)` after the loop.

No blocker or major. The oracle checks below all hold:
- Registration comes only from `serial()`, a function of the test file that product code cannot call. A product thread spawned from a test thread gets a new tid and is never in `TEST_THREADS`. The `remote_guard_fake` row shows that a thread named like a test is still reported.
- Lifetime: the tid is pushed before the thread waits on `LOCK`. `Serial::drop` runs before its `_lock` field drops, so the tid is removed before `LOCK` is released, also during unwinding (`lock()` does not panic when the mutex is poisoned, so there is no double panic). `Serial` holds a `MutexGuard` and is therefore `!Send`. It is always dropped on the thread that registered while that thread is still alive, so a registered tid cannot be reused by another thread. No `forget`/`leak` anywhere. No test calls `serial()` twice on the same thread (a second call would deadlock and leave the tid registered).
- Comparison sites: `Sweep::new`, the step `before`, `seen_turn`, `keep_left`, `wait_left` (`now`), `finish`, and the spare-host and second-server diffs (lines 1692/1707) all go through `threads()`. The other `/proc/self/task` reads are `children()`, which stays unfiltered and fail-closed, plus `comm_at` and `thread_named` for labels only.
- Race inside `threads()` (the clone happens before `read_dir`): a thread that registers between the two reads is still counted, which only errs toward reporting. A thread that unregisters only does so after its own test's sweep has finished.
- Lock order: the `TEST_THREADS` guard is a temporary that is released before `lock(&LOCK)`, so there is no inversion with `threads()`.
- All 25 `#[test]` that use the machine take `serial()` (directly or through `session_case`). `remote_guard_children_check_fails_closed_without_proc_children` takes no lock. It was unchanged, ends in milliseconds and is not loosened.

## Files read
- `git show 16c4f02` (crates/vr-ide/tests/remote_guard.rs)
- crates/vr-ide/tests/remote_guard.rs:320-345, 1335-1460, 1685-1715, 1800-1830, 1920-1945, 2675-2695, 4296-4316 (callees of `threads()` and its comparison sites)
- .ai-dev-team/workspace/04_dev_NGF6.md
- .ai-dev-team/workspace/qa-artifacts/NGF6/{red_mutation.log, green_single.log, fixed_load_r1.log, base_load_r1.log}

## Rule check NGF6
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | red_mutation.log: new test FAILED at :4193 "left running past the bound: remote_guard_qu/180950" with the filter removed; green_single.log 1 passed; fixed_load_r1.log 26 passed, exit=0, under the same load that made base_load_r1.log red (24/25) |
| Oracle integrity (fail-closed) | pass | registration only via the test-file `serial()`; tid removed in `Drop` before `LOCK` is released (also when unwinding); `!Send` guard keeps tid lifetime within the thread's life; every thread comparison goes through `threads()`; `children()` is unfiltered; ANSWER/THREADS_SETTLE unchanged; the fake-named-thread row stays reported |
| USER-21 | pass | new names `remote_guard_queued`, `remote_guard_fake`; comments and commit message name no project, host, account or customer |

APPROVED
