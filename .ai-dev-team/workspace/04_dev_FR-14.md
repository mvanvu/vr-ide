# FR-14 Server PTY input credit (repeated large pastes into a program that reads nothing)
Worktree: .claude/worktrees/fr14 (branch fr14-task). Side: be (vr-proto, vr-server, vr-remote; vr-ide comment only).

## Progress
- read: R24 deviation 3 / review_R24 residual, SEC-R21, SEC-R29, FR-6 notes, vr-server pty.rs/conn.rs/dispatch.rs, vr-proto frame/msg, vr-remote session.rs/pty.rs, vr-term write cap, vr-ide paste().
- design: new s→c frame kind InputCredit (10, u32 LE) on PTY streams; initial input credit 256 KiB; helper returns credit after the bytes are written to the PTY; client waits for credit (no deadline while the stream lives); PROTO 1 → 2.
- vr-proto: Kind::InputCredit = 10 (s→c, u32, stream ≠ 0), ServerMsg::InputCredit, INITIAL_PTY_INPUT_CREDIT = 256 KiB, PROTO 2; codec + golden tests updated (golden diff = Hello/Welcome proto byte 01→02 + new InputCredit line). vr-proto tests green.
- vr-server: pty.rs input credit (owed counter ≤ INPUT_CREDIT, writer grants written bytes in 64 KiB batches), dispatch.rs Stream::input_credit. Tests: pty_repeated_large_pastes_into_a_program_that_reads_nothing_wait_and_it_lives, pty_input_credit_comes_back_as_the_program_reads_it, renamed pty_input_past_the_credit_ends_the_stream_busy_and_closes_the_session, conn_a_proto_1_client_without_input_credit_is_refused. Green. Red vs HEAD pty.rs: credit_comes_back FAILED (qa-artifacts/FR-14/red-old-server.log). Mutation M1 (grant on receipt): noread test + past-credit test FAILED (mutation-M1.log); restored, cmp ok.
- vr-remote: session.rs input credit per PTY slot (take_input_credit waits on input_cv, no deadline while the stream lives; outbox deadline re-taken after each credit wait), dispatch of InputCredit with Violation::UnexpectedInputCredit / OverInputCredit; StreamSender knows pty. Tests added (fake helper: pty_input_waits_for_the_helpers_input_credit_instead_of_failing, closing_a_tab_whose_input_waits_for_credit_ends_the_wait, input_credit_past_what_was_sent_or_on_a_stream_without_input_closes_the_session; in-process: repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives, typing_into_a_server_program_that_reads_echoes_each_key_quickly). Green.
- vr-ide: comment-only change at commands/terminal.rs REMOTE_PASTE_MAX and paste().
- red on HEAD copy (git archive HEAD → qa-artifacts/FR-14/head): first attempt shared the worktree target dir and cargo reused mismatched units — discarded; touched all changed files to force a clean rebuild; rerun with its own target dir.
- red (clean, own target dir): HEAD client + HEAD helper with the new in-process test → `repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives` FAILED, status `Some(Exited(-1))` after 1302528 bytes taken (qa-artifacts/FR-14/red-old-client-server.log; test copy with byte counter: head_tests_pty.instrumented.rs). Scratch tree and its 998 MB target dir deleted.
- whole vr-proto + vr-server + vr-remote once via run-heavy: all green (crates-run.log). Client PROTO-1 welcome case added to session.rs and run. vr-ide `--lib remote_terminal`: 25 passed. Guard: exit 0.

## Summary
- Files changed:
  - crates/vr-proto/src/frame.rs, msg.rs, limits.rs, lib.rs (wire: `Kind::InputCredit = 10`, `ServerMsg::InputCredit { stream, bytes }`, `INITIAL_PTY_INPUT_CREDIT = 262_144`, `PROTO` 1 → 2)
  - crates/vr-proto/tests/codec.rs, golden.rs, golden/client.txt, golden/server.txt
  - crates/vr-server/src/pty.rs (input credit: `INPUT_CREDIT`, `INPUT_GRANT_BATCH` = 64 KiB, owed counter, `grant`), crates/vr-server/src/dispatch.rs (`Stream::input_credit`)
  - crates/vr-server/tests/pty.rs, crates/vr-server/tests/conn.rs
  - crates/vr-remote/src/session.rs (per-slot `input_credit`, `input_cv`, `take_input_credit`, InputCredit dispatch), error.rs (2 Violation variants), pty.rs (docs only)
  - crates/vr-remote/tests/pty.rs, crates/vr-remote/tests/session.rs
  - crates/vr-ide/src/commands/terminal.rs (comments only, at `REMOTE_PASTE_MAX` and `paste()`)
