# Review FR-6 — bounded bulk send + reader drains after a write failure

Mode: code + security review. Scope: `git -C .claude/worktrees/fr6 show HEAD` (ac3f7a9).

Tools I had: Read, Bash (only commands that change nothing), Write (this report only), Skill. I ran no test suites. The developer's logs in `qa-artifacts/FR-6/` show: guard exit=0; the whole crate passed twice (lib 54, fetch 21, git 17, install 30, pty 16, search 18, session 50, testkit 6); before the fix the PTY test failed 11 of 30 runs and the two send tests hung; after it, 5/5 pass.

## Files read
- crates/vr-remote/src/session.rs — read (diff, plus the code it touches: `end`, `cancel_stream`, `open`, `recv_inner`, `check_send`, `StreamSender::live`, `reader_main`, `demux`, `heartbeat_main`)
- crates/vr-remote/tests/session.rs — read
- crates/vr-remote/tests/pty.rs — read
- Followed outside the diff: crates/vr-server/src/conn.rs:789 (the server ignores late frames), crates/vr-server/src/pty.rs:12,622 (PTY input queue; when it is full the server answers `Busy` and its reader never blocks)

## Verification of the brief's points
- **Lost wakeups.** `push_bulk` checks its condition in a loop, under the lock, with `wait_timeout`. It is woken by `pop` (bulk pop), `purge`, `close` and `push_*`, and it handles spurious wakeups. `wait_end` uses `wait_timeout_while`, and `end` notifies while it holds `st`. No wakeup is lost.
- **Purge.** It drops only frames whose id is `id`. Stream ids only go up (`next_id`, never reused). It recomputes `bulk_bytes` exactly and notifies waiters. Other streams' frames and the control queue (credit, Ping, Cancel) are untouched. PTY credit belongs to the server→client direction, so purge cannot affect it. A mutation test (purge removed) is caught.
- **Cancel ordering.** Holds in the test, because there the writer is stuck in `write_all`. In general it is not strict; see minor finding 1. The effect is harmless.
- **Deadline choice.** `Stream::send_data/send_end` use the stream's deadline, else now + `send_timeout`. `StreamSender` uses now + `send_timeout` per call. Right: a save is bounded by its save deadline, and PTY input by 30 s without room in the queue. The PTY change is acceptable. The server never blocks its frame reader on PTY input: it answers `Busy` at 1 MiB, see vr-server pty.rs:622. So the 30 s cancel only fires when the helper's whole reader has stopped while its output threads still send frames. Before this change the input pump hung forever in that case.
- **Write-failure path.**
  - `out.close()` makes queued and later sends/opens fail with `Disconnected` at once. Waiting `push_bulk` callers wake up, and `open` removes its slot.
  - `wait_end(1 s)` holds no outbox lock.
  - At EOF the reader ends the session itself; the writer's later `end(Dropped)` does nothing, so the session is never ended twice and the watchers run once.
  - If the reader is blocked on a silent link, the writer's `end` after 1 s calls `killer.kill()`, which wakes the reader. No deadlock and no hang.
  - Cost: for up to 1 s, `state()` still says `Connected` while sends fail. Acceptable.
- **Forced-order test.** It really forces the order. `GatedReader` holds a chunk it has already read until `write_failed_at` is set, plus 200 ms. The writer's grace is 1 s, so the answer is handled after the write failure and inside the grace. Before the fix, `end(Dropped)` on the write failure failed the slot, which is the red run.
- **Known limit.** The writer can sit in `write_all` until the heartbeat stall or `close()` kills the transport. Acceptable: every wait a caller sees is bounded, and the transport kill releases the writer.

## Findings

[minor] crates/vr-remote/src/session.rs:1126-1127 — Cancel is queued before the purge, so a stream's data queued before the timeout can still go out after its Cancel
Scenario: on a link that is slow but still being read, the writer returns from `write_all` between `cancel_stream(id)` and `purge(id)`. It pops the Cancel (control goes first), then pops one more queued Data frame of `id`, which reaches the wire after the Cancel. Also, `Stream::check_send` (line 1016) does not check `slot.cancelled`, so calling `send_data` again on a Stream that timed out still queues data. Nothing a user can see: the server ignores late frames of a cancelled stream (vr-server conn.rs:789).
Fix: call `purge(id)` before `cancel_stream(id)`, or do both under the outbox lock. Optionally make `check_send` return `Disconnected` (or `Cancelled`) once the slot is cancelled, as `StreamSender::live` already does.

[minor] crates/vr-remote/tests/session.rs:1500 — `a_write_failure_after_the_helper_closed_ends_the_session_at_once` was green before the fix and does not exercise the writer path
Scenario: the fake shuts its write half, so the reader reaches EOF and calls `end(Dropped)` whether or not a write ever failed. The test cannot tell whether the grace delays an already-closed link. It only guards that the reader still ends the session on EOF.
Fix: keep it as a guard, but rename it (for example `a_helper_that_closed_ends_the_session_without_the_grace`), or let the write fail first and shut the fake afterwards.

