# FR-16 PTY inbox bounded by bytes, not frames
Worktree: .claude/worktrees/fr16 (branch fr16-task, from master 4629173 with FR-14). Side: be (vr-server).

## Progress
- start: notes created before any change.
- read: FR-14 notes + review (FR-16 severity), conn.rs on_input/start/InputRule, dispatch.rs Input, pty.rs run loop (owed check), fs_write receive, limits.rs.
- design: replace the 16-frame sync_channel of a PTY stream by a byte-bounded inbox (new crates/vr-server/src/inbox.rs): Data frames joined into one byte queue (cap INBOX_BYTES = the 256 KiB input credit), Credit frames into one sum, End a flag. Write uploads keep their mpsc channel. `Input::recv_timeout` serves both, so pty.rs and fs_write.rs are unchanged.
- red (conn.rs unit): conn_pty_input_in_many_tiny_frames_within_the_credit_is_never_busy FAILED `left: Res { stream: 2, res: Err(Busy("input queue full")) } right: Pong(1)` (qa-artifacts/FR-16/red-conn.log).
- red (real helper): pty_a_burst_of_tiny_input_frames_within_the_credit_reaches_a_slow_reader_in_order FAILED `the program was ended after 0 bytes: Err(Busy("input queue full"))` (qa-artifacts/FR-16/red-pty.log). New fake-agent mode `slowcat` (raw, sleeps 1 s, then cat).
- code: crates/vr-server/src/inbox.rs (new), lib.rs (`mod inbox;`), limits.rs (`INBOX_FRAMES` → `INBOX_BYTES`), dispatch.rs (`Input` holds `InputRx::{Channel, Pty}` with an inherent `recv_timeout`; `Deref` removed), conn.rs (PTY rule uses `inbox::Sender`, push errors map as before). Existing conn overflow test changed to a byte flood (4 × 64 KiB fit, 1 byte more → Busy).
- green: conn_pty_input* + inbox_* 6 passed (green-unit.log); tests/pty.rs tiny-frames + credit/past-credit/noread 4 passed (green-pty.log).
- mutation M1 (cap off by one + credit never handed on): 4 FAILED (mutation-M1.log); restored from inbox.fixed.rs, cmp ok.
- whole vr-server via run-heavy: started in background (crate-run.log).
- whole vr-server via run-heavy: every binary ok except `tests/search.rs` `search_regex_over_the_size_limit_is_an_error_not_a_hang` (timing assert `started.elapsed() < 10s`, load avg 23). Rerun of search + watch once: same search test failed, watch 13 ok (crate-rerun.log). Alone it passes in 0.36 s. not mine: crates/vr-server/tests/search.rs — `assertion failed: started.elapsed() < Duration::from_secs(10)` (search::search called directly; no stream, no inbox).
- e2e helper rebuild: not triggered. vr-remote merges pipe reads into frames of up to 64 KiB, so no flow the e2e tests drive changes; only a burst of >16 tiny frames behaves differently.

## Summary
- Files changed:
  - crates/vr-server/src/inbox.rs (new: byte-bounded PTY inbox + 4 unit tests)
  - crates/vr-server/src/lib.rs (`mod inbox;`)
  - crates/vr-server/src/limits.rs (`INBOX_FRAMES = 16` → `INBOX_BYTES = INITIAL_PTY_INPUT_CREDIT` = 256 KiB)
  - crates/vr-server/src/dispatch.rs (`Input { rx: InputRx }`, `InputRx::{Channel, Pty}`, inherent `Input::recv_timeout`; `Deref<Target = Receiver>` removed; `Stream::new` takes `Option<InputRx>`)
  - crates/vr-server/src/conn.rs (PTY inbox path only — hunks below)
  - crates/vr-server/tests/pty.rs (fake-agent mode `slowcat`, new test)
