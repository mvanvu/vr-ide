# FR-6 — session bulk send deadline + drain reader on write failure

Worktree: .claude/worktrees/fr6 (branch fr6-task, base master 19df458). Side: be.

## Progress
- read brief, common.md, session.rs, R17/R18 notes, review_R18 last section; R17's fs.rs write_stream (read-only, other worktree) sets the stream deadline before send_data and maps RemoteError::Timeout to TimedOut.
- tests written first: tests/session.rs mod stalled_writes (5 tests), tests/pty.rs an_exit_then_a_full_close_while_credits_are_in_flight_is_reported_as_the_exit; SessionOptions.send_timeout field added alone so they compile; red run started
- red (pre-fix + field only): both send tests hung past 60 s (killed by timeout 300, exit 124); an_answer_read_before_a_write_failure... FAILED; pty full-close test 11/30 FAILED (ConnectionLost vs Exited(0)). Logs qa-artifacts/FR-6/red-session.log, pty-30x-red.log.
- fix in session.rs; green: stalled_writes 5/5; pty full-close 30/30 alone (pty-30x.log). Mutation (purge removed) caught: 1048576 bytes after Cancel (mutation-purge.log). Restores by cp, cmp identical.
- whole-crate runs ×2 + guard started in background
- whole crate ×2 + guard green (logs below). Notes completed; capability line added to $TEAM_STATE/capabilities.md.

## Root causes
(a) `Outbox::push_bulk` waited on the condvar with no time limit while the bulk queue held >= 1 MiB. A helper that stops reading fills the socket, the writer blocks in `write_all`, the queue never drains, and `Stream::send_data` (a save) blocks until the session ends.
(b) `writer_main` called `Shared::end(Dropped)` on the first write error. `end` takes every open slot and fails it `Disconnected` and kills the transport, so an answer already sitting in the socket (an exit sent just before the helper closed both ways) was never handed to its stream: the PTY showed ConnectionLost instead of Exited(0) (11/30 in the new pty test before the fix).

