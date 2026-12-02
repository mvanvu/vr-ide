# Review FR-14: PTY input credit (PROTO 1 → 2)

Reviewer tools: Read, Bash (read-only git/grep, one targeted test through run-heavy.sh), Write (this file), Skill.
Scope: `git -C .claude/worktrees/fr14 show HEAD` (7657cd5). Skills: code-review-checklist, security-review-checklist.
Targeted run: `run-heavy.sh cargo test -p vr-remote --test pty` → 21 passed, 0 failed (3.40 s).

## Findings

[major] crates/vr-remote/tests/pty.rs (new tests ~L48–L267) — two of the three ways the no-deadline credit wait ends have no test
Scenario: the brief and the notes say the wait in `take_input_credit` (session.rs:1203) ends on tab close, program exit or link drop. Only tab close is tested (`closing_a_tab_whose_input_waits_for_credit_ends_the_wait`). No test has the pump waiting with no credit left when (a) the helper answers `Res(PtyExit)` (the slot is removed), or (b) the link drops (`end()` → state leaves Connected). Today the code handles both (the state/slot check plus `input_cv.notify_all()` in `end()` and on Res, with a 250 ms tick behind them). But if a later change dropped either check, the input pump thread would wait forever and the terminal's writer would stay blocked on a full pipe. No test would catch that.
Fix: add two Fake-based cases shaped like the tab-close test. Write 400 KiB, check that `input_bytes == INITIAL_PTY_INPUT_CREDIT`, then (a) `f.res(pty, Ok(PtyExit…))` or (b) drop the fake link. Assert that `writer.join()` returns `Err` within `T`, and that the status is Exited / ConnectionLost.

[minor] crates/vr-remote/src/session.rs:~503 (`deliver` overflow path) — sets `slot.cancelled = true` without `input_cv.notify_all()`
Scenario: an output overflow cancels a PTY stream while its input pump waits for credit. The pump only notices at the next 250 ms tick, not at once. Nothing user-visible beyond a 250 ms delay, and the slot is already cancelled.
Fix: call `self.input_cv.notify_all()` next to the other cancel sites, for consistency.

[minor] $TEAM_WS/02_plan-remote.md (wire contract, P-12 "1 MiB input queue") and 02_threat-model-remote.md SEC-R29 — still describe PROTO 1 and the 1 MiB input queue
Fix (leader): record `InputCredit` (kind 10, s→c, u32, stream ≠ 0), `INITIAL_PTY_INPUT_CREDIT` = 256 KiB, grants ≥ 64 KiB after the PTY write, PROTO 2. Add "client input credit mirrored; a grant above the start or on a non-PTY stream is a violation" to SEC-R29.

### Checked and found correct (no finding)
- Accounting: the client takes `min(want, credit)` before queueing, with no underflow. A grant uses a saturating add and is checked against the starting credit, with no overflow. Helper: `owed` is added only on the run-loop thread, before the send, and subtracted before the grant goes out. So `client credit + in-flight + owed + in-flight grants == 256 KiB`, and a conforming client can never trip `Busy`. The unbatched remainder is < 64 KiB, so the client always keeps > 192 KiB once the program has read: no deadlock.
- Grant after Res: `Outbox::push` returns `Gone` once `finish` removed the stream, and `finish` takes `shared.stream` under the same lock that `grant` uses. A grant can never follow the Res, so no spurious `UnknownStream` on the client.
- Reconnect: `end()` takes every slot. A new session gets new slots with full credit and a new helper connection. Stream ids are per session and never reused (`next_id`). No PTY is re-attached, so no grant carries over.
- Hostile helper: the codec refuses kind 10 on stream 0 and bodies other than 4 bytes. A grant on a non-PTY stream → `UnexpectedInputCredit`; a grant over the start → `OverInputCredit`; an unknown stream → `UnknownStream`. Each grant costs O(1) work and no allocation. Zero-byte grants only wake a waiter that waits again, at the helper's own frame rate. SEC-R7 holds: the grant is not a request.
- Client past credit: the helper's check is `owed + n > INPUT_CREDIT` → `Busy("input past its credit")` + kill ladder. This is tested (`pty_input_past_the_credit_…`, mutation M1).
- UI thread: only `vr-remote-pty-in` (`StreamSender`) and fs Write uploads (pty = false, deadline unchanged) call `push_data`. vr-term `Terminal::write` reserves and returns `InputBacklog` and never blocks. `StreamSender` holds an `Arc<Shared>`, not the `Guard`, so dropping the last session handle still ends the wait. `RemotePty::drop` cancels the stream and notifies, which closes the pipe.
- Handshake: the helper refuses `proto != 2` with `Proto{server:2}` + drop (tested). The client refuses a Welcome with proto 1 (tested). A stale proto-1 helper is replaced by the sha256 install check before launch.
- Golden: client.txt and server.txt change only the proto byte (01→02) in `Req.Hello` and `Res.Welcome`, plus one new `InputCredit` line.

### FR-16 (16-frame PTY inbox) severity
Pre-existing, and FR-14 does not make it worse: InputCredit travels s→c, and the client's frames get larger, not more numerous, because the client takes credit in chunks of up to 64 KiB. The bad case needs the PTY run loop to stall while more than 16 Data/Credit frames arrive. The loop's pushes do not block, so this takes an unusual stall. Impact: the program is ended with `Busy`, which loses a running program, but the connection survives. Rating: **minor / low**, availability only, not exploitable by a third party. Keeping it as a separate queued fix is right; it does not block FR-14.

