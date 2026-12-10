# BUG-RPTY Closing a remote terminal tab cancels its server PTY stream at once
Worktree: .worktrees/bug-rpty (branch team/bug-rpty @0f8dce3). Mode: bug (reproduce first). Side: be.

- Files changed: crates/vr-ide/src/commands/terminal/remote.rs (code + unit tests). No other file.
- Tests added (crates/vr-ide/src/commands/terminal/remote.rs, `mod tests`):
  - `remote_terminal_closing_the_tab_drops_the_link_control_when_its_signals_are_lost` — real `Terminal::attach` over the same `attach()` the product uses, a fake server PTY (`Silent`) whose program prints nothing, never ends and loses both signals (HUP, KILL return true and do nothing). Proves: an open tab keeps its program (no drop within 200 ms after the start); dropping the Terminal sends HUP then KILL and then drops the link's control (= `RemotePty::drop`, the stream cancel) within 5 s; output written after the close ends the copy thread without a panic; the control is dropped exactly once.
  - `remote_terminal_closed_while_starting_drops_the_link_without_signals` — path B: the tab closes before the server answers; `carry` drops the link's control at once, sends no signal, drops it once.
- Deviations from the plan: none. The suggested fix (drop the thread's control after `hand_over`) is what was done; to make it testable without a server, `start` was split into `attach()` (pipes + `Deferred` + `Terminal::attach`, returns the thread's `Tab`) and `run()` -> `carry(link, tab, size)` (everything after `spawn_pty`). Behaviour of start, refusal and path B is unchanged.
- Out-of-scope issues noticed: none.

## Root cause
Owners of the link's control (`Arc<RemotePty>`, whose `Drop` cancels the stream so the server runs its HUP/TERM/KILL ladder) after a start:
- the `Deferred` (`st.inner`), owned by the Terminal (`control`, waiter thread, reader `Root::Link`) and by the start thread's `Arc<Deferred>` (closure capture of `start`);
- the start thread's own `inner` clone (`hand_over(inner.clone(), ..)`).
The start thread blocks in `io::copy(from_server, out_w)` for the life of the program. Closing the tab drops every Terminal owner, but the thread's two references stay until that copy ends: only on the server's answer, or when the program next prints (write to the closed tab fails). So a silent program whose HUP and KILL were lost lived on until the connection ended.

## Fix
- `hand_over` takes the link's control by value (no clone kept by the thread).
- After the input thread is running, `carry` drops the thread's `Arc<Deferred>` before the copy. The Terminal is then the last owner: its close drops the `Deferred`, hence the `RemotePty`, hence the cancel, within the close path (bounded by the Terminal's own drop: `KILL_GRACE` x2 + the waiter's 100 ms ask).
- The input-thread failure path signals HUP through the `Deferred` (it forwards to the link) instead of the dropped clone.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| fake PtyControl + pipe harness | capabilities.md (vr-term link.rs, `crates/vr-term/tests/attach.rs` `Fake`), remote.rs `mod tests` `Fake` | integration-test helpers are not reachable from vr-ide unit tests; added a small `Silent` fake beside the existing `Fake` (needs a Drop probe, which `Fake` has not) |
| attach a terminal to pipes + Deferred | remote.rs `start` | extracted to `attach()`, used by `start` and the tests |

## Failure cases
- lifetime leak through Arc clones held by threads -> test remote.rs::tests::remote_terminal_closing_the_tab_drops_the_link_control_when_its_signals_are_lost
- dropping during start (path B) still ends the program -> test remote.rs::tests::remote_terminal_closed_while_starting_drops_the_link_without_signals
- no double cancel or panic on drop -> both tests above (exactly one drop: the channel is `Disconnected` after one message; `carrying.join().unwrap()` proves no panic). `Canceller::cancel` is also idempotent (`slot.cancelled`).
- a write to a closed tab must not crash -> test remote.rs::tests::remote_terminal_closing_the_tab_drops_the_link_control_when_its_signals_are_lost (server output after the close; the copy thread ends)
- tab closes between `hand_over` and `drop(control)` -> n-a for a test (a sub-microsecond window): the Terminal's signals then reach the link, and the thread's `drop(control)` is the last owner, so the cancel happens there.
- an open tab must keep its program (no over-eager drop) -> test ...closing_the_tab_drops_the_link_control_when_its_signals_are_lost (no drop within 200 ms while open)
- refused start (`spawn_pty` error) -> unchanged code path; existing test remote_terminal_deferred_a_refused_start_ends_the_wait

