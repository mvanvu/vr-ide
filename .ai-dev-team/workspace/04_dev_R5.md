# R5 vr-server core: serve loop, marker, Hello/Welcome, install id, writer, cancel, limits, heartbeat, hardening

## Progress
- 13:32 started; task base 3034f2c; read board row, plan vr-server/wire/Proxy review, threat model SEC-R4/5/6/7/16/20/26/28/29, spec AC-R3/AC-R22, D32-D51, R2 notes, BASE §3 + COST.
- 13:40 design done (serve loop, Out writer with 2 lanes, Stream API for handlers, procs hand-off hooks, hello/install id, log, main hardening + SIGHUP self-pipe); writing tests first
- 13:49 tests/conn.rs written (red run queued in run-heavy, slots busy); source drafted in qa-artifacts/R5/draft/ (copied in after red)
- 13:51 red: cargo test -p vr-server conn fails to compile (unresolved vr_server::serve/End/ServeOptions/check_ids/parse_args/limits/hello) — qa-artifacts/R5/red.log; source copied in
- 13:52 green: cargo test -p vr-server → 22 unit + 28 conn pass; clippy (also --features testkit) clean; rustfmt on own files
- 13:55 red proofs M1 silence, M2b lane order, M3 sighup hook, M4 owner check, M5 drop cancel → each FAILED, files restored (cmp identical) — qa-artifacts/R5/red-mutations.log; starting musl zigbuild
- 13:59 musl zigbuild ok: statically linked, stripped, 639680 B, --version ok; musl binary: marker written, SIGHUP → exit 0 (handler works under musl); target dir deleted (D51); starting guard
- 14:12 guard run 1 green (fmt exit 0, clippy exit 0, Finished in 36.69s). Final crate test then showed `conn_binary_survives_a_closed_stdout` flaky (pongs fit the pipe buffer before the test's reader closed it, so no EPIPE came) → test now keeps pinging until the helper exits; 3/3 single runs + full crate run green; guard re-run on the final tree

## Files changed (all in `crates/vr-server/**`)
- `src/conn.rs` (new) — `serve`, `ServeOptions`, `End`, `DropReason`, the writer `Out` (two queues), the loop, `wait_grace`; unit tests with injected handlers.
- `src/dispatch.rs` — handler API (`Ctx`, `Stream`, `Inbound`, `Lane`, `SendError`, `rpc_io`), `route`, `takes_input`, `is_pty`.
- `src/hello.rs` (new) — host facts with fallbacks, `welcome`, install id, `random_id`.
- `src/log.rs` (new) — opt-in log, `proto_kind`.
- `src/limits.rs` (new) — helper caps and timings, `grace_from_env`.
- `src/lib.rs` — modules, re-exports, `check_ids`, `Ids`, `Refusal`, `parse_args`, `Mode`; crate lints (`print_stdout` denied: stdout is the wire; `unwrap/expect/panic` denied outside tests).
- `src/main.rs` — args, id rule, hardening, SIGHUP self-pipe, stdin/stdout as `File`s, exit codes.
- `src/{fs_read,fs_write,git,pty,search,watch}.rs` — each stub gained `State` + `handle(ctx, stream, req)` answering `Unsupported`; `src/procs.rs` gained `State` + `live` / `stop_reading` / `cleanup` (no-ops). See Deviations.
- `tests/conn.rs` (new) — 28 tests (in-process over OS pipes + the real binary).
- Team files: this note, `capabilities.md` (vr-server core section).

## Serve loop design
- `serve(reader, writer, ServeOptions) -> End`. Reader thread: `read_start_line` (exactly 38 bytes), then `ClientMsg::read` frames into a bounded queue (16 frames). Loop on the caller's thread. Writer thread. One thread per request (bounded by the 64-stream cap).
- Start: wait for the start line at most `silence`; a bad line → `End::BadStart`, nothing written. Then the marker is the first thing queued on stdout.
- Hello: must be the first request (else `DropReason::HelloOrder`, no answer); `proto != PROTO` → `Res(Err(Proto { server: 1 }))`, flush, close (`Refused`); install id unreadable → `Res(Err(Io{..,"install id unavailable"}))`, close (`Refused`); a second Hello → `HelloOrder`. Ping/Pong is allowed before Hello (stream 0, D50).
- Streams: ids must rise (`Req` on id ≤ the highest seen → `Protocol(BadStream)`); Data/End/Cancel/Credit for an id never opened (above the highest id, or a skipped id — up to 1024 skipped ranges remembered, oldest forgotten first) → `Protocol(BadStream)`; for an id that already ended → ignored (late frames). (fix round 1) 65th open stream → `Res(Err(Busy("too many open streams")))`. A slot is freed when the handler thread has returned (Arc count), so a handler stuck after a cancel still holds its slot: thread count stays ≤ 64.
- Cancel: the loop sets the stream's flag and answers `Res(Err(Cancelled))` itself at once (works even if the handler is stuck on a hung fs); the handler's own later answer is dropped. Exactly one `Res` per stream: the check "stream still open" and the enqueue happen under the writer lock, so nothing of a stream can be queued after its answer.
- Input (changed in fix round 1, see there): `PtyOpen` streams get a 16-frame inbox, full → `Busy("input queue full")` (plan P-12). `Write` streams: `size > MAX_FILE` → `TooLarge` before any Data; else the size is reserved in a 64 MiB per-connection input budget (no room → `Busy("input budget in use")` at open), Data is queued without a frame bound up to the declared size (more → `DropReason::DataOverSize`), at most `size/1024 + 2` frames (more → `Busy`), Credit not forwarded. Late input on a stream that takes input but whose handler stopped reading is dropped silently; Data/End for a stream without input → `DropReason::UnexpectedData`; Credit there is ignored.
- Writer: interactive queue (Res, Evt, Pong, PTY Data) drained before bulk (file data, listings, search). An interactive frame waits behind at most the one bulk frame being written. A stream that used bulk keeps all its later frames on bulk (order within a stream is kept: `Res` never overtakes its own DirBatch). Bulk producers wait above 1 MiB queued (backpressure, wake on cancel/close). Interactive never blocks; above 8 MiB queued the client is treated as gone (`Overflow`), so a client that stops reading cannot grow helper memory.
- Drop (D32): EOF, `hangup` message (SIGHUP in main), `silence` without a client frame, protocol error, write failure, overflow → cancel every non-PTY stream, close the writer, `procs::stop_reading`, wait `grace` while `procs::live > 0` (returns at once with no children, ends early when they exit), `procs::cleanup`, return. `Shutdown`: cancel all, `procs::cleanup`, answer `Ok`, flush (≤ 5 s), return.
- main: exact args (`--stdio [--allow-root]`, `--version`, else exit 2) → `check_ids` (euid≠uid or egid≠gid → exit 4; uid 0 without `--allow-root` → exit 3; nothing on stdout) → umask 077, `PR_SET_DUMPABLE 0`, `RLIMIT_CORE 0/0`, `PR_SET_CHILD_SUBREAPER` (any failure → exit 6) → SIGHUP handler (self-pipe; a handler, not SIG_IGN, so exec'd children get default SIGHUP) → install dir = parent of the version dir of `current_exe` → `VR_SERVER_LOG=1` opens `<version dir>/log` → `VR_SERVER_GRACE_MS` (only shortens) → `serve` on dup'd fd 0/1 → `process::exit` (0 on drop/shutdown, 5 on a bad start line). SIGPIPE: the Rust runtime already ignores it (proven by `conn_binary_survives_a_closed_stdout`).

## Limits (helper side)
| Cap | Value | Where |
|---|---|---|
| open streams | 64 (`MAX_STREAMS`), 65th → Busy | `conn.rs` `start` |
| reader queue | 16 decoded frames (≤ 4 MiB) | `limits::READER_QUEUE` |
| PTY input | 16 frames (≤ 1 MiB) → Busy | `limits::INBOX_FRAMES` |
| Write input | declared size ≤ 16 MiB, reserved in a 64 MiB per-connection budget; ≤ size/1024 + 2 frames | `limits::INPUT_BUDGET`, `WRITE_MIN_CHUNK` |
| skipped id ranges | 1024 | `limits::MAX_GAPS` |
| bulk queue | 1 MiB, producers wait | `limits::BULK_QUEUE_MAX` |
| interactive queue | 8 MiB, over → drop (Overflow) | `limits::INTERACTIVE_QUEUE_MAX` |
| silence | 30 s; also for the start line | `limits::SILENCE` |
| grace | 60 s; env may only shorten | `limits::GRACE`, `grace_from_env` |
| log | 1 MiB + one rotation, 0600 | `limits::LOG_MAX` |
| flush on Shutdown / refused Hello | 5 s | `limits::FLUSH_WAIT` |
| Data frames | split to 64 KiB | `Stream::data` |

## Tests (red → green)
- Red: `tests/conn.rs` written first; `cargo test -p vr-server conn` did not compile (8 errors: unresolved `vr_server::serve`, `End`, `ServeOptions`, `DropReason`, `check_ids`, `Ids`, `Refusal`, `parse_args`, `Mode`, `limits`, `hello`) — `qa-artifacts/R5/red.log`. Unit tests in `conn.rs`/`hello.rs`/`log.rs`/`dispatch.rs` came with the code, so they got mutation red proofs:
- Mutations (`qa-artifacts/R5/red-mutations.log`), each file copied to `qa-artifacts/R5/mut/`, restored with `cp`, then `cmp` (all `identical`; copies deleted):
  - M1 silence timeout ignored → `conn_silence_drops_and_pings_keep_alive` FAILED
  - M2b writer pops bulk first → `conn::tests::conn_writer_sends_interactive_before_bulk` FAILED (M2 first expression did not compile; replaced)
  - M3 no SIGHUP hook in main → `conn_binary_sighup_runs_the_drop_path_instead_of_dying` FAILED (killed by the signal)
  - M4 owner/mode check off → `conn_untrusted_install_id_file_is_refused_without_welcome` FAILED
  - M5 drop does not cancel streams → `conn::tests::conn_drop_cancels_non_pty_streams` FAILED
- Green, final run on the final tree (`qa-artifacts/R5/final-test.log`), `cargo test -p vr-server` (the row's `cargo test -p vr-server conn` filter selects the same conn tests plus the `conn::tests` unit tests):
  - `Running unittests src/lib.rs … test result: ok. 22 passed; 0 failed`
  - `Running tests/conn.rs … test result: ok. 28 passed; 0 failed … finished in 1.61s`
- `cargo clippy -p vr-server --all-targets -- -D warnings` → `Finished` (also with `--features testkit`); only cargo's known `unused dependency vr-fs/vr-git/vr-search` manifest notes (R1 scaffolding, used by R10–R13).
- Musl static proof: `run-heavy.sh cargo zigbuild -p vr-server --release --target x86_64-unknown-linux-musl --target-dir $TEAM_WS/qa-artifacts/R5/target` → `Finished release … in 1m 05s`; `file`: `ELF 64-bit LSB executable, x86-64, … statically linked, stripped`, 639680 bytes; `--version` → `vr-server 0.1.0`; the musl binary in a temp install layout wrote the marker for a start line and exited 0 on SIGHUP (handler works under musl's `signal`). Target dir and temp layout deleted (D51).

Test map: handshake/marker `conn_hello_returns_welcome…`, `conn_bad_start_line_writes_nothing`, `conn_silence_before_the_start_line_ends_the_helper`; Hello order `conn_first_request_other_than_hello…`, `conn_second_hello…`, `conn_proto_mismatch…`; install id `conn_install_id_is_stable…`, `…_created_once_under_concurrent_first_runs`, `conn_untrusted_install_id_file…` (group-writable, wrong size, symlink, dir 0777); D50 `hello_empty_shell_and_relative_home_fall_back`, `hello_environment_only…`, `hello_text_fields_are_cut…` (Welcome encodes under the bounds); routing `conn_requests_reach_the_handler_modules`; stream rules `conn_stream_ids_must_rise`, `conn_frame_for_a_never_opened_stream…`, `conn_late_frames…`, `conn_data_for_a_stream_without_input…`; cancel `conn_cancel_answers_cancelled_once…`; cap `conn_stream_cap_answers_busy…`; input `conn_pty_input_reaches_the_handler_and_overflow…` (renamed in fix round 1); writer `conn_writer_sends_interactive_before_bulk`, `conn_frames_of_one_stream_keep_their_order…`, `conn_bulk_producers_wait…`, `conn_interactive_queue_over_its_cap…`, `conn_client_that_stops_reading…`; hostile frames `conn_hostile_frames_close_the_connection_without_panic`; heartbeat/drop `conn_ping_gets_pong…`, `conn_silence_drops_and_pings_keep_alive`, `conn_stdin_eof_drops_at_once_without_children`, `conn_hangup_signal_drops`, `conn_drop_cancels_non_pty_streams`, `conn_grace_waits_while_children_live…`, `conn_shutdown_answers_ok_and_ends`, `conn_grace_from_env_only_shortens`; main `conn_ids_check_refuses_elevation_and_root`, `conn_args_are_exact`, `conn_binary_is_hardened_and_holds_no_socket` (Umask 0077, core 0/0, /proc entry owned by root = not dumpable, `/proc/<pid>/fd` closed to the uid (fix round 1; sockets via `conn_binary_makes_no_socket_or_fifo_syscalls`), install id beside the version dir, no log by default), `conn_binary_sighup…`, `conn_binary_survives_a_closed_stdout`, `conn_binary_log_is_opt_in_0600_and_holds_no_content`, `conn_binary_exit_codes`; source `conn_helper_source_opens_no_socket_or_fifo`; log `log_rotates_once_and_stays_0600`, `log_refuses_a_symlink…`.

## Deviations / interpretations (for review)
- Handler stubs: the plan's integration section says "R5 writes dispatch.rs calling them; handler tasks touch only their file", but R1's stubs held only a doc line. Each stub now has `State` + `handle(&Arc<Ctx>, Stream, Request)` answering `Unsupported` (procs: `live`/`stop_reading`/`cleanup`). These files are outside the row's list but inside `crates/vr-server/**`; R10–R13/R15/R11 replace the bodies.
- The start line and marker are handled inside `serve`, not in `main` as the plan's prose says, so the in-process testkit (R6) and the binary run the same handshake code (BASE-23). `main` still does all process-wide work.
- `ServeOptions` gained `install_dir` (where `install-id` lives; `None` → random id per connection), `log` and `hangup` (SIGHUP channel from main) beside the plan's `grace`, `silence`, `fs_prefix`: the library sets no process-global state, so main passes these in. R6's testkit should set `install_dir` to a temp dir when it wants a stable id across reconnects.
- `Welcome.server` = crate version (`0.1.0`); the helper does not hash itself ("an unverified binary must not vouch for itself"). R6 compares it with its own `CARGO_PKG_VERSION`.
- `Welcome.git` = absolute path of `git` found on an absolute `PATH` entry (regular file with an exec bit), `None` when absent or the path is over 256 bytes; no subprocess at Hello.
- Host facts: passwd entry first; with an entry, a relative/empty home → `/` and an empty shell → `/bin/sh` (D50), the environment is not consulted; without an entry (directory-service users) `USER`/`LOGNAME`, `HOME`, `SHELL` are used with the same fallbacks; user falls back to the uid number, host to `unknown`. With `fs_prefix` (testkit) home is shown beneath it, else `/`.
- Install id: also refuses an install dir writable by group/other or owned by another account (helper-side defence for SEC-R1/SEC-R16); create-once via temp file + hard link.
- Cancel answers `Cancelled` from the loop immediately (not from the handler).
- Second `Hello` and a non-Hello first request close the connection without an answer (no wire error type for connection-level errors exists; contract: "first request other than Hello is a protocol error").
- `Shutdown` answers `Ok` after `procs::cleanup` returns (so the client knows processes are gone; R11's ladder can take up to 8 s — R6/R29 deadline should allow it).
- SIGHUP uses a 2-function `extern "C"` declaration (`signal`, `write`) in `main.rs` instead of a new crate (vr-server's manifest has no signal crate and manifests belong to R1/leader); pure Rust, links statically (proven on musl).
- Not testable from outside in R5: `PR_SET_CHILD_SUBREAPER` (no observable effect without children; set in `harden()`, failure exits 6) — R11/R30 prove it by behaviour. The root refusal and euid≠uid exits are proven through `check_ids` (seam) since tests do not run as root/setuid.

## Notes for later tasks
- R11: PTY streams are not cancelled on a drop; `procs::{live, stop_reading, cleanup}` are called by the loop; `Stream::input()` carries Data/Credit; Cancel on a PTY stream sets the flag and answers Cancelled — kill the group when you see it. SIGHUP disposition in children is default (handler, not ignore).
- R10/R12/R13: use `Stream::event_bulk` for batches, `data(Lane::Bulk, …)` for file/git output, `cancel_flag()` for vr-search; `rpc_io` maps errnos.
- R6: stream ids from 1; `Welcome.server` is the crate version; `End` codes: exit 3 root refused, 4 elevated, 5 bad start line, 2 usage, 6 hardening failed.

## Out-of-scope issues noticed
- cargo warns `unused dependency vr-fs / vr-git / vr-search` for vr-server and `vr-remote` for vr-ide (R1 scaffolding; goes away when R10–R13 use them).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| framing, start line, marker, bounds | `crates/vr-proto` (R2), capabilities.md | reused `read_start_line`, `start_marker`, `ClientMsg::read`, `ServerMsg::encode`, `limits::*` |
| ids, prctl, rlimit, umask | rustix 1.1.6 `process` feature (already enabled) | reused |
| SIGHUP handling | `grep -rn "signal_hook\|sigaction" crates`, vr-server manifest | signal-hook exists in the workspace but not in vr-server's manifest (R1/leader own manifests) → new 2-line FFI self-pipe in `main.rs` |
| passwd lookup, hostname | `grep -rn "passwd\|hostname" crates` | new — nothing in the repo; static musl has no NSS anyway |
| random bytes | `grep -rn "urandom\|getrandom" crates` | new `hello::random_id` (`/dev/urandom`, no new feature) |
| log with caps | `grep -rn "rotate\|LOG_MAX" crates` | new `log.rs` (typed, content-free by API) |
| added to capabilities.md | — | "vr-server core (run 7 R5)" section |
Edit methods: Write for new files (drafted in `qa-artifacts/R5/draft/`, copied in after the red run, draft deleted), Edit and `perl -pi -e` for changes, `rustfmt --edition 2024` on the own files only; no python.

## Guard (BASE-25), as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
- Part 1 `cargo fmt --all --check` → `fmt exit 0`
- Part 2 `/run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `clippy exit 0`, `Finished dev profile … in 0.92s` (re-run on the final tree after the last test-file change; first run `Finished … in 36.69s`, also exit 0). Logs: `qa-artifacts/R5/guard.log`, `qa-artifacts/R5/guard2.log`.
- 14:12 guard re-run green on the final tree; notes complete.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short crates/` lists only `crates/vr-server/**`; stub files touched as stated under Deviations |
| BASE-2 | pass | vr-proto unchanged (no file in `crates/vr-proto` modified); wire behaviour per plan + D32/D48/D50; interpretations listed under Deviations |
| BASE-3 | pass | red compile run `qa-artifacts/R5/red.log`; mutation red proofs M1, M2b, M3, M4, M5 `qa-artifacts/R5/red-mutations.log` |
| BASE-4 | pass | trimmed final test, clippy, musl and guard output above; logs in `qa-artifacts/R5/` |
| BASE-5 | pass | crate tests run directly (one crate); musl build and workspace clippy via `run-heavy.sh`; nothing left running |
| BASE-6 | pass | English; comments explain why (e.g. `conn.rs` lane stickiness, `main.rs` handler vs SIG_IGN) |
| BASE-8 | pass | no dependency or feature added (`Cargo.toml` untouched); SIGHUP via std-linked libc symbols |
| BASE-9 | pass | every client frame through the bounded decoder; Welcome fields forced into bounds (`hello_text_fields_are_cut…`); errors carry kinds only (`rpc_io` test); log API takes static names + integers only (`conn_binary_log_is_opt_in_0600_and_holds_no_content`); install id file/dir ownership checked |
| BASE-10 | pass | ran `cargo test -p vr-server` (related set; guard map `crates/vr-server/**`), clippy `-p vr-server`, the guard; no other suites |
| BASE-11 | pass | no checkout/restore/stash/reset; mutations undone by cp + cmp |
| BASE-13 | pass | deleted only own throwaway files: `qa-artifacts/R5/{draft,mut,target,inst,musl-out.bin}` |
| BASE-14 | pass | long commands (red run, mutations, musl, guard) ran as background tasks; turn ended without waits; no loops |
| BASE-15 | pass | stopped nothing of others; the one `kill -HUP` hit my own musl helper started in that command (pid via its unique temp path) |
| BASE-16 | pass | `## Reuse` table; capabilities.md section added |
| BASE-17 | pass | nothing installed (cargo-zigbuild and zig already present) |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at 13:32, progress lines from `date` per step |
| BASE-22 | pass | env names `VR_SERVER_LOG`, `VR_SERVER_GRACE_MS` as in the plan (neighbours `VR_PROTO_BLESS`, `VR_IDE_STATE_DIR`); file `install-id` as in the plan's data model |
| BASE-23 | pass | in-process `serve` path (tests over OS pipes) and the real binary path (`conn_binary_*`) both tested; handshake code shared |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | guard as written, both parts exit 0 (above) |
| BASE-32 | pass | D32 (no detach/resume: drop → grace → cleanup), D48 (stdin ≤ one frame: unchanged vr-proto), D50 (stream 0 Ping/Pong only; home/shell absolute with `/`, `/bin/sh` fallbacks — `hello_empty_shell_and_relative_home_fall_back`), D51 (musl target deleted) |
| BASE-38 | pass | `rustfmt --edition 2024` only on `crates/vr-server/src/*.rs` and `tests/conn.rs` |
| BASE-46 | pass | final crate test run and guard after the last change (test file) |
| BASE-51 | pass | `cmp crates/vr-server/src/conn.rs … restored: identical` (M1, M2b, M5), `main.rs` (M3), `hello.rs` (M4) — `qa-artifacts/R5/red-mutations.log` |
| COST-1 | pass | heavy commands through `run-heavy.sh` |
| COST-3 | pass | no polling of commands; test-only timeouts are inside test code |
| COST-8 | pass | Write for new files, Edit / `perl -pi -e` for edits, no python |
| COST-9 | pass | nothing left running (all background tasks completed) |
| COST-10 | pass | related set: `grep -rl` of the changed file names over `crates/*/tests` finds only `crates/vr-server/tests/conn.rs` (no other crate depends on vr-server yet) |
| COST-13 | pass | throwaway files only in `qa-artifacts/R5/` |
| COST-16 | pass | test/build output to logs, summaries read |
| AC-R3 | pass (R5 part) | Welcome carries `server` = crate version and `proto` for the client's exact check, `install_id` from `<install>/install-id` beside `<version>/vr-server` (`conn_binary_is_hardened_and_holds_no_socket`); upload/permissions are R14 |
| AC-R22 | pass (R5 part) | oversized frame, unknown kind, wrong direction, garbage body → connection closed, no panic (`conn_hostile_frames_close_the_connection_without_panic`); no content in logs (`conn_binary_log…`); path-not-beneath-root is R10 |
| SEC-R4 | pass | `conn_binary_is_hardened_and_holds_no_socket` (no `socket:` fd in /proc/<pid>/fd), `conn_helper_source_opens_no_socket_or_fifo` (source + manifest scan) |
| SEC-R5 | pass (server part) | helper reads exactly the start line and writes the marker as its first bytes (`Client::launch` asserts), bad line → nothing written (`conn_bad_start_line_writes_nothing`, binary exit 5), silent client → ends after `silence` |
| SEC-R6 | pass (server part) | bounded reader queue, inbox, bulk and interactive caps (`conn_client_that_stops_reading…`, `conn_input…overflow…`, `conn_bulk_producers_wait…`), 64-stream cap (`conn_stream_cap…`), unknown stream / id reuse → close; lib denies unwrap/expect/panic outside tests |
| SEC-R7 | pass (server part) | the helper only sends `ServerMsg` (answers/events on client streams, Pong); Welcome proto exact, mismatch → `Proto { server }` and close (`conn_proto_mismatch…`) |
| SEC-R16 | pass (server part) | install id created once 0600, stable per install dir, different per dir, concurrent first runs agree, untrusted file/dir refused (`conn_install_id_*`, `conn_untrusted_install_id_file…`); uid in Welcome |
| SEC-R20 | pass (detection) | EOF, SIGHUP (`conn_hangup_signal_drops`, `conn_binary_sighup…` also on musl), 30 s silence (`conn_silence_drops_and_pings_keep_alive`), non-PTY streams cancelled (`conn_drop_cancels_non_pty_streams`), grace wait with `procs::live` (`conn_grace_waits…`); subreaper set in `harden()`; ladder is R11 |
| SEC-R26 | pass | opt-in log 0600, 1 MiB + one rotation, symlink refused, no canary (`log_*`, `conn_binary_log…`); dumpable 0 and core 0/0 (`conn_binary_is_hardened…`) |
| SEC-R28 | pass (helper part) | `conn_ids_check_refuses_elevation_and_root` (euid≠uid, egid≠gid → Elevated; uid 0 without `--allow-root` → Root); main exits 4 / 3 with nothing on stdout |
| SEC-R29 | pass (R5 part) | 64 streams, queue caps above; PTY/listing caps are R10–R12 |

n-a: BASE-7 (no commit in this task) · BASE-12 (no other repository) · BASE-20 (nothing removed; stubs only gained code) · BASE-21 (no secret handled; the nonce never leaves memory, `Nonce` Debug redacted by vr-proto) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser, outward write or login) · BASE-31 (no containers) · BASE-33 (no other system's state relied on) · BASE-34 (no step blocked) · BASE-35 (no USER rule covers the helper) · BASE-36 (helper is in the plan's scope) · BASE-37 (not a runtime defect fix) · BASE-39 (no schema) · BASE-42 (no test-runner settings changed) · BASE-43 (no access rule) · BASE-44 (server task; client fakes are R6) · BASE-45 (AC-R3, AC-R22 are in `01_spec-remote.md` with the same ids) · BASE-47 (no computed value fixed) · BASE-48 (no machine state claimed beyond the quoted outputs) · BASE-49 (no unknown program probed with --help; `vr-server --version` is our own, its source handles it) · BASE-50 (developer, not verifier) · COST-2 (developer ran only its own tests) · COST-4 (no full suite) · COST-5 (no browser/server/watcher) · COST-6 (no audit) · COST-7 (no UI or API data to inspect) · COST-11 (no e2e in the profile; none run) · COST-12 (leader rule) · COST-14 (no CI/deploy wait) · COST-15 (no goldens) · COST-17 (no images) · COST-18 (no full run) · COST-19, COST-20, COST-21 (qc rules)

DONE R5

## Fix round 1
### Progress
- 14:33 started (fresh developer, opus); read review_R5.md, QC R5, notes, plan lines 79/169/215-237, threat model SEC-R6; baseline copies in qa-artifacts/R5/fix1/
- 14:37 red: 4 new unit tests FAILED on the old loop (late input → closed; slow 16 MiB write → Busy; size > MAX_FILE reached handler; skipped id ignored) — qa-artifacts/R5/fix1/red-unit.log
- 14:45 green: `cargo test -p vr-server` 30 unit + 29 conn pass; mutation red proofs M6–M11; clippy -p clean; guard run 1 failed in `crates/vr-ide` (`TermStatus::ConnectionLost`, R7 merge landed on master mid-run, not mine), rerun once → green

### Findings → changes
| # | Finding | Reply | Change |
|---|---|---|---|
| 1 | Major (BASE-2): late Data/End after an early answer drops the connection | fixed | `conn.rs` `Entry.input: InputRule::{None, Pty(Option<SyncSender>), Write{tx,left,frames,ended}}`. A stream that takes input but whose sender is gone (handler answered/returned, cancelled, overflowed) drops later Data/End silently. `UnexpectedData` only for `InputRule::None` (streams that never take input); ids never opened → `BadStream` (finding 3). |
| 2 | Major (BASE-2, plan deviation): Write under the 16-frame/Busy PTY rule | fixed | Write no longer has a frame-bounded inbox. `start`: `size > MAX_FILE` → `TooLarge{size,max}` before any Data (plan line 170). Else `Reservation::take` reserves `size` bytes of a per-connection budget (`limits::INPUT_BUDGET` = 64 MiB, `Caps.input`); no room → `Busy("input budget in use")` at open, never mid-upload. Data goes to an unbounded `mpsc::channel` whose content is bounded by the declared size (more Data → `DropReason::DataOverSize`, plan line 170 "protocol error") and by `write_frame_cap(size) = size/1024 + 2` frames (tiny-frame overhead; more → `Busy` for that stream only). The reservation lives in `Stream` and is given back when the handler answers or returns. Credit on a Write is not forwarded. The 16-frame Busy rule stays for PTY input only (plan P-12). |
| 3 | Minor (SEC-R6): skipped never-opened id ≤ max_seen ignored | fixed | `Gaps` (BTreeMap of skipped id ranges, filled in `on_req` when an id jumps). `unknown_stream`: `> max_seen` or in a gap → `BadStream`. Bounded at `MAX_GAPS` = 1024 ranges; the oldest is forgotten (a frame for a forgotten id is then ignored, harmless). Notes design section corrected. |
| 4 | Minor (SEC-R4): scan misses FFI socket declarations | fixed | `conn_helper_source_opens_no_socket_or_fifo` also bans `mknod`, `AF_UNIX`, `AF_INET`, `fn socket(`, `fn socketpair(`, `fn bind(`, `fn listen(`, `fn connect(`, `fn accept(`, `libc::`, `syscall(`. |
| QC | fd check skipped silently once non-dumpable | fixed | `conn_binary_is_hardened_and_holds_no_socket`: reading `/proc/<pid>/fd` must fail with `PermissionDenied` for a non-root tester (readable → assert fails "helper is dumpable"; as root the fds are checked for `socket:`). New `conn_binary_makes_no_socket_or_fifo_syscalls` runs the helper under `strace -f -e trace=socket,socketpair,bind,listen,connect,accept,accept4,mknod,mknodat,pipe2` through Hello, a routed Stat and Shutdown; asserts `pipe2(` is seen (the trace covered the helper) and none of the others. No strace on PATH → the test panics with "strace is required…" (never skips). |
| Note | install dir 0777 | answered | Intended. `hello::install_id` refuses an install dir that is group/other-writable or owned by another uid (helper-side defence for SEC-R1/SEC-R16; the bootstrap already refuses such a dir before launch, plan line 339). The client then sees `Res(Err(Io { kind: 0 or errno, msg: "install id unavailable" }))` on the Hello stream and the connection closes (`End::Dropped(Refused)`); no Welcome, no install-id file written. Covered by `conn_untrusted_install_id_file_is_refused_without_welcome` case "install dir writable by others". R6 should map this to a "remote install dir is unsafe" error. |

### Tests (red → green)
- Red before code (`qa-artifacts/R5/fix1/red-unit.log`, old loop + the new tests that compile against it):
  - `conn_late_input_after_an_early_answer_is_ignored` FAILED — `expected a frame, got Ok(None)` (connection closed)
  - `conn_large_write_to_a_slow_handler_completes` FAILED — `left: Res { stream: 2, res: Err(Busy("input queue full")) }` (16 MiB, handler 1 ms/frame)
  - `conn_write_over_max_file_is_refused_before_any_data` FAILED — handler ran, `Io "request ended without an answer"` instead of `TooLarge`
  - `conn_frame_for_a_skipped_stream_id_is_a_protocol_error` FAILED — `expected the connection to close, got Err(Timeout)`
- Tests needing the new API (did not compile on the old code) got mutation red proofs (`qa-artifacts/R5/fix1/red-mutations.log`; files copied first, restored with `cp`, `cmp` identical):
  - M6 frame cap off → `conn_write_in_tiny_frames_past_the_frame_cap_ends_busy` FAILED
  - M7 budget unchecked → `conn_open_writes_share_one_input_budget_per_connection` FAILED
  - M8 size rule off → `conn_write_data_past_its_size_is_a_protocol_error` FAILED
  - M9 gaps ignored → `conn_frame_for_a_skipped_stream_id_is_a_protocol_error` FAILED
  - M10 `UnixDatagram::unbound()` in `main` → `conn_binary_makes_no_socket_or_fifo_syscalls` FAILED (`helper called socket: … socket(AF_UNIX, SOCK_DGRAM|SOCK_CLOEXEC, 0) = 3`) and the source scan FAILED
  - M11 `fn bind(fd: i32) -> i32;` in main.rs's `extern "C"` block → `conn_helper_source_opens_no_socket_or_fifo` FAILED
  - `conn.rs restored: identical`, `main.rs restored: identical`
- Also added: `conn_skipped_id_ranges_are_bounded` (unit, Gaps cap). Changed: `conn_input_reaches…` → `conn_pty_input_reaches…` drives a PtyOpen stream (the 16-frame rule is PTY's).
- Green (`qa-artifacts/R5/fix1/final-test.log`), `cargo test -p vr-server`:
  - `Running unittests src/lib.rs … test result: ok. 30 passed; 0 failed … finished in 2.30s`
  - `Running tests/conn.rs … test result: ok. 29 passed; 0 failed … finished in 1.80s`
- `run-heavy.sh cargo clippy -p vr-server --all-targets -- -D warnings` → exit 0, `Finished … in 7.45s` (only the known unused-dependency manifest notes) — `fix1/clippy.log`
- Guard as written `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings`: run 1 `fmt exit 0`, clippy failed in `crates/vr-ide/src/ai/mod.rs:1993`, `ui/terminal_view.rs:163,399` (`no variant ConnectionLost for vr_term::TermStatus`) — master moved to `b5b051c Merge R7` during the run (`fix1/guard.log`); not mine. Rerun once: `fmt exit 0`, `Finished … in 16.82s`, `clippy exit 0` (`fix1/guard2.log`).
- `rustfmt --edition 2024` only on `src/conn.rs`, `src/dispatch.rs`, `src/limits.rs`, `tests/conn.rs`.

### Files changed (round 1)
`crates/vr-server/src/conn.rs` (InputRule, Reservation, Gaps, write_frame_cap, `Caps.input`, `DropReason::DataOverSize`, start/on_input/on_req/unknown_stream; 8 new unit tests), `crates/vr-server/src/dispatch.rs` (`Stream` holds the reservation; `takes_input` removed — its only caller was `start`), `crates/vr-server/src/limits.rs` (`INPUT_BUDGET`, `WRITE_MIN_CHUNK`, `MAX_GAPS`; `INBOX_FRAMES` doc = PTY only), `crates/vr-server/tests/conn.rs` (fd check, strace test, scan patterns). Team: `capabilities.md` (Stream input rules, limits).

### Deviations (round 1)
- `TooLarge` for `size > MAX_FILE` is answered by the connection, not by R15's handler (the handler never sees such a Write). R15 may keep its own check; it is unreachable.
- Data or End after a Write's End is dropped silently (not a protocol error); the plan only names "more Data than size".
- New client contract for R17: a Write must average ≥ 1 KiB per frame (`size/1024 + 2` frames); 64 KiB chunks use 1/64 of it.
- A frame for a stream whose entry was pruned (handler returned and the 64-slot table needed room) is treated as late and ignored, even Data for a non-input stream; while the entry is present the same Data is `UnexpectedData`.

### New states (round 1)
- Input reservation (per Write, held by `Stream`): quit/drop → cancel flag set, handler returns, reservation dropped; Cancel → conn answers `Cancelled`, reservation kept until the handler returns (a hung disk keeps it, like the stream slot — bounded by the budget, new Writes get `Busy` at open, nothing is lost); error halfway (handler answers early) → sender dropped on next frame, late frames ignored (`conn_late_input…`), reservation back on return (`conn_open_writes_share…`); second request → its own reservation or `Busy` at open; a handler that never returns → reservation and slot stay until the connection ends. Rule for handlers: do not keep the input `Receiver` past the handler's return.
- Gaps map: bounded (`conn_skipped_id_ranges_are_bounded`); no thread, no timing.
- Write counters (`left`, `frames`, `ended`): loop-thread only, no lock.

### Rule compliance (round 1 — rows touched by the fix; the rest of the table above stands)
| Rule | Status | Evidence |
|---|---|---|
| AC-R3 | pass (R5 part) | unchanged; untrusted install dir answers `Io "install id unavailable"` + close (note above) |
| AC-R22 | pass (R5 part) | hostile frames still close (`conn_hostile_frames…` green); data over a Write's size closes (`conn_write_data_past_its_size…`) |
| SEC-R4 | pass | `conn_binary_makes_no_socket_or_fifo_syscalls` (strace, red M10), scan with FFI names (red M11), `/proc/<pid>/fd` closed (`conn_binary_is_hardened…`) |
| SEC-R5 | pass (server part) | unchanged; `conn_bad_start_line_writes_nothing`, `conn_silence_before_the_start_line…` green |
| SEC-R6 | pass (server part) | never-opened incl. skipped ids → BadStream (`conn_frame_for_a_skipped_stream_id…`, red M9); Write memory bounded per stream by size + frame cap and per connection by `INPUT_BUDGET` (`conn_write_in_tiny_frames…`, `conn_open_writes_share…`, red M6/M7); gaps bounded |
| SEC-R20 | pass (detection) | unchanged; drop tests green |
| SEC-R26 | pass | unchanged; `log_*`, `conn_binary_log…` green |
| SEC-R28 | pass (helper part) | unchanged; `conn_ids_check_refuses…` green |
| SEC-R29 | pass (R5 part) | 64-stream cap unchanged; input budget per connection added |
| BASE-1 | pass | only `crates/vr-server/{src/conn.rs,src/dispatch.rs,src/limits.rs,tests/conn.rs}` edited this round |
| BASE-2 | pass | late input per plan line 79 semantics as the brief states; Write without the PTY Busy rule (plan 170, 237, P-12); deviations listed |
| BASE-3 | pass | `fix1/red-unit.log`, `fix1/red-mutations.log` |
| BASE-4 | pass | trimmed outputs above; logs in `qa-artifacts/R5/fix1/` |
| BASE-10 | pass | `cargo test -p vr-server`, clippy -p, guard once (plus one rerun after the concurrent merge) |
| BASE-14 | pass | no waits or loops; long commands finished within the foreground limit |
| BASE-15 | pass | killed nothing; test helpers are reaped by the tests |
| BASE-16 | pass | reused vr-proto limits (`MAX_FILE`, `MAX_DATA`), std mpsc; capabilities.md updated |
| BASE-19 | pass | progress lines under `## Fix round 1` |
| BASE-25 | pass | guard as written, `fix1/guard2.log` both parts exit 0 |
| BASE-38 | pass | rustfmt on the 4 own files only |
| BASE-46 | pass | final test, clippy and guard after the last code change |
| BASE-51 | pass | `cmp … identical` lines in `fix1/red-mutations.log`; copies deleted afterwards |
| COST-8 | pass | Edit and `perl -pi -e`; no python |
| COST-9 | pass | nothing left running (strace and helper children exit in the tests) |
| COST-13 | pass | throwaway files only in `qa-artifacts/R5/fix1/` |

DONE R5