- Tests added: vr-server `pty_repeated_large_pastes_into_a_program_that_reads_nothing_wait_and_it_lives`, `pty_input_credit_comes_back_as_the_program_reads_it`, `conn_a_proto_1_client_without_input_credit_is_refused`; renamed `pty_input_overflow_…` → `pty_input_past_the_credit_ends_the_stream_busy_and_closes_the_session`. vr-remote `pty_input_waits_for_the_helpers_input_credit_instead_of_failing`, `closing_a_tab_whose_input_waits_for_credit_ends_the_wait`, `input_credit_past_what_was_sent_or_on_a_stream_without_input_closes_the_session`, `repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives`, `typing_into_a_server_program_that_reads_echoes_each_key_quickly`; PROTO-1 welcome case in `welcome_must_carry_the_exact_protocol_and_server_version`. vr-proto: InputCredit direction, body size, stream 0, round-trip, golden.

## Design
- Wire (PROTO 2): new s→c frame `InputCredit` (kind 10, body u32 LE, stream ≠ 0). A PTY stream starts with 256 KiB of input credit on both sides. The client deducts before it queues a Data frame and waits when it has none. The helper keeps `owed` (received and not yet granted back) ≤ 256 KiB; its writer grants written bytes back in batches of ≥ 64 KiB (so typing costs no grant per key; the client always keeps ≥ 192 KiB while the program reads). Input past the credit is still `Busy` + session close (a client that breaks the contract).
- Version: `PROTO` 1 → 2. Old/new pairs fail closed at the hello: helper refuses proto 1 (`conn_a_proto_1_client_without_input_credit_is_refused`), client refuses a proto-1 welcome (session.rs case). An old client that skipped the hello check would see kind 10 as `UnknownKind` and close (codec `unknown_kinds_are_refused` keeps 11/12 as unknown).
- Client wait: `take_input_credit` has no deadline while the stream lives. It ends on cancel (tab closed), answer, or the session leaving Connected (condvar + 250 ms tick). The outbox deadline is taken again after each credit wait, so time spent waiting on a slow program does not count against the link. Write uploads keep one deadline for the whole send, as before.
- vr-ide: no code change. When the pump waits, the 64 KiB pipe fills, then vr-term's 1 MiB input queue; `Terminal::write` never blocks and returns `InputBacklog`, which `send()` shows as the existing "terminal.error" notice. That is the same path as a local program that reads nothing, so the UI thread never hangs. `REMOTE_PASTE_MAX` (256 KiB per paste) is kept; only its comments changed.
- Hostile server (SEC-R6 mirror): a grant on a non-PTY stream → `Violation::UnexpectedInputCredit`. A grant that would raise the credit above its start → `Violation::OverInputCredit`. Both close the session.

## New states
- Client PTY sender waiting for credit: on tab close/cancel → wakes and returns `Disconnected`, the pump closes its pipe and the terminal's blocked write fails (`closing_a_tab_whose_input_waits_for_credit_ends_the_wait`, in-process test end). On link drop → `end()` notifies and returns Disconnected. On program exit/answer → Res notifies and the slot is gone. A second paste just queues behind it in the pipe / vr-term queue. A call that never returns does not apply: no remote call is made while waiting.
- Helper writer blocked on a program that reads nothing: no grants. On Cancel the kill ladder runs, the write gets EIO and the thread ends (noread test ends with Cancel + `wait_none`).

