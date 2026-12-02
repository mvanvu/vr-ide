# R6 vr-remote core: Transport, pipe transport, Session, Remote facade, errors

Worktree: `/home/rainy/DEV/vr-ide/.claude/worktrees/agent-afc21ee6dc15573ca`, branch `worktree-agent-afc21ee6dc15573ca` (base 28e538d). Nothing staged or committed.

## Progress
- 13:41 started; worktree HEAD was b90dac5 (older than the brief's base) → `git merge --ff-only 28e538d` on the own worktree branch (fast-forward, no commit, clean tree) so R1–R4 are present. Read board row R6, plan `### Wire`, `### vr-remote (client)`, `## Proxy review`, threat model SEC-R5/6/7/10/26/29, spec AC-R13/AC-R22, decisions D32–D50, R2 notes (vr-proto API), builds.rs (ConnectError), BASE §3 + COST list.
- 13:58 red: `crates/vr-remote/tests/session.rs` written first (tests in `mod session`); `run-heavy.sh cargo test -p vr-remote --test session` → exit 101, does not compile: unresolved `vr_remote::error`, `session::{Session, Stream, Item, SessionOptions, SessionState, STREAM_QUEUE_MAX}`, `remote::{Remote, LinkState, FailReason, HostInfo, RemoteEvent}`, `transport::{pipe, PipePeer}` (`qa-artifacts/R6/red.log`).
- 14:02 code: `error.rs`, `transport.rs`, `remote.rs`, `session.rs`; ConnectError moved out of `builds.rs` (re-exported there); `lib.rs` gains `pub mod error`.
- 14:05 first green run: 35/38 — fixed (a) source-scan hit "File::" in a doc comment of error.rs (reworded), (b) EOF tail missed the bytes the MarkerScanner holds back as a partial marker → reader keeps its own raw 4 KiB tail, (c) test bug (stream dropped before its answer → correct Cancel); then (d) U+2028/U+2029 not made visible by `vr_git::sanitize_line` → error.rs wrapper adds them. 38/38.
- 14:08 clippy `-p vr-remote --all-targets` (2 test type-complexity fixes) clean; rustfmt on own files; mutation red proofs M1/M2 + restore with cp/cmp.
- 14:10 verify column, builds lib tests, related-tests; 14:11 guard as written green. capabilities.md gained a vr-remote core section.
- resume (after usage-limit stop): no code change since 14:11; `git merge-base --is-ancestor 842717c HEAD` → exit 1 (base 28e538d is stale; reported to the leader for the master merge). Re-ran `run-heavy.sh cargo test -p vr-remote session` → `38 passed; 0 failed` (`qa-artifacts/R6/resume-verify.log`), `cargo fmt --all --check` → exit 0. testkit still not buildable: the worktree vr-server has no `serve`/`ServeOptions` (R5 is uncommitted in the main tree).

## Files changed
- `crates/vr-remote/src/error.rs` (new) — `ConnectError` (moved from builds.rs; adds `StartGarbage { details }`, `Proto { server }`, `Timeout(Step)`, `Ssh { code, tail }`, `Protocol(Violation)`), `Step`, `Violation`, `RemoteError`, `server_text`, `details`.
- `crates/vr-remote/src/transport.rs` — `Transport`, `Killer`, `pipe()` / `PipePeer`.
- `crates/vr-remote/src/session.rs` — `Session`, `SessionOptions`, `SessionState`, `Stream`, `Item`, `fresh_nonce`, caps.
- `crates/vr-remote/src/remote.rs` — `Remote`, `HostInfo`, `LinkState`, `FailReason`, `RemoteEvent`.
- `crates/vr-remote/src/builds.rs` — enum removed, `pub use crate::error::ConnectError;` (all builds.rs code and tests unchanged otherwise).
- `crates/vr-remote/src/lib.rs` — `pub mod error;`.
- `crates/vr-remote/tests/session.rs` (new) — 38 tests in `mod session` (so `cargo test -p vr-remote session` selects them).
- `.ai-dev-team/capabilities.md` — vr-remote core section (team file).

## Design as built
### Transport
`Transport::new(reader, writer, Killer)`: any byte pair plus a kill that must wake a blocked read (R14: kill the ssh process group). `transport::pipe()` is the in-process pair: an anonymous `UnixStream::pair()` (never bound or listening) instead of two OS pipes, because `shutdown(Both)` from any thread wakes a blocked read — which the stall/violation kill needs. `PipePeer.{reader, writer}` is the helper side (the testkit will hand it to `vr_server::serve`).

### Handshake (SEC-R5, SEC-R7)
`Session::start(transport, opts)`: fresh nonce (rustix getrandom) → the `VRC1 <nonce>` line is the first and only thing queued; reader thread runs `MarkerScanner` (64 KiB cap) and keeps its own raw 4 KiB tail; start waits ≤ `start_timeout` (default 15 s). Outcomes: >64 KiB → `StartGarbage { details }`; EOF/error → `Ssh { code: None, tail }`; nothing → `Timeout(Starting)`; each kills the transport. After the marker: `Hello { PROTO, CLIENT }` on stream 1 (D50), and `Welcome.proto == PROTO && Welcome.server == opts.expect_server` exactly, else `Proto { server }`; `Err(Proto)` → `Proto`; any other answer/event/frame → `Protocol(Violation)`. `details` / `tail` are sanitized (vr-git line filter + U+2028/2029, CR stripped per line, 16 KiB cap) and never part of `Display`.

### Demux and shapes (SEC-R6, SEC-R7)
One reader thread decodes with `FrameDecoder(Side::Server)` + `ServerMsg::from_frame` and applies each frame under the session lock with an exhaustive match (no catch-all, source-scanned). Each stream records the request kind (`Op`) it was opened for:
| Frame | Allowed only when |
|---|---|
| `Res` | stream open; the variant answers that request (`answer_fits`: Welcome↔Hello, Root↔OpenRoot, Ok↔CloseRoot/Create/Rename/Copy/Watch/WatchSet/PtyResize/PtySignal/Shutdown, Dir↔List/Browse, …; `Deleted`/`Probes`/`Found` with exactly the asked count) |
| `Evt` | DirBatch↔List/Browse, Fs↔Watch, SearchBatch↔Search, Files↔FileList, PtyStarted/PtyFg↔PtyOpen |
| `Data` | Read (≤ min(max, 16 MiB) in total), GitRun (≤ max_output), PtyOpen (≤ granted credit, initial 262144); never after `End` |
| `End` | only on those three, once |
| `Pong` | value answers an outstanding ping (> last pong, ≤ last ping) |
Anything else — and any frame/decode/bound error from vr-proto — is a `Violation` (ids and kinds only, never peer bytes): state `Violated`, transport killed, every stream fails `Disconnected`. Late frames of a stream this client cancelled are dropped; its `Res` closes it. The server has no way to start anything on the client: there is no server→client request kind and the session only hands typed items to the code that opened the stream; no local file, process, clipboard, URL or setting is touched (source scan bans `std::fs`, `File::`, `OpenOptions`, `Command`; fuzz test checks no child process appears).

### Requests, streams, deadlines, cancel, credit
`open(req)` checks state, the caps, encodes (bounds checked before anything is sent → `Invalid`), registers the slot and queues the `Req` under the lock so ids reach the wire rising (1 = Hello, then 2, 3, …; never reused; 0 only for Ping). `Stream::recv()` returns `Item::{Event, Data, End, Done(Response)}` or an error (`Rpc`, `Cancelled`, `Timeout`, `Overflow`, `Disconnected`). A deadline (`set_deadline`, `call(req, deadline)`) cancels the stream and returns `Timeout`. `cancel()` / dropping an unanswered stream sends one `Cancel`. `send_data` (Write/PTY only, ≤ 64 KiB frames), `send_end`, `credit(n)` (PTY only; counted before the frame leaves). Writer thread: control queue (Req, Cancel, Credit, Ping — never blocks) before the bulk queue (Data, End — blocks the sender above 1 MiB; keeps Data/End order).

### Caps mirrored (SEC-R29)
≤ 64 open streams (cancelled-but-unanswered count until their `Res`), ≤ 16 PTY streams → `Busy` without sending; per-stream undelivered bytes ≤ 4 MiB and per-session ≤ 32 MiB → that stream alone is cancelled with `Overflow`, its queue released, the connection stays up; PTY output bounded by credit; per-request data limits above.

### Heartbeat and states (AC-R13 part)
Ping every `ping_every` (5 s); no frame for `stall_after` (15 s) → `Stalled`, transport killed. `SessionState::{Connected, Stalled, Dropped (EOF / I/O error), Violated(v), Closed}`; the first final state wins; once not `Connected` every call and every pending `recv` fails at once with `Disconnected` (an answer already received is still given). `close()`; `shutdown(kill_processes)` sends `Shutdown` (3 s) first when asked. The last `Session`/`Stream` handle dropping closes the session (worker threads hold only shared state). `on_state` callbacks fire outside the lock.

### Remote facade
`Remote::start(transport, opts)` / `Remote::new(session, info)`; `info()`, `state() -> LinkState::{Connected, Stalled, Reconnecting{n}, LoginNeeded, Failed(FailReason), Closed}`, `events()` (one receiver per call; `StateChanged`, `Reconnected`, `FilesChanged`, `PtysLost`), `session()` (`Disconnected` unless `Connected`), `call`, `open`, `shutdown(kill)` (kill → helper ends its processes now; else link closes and the helper's 60 s drop timer cleans up, D32). Session state maps to `Stalled` (stalled/dropped), `Failed(Protocol(v))`, `Closed`. `pub(crate) set_state / replace_session / emit` for R21 (a generation counter ignores the old session's reports; `Closed` is final). `FailReason` already holds R21's `DifferentServer`, `DifferentFolder`, `GaveUp`, `Version`, `Connect`, so R21 needs no edit here.

## Tests (red → green)
- Red: test file first, compile failure (above, `qa-artifacts/R6/red.log`).
- Green: `cargo test -p vr-remote --test session` → 38 passed (`qa-artifacts/R6/t3.log`).
- Mutation red proofs (`qa-artifacts/R6/mutation.log`): M1 `answer_fits` bypassed (`true ||`) + M2 credit check off (`false &&`) in session.rs → `events_data_and_answers_must_fit_the_request` FAILED, `pty_output_beyond_the_credit_is_a_protocol_error` FAILED. Restored: `cp qa-artifacts/R6/session.rs.orig crates/vr-remote/src/session.rs; cmp …` → `cmp session.rs: identical`.
- Coverage: handshake (noise + fake frame + wrong-nonce marker + split marker; start line first and fresh nonce per launch; 1 MiB noise → StartGarbage with sanitized, capped details not in Display; U+202E/U+2028/ESC in tail; silent shell → Timeout(Starting) + transport killed; default 15/5/15 s; EOF → Ssh with sanitized tail; proto / server-string mismatch and `Err(Proto)` → Proto; five non-Welcome answers → Protocol), demux (ids 2,3,4; out-of-order answers; call; List events then Dir; Read data/End/answer; Write chunking ≤ 64 KiB + End; data/credit refused on other streams; bad field bound refused before sending), hostile (Res on stream 0/99/1-after-close; 8 shape cases; violation text holds no canary; credit overrun; unsolicited Pong; 300 fuzz rounds of mutated/random frames → no panic, session ends, no child process; source scan), deadlines/cancel/caps (deadline → Cancel + Timeout, late frames dropped; cancel and drop-cancel; 16 PTYs / 64 streams → Busy, an answer frees a slot; 12 MiB flood on one stream → that stream Overflow + Cancel, queue ≤ cap, connection stays), heartbeat/states (pings keep it up; silence → Stalled ≥ 250 ms, transport killed, calls fail in < 100 ms; EOF → Dropped; close final), Remote (StateChanged(Stalled) event + fail fast; violation → Failed(Protocol); shutdown(true) sends Shutdown, shutdown(false) only EOF), errors (server text sanitized/capped; `builds::ConnectError` is `error::ConnectError`).

## Commands run (final, trimmed)
- `run-heavy.sh cargo test -p vr-remote session` (verify column) → exit 0: `Running unittests src/lib.rs … ok. 0 passed; 44 filtered out` · `Running tests/session.rs … test result: ok. 38 passed; 0 failed … finished in 1.42s`
- `run-heavy.sh cargo test -p vr-remote --lib builds` (ConnectError move) → `test result: ok. 44 passed; 0 failed`
- `run-heavy.sh cargo clippy -p vr-remote --all-targets -- -D warnings` → `Finished dev profile` (only R1's manifest note `unused dependency vr-term`)
- `rule-checks.sh related-tests R6` → 42 files (`qa-artifacts/R6/related.txt`); the only one that imports vr-remote is `crates/vr-remote/tests/session.rs` (`grep -ln vr_remote crates/*/tests crates/*/src`); the vr-ide/vr-git/… hits match the generic names `session.rs` / `error.rs` / `remote.rs` of their own crates.
- Guard, as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` — part 1 `cargo fmt --all --check` → `fmt exit 0`; part 2 `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile … in 3m 46s`, `clippy exit 0` (`qa-artifacts/R6/guard-fmt.log`, `guard-clippy.log`).

## Deviations / interpretations (for review)
- **testkit not built**: the row lists `testkit.rs` (`remote`, `remote_at`, cut/heal/kill), but it runs `vr_server::serve`, which R5 (in progress) has not delivered — the crate has only stubs at 28e538d; the brief's scope line also leaves it out. `transport::pipe()` + `PipePeer` is the piece the testkit will use; the testkit remains for after R5 (leader: small follow-up task or add to R17's start).
- `pipe()` uses an anonymous socket pair, not two OS pipes (reason above); nothing is bound or listening.
- `Welcome.server` expected value is a parameter (`SessionOptions::new(expect_server)`): R14 passes the version id it launched; R5 decides what the helper reports.
- ConnectError additions beyond the plan's list: `StartGarbage { details }` and `Ssh { code, tail }` carry the sanitized tail as fields (the plan keeps it "for Details"); `Protocol(Violation)` for a handshake violation. `Proto { server }` covers both protocol and server-string mismatch (same action: reinstall once).
- `Remote::shutdown(kill)`: kill = send `Shutdown` so the helper ends its processes now; no kill = just close (D32 drop timer).
- `RemoteError` variants: `Disconnected`, `Rpc`, `Busy`, `Timeout`, `Cancelled`, `Overflow`, `Invalid` (plan names only `Disconnected`).
- SEC-R26 client logs: `tracing` events carry stream ids, op kinds, sizes, error kinds and violation kinds only (no body, path or tail); proven by review of the `tracing::` lines in session.rs, no log-capture test (no tracing subscriber dev-dep; R30 has the canary test).

## Out-of-scope issues noticed
- `vr_git::sanitize_line` leaves U+2028/U+2029 visible-as-is, unlike vr-ide `safe_text::sanitize`; vr-remote wraps it, other vr-git callers (git output in the UI) still pass them through.
- R1 manifest notes `unused dependency vr-term / vr-fs …` remain until the adapters land.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| framing, marker scan, bounds | capabilities.md vr-proto section | reused `FrameDecoder`, `ServerMsg/ClientMsg`, `MarkerScanner`, `start_line`, limits |
| sanitize server text | capabilities.md, `grep -rn "fn sanitize" crates` | reused `vr_git::sanitize_line` (vr-remote already depends on vr-git; vr-ide's `safe_text` is not reachable from here) + 2-line separator wrapper |
| random nonce | R1 manifest (`rustix` feature `rand`) | `rustix::rand::getrandom` |
| test fake server | `grep -rn "fake" crates/vr-remote` | new (scripted frame-level fake in the test file; the testkit will run the real server) |
Edit methods: Write for new files, Edit + `perl -pi -e` / `perl -0pi -e` for changes, rustfmt on own files only; no python.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only `crates/vr-remote/src/{builds,lib,remote,session,transport,error}.rs`, `crates/vr-remote/tests/session.rs` + team files |
| BASE-2 | pass | vr-proto untouched; plan's client contract followed, additions listed under Deviations |
| BASE-3 | pass | tests first (compile red, `red.log`); mutation proofs M1/M2 (`mutation.log`) |
| BASE-4 | pass | trimmed outputs above; logs in `qa-artifacts/R6/` |
| BASE-5 | pass | tests, clippy, guard through `run-heavy.sh`; nothing left running |
| BASE-6 | pass | English; comments say why |
| BASE-9 | pass | every server frame validated before use (shape table, data/credit limits, vr-proto bounds); requests bound-checked before sending; no secrets — nonce never logged (`Nonce` Debug redacted), tail only in details |
| BASE-10 | pass | ran the verify column, builds lib tests, own clippy, guard; no other suites |
| BASE-11 | pass | no stash/checkout/restore/reset; the only git write was the brief-aligned `merge --ff-only` of the own isolated worktree branch on a clean tree (no commit created); mutation undone with cp + cmp |
| BASE-14 | pass | long runs (first build, guard) as background tasks, turn ended, resumed on notification; no waits |
| BASE-15 | pass | stopped nothing; background tasks all completed on their own |
| BASE-16 | pass | `## Reuse`; capabilities.md updated |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created 13:41, progress lines per step |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | guard line quoted part by part above, both exit 0 |
| BASE-32 | pass | D32 (no resume/reattach: fresh session only, no resume fields), D50 (ids start at 1, Hello = 1, 0 = Ping/Pong), D49 (ConnectError moved to error.rs, builds.rs re-exports), D41 (16 PTYs) |
| BASE-38 | pass | `rustfmt --edition 2024` on the 7 own files only |
| BASE-46 | pass | verify/guard runs after the last code change (rustfmt + test type fix) |
| BASE-51 | pass | `cp crates/vr-remote/src/session.rs qa-artifacts/R6/session.rs.orig` before M1/M2; restored by cp; `cmp session.rs: identical` |
| COST-1 | pass | heavy commands via `run-heavy.sh` |
| COST-3 | pass | no polling loops; background runs waited via notification |
| COST-8 | pass | Write/Edit/perl only; no python |
| COST-9 | pass | nothing left running |
| COST-10 | pass | `rule-checks.sh related-tests R6` run, output in `related.txt`, assessed above |
| COST-13 | pass | throwaway files only under `qa-artifacts/R6/` |
| COST-16 | pass | outputs to logs, only summaries read |
| AC-R13 | pass (session part) | `silence_stalls_the_session_kills_the_link_and_fails_calls_at_once` (stall → link killed, calls fail at once), `remote_reports_state_changes_and_fails_fast_when_down` (StateChanged(Stalled)); backoff/login are R21/R29 |
| AC-R22 | pass (client part) | oversized/unknown frames and bad streams → one final `Violated` state, no panic (`frames_for_streams…`, `events_data_and_answers…`, `fuzzed_server_bytes…`); pre-marker overflow → `StartGarbage` (`too_much_noise…`); no local file written (source scan); errors carry no peer content (`violations_hold_ids_and_kinds_never_peer_bytes`, details not in Display) |
| SEC-R5 | pass (client) | start line first on stdin, fresh nonce (`the_start_line_is_the_first_thing_written_and_nonces_are_fresh`); MarkerScanner skips MOTD/fake frames/wrong nonce (`handshake_skips…`); 1 MiB noise → error, sanitized tail only in details; silent → Timeout(Starting) + kill |
| SEC-R6 | pass (client) | vr-proto decoder + session rules: unknown stream, wrong answer, unexpected event/data, over limit/credit → disconnect; 64-stream cap (`at_most_64_streams_and_16_ptys…`); fuzz test; source scan bans unwrap/expect/panic |
| SEC-R7 | pass | exhaustive demux match (source scan: no catch-all), answers/events must fit their request, `Welcome` exact version check (`welcome_must_carry_the_exact…`), fuzz → no child process, no fs API in the client core (source scan) |
| SEC-R10 | pass (tail + error text) | `noise_tail_is_sanitized_for_details`, `too_much_noise…`, `server_text_in_errors_is_sanitized_and_capped`; HostInfo strings documented as raw for the UI's sanitize |
| SEC-R26 | pass (client) | `tracing::` calls in session.rs log ids, op, sizes, kinds only (review: `grep -n "tracing::" crates/vr-remote/src/session.rs`); Violation has no peer bytes (test above); canary run is R30 |
| SEC-R29 | pass (client mirror) | 16 PTYs / 64 streams → Busy; `a_flood_on_one_stream_is_bounded_and_cancels_only_that_stream`; credit bound (`pty_output_beyond_the_credit…`) |

n-a: BASE-7 (no commit) · BASE-8 (no dependency or version added; manifests untouched) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted) · BASE-20 (nothing removed except the moved enum, all references kept via re-export, builds tests green) · BASE-21 (no secrets handled; nonce never printed) · BASE-22 (no new env var / config key) · BASE-23 (one entry path; `Session` and `Remote` start paths both tested) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser, outward write, login) · BASE-31 (no containers) · BASE-33 (no other system) · BASE-34 (no blocked step) · BASE-35, BASE-36 (no UI / user rule area) · BASE-37 (no runtime defect fix) · BASE-39 (no schema) · BASE-42 (no test-runner settings) · BASE-43 (no access rule) · BASE-44 (no fake adapter flow in an app) · BASE-45 (AC-R13/AC-R22 text is in `01_spec-remote.md`) · BASE-47 (no computed display value fixed) · BASE-48 (no machine state claimed) · BASE-49 (no unknown program run) · BASE-50 (not a verifier) · COST-2, COST-4 to COST-7, COST-11, COST-12, COST-14, COST-15, COST-17 to COST-21 (no UI, browser, golden, e2e, audit, CI, deploy or sign-off in this task)