## Rule check FR-6
| Rule | Result | Evidence |
|---|---|---|
| SEC-R29 | pass | The client-side send queue is capped (BULK_QUEUE_MAX), and every wait for room is now bounded: `push_bulk` uses `wait_timeout` until the stream deadline or `send_timeout` (session.rs push_bulk/push_frame). The write-failure drain is bounded by WRITE_FAIL_GRACE. Tests: stalled-write Timeout in [0.5 s, 3 s) with the session still Connected; StreamSender gives up at 500 ms; Dropped ≤ 3 s after a silent write failure. |
| BASE-1 | pass | The diff touches only session.rs and the two test files. |
| BASE-2 | pass | No wire change. The only public addition is `SessionOptions.send_timeout`, which defaults in `new`. Clippy over the workspace passes (guard.log). |
| BASE-3 | pass | red-session.log (2 hangs, 1 FAILED) and pty-30x-red.log (11 FAILED / 19 ok) come from the code before the fix; the purge mutation is caught. |
| BASE-6 | pass | Comments are in English and say why. |
| BASE-9 | pass | A hostile or stuck helper can no longer hang a save or the PTY input pump. Logs carry only the stream id and the error kind. |
| BASE-16 | pass | Reuses `cancel_stream` (the same path as the recv deadline) and the existing test fakes. |
| BASE-22 | pass | The field name and doc follow the other `SessionOptions` fields. |
| BASE-25 | pass | guard.log: fmt check plus workspace clippy, exit=0. |
| BASE-38 | pass | rustfmt was run only on the 3 changed files (notes); `fmt --all --check` is clean. |

Neither finding blocks: both are minor and change nothing a user can see.

APPROVED

## FR-6 quick-pass re-check

Scope: `git -C .claude/worktrees/fr6 show HEAD` (1df1e87; base a174c45 = master with R17 merged in). I read only this round's diff, plus the callers of `credit`, `send_data` and `send_end`.

### Files read
- crates/vr-remote/src/session.rs — read
- crates/vr-remote/tests/session.rs — read
- Followed outside the diff (callers only): crates/vr-remote/src/pty.rs:409 and 450-454; crates/vr-remote/src/fs.rs:776-789 (R17 `write_stream`); crates/vr-server/src/pty.rs:645

### Minor 1 — fixed
- **`cancel_and_purge`.** Under the session lock it marks the slot cancelled and encodes the Cancel. `Outbox::purge(id, cancel)` then drops `id`'s queued frames and pushes the Cancel inside one outbox critical section. The writer's `pop` takes the same outbox lock, so it cannot pop a frame of `id` that was queued before the Cancel and send it after the Cancel.
- **Lock order.** Session then outbox. `open`, `cancel_stream` and `credit` use the same order. No path takes the outbox lock and then the session lock: `push_bulk` and `pop` touch only the outbox, and `end` releases the session lock before `out.close()`. No deadlock.
- **Already cancelled or answered.** Purge still runs and no second Cancel is sent. Correct.
- **Residual.** A second thread already waiting in `push_bulk` on the same stream can still queue a frame after the purge. Today only one thread sends per stream, and the server drops late frames (conn.rs:789). Acceptable.

### Minor 1b — `check_send` refuses a cancelled stream
- **Remote cancel.** The server never sends Cancel; it answers `Res`, which removes the slot. `is_some_and(cancelled)` is then false, so `send_end` after an answer behaves as before. A legitimate send is not broken.
- **Only local cancels are refused:** the recv deadline, `Stream::drop`, `Canceller`, overflow, and the send timeout. The one fs caller (fs.rs:787-789) stops at the first error. `StreamSender::live` already refused cancelled streams.
- **Credit.** `credit` on a cancelled PTY stream now fails before it grants anything. pty.rs:409 ignores the result. The server can never exceed the credit it was granted, so the client-side `slot.credit` check (session.rs:583) stays consistent. The server handles Cancel in its control loop whether or not credit was granted (vr-server pty.rs:645). Output that was already in flight for the cancelled slot is still within the old credit. No breakage.
- **Locking.** `check_send` takes only the session lock. Same order as above.

### Minor 2 — fixed
`a_write_failure_waits_for_the_reader_and_the_helper_close_ends_it_before_the_grace` now exercises the writer path:
1. The write fails first (it waits on `write_failed_at`).
2. The test asserts that the session does not end within 150 ms.
3. Only then does the fake close, and `Dropped` must follow within 500 ms.

Red on the code before the fix, from qp-red-old.log: `left: Ok(Dropped)` at tests/session.rs:1523. The new `send_data`/`send_end` → `Disconnected` assertions were red before the `check_send` change: qp-red-current.log fails at tests/session.rs:1326.

### Evidence (logs, not rerun)
- qp-green.log: stalled_writes 5 passed.
- qp-whole.log: 10 result lines ok, 0 FAILED (fs_conformance 51 included).
- qp-guard.log: exit=0.

No new findings.

## Rule check FR-6
| Rule | Result | Evidence |
|---|---|---|
| SEC-R29 | pass | Bounded send unchanged. A timed-out stream takes no more data (check_send, tests/session.rs:1326 asserts). Purge and Cancel happen in one step. |
| BASE-1 | pass | This round's diff touches only session.rs and tests/session.rs. |
| BASE-2 | pass | No wire or public API change. `check_send` returns the existing `Disconnected`, the same error `StreamSender` returns. |
| BASE-3 | pass | qp-red-current.log and qp-red-old.log fail before the fix; qp-green.log passes after. |
| BASE-6 | pass | Comments are in English and say why (purge, cancel_and_purge, check_send). |
| BASE-9 | pass | No new input path; logs carry only the stream id. |
| BASE-25 | pass | qp-guard.log: fmt check plus workspace clippy, exit=0. |
| BASE-38 | pass | rustfmt was run only on the 2 changed files (notes); the fmt check is clean. |

APPROVED