## Commands (trimmed)
- `cargo test -p vr-proto` → codec 33 passed, golden 4 passed (after one `VR_PROTO_BLESS=1` bless; diff = proto byte in Req.Hello/Res.Welcome + new InputCredit line)
- red vs HEAD server pty.rs (`git show HEAD:…` copy, restored + cmp): `pty_input_credit_comes_back_as_the_program_reads_it … FAILED` (red-old-server.log)
- mutation M1 (grant on receipt): `pty_repeated_large_pastes… FAILED`, `pty_input_past_the_credit… FAILED` (mutation-M1.log); restored, `cmp` ok
- red HEAD client+helper: `repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives … FAILED` — `the program was ended`, status `Some(Exited(-1))` (red-old-client-server.log)
- `run-heavy.sh cargo test -p vr-proto -p vr-server -p vr-remote -j 4` → every binary `ok` (vr-remote pty 21 passed, session 50 passed; vr-server pty 15 passed, conn 30 passed; …) — crates-run.log
- `cargo test -p vr-remote --test session -- welcome_must_carry` → 1 passed (after adding the PROTO-1 case)
- `cargo test -p vr-ide --lib remote_terminal` → 25 passed
- guard, as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile … guard exit 0` (guard.log)

## Deviations
1. The vr-server noread test sends 5 pastes, not 4, through a client that follows the credit. In this kernel, 4 × 255 KiB minus what the PTY buffers stays under the old 1 MiB queue, so the old bug did not show with 4. The in-process vr-remote test also uses 5 pastes and raw mode (a canonical tty with -echo drops an unread line past 4 KiB instead of holding it).
2. Server-side red for the noread test is a mutation (M1), not HEAD: a conforming client never goes past the credit, so HEAD's helper keeps it alive. HEAD fails the read-back test, and the end-to-end red (HEAD client + helper) fails the in-process test.

## Out of scope noticed
- conn.rs PTY inbox is 16 frames regardless of size: a burst of > 16 tiny Data/Credit frames faster than the PTY loop drains could still end the stream `Busy`. vr-remote's pump coalesces pipe reads up to 64 KiB, so this did not show in tests.
- Plan/threat-model text (02_plan-remote.md wire contract, P-12 "1 MiB input queue") should record PROTO 2 / InputCredit — leader's files, not edited.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| pacing of PTY input | FR-6 notes, vr-remote session.rs (output `Credit`, outbox deadline), vr-server pty.rs output credit | mirrored the existing output-credit design in reverse (initial credit + batched grants, client deducts before queueing); reused `Outbox::push_bulk` deadline and `Slot` |
| server test client | vr-server tests/pty.rs `Helper` | extended with `grant`, `paced_pastes`, `ping` |
| client fake / in-process server | vr-remote tests/pty.rs `Fake`, `testkit::remote` | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = vr-proto, vr-server, vr-remote (+ tests) and vr-ide comments only (`git diff --stat`: 18 files); no R30 e2e_* file touched |
| BASE-2 | pass | contract change is the task's ask (board row: input credit per stream in vr-proto); version bumped, fail-closed proven (conn_a_proto_1…, session.rs PROTO-1 case) |
| BASE-3 | pass | red: red-old-server.log, red-old-client-server.log, mutation-M1.log; proto tests updated alongside the wire change |
| BASE-4 | pass | ## Commands (trimmed) |
| BASE-5 | pass | crate suites and red builds through run-heavy.sh |
| BASE-6 | pass | code, comments and notes in English |
| BASE-9 | pass | hostile-peer checks both sides: OverInputCredit/UnexpectedInputCredit (client), Busy past credit (helper); test input_credit_past_what_was_sent… |
| BASE-10 | pass | related tests + three crates once, as the brief asked; vr-ide only `remote_terminal` filter |
| BASE-11 | pass | no checkout/stash/reset; HEAD via `git show`/`git archive` into qa-artifacts, restores by cp + cmp |
| BASE-14 | pass | long runs as background tasks, turn ended each time, no sleep/Monitor |
| BASE-15 | pass | no kill commands; test helpers end with their handles |
| BASE-16 | pass | ## Reuse |
| BASE-19 | pass | notes created before the first change; progress lines per step |
| BASE-22 | pass | test names follow neighbours (`pty_…` in vr-server, sentence names in vr-remote) |
| BASE-23 | pass | both entry paths: `Stream::send_data` and `StreamSender::send_data` go through `push_data(pty)`; tested via pump (StreamSender) and fake |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard as written, last: exit 0 (guard.log) |
| BASE-38 | pass | rustfmt only on the changed files |
| BASE-44 | pass | fake helper sends InputCredit and bad grants (new fake modes in tests) |
| BASE-46 | pass | crate runs and guard on the final code (only a test comment changed after the crate run; guard ran after it) |
| BASE-47 | pass | readers of the old cap: `INPUT_QUEUE_MAX` removed (grep: no users), `REMOTE_PASTE_MAX` comments, vr-remote END_UNKNOWN doc and test comment updated |
| BASE-51 | pass | experiments from copies in qa-artifacts/FR-14 (pty.fixed.rs; HEAD via git show); `cmp` ok after each |
| COST-1 | pass | heavy runs through run-heavy.sh |
| COST-3 | pass | no polling loops; background tasks + notification |
| COST-4 | pass | each crate suite once |
| COST-5 | pass | scratch HEAD tree + 998 MB target removed |
| COST-8 | pass | edits by Edit tool and perl -pi; no python heredocs |
| COST-9 | pass | nothing left running (all background tasks completed; no servers) |
| COST-10 | pass | related set: tests naming pty/session/conn (vr-server tests/pty.rs, conn.rs; vr-remote tests/pty.rs, session.rs) inside the whole-crate runs; vr-ide remote_terminal for REMOTE_PASTE_MAX |
| COST-13 | pass | scripts/logs under qa-artifacts/FR-14 |
| COST-15 | pass | proto golden blessed once after the wire code was final |
| COST-16 | pass | logs in qa-artifacts, only summary lines read |
| SEC-R21 | pass | output path untouched (vr-term emulator rules unchanged); input credit adds no s→c request or content: InputCredit is a u32 grant on a client-opened PTY stream, allowed list reviewed in codec `server_to_client_messages_are_answers_and_stream_events_only`; hostile grants close the session |

n-a: BASE-7 (no commit asked) · BASE-8, BASE-28 (no dependency change) · BASE-12 (no other repo) · BASE-13, BASE-31 (no shared env/containers) · BASE-17, BASE-27, BASE-30 (no toolchain install, no shared data written) · BASE-18 (no sub-agents) · BASE-20 (only `INPUT_QUEUE_MAX` removed, grep shows no other reader) · BASE-21, BASE-41 (no secrets/credentials) · BASE-26 (no rewrite) · BASE-29, BASE-40 (no browser, no outward writes) · BASE-32 (no decision touched) · BASE-33 (local Linux target as profile) · BASE-34 (nothing blocked) · BASE-35 (user rules: English in repo kept) · BASE-36 (no app scope) · BASE-37 (no live-app repro; reproduced in tests with real helper) · BASE-39 (no schema) · BASE-42 (no test-runner settings) · BASE-43 (no access fix) · BASE-45 (criteria from the board row) · BASE-48 (no state read-back step) · BASE-49 (no usage probe) · BASE-50 (not a verifier) · COST-2 (developer role only) · COST-6 (no audit) · COST-7 (no browser/page checks) · COST-11 (no e2e spec) · COST-12 (no network requests) · COST-14 (no CI) · COST-17 (no images) · COST-18 (no doomed run) · COST-19, COST-20 (single check set) · COST-21 (no failure to classify) · COST-22 (leader: worktree target cleared after merge)

## Fix round 1
- start: on top of 7657cd5; items D1 (writer thread blocked after cancel), review major (Res/drop wait tests), review minor (deliver overflow notify).
- D1 red: new vr-server test `pty_closing_a_tab_whose_input_waits_ends_every_thread_of_that_pty` FAILED on 7657cd5 code: `threads 5 -> 6 after the tab closed` (qa-artifacts/FR-14/r1-red-server.log).
- D1 fix: crates/vr-server/src/pty.rs — the master is set O_NONBLOCK in `spawn` (only the helper uses it). Reader and writer wait in `ready()` (poll with a 100 ms tick and a stop check) on EAGAIN. New `Shared.input_stop` is set when the session starts closing; the writer stops on `input_stop` or `done`, even with the PTY full, so it releases its handle on the master. crates/vr-server/Cargo.toml: rustix feature `event` added (the workspace already builds it for vr-term; no new crate, Cargo.lock unchanged). Green: vr-server pty 16 passed (r1-green-server.log).
- review major: vr-remote `a_program_that_exits_while_its_input_waits_for_credit_ends_the_wait` and `a_link_drop_while_input_waits_for_credit_ends_the_wait` (Fake, 400 KiB, `joined_within(T)` is Err). Green (r1-remote.log). Mutation M2 (credit wait ignores a missing slot / dropped session): both FAILED and the tab-close test hung (r1-mutation-M2.log); restored from r1-session.fixed.rs, cmp ok.
- review minor: session.rs `deliver` overflow branch now calls `input_cv.notify_all()`.
- QC harness: run2.sh → scen1 `threads 2 -> 2`, scen2 `threads 2 -> 2`; run3.sh (SCEN=2) `threads 2 -> 2`; all `ok` (qc/harness-scen1.log, harness-scen2.log, harness-scen2b.log).
- whole vr-proto + vr-server + vr-remote via run-heavy: exit 0, every binary ok (vr-server pty 16, vr-remote pty 23, session 50, …) (r1-crates-run.log).
- guard, as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → guard exit 0 (r1-guard.log).

### Findings
| Finding | Reply | Evidence |
|---|---|---|
| QC D1 writer thread left blocked after tab close | fixed | non-blocking master + `input_stop`; test pty_closing_a_tab_whose_input_waits_ends_every_thread_of_that_pty red→green; QC harness threads 2 -> 2 (3 runs) |
| review major: Res / link-drop wait ends untested | fixed | a_program_that_exits_while_its_input_waits_for_credit_ends_the_wait, a_link_drop_while_input_waits_for_credit_ends_the_wait; M2 red |
| review minor: deliver overflow without notify | fixed | session.rs deliver: `self.input_cv.notify_all()` after setting `cancelled` |

### New states (round 1)
- PTY reader/writer waiting in `ready()` on the non-blocking master:
  - tab close / Shutdown / input past credit → `input_stop`, the writer ends within 100 ms;
  - program exit → `done`, both end;
  - link drop → the reader stops (`lost` / `!reading`); the writer keeps writing queued input while the program lives through the grace, as before;
  - poll error → the loop ends (input dropped; the stream's own end follows).
- Queued input at close is dropped rather than written to a closing session.

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round diff: vr-server pty.rs, Cargo.toml (feature), tests/pty.rs; vr-remote session.rs, tests/pty.rs |
| BASE-3 | pass | r1-red-server.log (red before the fix), r1-mutation-M2.log |
| BASE-4 | pass | trimmed outputs above |
| BASE-5 | pass | crate runs through run-heavy.sh |
| BASE-8 | pass | no new crate; only the rustix feature `event`, which the workspace already compiles (vr-term, vr-ide); Cargo.lock unchanged |
| BASE-10 | pass | related tests, then the three crates once as asked |
| BASE-11 | pass | experiments from copies (r1-pty.before.rs, r1-session.fixed.rs), cmp ok |
| BASE-14 | pass | long runs in background, turns ended |
| BASE-19 | pass | "## Fix round 1" written before the first change |
| BASE-24 | pass | no stage/commit |
| BASE-25 | pass | guard exit 0, last |
| BASE-38 | pass | rustfmt on changed files only |
| BASE-46 | pass | crate runs and guard on the final code |
| BASE-51 | pass | M2 restored, cmp `same` |
| COST-9 | pass | nothing left running |
| COST-10 | pass | vr-server tests/pty.rs and vr-remote tests/pty.rs (both name pty), whole crates |
| SEC-R21 | pass | output path unchanged apart from the non-blocking read (same data, same credit); vr-server pty 16 passed, including pty_output_waits_for_credit |