DONE R6

## Quick pass 1
- Minor 1 fixed: `dispatch` (session.rs) sends `Fail(Cancelled)` for a cancelled slot's `Res` (`Fail(Overflow)` if it overflowed) instead of dropping the sender. Test `a_cancelled_stream_that_did_not_overflow_reports_cancelled`.
- Minor 2 fixed: the reader hands the pre-marker tail with the "started" signal; `ended_error(sh, tail)` maps a link that ended in the handshake: `Violated` -> `Protocol(..)`, otherwise `Ssh { tail }`; used in both the `open` and the `recv` paths. Tests `marker_then_end_of_output_is_an_ssh_error_with_the_tail`, `marker_then_bad_bytes_is_a_protocol_error`.
- Minor 3 fixed: `Proto` text now "not the version this vr-ide expects (it reports protocol N)". Test `version_mismatch_wording_...`.
- Low 4 fixed: manual `Debug` for `ConnectError` prints kinds and lengths only. Test `debug_of_connect_errors_never_prints_remote_text`.
- Minor 5: documented, not changed. Caps count wire bytes; decoded batches cost up to ~4x, so real memory is bounded by ~16 MiB per stream / ~128 MiB per session (comment on `STREAM_QUEUE_MAX`).
- R5 note: `SHUTDOWN_DEADLINE` = 10 s (was 3 s), test `shutdown_deadline_covers_the_server_grace`.
- Evidence: `cargo test -p vr-remote session` -> 44 passed. Red proof by mutation (copy in qa-artifacts/R6q, restored, cmp ok): 4 of the new tests fail. Guard as written: `cargo fmt --all --check` ok, clippy workspace via run-heavy finished clean (only existing vr-term manifest warnings).
- Red proofs for the remaining new tests (mutation on copies in `qa-artifacts/R6q/`, restored with cp, `cmp` ok): Debug printing `details` -> `debug_of_connect_errors_never_prints_remote_text ... FAILED`; old Proto wording ("a different protocol ({server})") -> `version_mismatch_wording_does_not_blame_the_protocol_number ... FAILED`; `SHUTDOWN_DEADLINE` 3 s -> `shutdown_deadline_covers_the_server_grace ... FAILED` (`test result: FAILED. 41 passed; 3 failed`). After restore: `44 passed; 0 failed`.