## Fix (crates/vr-remote/src/session.rs)
- `SessionOptions.send_timeout` (default 30 s) and `Shared.send_timeout`.
- Bulk queue entries carry their stream id. `push_bulk(id, frame, deadline) -> Push::{Queued, Closed, TimedOut}` waits with `wait_timeout` until the deadline.
- `push_frame`: on `TimedOut` → `cancel_stream(id)` (Cancel goes out as a control frame) + `Outbox::purge(id)` (drops that stream's queued frames so they do not hold back other streams) → `Err(RemoteError::Timeout)`. The session stays `Connected`.
- Deadline: `Stream::send_data/send_end` use the stream's own deadline when set (fs save sets it before sending), else now + `send_timeout`; `StreamSender::send_data/send_end` (PTY input pump) use now + `send_timeout`.
- `writer_main` on a write error: `out.close()` (nothing more is sent; later sends/opens fail `Disconnected` at once), `wait_end(WRITE_FAIL_GRACE = 1 s)` on a new `Shared.ended` condvar (notified in `end`), then `end(Dropped)`. The reader keeps handling frames and ends the session itself at end of stream; a helper that keeps the link open silently is declared lost after at most 1 s.

## Callers checked
- R17 `crates/vr-remote/src/fs.rs` `write_stream` (read in .claude/worktrees/r17, not edited): sets `st.set_deadline(now + deadline(len))` before `send_data`/`send_end`, maps `send_data` errors through `fail(e, false)` → `doc_err` → `RemoteError::Timeout` ⇒ `io::ErrorKind::TimedOut` (fs.rs:102). A stalled save now reports TimedOut at the save deadline; resend_lost_saves already treats TimedOut as a passing error. No change needed in R17 files.
- `crates/vr-remote/src/pty.rs` `pump_input`: `sender.send_data(..).is_err()` → stops the pump (terminal writes then fail). After 30 s without send-queue room the PTY stream is now cancelled (the output pump gets the Cancelled answer → Exited(END_UNKNOWN), or ConnectionLost if the link dies). Normally the heartbeat stall (15 s without any frame) ends such a session first; the send deadline only bites for a helper that keeps sending but never reads.
- `pump_output` credit: `send_control` fails `Disconnected` during the grace; result is ignored as before.
- No other caller of `send_data`/`send_end`/`sender()` in the workspace (grep over crates/).
- Known limit, not in scope: the writer thread itself can still sit in `write_all` on a helper that never reads; it is released when the heartbeat stall or `close()` kills the transport. Every caller-facing wait is bounded.

## Tests (red first)
| Test | Before fix | After |
|---|---|---|
| tests/session.rs `stalled_writes::a_write_whose_helper_stops_reading_times_out_at_the_stream_deadline` (helper reads the Write request then stops; 16 MiB send, 800 ms stream deadline → Timeout in [0.5 s, 3 s); Cancel sent; no data of the stream after the Cancel; a Stat on another stream answered; session Connected) | hung > 60 s | ok |
| `stalled_writes::a_send_without_a_stream_deadline_gives_up_after_the_session_send_timeout` (StreamSender, send_timeout 500 ms) | hung > 60 s | ok |
| `stalled_writes::default_send_timeout_is_thirty_seconds` | ok (field added first so tests compile) | ok |
| `stalled_writes::an_answer_read_before_a_write_failure_still_reaches_its_stream` (gated transport: reader holds an arrived Res until the write fails; call returns Stat; later open Disconnected; silent helper → Dropped within 3 s of the write failure) | FAILED | ok |
| `stalled_writes::a_write_failure_after_the_helper_closed_ends_the_session_at_once` | ok | ok |
| tests/pty.rs `an_exit_then_a_full_close_while_credits_are_in_flight_is_reported_as_the_exit` (hang_up both halves) ×30 alone | 11/30 FAILED (`left: Some(ConnectionLost) right: Some(Exited(0))`) | 30/30 ok |
Mutation: `sh.out.purge(id)` removed → stalled-write test FAILED "data of the cancelled stream still sent after the Cancel, left: 1048576". Restored with cp, cmp identical (qa-artifacts/FR-6/mutation-purge.log).

## Commands and output (logs in $TEAM_WS/qa-artifacts/FR-6/)
- red: `run-heavy.sh timeout 300 cargo test -p vr-remote --test session stalled_writes` → 2 tests "running for over 60 seconds", 1 FAILED, exit=124 (red-session.log); pty ×30 on the pre-fix copy (pty-30x-red.log).
- green: `cargo test -p vr-remote --test session stalled_writes` → `test result: ok. 5 passed` (green-session.log); pty ×30 → 30 × `ok. 1 passed` (pty-30x.log).
- `run-heavy.sh cargo test -p vr-remote` run 1 (whole-1.log) and run 2 (whole-2.log), both exit=0: lib 54, fetch 21, git 17, install 30, pty 16, search 18, session 50, testkit 6, doc 0 — all passed, 0 failed.
- guard `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → exit=0, "Finished `dev` profile" (guard.log).
- formatting: `rustfmt --edition 2024` on the 3 changed files only.

## Files changed (repo-relative, worktree fr6)
- crates/vr-remote/src/session.rs
- crates/vr-remote/tests/session.rs
- crates/vr-remote/tests/pty.rs

## Reuse
| Need | Reused | Where |
|---|---|---|
| stream cancel on deadline | `Shared::cancel_stream` (same path as the recv deadline) | session.rs push_frame |
| fake helper | existing `Fake`, `connect_with`, `handshake` in tests/session.rs; `Fake`, `connect`, `hang_up` in tests/pty.rs | new tests |
| test transport | `transport::Transport::new` + `Killer::new` (public API) | `stalled_writes::connect_gated` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| SEC-R29 | pass | every caller-facing send wait is bounded: `push_bulk` wait_timeout to the stream deadline or `send_timeout`; write-failure drain bounded by `WRITE_FAIL_GRACE`; tests a_write_whose_helper_stops..., a_send_without_a_stream_deadline..., an_answer_read_before_a_write_failure... (Dropped within 3 s) |
| BASE-1 | pass | `git diff --stat`: only session.rs, tests/session.rs, tests/pty.rs; R17 files untouched; writer-thread limit noted, not fixed |
| BASE-2 | pass | no wire/protocol change; public API adds `SessionOptions.send_timeout`; send errors stay `RemoteError` (Timeout already mapped by callers, fs.rs:102) |
| BASE-3 | pass | red runs before the fix: red-session.log (hang ×2, FAILED ×1), pty-30x-red.log 11/30 FAILED; purge mutation caught |
| BASE-4 | pass | trimmed output above; logs whole-1/2.log, guard.log |
| BASE-5 | pass | crate runs and clippy via run-heavy.sh in a background task; no server/watcher started |
| BASE-6 | pass | English, comments say why (session.rs writer_main, push_frame, purge) |
| BASE-9 | pass | untrusted helper cannot hang the client (SEC-R29); logs carry stream id / error kind only |
| BASE-10 | pass | related set = vr-remote (the brief asks for the whole crate ×2) + guard as written |
| BASE-14 | pass | long runs as background tasks, turn ended, no sleep/Monitor |
| BASE-16 | pass | `## Reuse` table; capability line added |
| BASE-19 | pass | notes created at start, progress lines per step |
| BASE-25 | pass | guard run as written, exit=0 (guard.log) |
| BASE-38 | pass | rustfmt on the 3 changed files only; `cargo fmt --all --check` clean |
| BASE-51 | pass | session.rs copied to qa-artifacts/FR-6/session.rs.fixed before each experiment; restored with cp, `cmp` printed "restored" both times |
| COST-1 | pass | heavy runs through run-heavy.sh |
| COST-3 | pass | no sleep/pgrep polling by the agent |
| COST-8 | pass | edits with Edit / perl -pi; no python heredocs |
| COST-9 | pass | nothing left running: both background tasks completed (bd0d14k66, bi2b0c18p) |
| COST-10 | pass | related set includes tests/pty.rs (uses Stream credit/sender) and tests/session.rs; whole crate run |
| COST-13 | pass | scratch copies/logs only under $TEAM_WS/qa-artifacts/FR-6/ |
| COST-16 | pass | full output in logs, grep-trimmed in context |

n-a: BASE-7, BASE-24 (no commit/staging) · BASE-8 (no dependency) · BASE-11, BASE-13 (own worktree, nothing deleted/stashed) · BASE-12 (no other repository) · BASE-15 (no task needed stopping; both completed) · BASE-17 (no toolchain install) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (new option name follows SessionOptions fields) · BASE-23 (one entry path: Session send API used by fs and pty, both checked) · BASE-26 (no rewrite) · BASE-27, BASE-30 (tests use in-process sockets only) · BASE-28 (own code) · BASE-29, BASE-40, BASE-41 (no browser / outward writes / credentials) · BASE-31 (no containers) · BASE-32 (no decision touched) · BASE-33 (no external system state) · BASE-34 (nothing blocked) · BASE-35 (no USER-n line covers the session layer) · BASE-36 (within app scope) · BASE-37 (defect found by code review/tests, not on a running app; reproduced by fake-helper tests) · BASE-39 (no schema) · BASE-42 (no test-runner settings) · BASE-43 (no access rule) · BASE-44 (no fake data adapter) · BASE-45 (no AC-n named) · BASE-46 (no runtime walk; unit/integration evidence on the final code) · BASE-47 (no displayed value) · BASE-48 (no machine state claimed) · BASE-49 (no external program usage) · BASE-50 (developer, not verifier) · COST-2 (developer role only) · COST-4 (no full-suite run beyond the brief's crate runs) · COST-5, COST-6, COST-7 (no browser/audit/UI) · COST-11 (no e2e) · COST-12, COST-14, COST-22 (leader / CI / worktree cleanup) · COST-15, COST-17 (no goldens) · COST-18 (no doomed run) · COST-19, COST-20, COST-21 (qc items)

Nothing left running. No commit.
DONE FR-6
- quick pass: merged master (R17) into fr6 → a174c45; tests changed first, red shown (qp-red-current.log, qp-red-old.log); fix applied; stalled_writes 5/5 (qp-green.log); whole crate + guard started in background

## Quick pass
Source: review_FR-6.md (APPROVED, 2 minors). Base: master ada0a79 (R17) merged into fr6-task → a174c45 (no conflicts; R17 did not touch the FR-6 files).

### Changes
- Minor 1 (crates/vr-remote/src/session.rs):
  - New `Shared::cancel_and_purge(id)`: under the session lock it marks the slot cancelled and builds the Cancel frame. `Outbox::purge(id, cancel)` then drops `id`'s queued frames and queues the Cancel in one outbox critical section, so the writer can never pop a frame of `id` after its Cancel. `push_frame` calls it on `Push::TimedOut` (it replaces the separate `cancel_stream` + `purge` calls). Lock order is unchanged: session, then outbox.
  - `Stream::check_send` now refuses a stream whose slot is cancelled (`Disconnected`), as `StreamSender::live` already did. This covers `send_data`, `send_end` and `credit`. A stream whose slot is already gone (answered) behaves as before.
- Minor 2 (crates/vr-remote/tests/session.rs): `a_write_failure_after_the_helper_closed_ends_the_session_at_once` is replaced by `a_write_failure_waits_for_the_reader_and_the_helper_close_ends_it_before_the_grace`. The write fails first. The test then asserts that the session does not end within 150 ms, then closes the fake's write half and asserts `Dropped` within 500 ms of the close (well inside the 1 s grace).
- `a_write_whose_helper_stops_reading_times_out_at_the_stream_deadline` now also asserts that `send_data`/`send_end` on the timed-out Stream return `Disconnected`.

### Red / green
- Before the check_send change: stalled-write test FAILED at tests/session.rs:1326 (`send_data(b"late")` was Ok). Log: qa-artifacts/FR-6/qp-red-current.log.
- Rewritten writer-path test on the pre-fix session.rs (qa-artifacts/FR-6/session.rs.field-only): FAILED `left: Ok(Dropped) right: Err(Timeout)`, i.e. the old code ended at the write failure itself (qp-red-old.log). Restored from session.rs.qp-before with cp; cmp printed "restored".
- Ordering (minor 1): the window between two calls cannot be forced from outside. It is closed by construction (one critical section), and the existing assertions (no data of the stream after the Cancel, none left queued) still pass.
- After the fix: `cargo test -p vr-remote --test session stalled_writes` → ok, 5 passed (qp-green.log).

### Runs
- `run-heavy.sh cargo test -p vr-remote` (qp-whole.log) exit=0, all 0 failed: lib 66, fetch 21, fs_conformance 51, git 17, install 30, pty 16, search 18, session 50, testkit 6, doc 0.
- Guard `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` (qp-guard.log) → exit=0, "Finished `dev` profile".
- rustfmt only on session.rs and tests/session.rs.

### Residual (not changed)
A second thread that is already waiting in `push_bulk` for the same stream can still queue a frame after the purge. Only one thread sends per stream today (fs save, PTY input pump), and the helper drops late frames of a cancelled stream (vr-server conn.rs:789).

### Rule compliance (quick pass)
| Rule | Status | Evidence |
|---|---|---|
| SEC-R29 | pass | the bounded send is unchanged; the cancelled stream takes no more data; tests stalled_writes 5/5 |
| BASE-1 | pass | `git diff --stat`: session.rs, tests/session.rs only |
| BASE-3 | pass | qp-red-current.log, qp-red-old.log before the fix; qp-green.log after |
| BASE-4 | pass | trimmed output above |
| BASE-5 | pass | crate tests and clippy via run-heavy.sh in a background task |
| BASE-6 | pass | English why-comments (purge, cancel_and_purge, check_send) |
| BASE-14 | pass | background task, turn ended, no sleep/Monitor |
| BASE-19 | pass | progress line added at the start of the quick pass |
| BASE-25 | pass | guard as written, exit=0 |
| BASE-38 | pass | rustfmt on the 2 changed files only |
| BASE-51 | pass | session.rs copied to qa-artifacts/FR-6/session.rs.qp-before before the old-code run; restored by cp, cmp identical |
| COST-1 | pass | run-heavy.sh for heavy runs |
| COST-9 | pass | background task bi1k26k82 completed; nothing running |
| COST-16 | pass | full logs in qa-artifacts/FR-6/qp-*.log |
n-a: all other BASE/COST IDs, for the same reasons as the main table above (no commit by me other than the merge the leader asked for under D60; no dependency, browser, schema, UI or goldens).

Nothing left running. No commit beyond the D60 merge a174c45.
DONE FR-6
