# Review FR-16: PTY inbox bounded by bytes (code + security)

Reviewer: opus. Diff: `git -C .claude/worktrees/fr16 show HEAD` (3dcd694). Targeted run: `cargo test -p vr-server --lib inbox` (via run-heavy.sh): 4 passed.

## Files read
- crates/vr-server/src/inbox.rs: read (whole file)
- crates/vr-server/src/conn.rs: read (diff, plus `on_input` 830-900 for context)
- crates/vr-server/src/dispatch.rs: read
- crates/vr-server/src/lib.rs: read
- crates/vr-server/src/limits.rs: read
- crates/vr-server/tests/pty.rs: read
- Callee/caller context only: pty.rs `run` (608-680), `write_loop` / `grant` (765-825); fs_write.rs `receive` (340-370)

## Verification of the brief's points
- **Credit vs data order (FR-14).** `Inbound::Credit` is the client's *output* credit. It goes into `shared.credit` and only lets the helper send more output. The FR-14 input accounting (`owed`, grant after the PTY write in `write_loop`) never reads it. Handing output credit over earlier only releases output the client has already allowed. Safe.
- **Joined chunks vs the `owed` check (pty.rs:642).** For a conforming client, inbox bytes + `owed` stay at or below INPUT_CREDIT, so `owed + chunk` stays at or below INPUT_CREDIT however the frames are merged. The run loop's Busy "input past its credit" therefore fires exactly when it did before.
- **No loss or duplication.** `extend` and `drain(..n)` happen under one mutex and keep FIFO order. A chunk is at most MAX_DATA. End is handed on only once the deque is empty, and `end_taken` makes it one-shot. Empty Data is dropped, which is the same as before: a zero-length write did nothing.
- **u64 credit.** `saturating_add`, then split into u32 pieces. No overflow.
- **Condvar.** `push` changes state under the lock and calls `notify_one` after the unlock. The single receiver checks every condition under the lock before it waits, and it loops on spurious wakeups. `Sender::drop` notifies too. No missed wakeup and no deadlock. The sender never waits, so `Receiver::drop` needs no notify.
- **Busy past the cap.** On Full, `on_input` sets `*tx = None` and replies `Busy("input queue full")`. The updated conn test covers it: 4 x 64 KiB fit, then 1 more byte gets Busy.
- **Disconnected.** Returned after the queue drains and the sender is dropped. Every later call returns it again, the same as `mpsc`. pty.rs sets `input = None` on the first one.
- **fs_write / pty.rs.** Not changed. `Input::recv_timeout` has the same signature and semantics. Write still uses its `mpsc` channel plus its budget reservation.
- **FR-15 overlap.** `git merge-tree fr15-task fr16-task` shows one conflict: the `crate::limits::{...}` import in conn.rs. FR-15 adds `WRITE_WAIT` and FR-16 removes `INBOX_FRAMES`. Resolution: keep `WRITE_WAIT` and drop `INBOX_FRAMES`. No hunk touches the save-wait code, and limits.rs merges on its own.
- **No helper rebuild / e2e.** Acceptable. The wire is unchanged (no vr-proto diff), and vr-remote merges pipe reads into frames of up to 64 KiB, so e2e flows do not reach the changed path. The real-helper test in tests/pty.rs already covers it. The leader must rebuild the helper before the e2e at merge.

## Findings

[minor] crates/vr-server/src/inbox.rs:72: the deque's buffer can reach about 2 x INBOX_BYTES, but the docs say "at most 256 KiB"
Scenario: Push 192 KiB, so cap = 192 KiB. The handler drains 64 KiB, leaving len 128 KiB, and the capacity is kept because the deque is not empty. Push 128 KiB: 256 KiB is needed, and amortized growth gives cap = max(2 x 192, 256) = 384 KiB. The worst case is just under 512 KiB per PTY, so about 8 MiB over MAX_STREAMS = 16 PTYs. That is still bounded, and still less than the old 16 x 1 MiB frame bound, so memory does not grow without limit. But limits.rs:17 and the notes ("<= 256 KiB of bytes per PTY stream") overstate the bound.
Fix: before `extend`, grow with a cap: `let need = len + d.len(); if need > cap { s.data.reserve_exact(need.max(cap * 2).min(INBOX_BYTES) - len); }`. This keeps growth amortized and caps the buffer at INBOX_BYTES. The other option is to correct the doc to "< 2 x INBOX_BYTES".

Security: no finding. A flood of Credit or empty frames takes O(1) memory, and so does Data after End, which is now dropped at the push instead of using up a frame slot. Byte floods still get Busy. No new server-to-client message and no output path change (SEC-R21).

Note, not a finding: Data after End is now ignored silently. Before, it reached the run loop, which dropped it at the dead writer, so nothing changes for the user.

## Rule check FR-16
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to vr-server: inbox.rs, conn.rs PTY path, dispatch.rs Input, limits.rs, lib.rs, tests/pty.rs |
| BASE-2 | pass | no vr-proto change; Busy codes and InputCredit unchanged |
| BASE-3 | pass | red logs cited for both new tests; mutation M1 kills the inbox tests |
| BASE-4 | pass | notes carry trimmed command output and log paths |
| BASE-9 | pass | flood past the cap gets Busy (conn test, tests/pty.rs past-credit); Credit and empty-frame floods take O(1) memory (inbox test with 10,000 x u32::MAX credit) |
| BASE-10 / COST-4 | pass | related tests plus one whole-crate run; the search.rs timing failure is outside the diff (no stream or inbox on that path) |
| BASE-15 | pass | no kill commands in notes or tests |
| BASE-16 | pass | no per-stream byte queue existed (Out lanes do a different job) |
| BASE-23 | pass | both entry paths tested: conn loop unit test and the real helper over stdio |
| BASE-24 | pass | committed by the leader flow; the developer did not commit |
| BASE-47 | pass | `INBOX_FRAMES` readers: only conn.rs, all updated; `Deref` users call only `recv_timeout` |
| BASE-50 | pass | reviewer stayed read-only; only the allowed targeted test was run |
| SEC-R21 | pass | output, emulator and title paths untouched; only client-to-helper input buffering changed |
| COST-1 / COST-11 | pass | heavy run via run-heavy.sh; no e2e rebuild, with a sound reason (above) |

APPROVED

## Quick pass re-check
Scope: `git -C .claude/worktrees/fr16 diff HEAD` (uncommitted, on top of 3dcd694), only crates/vr-server/src/inbox.rs. Read in full.
- Fixed: the earlier minor at inbox.rs:72. Growth happens only when `need > capacity`, and the target is `need.max(cap*2).min(INBOX_BYTES)`. The Full check runs first, so `need <= INBOX_BYTES` and `target >= need > cap >= len`. `target - len` therefore cannot underflow and is at least `d.len()`. After `reserve_exact`, capacity is at least `need`, so `extend` does not reallocate. The buffer stays at or below INBOX_BYTES.
- Nothing new is broken. Tiny frames still grow the buffer by doubling, so there is no copy-per-push cost. Push order, the Full result and the free-on-empty in `recv_timeout` are unchanged.
- Test: `inbox_buffer_never_grows_past_its_bound_across_pushes_and_partial_drains` covers the reviewer's case plus 200 odd-sized rounds. The developer reports it fails at 393216 without the cap. Its loop arithmetic cannot underflow, because the inner count is `room - n.min(room)`.

APPROVED