### Rule compliance (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff only in crates/vr-remote/{src/session.rs,src/error.rs,tests/session.rs} and this notes file |
| BASE-2 | pass | each finding has a test; `cargo test -p vr-remote session` -> 44 passed |
| BASE-3 | pass | no new files or APIs beyond `SHUTDOWN_DEADLINE`, `ended_error`; no scope growth |
| BASE-4 | pass | red proofs: 4 tests red under mutation 1, 3 more under mutation 2 (see above) |
| BASE-9 | pass | fixes sit in the files named by the findings; no out-of-scope edits |
| BASE-25 | pass | `cargo fmt --all --check` ok; `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` finished clean |
| BASE-38 | pass | `rustfmt --edition 2024` on my three files only |
| BASE-51 | pass | copies in qa-artifacts/R6q, restored with cp, `cmp` ok after each mutation |
| SEC-R26 | pass | manual `Debug` for `ConnectError`: `debug_of_connect_errors_never_prints_remote_text` |
| SEC-R29 | pass | caps unchanged; real bound (~4x wire) documented on `STREAM_QUEUE_MAX`; `a_flood_on_one_stream_is_bounded_and_cancels_only_that_stream` green |
| AC-R13 | pass | handshake error mapping and cancel results: `marker_then_*`, `a_cancelled_stream_that_did_not_overflow_reports_cancelled`; `shutdown_deadline_covers_the_server_grace` |

n-a: BASE-5, BASE-6, BASE-7, BASE-8 (no dependency, commit or UI change) · BASE-10, BASE-11, BASE-13, BASE-14, BASE-15 (related tests only; no background wait, no process stop or git discard) · BASE-17, BASE-18, BASE-19, BASE-23, BASE-24, BASE-26, BASE-27, BASE-29, BASE-31, BASE-32, BASE-34, BASE-37, BASE-40, BASE-41, BASE-43, BASE-45, BASE-46, BASE-49, BASE-50 (not exercised by this quick pass: no new SDK, agent, commit, bug replay on a running app, browser, source fetch or review role) · COST-3, COST-4, COST-6, COST-11 (no audit, no browser, no extra heavy runs)
