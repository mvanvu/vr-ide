# Review NGF3: remote_guard harness waits for forked children to exec

Scope: `git diff 7fcbd1a 0f8dce3 -- crates/vr-ide/tests/remote_guard.rs` (commit 0f8dce3). Mode: correctness + test-oracle integrity.

## Answers to the brief's questions
- **Fail-open?** No. `children_within` returns `""` only when, after the wait, the argv is empty and `exited(pid)` holds (stat gone, or state `Z`/`X`). That is the same set the callers already skipped as an exited child (`alarms` at :1512, `server_spawns`, `started_since`). Before this change, a running child inside its exec also came back as `""` and was skipped. Now it is read again and, at the bound, named by `/proc/<pid>/exe` or by the marked text `(a program without a command line, pid N)`. Both names are non-empty, so the child is judged. A child that never exec'd comes back with this binary's argv and its real cwd, so it alarms unless its cwd is already the server folder (correct: its fchdir ran, and its exec target is the server's program). Transient `ESRCH`/`EACCES` reads count as running (`exited` is false), so they are waited for, never skipped. The oracle is tighter than at 7fcbd1a, not looser.
- **Time cost:** `until` is set once per call, so one `children()` call waits at most ANSWER (5 s) in total, never 5 s × children. A healthy step waits only for an exec window (ms) or for a child's exit-to-zombie step (µs). Zombies and gone children return at once. whole2.log took 568.59 s, against 556.06 s before the fix and 569.50 s at the gate, so there is no measurable cost. The polling loops in `seen_turn`/`wait_left` can stretch to about 2 × ANSWER only when a child is stuck, which is already a failing state. That is acceptable.
- **Zombie/exited detection:** correct. `exited` reads the state after the last `") "` of `/proc/<pid>/stat` (safe for a `comm` that contains `") "`). `Z`/`X`, or a `NotFound`, counts as exited. Any other read error counts as running (fail closed). A child between `exit_mm` and `EXIT_ZOMBIE` shows an empty cmdline in state R/D. It is treated as unsettled until it turns `Z`, which is right.

## Findings

[minor] crates/vr-ide/tests/remote_guard.rs:341-347 — one stuck child uses up its siblings' wait
Scenario: in one `children()` call, child A stays between fork and exec past ANSWER (a stall under IO pressure). The loop reaches child B only after the bound, so B gets one read. If B is in its normal fork-to-exec window at that moment (before its fchdir), B is reported as the test binary in the crate folder: "a local child process: <test binary> …". The pid on that red is a healthy one. The result is fail closed, but the cause is misnamed, and it shows up only when the step is already failing because of A.
Fix: do the first read for every pid, then poll only the set of unsettled pids together every 1 ms until that set is empty or the bound is reached. Each pid then gets the whole bound in parallel, and the total cost stays one bound per call.

No blocker or major findings. The diff fixes both causes in the notes: the fork window and the empty argv during exec, which failed open. Every `children` file is read before any wait, which narrows the thread-move window. That part has no dedicated test, and the notes give the reason (the move cannot be forced at a chosen moment). This is acceptable, since it only narrows a gap that existed before. The `wait_left` context lines are added only when `wrong` is already non-empty, so they cannot turn a green step red. The self-test's `pre_exec` uses only getpid, one write and nanosleep (async-signal-safe), and a child that fails before its write gives EOF instead of a hang. Cases (a), (b) and (c) clean up their children.

## Files read
- crates/vr-ide/tests/remote_guard.rs (diff 7fcbd1a..0f8dce3; plus `children`/`exited` at :290-395 and the callers at :715-727, :1320-1425, :1505-1515, :2104-2113)
- .ai-dev-team/workspace/04_dev_NGF3.md
- .ai-dev-team/workspace/qa-artifacts/NGF3/{red3,red4,fork-green2,whole2,clippy}.log (result lines)

## Rule check NGF3
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | red1.log: case (a) red without the fork wait. red3.log: `remote_guard.rs:4258 left: "" right: "/bin/sleep 30"`, red without the empty-argv wait (the run hits a timing window, so this red is not certain every time). red4.log: `:4280 left: "" right: "/usr/bin/dash"`, red without the fallback. Case (c) `took >= wait` (:4285) pins the empty-argv wait with no timing luck. Green: fork-green2.log (1 passed), whole2.log (25 passed, 0 failed); clippy.log is clean. |
| Test-oracle integrity (fail closed) | pass | `""` is returned only for `exited` (Z/X/gone), the same set the callers skipped before. A running child without a cmdline is named by exe or by a marked text. A child that never exec'd is reported with this binary's argv (case (b)). Nothing that was judged before is skipped now. |
| USER-21 | pass | The new test data is `/bin/sh`, `/bin/sleep` and `/proc/self`. The comments and notes name no project, host, account or company. |

APPROVED