## Tests for the gate (R-steps, run by qc; USER-20: no cargo test was run by the developer)
Target dir for all: CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-RPTY/target, through `$TEAM_BIN/run-heavy.sh`, from the worktree.
- R1 green: `cargo test -p vr-ide --lib -- commands::terminal::remote::tests` -> all 6 tests pass (4 existing + 2 new).
- R2 red proof (BASE-3, BASE-51): `cp crates/vr-ide/src/commands/terminal/remote.rs $TEAM_WS/qa-artifacts/BUG-RPTY/remote.rs.fix`; delete the line `    drop(control);` in `carry` (this restores the old lifetime: the thread holds the control until the copy ends); run `cargo test -p vr-ide --lib -- --exact commands::terminal::remote::tests::remote_terminal_closing_the_tab_drops_the_link_control_when_its_signals_are_lost` -> FAILED with "closing the tab must drop the link's control (stream cancelled) while the program is silent" after ~5 s. Restore: `cp $TEAM_WS/qa-artifacts/BUG-RPTY/remote.rs.fix crates/vr-ide/src/commands/terminal/remote.rs && cmp` both -> identical. Rerun R1 green.
- R3 regression: `cargo test -p vr-ide --test remote_guard` (the real server path: tab close ends the program) -> green as on base.
- R4: `rustfmt --edition 2024 --check crates/vr-ide/src/commands/terminal/remote.rs` -> no output; clippy at the gate as usual.

## Commands run + result (trimmed)
- `rustfmt --edition 2024 crates/vr-ide/src/commands/terminal/remote.rs` -> formatted.
- `cargo check -p vr-ide --all-targets` (run-heavy, CARGO_TARGET_DIR=qa-artifacts/BUG-RPTY/target; queued behind the gate), log qa-artifacts/BUG-RPTY/check.log:
  `Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 09s`, exit=0, no warning or error lines.

## Self-review
- Every owner of the link's control after the start is listed in "Root cause"; after the fix the only ones left are the Terminal's (field, waiter thread, reader root) and the `Deferred` they share. vr-remote's pump threads hold `PtyState`, not `RemotePty`, so they do not keep the stream.
- Path B unchanged in effect: `hand_over` false drops `inner` (now inside `hand_over`, after the lock guard), which is what dropping the link did before.
- `RemotePty::drop` runs once (Arc semantics); `Canceller::cancel` is idempotent and does not block (queues a Cancel). The last drop may now run on the UI thread inside `Terminal::drop` instead of the start thread: cheap (a lock and a queued control frame).
- A refused start still writes into the tab and ends it; `run` only moved the post-start part into `carry`.
- The copy thread still ends on the program's end (EOF) or on a write to the closed tab (EPIPE; SIGPIPE ignored by Rust binaries).
- Tests use a real `Terminal::attach` through the same `attach()` as `start`, so they cover the Terminal's own clones too; not a mock of the ownership graph.
- Not run by me (USER-20): the tests; they are the gate's R-steps above.

## Rule compliance
LIFE (the brief's line, not a pack rule ID here; the LIFE pack covers CRUD record lifecycles): "a resource's lifetime ends with its owner" — pass: the tab is the last owner of the link's control; its close cancels the stream whatever signals were lost (test ...closing_the_tab_drops_the_link_control_when_its_signals_are_lost).

| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | R2 red proof (delete `drop(control);` -> the new test fails), R1 green; run at the gate per USER-20 |
| BASE-11 | pass | no checkout/restore/stash/switch used |
| BASE-19 | pass | notes created before the first change |
| BASE-25 | n-a | no guard run per task under USER-20; the gate runs it |
| BASE-38 | pass | rustfmt only on crates/vr-ide/src/commands/terminal/remote.rs |
| BASE-51 | pass | base copy qa-artifacts/BUG-RPTY/remote.rs.base taken before editing; red-proof mutation is restored by cp + cmp (R2) |
| BASE-54 | pass | target dir and logs only under qa-artifacts/BUG-RPTY/ |
| COST-5 | pass | nothing left running (the one run-heavy check finished, exit 0) |
| COST-26 | pass | only the related unit tests and remote_guard listed for the gate |
| COST-31 | pass | ## Failure cases written before the code |
| USER-13 "vr-ide code is the primary decision maker." | pass | ending the remote program on tab close is done by code (ownership), nothing relies on a person or model |
| USER-20 "Rust builds never run in parallel and never per task." | pass | (amended: one queued compile check per task) one `cargo check -p vr-ide --all-targets` through run-heavy; tests listed as R-steps |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no such names in code, tests or notes |

## Quick pass 1
Reviewer minor: renamed `pipe_error` to `io_error` in crates/vr-ide/src/commands/terminal/remote.rs (definition and 3 callers); no behaviour change. rustfmt run on that file; one `cargo check -p vr-ide --all-targets` through run-heavy finished ok.
Rules BASE-38, USER-20, USER-21 hold as in the table above.
