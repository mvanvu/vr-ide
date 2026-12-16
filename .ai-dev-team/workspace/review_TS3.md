# Review TS3 (commit 923fef85 on team/ts3)

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Answers to the specific asks
1. **Nice inherited by the shell?** No. `spawn_with` forks the child on the caller's thread (terminal.rs:338-341) before `start_io` creates the reader (terminal.rs:477). `lower_own_priority` runs on the reader thread, and that thread changes only its own nice (rustix 1.1.6 `setpriority(PRIO_PROCESS, 0)` = current task on Linux). The reader starts no process or thread: `Notify` (vr-ide `notify_for`) only stores two atomics, and `Listener` only sends on a channel. No test guards this, see m1.
2. **Panic on the reader.** The IDE stays up. The release profile unwinds (it has no `panic = "abort"`). `lock()` recovers the poisoned emulator mutex, and the recovery hook only defers a worker's message. The tab is not marked: see M1.
3. **Fairness.** It is bounded. `term()` raises `snapshot_waiting` before it locks and lowers it once it holds the lock. The reader spins (holding nothing) only before a slice, so the UI waits for one 4 KiB slice at most, or two in the check-then-lock race. Lock order stays acyclic (size → status (released) → term → alt_left; reader: term → alt_left). There is a nice-induced inversion, see m3.

## Findings

[major, trigger uncertain] crates/vr-term/src/terminal.rs:477-479 / 1050 — BASE-9: a reader panic silently freezes the tab
Scenario: a panic while handling child output on the reader thread can come from alacritty's `advance`, vr-term's `alt::find_switch`, `Feed::leave` → `snapshot::capture`, or `Notify`. The reader unwinds and drops its fd. `master` stays open, so the child gets no EIO, blocks in `write` once the PTY buffer fills, and `status()` stays `Running` for good. The tab shows stale output with no mark, and the message is deferred until the TUI exits. On top of that, `lock()` hands the main thread a `Term` that the panic may have left half-changed, so the next `snapshot()` can panic on the main thread and take the IDE down, which goes against REQ 18. I found no concrete input that panics alacritty 0.26 / vte 0.15. The brief's failure-case list names this case, and the notes mark it n-a.
Fix: in `start_io`, wrap `read_loop` in `catch_unwind(AssertUnwindSafe(..))`. On `Err`, replace the emulator with a fresh `Term` (same size and config). Then hang up the child group (`signal_group(Hup)` path, or `control.signal` when attached) so the waiter sets `Exited` and the UI shows an ended tab, and call `mark_dirty`. Test: a terminal whose `Notify` panics on its first call (it runs on the reader thread). Assert that `wait_exit(T)` returns `Exited(_)`, that `snapshot()`, `resize()` and `write()` return without panicking, and that the test process is still alive.

[minor] crates/vr-term/tests/backpressure.rs:225 — ask (1) has no guard test
Scenario: a later refactor could spawn the child from a thread that already has its nice lowered. The shell would then run 10 steps lower and no test would fail.
Fix: in `reader_threads_run_below_the_priority_of_the_thread_that_started_them`, also assert `nice_of(&term.pid().unwrap().to_string()) == ui`.

[minor] crates/vr-term/tests/backpressure.rs:228-236 — the priority test can flake under parallel tests
Scenario: the test scans every `vr-term-reader` thread in the process. Another test in the same binary may have just spawned a reader that has its thread name but has not yet reached `lower_own_priority()`. Its nice then equals `ui` and the assert fails.
Fix: retry the scan for up to 1 s until every reader is lowered, or keep only readers whose nice equals `ui + 10` capped at 19, after waiting for this terminal's "ready".

[minor, uncertain] crates/vr-term/src/terminal.rs:1045 — priority inversion on the emulator lock
Scenario: a nice-10 reader holds the emulator lock for one slice while a nice-0 IDE thread (search, highlighter) uses the same CPU. The reader gets about 10% of that CPU, so the UI's `term()` waits about 10 times longer, a few ms. Users will not see it at current slice sizes.
Fix: none required. To remove it, lower the reader's nice only while it is out of the lock, or keep the slice small. A note in D-UX4-19 is enough.