## Files read
- crates/vr-ide/src/commands/terminal.rs — read (comments only)
- crates/vr-proto/src/frame.rs, lib.rs, limits.rs, msg.rs — read
- crates/vr-proto/tests/codec.rs, golden.rs — read
- crates/vr-proto/tests/golden/client.txt, server.txt — read (byte diff checked)
- crates/vr-remote/src/error.rs, pty.rs, session.rs — read
- crates/vr-remote/tests/pty.rs — read (new tests); tests/session.rs — read
- crates/vr-server/src/dispatch.rs, pty.rs — read
- crates/vr-server/tests/conn.rs — read; tests/pty.rs — read
- Followed contracts: vr-server/src/conn.rs (`Outbox::push`/`finish`, PTY inbox, `on_hello`), vr-remote/src/pty.rs `pump_input`/`RemotePty::drop`, vr-term terminal.rs:585, ssh/install.rs header

## Rule check FR-14
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 18 files, all in vr-proto / vr-server / vr-remote; vr-ide comments only |
| BASE-2 | pass | contract change asked by the board row; PROTO bumped; fail-closed both ways (conn.rs test, session.rs PROTO-1 case) |
| BASE-3 | fail | red/mutation logs exist for the main paths; wait-end on exit and on link drop untested (major finding above) |
| BASE-4 | pass | notes ## Commands; my targeted run 21/21 |
| BASE-9 | pass | hostile peer both sides: UnexpectedInputCredit / OverInputCredit / Busy past credit; codec stream-0 and body-size checks |
| BASE-16 | pass | mirrors the existing output-credit design; reuses `Outbox`, `Slot`, test `Helper`/`Fake` |
| BASE-23 | pass | `Stream::send_data` and `StreamSender::send_data` both go through `push_data(pty)` |
| BASE-47 | pass | `INPUT_QUEUE_MAX` removed with no other reader (grep); `REMOTE_PASTE_MAX` and `END_UNKNOWN` docs updated |
| SEC-R6 | pass | kind 10 bounded (len == 4, stream ≠ 0); unknown stream → violation; no peer-sized allocation |
| SEC-R7 | pass | InputCredit is a grant in the s→c allowed list, not a request (codec allowed-list test) |
| SEC-R21 | pass | output/emulator path untouched; no new s→c content |
| SEC-R29 | pass | client mirrors the helper's input cap (credit ≤ 256 KiB, violation otherwise); helper holds ≤ 256 KiB per PTY input whatever the program does |

CHANGES_REQUESTED

## Fix round 1 re-check
Scope: `git -C .claude/worktrees/fr14 diff HEAD` (uncommitted, on top of 7657cd5): vr-server pty.rs and Cargo.toml, vr-server tests/pty.rs, vr-remote session.rs, vr-remote tests/pty.rs. All read. I did not rerun tests: the developer's r1-crates-run.log and r1-guard.log show exit 0, and the two new vr-remote tests are red under mutation M2.

Earlier findings:
- major (wait-end tests): fixed. `a_program_that_exits_while_its_input_waits_for_credit_ends_the_wait` and `a_link_drop_while_input_waits_for_credit_ends_the_wait` each start with 400 KiB waiting on credit, and `joined_within(T)` must return `Err`. Mutation M2 turns both red.
- minor (deliver overflow notify): fixed at session.rs:506.
- minor (plan / threat-model text): leader's files, still open. It does not block this task.

Questions from the brief:
- **Latency / busy-wait: none.** The 100 ms is only the `poll` timeout. `poll` returns as soon as the master is readable or writable, so typing and output go through with the same latency as before. The loop wakes at most 10 times a second, and only while the PTY is full or empty. A tight spin would need `poll` to report ready while `read`/`write` keeps returning EAGAIN. That does not happen on a Linux PTY master: once the slave closes, read and write fail with EIO, and both loops end on EIO (`Err(_)`). Only the helper's reader and writer read or write the master; the other users (`tcgetpgrp`, `tcsetwinsize`, the `Handle` used for resize and signals) are ioctls, which O_NONBLOCK does not affect.
- **Dropping queued input at close: acceptable.** `input_stop` is set only on the `closing` path: tab closed, Shutdown, or input past the credit. That same path runs `procs::close`, the kill ladder. Input written into a session that is being killed would not reach the user anyway. Writing it could even run commands during the close, so dropping it is the safer choice. SEC-R21 covers output only, and the output path is unchanged: same credit, same data, now non-blocking. A link drop does not set `input_stop`, so queued input is still written during the grace, as before.
- **Stop flag vs. a program that exits on its own: no race.** On a normal exit the stream is taken only after `run()` returns, so `answered` stays false inside the loop and `input_stop` is never set. The writer instead gets EIO once the slave closes, or ends on `done`. `done` is set after `run()` returns, which happens after EOF or `EXIT_DRAIN`, so the reader still drains the final output as before. When the program exits during a close, both flags lead to the same end. Each flag is stored once and read with Acquire.
- Cargo.toml: adds only the rustix `event` feature, which the workspace already compiles for vr-term. No new crate, Cargo.lock unchanged, and no `net` feature (SEC-R4 holds).

New findings: none.

| Rule | Result | Evidence |
|---|---|---|
| BASE-3 | pass | the two wait-end tests plus mutation M2; D1 thread-count test red on 7657cd5 (r1-red-server.log) |
| BASE-8 | pass | feature only, Cargo.lock unchanged |
| SEC-R21 | pass | output path unchanged apart from the non-blocking read |
| SEC-R29 | pass | the helper no longer keeps a writer thread or the master past a closed tab |

APPROVED