- Tests added: conn.rs `conn_pty_input_in_many_tiny_frames_within_the_credit_is_never_busy` (4096 one-byte Data + 1025 Credit + an empty Data, handler stalled → no Busy, bytes in order, credit sum 3072); tests/pty.rs `pty_a_burst_of_tiny_input_frames_within_the_credit_reaches_a_slow_reader_in_order` (real helper, 4096 one-byte frames in one write, program sleeps 1 s then cats in raw mode → all bytes back in order, no answer); inbox.rs `inbox_joins_tiny_frames_and_keeps_the_byte_order`, `inbox_holds_exactly_its_bytes_and_hands_them_on_in_frame_sized_chunks`, `inbox_push_fails_gone_once_the_handler_dropped_its_end`, `inbox_receive_wakes_on_a_push_from_another_thread`. Changed: `conn_pty_input_reaches_the_handler_and_overflow_ends_the_stream_busy` now floods by bytes (4 × 64 KiB fit, then 1 byte → Busy "input queue full").

## Design
- Root cause: `mpsc::sync_channel(INBOX_FRAMES = 16)` bounded a PTY stream's queue by frame count, while the PTY input credit (PROTO 2) bounds the client by bytes. Any stall of the PTY loop longer than 16 frames (tiny Data, or Credit frames) ended the stream with Busy although the client kept its credit.
- Fix: the PTY inbox joins Data into one `VecDeque<u8>` capped at `INBOX_BYTES` (= the whole input credit; inbox bytes ≤ sent − granted ≤ credit for a conforming client, so it is never reached), Credit frames into one `u64` sum, End into a flag. Handed on as Credit first (output only), then the bytes in order in chunks ≤ `MAX_DATA`, then End once, then `Disconnected` after the sender is dropped. Data after End is dropped (the handler drops it too: its writer is gone at End). Empty Data is dropped.
- Memory per PTY stream: deque capacity ≤ `INBOX_BYTES` (256 KiB; growth is capped before `extend`, quick pass), freed after a paste once empty and on receiver drop, plus O(1) for Credit/End — independent of frame count. Over 16 PTYs: ≤ 4 MiB (the 16 × 1 MiB frame bound before).
- Flood: more than 256 KiB queued → `PushError::Full` → stream answered `Busy("input queue full")`, as before; the PTY loop's own `owed` check (`Busy("input past its credit")`) is unchanged. `tests/pty.rs pty_input_past_the_credit_…` still green.
- Write uploads keep their `mpsc::channel` + input-budget reservation; `fs_write.rs` and `pty.rs` are unchanged (`Input::recv_timeout` has the same signature as the channel's).

## conn.rs hunks (for the merge with FR-15)
All outside the drop/shutdown save-wait (~line 715):
1. `use` lines 14, 24–28: drop `TrySendError`; add `InputRx` to the dispatch import; add `use crate::inbox::{self, PushError};`; drop `INBOX_FRAMES` from the limits import (rustfmt rewrapped those two lines).
2. `enum InputRule` doc + variant (old 497–498): `Pty(Option<inbox::Sender>)`.
3. `on_input` PTY arm (old 845–852): `inbox.push(item)` with `PushError::Full` / `PushError::Gone` replacing `TrySendError::Full(_)` / `Disconnected(_)`.
4. `start` (old 981–982, 1012): `inbox::pair()` + `InputRx::Pty(rx)`; Write gets `InputRx::Channel(rx)`.
5. tests: overflow test body (old 1241–1253), new test inserted before `fn pty_req()` (old 1265).

## Commands (trimmed)
- red: `cargo test -p vr-server --lib conn_pty_input` → `conn_pty_input_in_many_tiny_frames… FAILED  left: Res { stream: 2, res: Err(Busy("input queue full")) } right: Pong(1)` (red-conn.log)
- red: `cargo test -p vr-server --test pty tiny_input_frames` → `the program was ended after 0 bytes: Err(Busy("input queue full"))` (red-pty.log)
- green: `cargo test -p vr-server --lib -- conn_pty_input inbox_` → 6 passed (green-unit.log)
- green: `cargo test -p vr-server --test pty -- tiny_input_frames input_past_the_credit input_credit_comes_back repeated_large_pastes` → 4 passed (green-pty.log)
- mutation M1: 4 FAILED; restored, `cmp` ok (mutation-M1.log)
- `run-heavy.sh cargo test -p vr-server -j 4` → lib 68, conn 30, drop 3, fs_read 19, fs_write 27, git 18, pty 17, roots_e2e 5 ok; search 14/15 (not mine, above); watch 13 ok in the rerun (crate-run.log, crate-rerun.log)

## Deviations
- dispatch.rs, limits.rs, lib.rs and a new inbox.rs are touched besides conn.rs: the handler side of the inbox has to receive from the new type, and `INBOX_FRAMES` is the limit being replaced. pty.rs / fs_write.rs unchanged.

## Out of scope noticed
- tests/search.rs `search_regex_over_the_size_limit_is_an_error_not_a_hang` uses a 10 s wall-clock bound that fails under heavy machine load (load avg 23) and passes alone in 0.36 s.
- Plan P-12 text ("16 frames / 1 MiB input queue") should say the PTY inbox is bounded by the 256 KiB input credit — leader's file, not edited.

## New states
- Inbox with bytes queued when the handler ends (program exit, Busy, cancel): the receiver drop marks it gone and frees the bytes; the next push returns Gone and the loop drops the sender (as `Disconnected` before). Covered by `inbox_push_fails_gone_once_the_handler_dropped_its_end`.
- Inbox full: the stream is cancelled and answered Busy, the sender is dropped, the handler drains what is queued and sees Disconnected (conn overflow test).
- Connection drop / Shutdown: the stream entry (and the sender) go away → `Disconnected` after the queue drains; the PTY loop closes on cancel as before. Poisoned lock: recovered (`PoisonError::into_inner`), no panic path in non-test code.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| byte-bounded queue | capabilities.md, `grep -rn "VecDeque\|Condvar" crates/vr-server/src` | nothing per-stream fits (Out's queues are connection lanes with lanes/caps of their own); new small `inbox.rs` |
| slow-reading PTY program | tests/pty.rs FAKE_AGENT modes | added `slowcat` beside `noread` / `drain` |
| test client | conn.rs `T`, tests/pty.rs `Helper` | reused (`next_msg`, `ping`, `backlog`) |
- final: guard first run failed (`unused import: INBOX_BYTES` in conn.rs, used by tests only) → import dropped, test names `crate::limits::INBOX_BYTES`; conn_* + inbox_* 27 passed (green-unit-final.log); guard, as written, last: `Finished dev profile … guard exit 0` (guard.log).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff only crates/vr-server (src conn/dispatch/limits/lib, new inbox.rs, tests/pty.rs); conn.rs touched only on the PTY inbox path (## conn.rs hunks) |
| BASE-2 | pass | no wire/plan contract changed: PROTO 2, InputCredit, Busy codes unchanged; only the helper's internal queue bound |
| BASE-3 | pass | red first on both new tests (red-conn.log, red-pty.log); inbox tests proven by mutation M1 (mutation-M1.log) |
| BASE-4 | pass | ## Commands (trimmed), logs in qa-artifacts/FR-16 |
| BASE-5 | pass | crate run via run-heavy.sh |
| BASE-6 | pass | code, comments, notes in English |
| BASE-9 | pass | hostile client: flood by bytes still Busy (conn overflow test, pty past-credit test); credit/empty-frame floods take O(1) memory (inbox_holds_exactly…) |
| BASE-10 | pass | related tests + vr-server whole once, as the brief asked |
| BASE-11 | pass | no checkout/stash/reset; HEAD red taken before the change |
| BASE-14 | pass | crate run as background task, turn ended, no sleep/Monitor |
| BASE-15 | pass | no kill commands; test helpers shut down their helpers |
| BASE-16 | pass | ## Reuse |
| BASE-19 | pass | notes created before the first change; progress line per step |
| BASE-22 | pass | test names follow neighbours (`conn_…`, `pty_…`, module-prefixed `inbox_…`) |
| BASE-23 | pass | both entry paths of the inbox: conn loop (unit `T`) and real helper over stdio (tests/pty.rs) |
| BASE-24 | pass | no git add/commit (`git status`: unstaged M + ?? inbox.rs) |
| BASE-25 | pass | guard as written, last: exit 0 (guard.log) |
| BASE-38 | pass | rustfmt only on the changed files |
| BASE-44 | pass | fake agent got the case being fixed: `slowcat` mode (slow reader) |
| BASE-46 | pass | after the last code change (import only) conn_*/inbox_* rerun 27 passed, guard after it |
| BASE-47 | pass | readers of `INBOX_FRAMES`: `grep -rn INBOX_FRAMES crates` → only conn.rs (import, doc, test) — all updated; `Input` Deref users: fs_write.rs/pty.rs/conn tests call only `recv_timeout`, now inherent |
| BASE-51 | pass | mutation from copy qa-artifacts/FR-16/inbox.fixed.rs, restored, `cmp` ok; originals saved as *.orig |
| COST-1 | pass | heavy run via run-heavy.sh |
| COST-3 | pass | no polling loops |
| COST-4 | pass | vr-server whole once (+ one rerun of the failing file per rule 6) |
| COST-8 | pass | Edit tool and perl -pi; no python heredocs |
| COST-9 | pass | nothing left running: background task completed; no servers |
| COST-10 | pass | related set: conn.rs unit tests, tests/pty.rs, tests/conn.rs, tests/fs_write.rs (Input users) inside the crate run |
| COST-13 | pass | logs and copies under qa-artifacts/FR-16 |
| COST-16 | pass | logs read by grep summary lines |
| COST-21 | pass | search.rs failure classified `not mine` (timing under load, passes alone) |
| SEC-R21 | pass | output path and terminal emulation untouched; the change only bounds client→helper PTY input by bytes; no new s→c message (`git diff` has no vr-proto change) |

n-a: BASE-7 (no commit asked) · BASE-8, BASE-28 (no dependency change; Cargo.toml untouched) · BASE-12 (no other repo) · BASE-13, BASE-31 (no shared env/containers) · BASE-17, BASE-27, BASE-30 (no install, no shared data) · BASE-18 (no sub-agents) · BASE-20 (only `INBOX_FRAMES` removed; grep shows no other reader) · BASE-21, BASE-41 (no secrets) · BASE-26 (no rewrite) · BASE-29, BASE-40 (no browser, no outward writes) · BASE-32 (no decision touched) · BASE-33 (local Linux target) · BASE-34 (nothing blocked) · BASE-35 (repo text in English per user rules) · BASE-36 (no app scope) · BASE-37 (no live-app repro; reproduced on the real helper binary) · BASE-39 (no schema) · BASE-42 (no runner settings) · BASE-43 (no access fix) · BASE-45 (criteria from the board row) · BASE-48 (no state read-back) · BASE-49 (no usage probe) · BASE-50 (not a verifier) · COST-2 (developer only) · COST-5 (no scratch trees) · COST-6 (no audit) · COST-7 (no browser) · COST-11 (no e2e spec; helper rebuild not triggered, see progress) · COST-12 (no network) · COST-14 (no CI) · COST-15 (no golden) · COST-17 (no images) · COST-18 (no doomed run) · COST-19, COST-20 (single check set) · COST-22 (leader: worktree target after merge)
- quick pass: start (reviewer minor: deque may grow to ~2× INBOX_BYTES).

## Quick pass
- Reviewer minor (inbox.rs:72, deque could grow to ~2× INBOX_BYTES): fixed. `Sender::push` now grows the deque itself before `extend`: `reserve_exact(need.max(cap * 2).min(INBOX_BYTES) - len)` when `need > capacity`, so capacity never passes `INBOX_BYTES` (need ≤ INBOX_BYTES is checked first). Design memory line updated.
- Test added: inbox.rs `inbox_buffer_never_grows_past_its_bound_across_pushes_and_partial_drains` (the 192 KiB / drain 64 KiB / 128 KiB case, then 200 rounds of partial drains with odd and tiny pushes filling to the bound; asserts capacity ≤ INBOX_BYTES each time).
- red (cap disabled from copy inbox.qp.fixed.rs): `… FAILED  capacity 393216` (qp-red.log); restored, `cmp` ok.
- green: `cargo test -p vr-server --lib -- inbox_ conn_` → 28 passed (qp-green.log).
- whole vr-server via run-heavy (`--no-fail-fast`): exit 0 — lib 69, conn 30, drop 3, fs_read 19, fs_write 27, git 18, pty 17, roots_e2e 5, search 15 (the earlier timing failure did not recur at lower load), watch 13 (qp-crate-run.log).
- guard, as written, last: `Finished dev profile` guard exit 0 (qp-guard.log). Compliance rows unchanged (BASE-3: qp-red.log; BASE-25: qp-guard.log; BASE-51: inbox.qp.fixed.rs + cmp ok).