## Files read
- crates/vr-term/src/terminal.rs: diff read, plus spawn_with / attach / start_io / term() / resize_with_pixels / keep_left_across_width / Feed / read_loop / wait_loop
- crates/vr-term/tests/backpressure.rs: read
- crates/vr-term/tests/many_floods.rs: read
- crates/vr-term/tests/common/mod.rs: diff read, plus Wake / spawn helpers
- crates/vr-term/tests/flood.rs: diff read
- callers followed: crates/vr-ide/src/recovery.rs:413-455 (hook), crates/vr-ide/src/commands/terminal.rs:1860-1900 (spawn, notify_for), crates/vr-ide/src/commands/terminal/remote.rs:284, crates/vr-remote/src/pty.rs:199 (foreground on the reader), Cargo.toml profiles, rustix 1.1.6 get/setpriority

## Rule check TS3
| Rule | Result | Evidence |
|---|---|---|
| BASE-9 | fail | M1: a panic on the reader thread is not handled, so the tab freezes silently and the main thread can see a half-changed `Term`. No concrete panicking input was found |
| COST-26 | pass | the new tests exercise the task's behaviors (keys and resize under a flood, crash exit codes, tail before SIGKILL, reader nice red→green). The resize→`term()` change has no deterministic test (measured instead, as the notes say). Gaps m1 and m2 |
| LIFE (races: locks, ordering, shutdown) | pass | lock order acyclic (terminal.rs:571-583, 943-949, 1007-1030). `term()` cannot deadlock with the spinning reader, which holds nothing while it spins. Shutdown: the `closed` check on each round plus the wake fd. The tail is drained until EIO (test the_last_bytes…) |
| REQ 18 | pass | flood: the reader reads only after it parses, so nothing queues in memory (terminal.rs:1060-1076). The snapshot bound is one slice. A child crash is covered by the SEGV/KILL/ABRT test. The IDE-down risk is filed under M1 |
| BASE-1 | pass | diff limited to vr-term terminal.rs and tests |
| BASE-6 | pass | the added comments (terminal.rs:6-8, 48-50, 1041-1042) describe current behavior and tell no history |
| BASE-16 | pass | `rss_kb` moved to tests/common. `grep "fn rss_kb"` finds one copy |
| BASE-42 | pass | runner assumption in both test headers; the oversubscribed case is `#[ignore]` |
| USER-21 | pass | grep of the new tests finds no host, account or project name (scripts use /bin/sh, yes, tempdir) |
| USER-22 | pass | nothing removed. `rss_kb` was moved, and its old copy in flood.rs is gone |
| REAL-* | n-o | no screen in this task |

CHANGES_REQUESTED TS3

## Re-check (fix round 1) — commit a75afead

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

### Earlier findings
- M1 BASE-9, reader panic: **closed**.
  - crates/vr-term/src/terminal.rs:515-520: the reader body runs inside `catch_unwind` and calls `end_after_panic` when it unwinds.
  - terminal.rs:222-241 `change_term`: every change the reader makes to the emulator (`parse` and `leave`) is caught under the lock. On a panic the emulator is swapped for an empty one and `alt_left` is cleared before the guard drops. Lock order stays term → alt_left. Any `alt_left` guard taken inside `f` was already released by the unwind, so there is no self-deadlock, and the mutex is never poisoned.
  - Tests: integration tests `a_panic_on_the_reader_thread_ends_the_tab...` and `..._kills_a_program_that_ignores_the_hang_up` (red on 923fef85, per r1/red.log), plus the unit test `reader_panic_tests`. A mutant without the emulator swap goes red.
