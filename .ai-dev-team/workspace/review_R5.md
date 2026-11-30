# Review R5: vr-server core (code + security)

Tools available: Read, Bash (read-only git/grep), Write (this team file only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-server/src/conn.rs:719-736 — An early answer on a Write or PTY stream makes in-flight client input drop the whole connection (BASE-2)
Scenario: The client sends `Write` + Data + Data + End (or keystrokes to a PTY). The handler answers early (Conflict, Denied, today's `Unsupported` stub, or the PTY exits) and returns, which drops the inbox `Receiver`. The first late Data hits `TrySendError::Disconnected`, so `inbox = None`. The next Data or End then reaches the `inbox.is_none()` branch and returns `Exit::Drop(DropReason::UnexpectedData)`. The connection is lost, and with it every terminal and open editor. The client cannot avoid this: it has not seen the `Res` yet. Plan §wire line 79 makes only frames for *unknown* streams an error. If the entry was already pruned, the same frames are ignored, so behaviour depends on the stream count. `conn_late_frames_of_a_finished_stream_are_ignored` covers only Stat + Cancel/Credit.
Fix: Keep a `takes_input: bool` in `Entry` (or `StreamShared`). Return `UnexpectedData` only when `!takes_input`. A stream that took input but whose inbox is gone (disconnected, full or answered) ignores the frame. Add a test: a Write handler answers at once, then the client sends Data ×3 + End + Ping and gets a Pong.

[major] crates/vr-server/src/conn.rs:819-822, 726-734; dispatch.rs:240-242 — Write uploads get the PTY rule "16 frames then Busy" with no flow control (BASE-2, plan deviation not listed)
Scenario: A user saves a 3 MiB file (48 Data frames, no client→server credit for Write per plan line 169). The loop moves frames from the pipe at link speed. A fs_write handler that blocks on disk or NFS for ~10 ms lets the 17th frame find the inbox full. The save then fails with `Busy("input queue full")`. On the in-process testkit pipes this is a race in every large-save test. The plan scopes the 1 MiB queue + Busy to PTY input only (line 237, P-12). The notes present it as "falls out of this" and do not list it under Deviations.
Fix: Size the Write inbox from the declared `size` (≤ `MAX_FILE`, so ≤ 257 frames). Bound total queued input bytes per connection (e.g. 32 MiB, over → Busy for the new stream). Data past `size` → `TooLarge`. Or document as a hard contract for R13 that the Write handler drains input into memory before any disk I/O, and add a test that proves a slow handler still receives a 4 MiB upload.

[minor] crates/vr-server/src/conn.rs:673-682 — Frames for a skipped, never-opened id ≤ max_seen are ignored, not a protocol error (SEC-R6)
Scenario: The client opens 1, then 5, then sends Data on 3. The frame is ignored as "late". The notes claim that never-opened ids → `BadStream`, but that only holds for ids > max_seen. There is no memory or security impact.
Fix: Track ids that ended (or keep `max_seen` plus a set of ids that were opened), or correct the notes and capabilities.md.

[minor] crates/vr-server/tests/conn.rs:933-968 — The SEC-R4 source scan does not look for `bind`, `listen` or `socket` FFI declarations
Scenario: `main.rs` already declares `extern "C"` functions. A later `fn socket(...)`/`fn bind(...)` declared the same way would pass the scan. The threat model's Verify asks for a grep on `bind`/`listen`.
Fix: Add `fn socket`, `fn bind`, `fn listen`, `fn mkfifo`, `mknod` to `banned` (scan `extern` blocks).

Notes for later tasks (not defects): R11 must give children explicit stdio, because fds 0/1 are inherited without CLOEXEC. `Shutdown` answers only after `procs::cleanup`, so R6 must allow up to about 8 s.

Deviations judged: handler stubs in other module files are accepted (needed for routing). Accepted as well: start line/marker inside `serve` (BASE-23), extra `ServeOptions` fields, `Welcome.server` set to the crate version, a second Hello closing without an answer, and SIGHUP through a 2-symbol FFI self-pipe (async-signal-safe; exec resets the handler). The Write/Busy deviation is not accepted (finding 2).

## Files read
- crates/vr-server/src/conn.rs: read (whole file; the unit tests skimmed)
- crates/vr-server/src/dispatch.rs, lib.rs, main.rs, limits.rs, hello.rs, log.rs: read
- crates/vr-server/src/{fs_read,fs_write,git,procs,pty,search,watch}.rs: read (stubs)
- crates/vr-server/tests/conn.rs: read (the binary, late-frame and source-scan tests; the rest by name)

## Rule check R5
| Rule | Status | Evidence |
|---|---|---|
| AC-R3 | pass (R5 part) | `hello.rs:234-260` install id beside the version dir; Welcome carries proto + version; `conn_binary_is_hardened…` |
| AC-R22 | pass (R5 part) | bounded decoder → `Input::Bad` → drop (`conn.rs:500-505,650`); `conn_hostile_frames…`; log API static names only |
| SEC-R4 | pass | no socket API in src or manifest; `/proc/<pid>/fd` has no `socket:`; scan gap is F4 (minor) |
| SEC-R5 | pass (server part) | `serve_with` waits for `read_start_line` ≤ silence, marker first (`conn.rs:548-559`); bad line → nothing written, exit 5 |
| SEC-R6 | fail (minor, F3) | 64-stream cap, bounded queues, no unwrap/expect/panic (`lib.rs:8-11`); frames for skipped ids are ignored |
| SEC-R20 (detection) | pass | EOF/Hangup/Silence → cancel non-PTY, close, `stop_reading`, `wait_grace`, `cleanup` (`conn.rs:587-602`); subreaper `main.rs:39` |
| SEC-R26 | pass | `log.rs` 0600, NOFOLLOW, 1 MiB + one rotation, `&'static str`-only API; dumpable 0, core 0/0 `main.rs:31-38` |
| SEC-R28 | pass | `check_ids` before hardening; nothing on stdout (`lib.rs:63-71`, `main.rs:100-106`) |
| SEC-R29 | pass (R5 part) | `MAX_STREAMS` → Busy (`conn.rs:805-813`); interactive 8 MiB → Overflow; bulk 1 MiB backpressure |
| BASE-1 | pass | `git status` shows only `crates/vr-server/**` changed among the crates |
| BASE-2 | fail (F1, F2) | late-input drop and Write/Busy rule contradict plan lines 79, 169, 237 |
| BASE-3 | pass | `qa-artifacts/R5/red.log` (unresolved imports); M1–M5 FAILED in `red-mutations.log` |
| BASE-4 | pass | `final-test.log` 22 + 28 passed; `guard2.log` clippy exit 0 |
| BASE-8 | pass | Cargo.toml / Cargo.lock unchanged |
| BASE-9 | pass | every client frame goes through the vr-proto decoder; Welcome fields cut to bounds; `rpc_io` text is the error kind only |
| BASE-16 | pass | Reuse table believable (signal-hook is not in vr-server's manifest); vr-proto marker and framing reused |
| BASE-25 | pass | guard as written, fmt + clippy exit 0 (`guard.log`, `guard2.log`) |
| BASE-38 | pass | `fmt --all --check` exit 0; no file outside vr-server touched |
| BASE-51 | pass | `cmp … identical` for each mutation in `red-mutations.log` |
| no unwrap/panic outside tests | pass | crate-level `deny(unwrap_used, expect_used, panic)` for non-test; `main.rs` uses none |

CHANGES_REQUESTED

---

# Re-review R5: fix round 1

Scope: the current `crates/vr-server/src/{conn.rs,dispatch.rs,limits.rs}` and `tests/conn.rs` (the baseline copies were deleted, so I read the changed regions in full: `conn.rs` 477-568, 760-1028; `dispatch.rs` 100-160; `limits.rs`; `tests/conn.rs` 845-912 plus the source scan). No crate other than vr-server is touched.

## Earlier findings
- F1 (late input drops the connection): **fixed.** `InputRule::Pty`/`Write` with `tx = None` ignore later Data/End (`conn.rs:827-878`). `UnexpectedData` remains only for `InputRule::None`. Streams answered at open (TooLarge, Busy) are not in the table, so their frames go to `unknown_stream` and are ignored as late frames.
- F2 (Write under the PTY Busy rule): **fixed.** Write uses an unbounded channel. Its content is bounded by the declared `size` (≤ `MAX_FILE`, reserved in the 64 MiB connection budget before any Data) and by `size/1024+2` frames. Busy comes only at open (budget) or for frame abuse. `left` is checked before the send, so the upload cannot outgrow its reservation.
- F3 (skipped ids): **fixed.** `Gaps` records `max_seen+1 ..= stream-1` (no overflow: the guard ensures `max_seen < u32::MAX-1`). `unknown_stream` and Cancel return BadStream for a gap id; a Req for a gap id is BadStream through `stream <= max_seen`. On eviction past 1024 ranges, a frame for an old skipped id is ignored. It allocates nothing and reaches no handler, so that is harmless.
- F4 (source scan): **fixed.** FFI names were added (M11 red). The strace syscall test (M10 red) and the `/proc/<pid>/fd` PermissionDenied assertion are stronger than what SEC-R4 asked for.

## Budget release paths (checked)
- Cap-Busy and TooLarge return before `Reservation::take`. Budget-Busy holds nothing.
- Thread spawn failure drops the closure, then the `Stream`, then the reservation.
- A handler panic unwinds and drops the `Stream`.
- On a drop or Shutdown the cancel flag makes the handler return.
- After a client Cancel the budget stays held until the handler returns (documented; the cost is bounded).
- The CAS loop in `Reservation::take` cannot overshoot `cap`. `fetch_sub` on drop is exact.
- When the handler returns, the Receiver is dropped and std mpsc discards the queued messages. The next loop send fails and sets `tx = None`.

## New findings
[minor] crates/vr-server/src/dispatch.rs:110,151 — The budget is tied to `Stream`, not to the input `Receiver`
Scenario: a future R13 handler calls `take_input()`, answers with `finish()` (which drops the reservation) and keeps reading the receiver on another thread. The loop keeps forwarding up to `size` bytes per stream that no budget covers. This is bounded per stream (16 MiB), but the connection-wide cap no longer holds. Today it is only a doc rule ("must not keep the input past that").
Fix: move the `Reservation` into a wrapper returned by `input()`/`take_input()` (e.g. `Input { rx, _res }`), so the budget lives exactly as long as the receiver.

[minor] crates/vr-server/tests/conn.rs:849-850 — `cargo test -p vr-server` now fails on any machine without `strace`
Scenario: a contributor or CI image without strace (or with ptrace blocked: Yama scope 3, some container seccomp profiles) sees a red crate test that has nothing to do with their change. The dependency is not stated in `project-profile.md` or the README.
Fix: record strace as a test prerequisite in the profile's test section (and in R23's docs). Alternatively put the test behind an env flag that CI always sets, so a missing strace still fails CI but local runs say clearly what is missing.

## Deviations (round 1) judged
- The connection answers `TooLarge` before the handler: accepted (plan line 170; one place).
- Data/End after a Write's End is dropped silently: accepted (nothing is forwarded or allocated; frames stay bounded by the reader queue).
- Client contract of at most `size/1024+2` frames per Write: accepted. The leader must put it in R17's brief and in the plan's wire section, or R17 may split differently.
- Frames for pruned streams are ignored even when they are Data for a non-input stream: accepted (harmless; the only alternative is unbounded memory of ended ids).

## Files read (round 1)
- crates/vr-server/src/conn.rs: read (changed regions + new unit-test names)
- crates/vr-server/src/dispatch.rs: read (Stream, reservation)
- crates/vr-server/src/limits.rs: read
- crates/vr-server/tests/conn.rs: read (fd check, strace test, scan)
- Evidence: `qa-artifacts/R5/fix1/{red-unit,red-mutations,final-test,guard2}.log`: read; matches the notes (4 red panics, M6–M11 FAILED, `cmp` identical, 30 + 29 green, clippy exit 0)

## Rule check R5 (round 1 — changed rows; other rows stand)
| Rule | Status | Evidence |
|---|---|---|
| BASE-2 | pass | late input ignored (plan line 79); Write rules per plan line 170; PTY Busy only (line 237/P-12); deviations listed and accepted |
| SEC-R4 | pass | strace syscall test + widened scan (M10/M11 red); fd table unreadable = not dumpable |
| SEC-R6 | pass | skipped ids → BadStream (`conn.rs:776-784,896-898`); Write memory ≤ size within the 64 MiB budget; gaps ≤ 1024 |
| SEC-R29 | pass (R5 part) | 64-stream cap unchanged; per-connection input budget `limits::INPUT_BUDGET` |
| BASE-3 | pass | `fix1/red-unit.log` (4 panics on the old loop), `fix1/red-mutations.log` M6–M11 |
| BASE-25 | pass | `fix1/guard2.log` fmt + clippy exit 0 (rerun after the concurrent R7 merge broke vr-ide) |
| BASE-51 | pass | `conn.rs`/`main.rs restored: identical` |

APPROVED

## FR-4 oracle check
Change (worktree fr4, `crates/vr-server/tests/conn.rs:517-538`): silence 400 → 1000 ms, ping loop 1200 → 2500 ms (ping every 100 ms). Assertions unchanged: Pong for each ping, `expect_closed`, a drop in under 3 s after the quiet starts, `End::Dropped(Silence)`.
- **Never drops**: caught. `expect_closed` fails (WAIT), or the `< 3 s` bound fails.
- **Ignores pings** (deadline not reset, or no Pong): caught. The drop comes at about 1 s, inside the 2.5 s loop, so `recv` gets `None`. A missing Pong fails `assert_eq`.
- **Drops too early**: only partly caught, the same as before the change. A drop less than about 100 ms after a ping fails the loop. A server that drops at, say, 0.5 × silence passes both the old and the new test, because nothing bounds the quiet time from below.
- The change only adds slack where load can delay the client. It weakens no assertion, and the loop still covers 2.5 silence windows. The coverage is no weaker than R5's original oracle.

Recommended in the same FR (strengthens the test; load cannot make it flaky because load only delays a drop): after `expect_closed`, add `assert!(quiet.elapsed() >= Duration::from_millis(850), "no drop before the silence window")`. This is 1000 ms minus the 100 ms sleep since the last ping, minus 50 ms of slack.

Side note: the FR-4 notes report `conn_helper_source_opens_no_socket_or_fifo` red on master. `src/search.rs` contains `fn accept(`, which is a real hit of the SEC-R4 scan pattern from R5 round 1. Before merge it needs its own task: rename the function, or narrow the pattern to `extern` blocks.

AGREED

## FR-4 round 2 review
Scope: commit `cb663da` on `fr4b-task` (worktree `.claude/worktrees/fr4b`). `src/conn.rs` `Conn::run` now sets the deadline after `on_msg` (one line moved), and the commit adds the unit test `conn_slow_frame_handling_is_not_client_silence`. tests/conn.rs is unchanged, and the oracle check (with the ≥ 850 ms lower bound) still holds.

### SEC-R20 judgement of the source change
- **No way for a client to avoid a drop it should get.** The window now starts when the loop finishes a frame instead of when it takes one. A client therefore gains at most the time `on_msg` itself takes, and only for that one frame; after that it must send again within `silence`.
- **The loop thread blocks only on Hello.** Every request goes to its own thread (`start` only spawns: `conn.rs` `.spawn(move || handler(...))`). Write input uses an unbounded `send`, PTY input uses `try_send`, Cancel and Ping only take the short `Out` lock. So a long Write, a PtyOpen or a stuck handler never holds the loop, and silence keeps counting while they run. Hello (`install_id` fsync, `/etc/passwd`) blocks the loop, but it runs once: a second Hello is `HelloOrder`.
- **EOF / SIGHUP / protocol error / writer failure: unchanged.** They arrive as `Input::Eof` / `Hangup` / `Bad` or through `out.failed()` and are handled on the next turn, exactly as before. A frame whose handling hangs forever (Hello on a hung install dir) also hides EOF and SIGHUP until it returns. That was already true before this change, so it is not a regression.
- The source change is a correct fix for a real SEC-R20 measurement defect. The reproduction in g/it19 (1478 ms Hello right after a relink) supports it.

### Finding
[major] crates/vr-server/src/conn.rs (new test, the `sleep(silence / 3)` + `Ping(2)` + `Eof` tail) — The new test has 200 ms of scheduling slack, the same class of flake this FR fixes
Scenario: after `drop(held)` the loop sends Pong(1) and starts a 300 ms window. The test thread sleeps 100 ms, then sends Ping(2) and Eof. If the test thread wakes more than about 200 ms late, the loop drops for `Silence` and the assertion fails. The FR's own traces show the client's 100 ms sleep waking after 228 ms under load (notes, loop d), which leaves about 70 ms of margin in exactly the conditions this FR targets.
Fix (keeps red on the old code): after `drop(held)`, poll until Pong(1) is queued (`out.lock().inter.len() >= 2`, the same way the test waits for Pong(0)), then send `Input::Eof` at once (drop the sleep and Ping(2)). Raise `silence` to 500 ms (hold `2 * silence`).
- Old code: the deadline has already passed when `on_msg` returns, so `recv_timeout(0)` times out before the test even sees Pong(1). The test stays red.
- New code: a 500 ms window against a 5 ms poll plus one channel send.

### Rule check (FR-4 round 2)
| Rule | Status | Evidence |
|---|---|---|
| SEC-R20 (detection) | pass | deadline measures client silence only; slow handlers are off the loop thread; EOF, SIGHUP and protocol drops unchanged |
| BASE-3 | pass | red 3/3 `left: Some(Silence) right: Some(Eof)` on the old code, then green (notes) |
| BASE-42 / test stability | fail (major, finding above) | new test slack 200 ms against observed wake-ups of up to 228 ms under load |

CHANGES_REQUESTED

## FR-4 round 2 re-check
Scope: commit `14c7e60` (test only, `conn_slow_frame_handling_is_not_client_silence`).
- Round 2 finding: **fixed.** `silence` is now 500 ms and the lock is held `2 * silence`. After `drop(held)` the test polls until `inter.len() >= 2` and sends `Eof` at once. No writer thread drains `inter`, so the only frames there are Pong(0) and Pong(1). On the fixed code the window is 500 ms, against one 5 ms poll plus one channel send; a false fail needs a stall of about 495 ms.
- Still red on the old code. There the deadline has already passed when `on_msg` returns, so `recv_timeout(0)` runs microseconds after Pong(1) is queued, well before the 5 ms poll sees it. The notes show 3/3 `Some(Silence)`. If the test thread were extremely lucky, the old code could pass by accident; that would weaken the red proof but never makes the fixed code fail. Acceptable.
- Source unchanged since round 2. The SEC-R20 judgement above stands.

| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | red 3/3 on the old code, then green 30/30 (notes) |
| BASE-42 / test stability | pass | 500 ms window against a poll of about 5 ms |

APPROVED
