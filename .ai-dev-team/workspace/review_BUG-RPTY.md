# Review BUG-RPTY — Closing a remote terminal tab cancels its server PTY stream at once

Scope: `git -C .worktrees/bug-rpty diff 0f8dce3 1636deb` (crates/vr-ide/src/commands/terminal/remote.rs only). Mode: code + concurrency/lifetime.

## Findings

[minor] crates/vr-ide/src/commands/terminal/remote.rs:88 — a thread-spawn failure goes through `pipe_error`
Scenario: `std::thread::Builder::spawn` fails → mapped by a helper named for pipes. The result is the same `TermError::Pty(msg)` as before, so nothing changes for the user; only the name is misleading.
Fix: rename it to something like `io_error` (or `local_error`).

No blocker or major findings. Checked against the brief's failure cases:
- Arc clones held by threads: after `hand_over` the only owners of `Arc<Deferred>` (and so of the `Arc<RemotePty>` in `st.inner`) are the Terminal's `control` field, the waiter thread's `waiter_control` and the reader's `Root::Link`. The input thread captures only `from_tab`/`to_server`, and `hand_over` takes `inner` by value. The Terminal's drop stops the waiter (100 ms ask, then `waiter_stop`) and the reader (wake). Its last owner then drops `RemotePty`, which calls `Canceller::cancel`.
- Every handle is freed after the cancel. The server answers `Res(Cancelled)`, then `pump_output` gets `Err(Cancelled)`, ends the state and drops `out`. The vr-ide copy thread then reads EOF and drops `out_w`. Closing `in_w` gives the input thread EOF, and `pump_input` sends the end. Dropping `cmds` ends `control_worker`. A lost link ends the pump through the `on_state` path.
- Drop on the UI thread: `cancel_stream` takes only a session lock and `push_control`, so it never blocks. Watchers are called outside `sh.st`. No lock order involves `Deferred`, because the `Deferred` is dropped with no guard held. This path could already happen before the fix (a program that ended before its tab closed).
- Double cancel or signal: `RemotePty::drop` runs once (Arc), and `cancel_stream` is idempotent (`slot.cancelled`). The `fed.is_err()` path sends one HUP through `Deferred`, as before.
- Output after close: the copy gets EPIPE, because Rust binaries ignore SIGPIPE. It ends without a panic, and the test covers this.
- Refusal and path B are unchanged. In `run`'s Err branch the text is written, then `end(status)` is called, then `tab` is dropped. `hand_over` false drops `inner` after the guard, because parameters drop after locals.
- A close racing `hand_over`/`drop(control)`: if the close comes before `hand_over`, it sets `end` and `hand_over` refuses. If it comes after, the signals go through to the link, and the thread's `drop(control)` becomes the last owner and cancels. Both are correct. The `n-a` for a test is justified.

BASE-3: R2 removes `drop(control);`. The thread's `Arc<Deferred>` then keeps `Silent` until the copy ends, and the copy ends only after `late output` is written, which comes after the 5 s `dropped` assertion. So the test really goes red at that assertion.

## Files read
- crates/vr-ide/src/commands/terminal/remote.rs (whole file, worktree)
- crates/vr-term/src/terminal.rs (`Terminal` fields, `attach`, `kill`, `signal_group`, `Drop`, `link_wait_loop`, `JOIN_WAIT`/`KILL_GRACE`)
- crates/vr-remote/src/pty.rs (`PtyState`, `RemotePty` + `Drop`, `spawn_pty`, `wait_started`, `pump_output`, `pump_input`, `control_worker`)
- crates/vr-remote/src/session.rs (`send_control`, `push_control`, `cancel_stream`, `Res`/`Evt`/`Data`/`End` on cancelled slots, `Canceller`, watcher dispatch)
- crates/vr-server/src/procs.rs (ladder constants and `close`), crates/vr-server/src/pty.rs (cancel → `procs::close`, grep only)
- $TEAM_WS/04_dev_BUG-RPTY.md, $TEAM_WS/04_dev_NGF3.md ("How a remote terminal ends today")

## Rule check BUG-RPTY
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | R2 (delete `drop(control);`) leaves `Silent` held by the copy thread past the 5 s `recv_timeout` at remote.rs test `..._when_its_signals_are_lost`, so the test goes red. With the fix it is green. qc runs it. |
| LIFE | pass | remote.rs:187 `drop(control)` leaves the Terminal as the last owner. Its drop cancels the stream whatever signals were lost. The pump, copy, input and control threads and their pipes all end after the cancel. Start, refusal (`run` Err) and path B (`hand_over` false) behave the same. |
| USER-13 | pass | The program ends through Arc ownership in code (`RemotePty::drop` → cancel → server ladder). Nothing depends on a signal arriving or on anyone noticing. |
| USER-21 | pass | The diff, comments and test data name no project, host, key, account or company. |

## Re-review round 1 (diff 1636deb..012f698)
- [minor] remote.rs:88 `pipe_error` naming: fixed. The helper is renamed to `io_error`, and its body (`StartError::Term(TermError::Pty(e.to_string()))`) is unchanged. All 3 callers were updated: the thread spawn in `start` and the two `std::io::pipe()` calls in `attach`. No `pipe_error` is left in the file.
- Behaviour: none changed. The diff is a rename in one file, 4 lines each way, and touches no logic, test or comment. Nothing new was introduced.

APPROVED