- m1, no test that the child keeps its nice: **closed**. backpressure.rs:249-251 asserts the child's nice equals the UI's; mutant2 (child at nice 15) goes red.
- m2, priority test flake: **closed**. backpressure.rs:227-243 rescans for up to 1 s, and `nice_of_opt` skips threads that have ended.
- m3, priority inversion: **closed as accepted**. Recorded as D? (TS3-R1) in the notes; the leader can fold it into D-UX4-19.

### Specific checks
- **Kill of an already-reaped group (pid reuse): safe.** The free function `signal_group` (terminal.rs:846-874) keeps the old guard: it signals only while it reads `Running` under the status lock, and `wait_loop` reaps under that same lock and sets `Exited` before it releases it. An unreaped leader (even a zombie) holds the pgid, so the kernel cannot reuse it. The reader never holds the status lock when it panics, so `end_after_panic` cannot deadlock on it.
- **Drain loop always ends.**
  - It returns on EOF/EIO (`Ok(0)`/`Err`), on the wake fd, or when `closed` is set; `closed` is checked every round, so a steady stream of data cannot keep it from seeing `Drop`.
  - `EAGAIN` waits in `poll`: until `kill_at` before the SIGKILL, with no timeout after it. It never busy-waits on an idle PTY.
  - The one case that runs until `Drop` is a holder of the slave outside the killed group: the loop keeps reading and dropping that output, and the tab still shows `Exited`.
- **KILL_GRACE (300 ms) only waits inside `poll`, and the wake eventfd is in that `poll`.** `Drop` writes the eventfd, which stays readable, so the reader returns well within `JOIN_WAIT`. No caller waits for the reader.
- **Attached terminals are covered.** `start_io` captures `self.control`, which `attach` sets before calling it (terminal.rs:481, 496). `signal_group` calls `control.signal` without holding the status lock. `link_wait_loop` (terminal.rs:1248) then sets `Exited` and raises the redraw signal, so the tab is marked. A dead link blocks only the reader, and `Drop` detaches it after `JOIN_WAIT`.

### New findings
[minor] crates/vr-term/tests/backpressure.rs:267-303 — the panic handling on an attached terminal has no test
Scenario: a later change to how `start_io` captures `control` would leave an attached tab frozen after a reader panic, and no test would fail (both panic tests spawn a local child).
Fix: add a test to tests/attach.rs that uses the existing fake `PtyControl` with `notify_that_panics_once`, then assert that `wait_exit` returns `Exited(_)` and that the control received `Hup`.

### Files read (round 1)
- crates/vr-term/src/terminal.rs: diff read, plus `Drop` (883-910), `KILL_GRACE`/`JOIN_WAIT`, `link_wait_loop`
- crates/vr-term/tests/backpressure.rs: diff read
- $TEAM_WS/04_dev_TS3.md `## Fix round 1`

## Rule check TS3 (re-check)
| Rule | Result | Evidence |
|---|---|---|
| BASE-9 | pass | reader panic caught (terminal.rs:515-520); emulator swapped under its lock (222-241); the group is hung up, then killed after 300 ms (1144-1188); the tab ends as `Exited` |
| REQ 18 | pass | a reader panic no longer leaves a half-changed emulator for the UI or a program blocked on a full PTY; flood and child-crash tests unchanged |
| LIFE (races: locks, ordering, shutdown) | pass | lock order term → alt_left kept in `change_term`; `signal_group` checks status and the waiter reaps under the same lock (no pid reuse); drain exits on wake, `closed` or EOF |
| COST-26 | pass | 2 integration tests and 1 unit test target the fix and were seen red; mutants red. Attached-path gap is the minor above |
| BASE-6 | pass | new comments (terminal.rs:218-221, 1140-1143, 1154) describe current behavior and tell no history |
| BASE-16 / BASE-1 | pass | `signal_group` moved, not copied; `term_config` shared by `Parts::new` and `empty_term`; diff limited to terminal.rs and backpressure.rs |
| USER-21 | pass | no host, account or project name in the new code or tests |
| USER-22 | pass | nothing removed |
| REAL-* | n-o | no screen in this task |

APPROVED TS3
