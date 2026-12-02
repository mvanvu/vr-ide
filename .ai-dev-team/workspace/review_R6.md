# Review R6 — vr-remote core (client session)

Scope: `git -C .claude/worktrees/agent-afc21ee6dc15573ca show 07efd46` (R6 only; master merge 5528056 not reviewed). Mode: code + security. Tools available: Read, Bash (read-only use), Write (this file only), Skill.

## Files read
| File | Status |
|---|---|
| crates/vr-remote/src/session.rs | read (whole file) |
| crates/vr-remote/src/remote.rs | read |
| crates/vr-remote/src/error.rs | read |
| crates/vr-remote/src/transport.rs | read |
| crates/vr-remote/src/builds.rs | read (enum moved out, re-export only) |
| crates/vr-remote/src/lib.rs | read |
| crates/vr-remote/tests/session.rs | read (test list, harness, source scan, flood/credit/fuzz tests) |
| .ai-dev-team/capabilities.md | read |

Contract fit checked against main-tree `crates/vr-server/src/conn.rs` (R5): the server ignores late client Data/End/Cancel for streams at or below `max_seen`; it never queues a frame after a stream's `Res`, and once a stream has used the bulk lane it stays there, so a `Res` cannot overtake its own Data; it echoes `Pong`; `Welcome.server` is `CARGO_PKG_VERSION`. Shapes, ids (Hello = 1, Ping = 0), initial credit 262144, `MAX_FILE` Read cap all match the plan's `### Wire`.

## Findings

[minor] crates/vr-remote/src/session.rs:443 — the answer to a cancelled stream comes back as `Disconnected`, not `Cancelled`
Scenario: the caller calls `st.cancel()` and then `st.recv()` (no deadline). The server answers `Res(Err(Cancelled))`. `dispatch` removes the slot and returns without sending anything, so the `Sender` is dropped and `recv` returns `RemoteError::Disconnected` while the link is still up. An adapter (R17/R19) that treats `Disconnected` as "link down" will then report the wrong cause.
Fix: for a cancelled slot that has not overflowed, send `Delivery::Fail(RemoteError::Cancelled)` before dropping it (the stream already returned if it timed out).

[minor] crates/vr-remote/src/session.rs:646-658 — an early end right after the marker is reported as `Timeout(Starting)`
Scenario: the helper prints the marker and then exits, or sends a bad frame, before `open(hello)` runs. The state becomes `Dropped` or `Violated`, `open` returns `Disconnected`, and the user gets "timed out while starting the helper" at once. It should be `Ssh` (with the tail) or `Protocol(v)`.
Fix: map `Disconnected` through `sh.state()` here too, as lines 679-690 already do.

[minor] crates/vr-remote/src/error.rs:118 — `Proto { server }` gives a misleading message when only the server string differs
Scenario: the helper speaks proto 1 but is a different build (`Welcome.server` does not match). The user sees "different version (protocol 1)", which is this client's protocol number too. The action (reinstall once) is correct.
Fix: word the message without the number (e.g. "the remote helper is a different build"), or add the server version to the variant (sanitized, capped).

[low] crates/vr-remote/src/error.rs:73 — CWE-532: `ConnectError` derives `Debug`, which includes the pre-marker text in `StartGarbage.details` / `Ssh.tail`
Data path: the remote shell's pre-marker output → `details()` → field → `tracing::warn!(?err)` in a later caller (R14/R28).
Exploit: none within R6; R6 logs no `ConnectError`. A caller that logs `{:?}` would write the shell's banner/MOTD text into the client log, which SEC-R26 bans.
Fix: a manual `Debug` that prints `details: <n bytes>` / `tail: <n bytes>`, the same way `Nonce` is redacted.

[minor] crates/vr-remote/src/session.rs:401-419 — the queue caps count wire body bytes, not decoded memory
Scenario: a hostile server fills the 32 MiB session cap with `DirBatch` / `Files` events of short names (`BATCH_MAX` 16384 entries per 256 KiB body). A decoded `Vec<DirEntry>` costs about 4× its wire size, so client memory reaches about 128 MiB before the cap triggers. It is still bounded, so SEC-R29 holds.
Fix (optional): weight `Evt` items by an estimate (entries × size_of + body), or keep the caps and document the factor.

Deviations judged:
- Extra `ConnectError` fields/variants (`StartGarbage { details }`, `Ssh { code, tail }`, `Protocol(Violation)`): accepted. The plan already names StartGarbage/Proto/Timeout/Ssh; the tail stays out of `Display`.
- Extra `RemoteError` variants (`Rpc`, `Busy`, `Timeout`, `Cancelled`, `Overflow`, `Invalid`): accepted, and needed by SEC-R29 and the deadline/cancel logic.
- `pipe()` on `UnixStream::pair()`: accepted. The pair is anonymous, never bound and never listening; it runs in the client process only, and `shutdown(Both)` is needed for the stall/violation kill. SEC-R4 (the helper opens no socket) is not touched.
- testkit split to R6b: out of scope, as the brief says.

## Rule check R6
| Rule | Result | Evidence |
|---|---|---|
| AC-R13 | pass (session part) | session.rs:1129-1152: stall 15 s after the last rx → `end(Stalled)` kills the transport and fails every slot; `recv`/`open` fail at once when not Connected (746, 889); remote.rs:276 maps it to `LinkState::Stalled` + `StateChanged`. Tests `silence_stalls…`, `remote_reports_state_changes…`. Backoff/login belong to R21/R29 |
| AC-R22 | pass (client part) | every bad frame → one `end(Violated)`, idempotent at 346, so there is one final state and one `StateChanged(Failed)`; no unwrap/expect/panic (source scan); `Violation` is `Copy` with ids/kinds only; truncated EOF → `Violated(Truncated)` (1084) |
| SEC-R5 | pass | start line queued first, writer only (609-615); fresh 128-bit nonce via getrandom loop (547-557); `MarkerScanner` 64 KiB cap → `StartGarbage` with a sanitized tail kept only in `details`; 15 s `recv_timeout` → `Timeout(Starting)` + killer; reads are 16 KiB chunks, memory bounded |
| SEC-R6 | pass | `FrameDecoder(Side::Server)` + `from_frame`; unknown stream / wrong answer / unexpected Evt/Data/End / over limit / over credit / unsolicited Pong → disconnect (427-521); 64-stream cap (749); late frames only for streams this client cancelled |
| SEC-R7 | pass | exhaustive `ServerMsg`/`Response`/`Event` matches with no catch-all (source scan); no fs/process API in the core (scan); `Welcome.proto == PROTO && server == expect_server` exact (700-705); the server can only answer or push onto client-opened streams |
| SEC-R10 (tail) | pass | `error::details` = vr-git filter + U+2028/2029, CR stripped, 16 KiB cap; `server_text` 256-char cap for `Busy`/`Io`/`BadRequest`; HostInfo is documented as raw for the UI's sanitizer |
| SEC-R26 | pass (client) | every `tracing::` line in session.rs logs stream id, op, size, ok-flag, error kind or violation only; nonce never logged; Debug-of-ConnectError hazard filed as low |
| SEC-R29 | pass (client mirror) | 16 PTYs / 64 streams → `Busy` without sending; 4 MiB per stream / 32 MiB per session → that stream gets `Overflow` + Cancel, link stays up; PTY data ≤ granted credit; Read ≤ min(max, 16 MiB), GitRun ≤ max_output |
| BASE-1 | pass | commit touches only the vr-remote files + capabilities.md |
| BASE-2 | pass | vr-proto untouched; wire shapes match the plan and R5's conn.rs (see contract-fit note) |
| BASE-3 | pass | red.log (compile red), mutation.log shows M1/M2 FAILED, resume-verify.log 38 passed |
| BASE-9 | pass | every server frame validated before use; requests bound-checked before queueing (759-762) |
| BASE-16 | pass | reuses vr-proto decoder/scanner/limits and `vr_git::sanitize_line`; capabilities.md updated |
| BASE-25 | pass | guard-fmt.log / guard-clippy.log for the workspace guard (`Finished`, exit 0) |
| BASE-32 | pass | D32: no resume fields; D41: 16 PTYs; D50: Hello = 1, Ping/Pong on 0 |
| BASE-51 | pass | mutation copy + `cmp` noted; committed session.rs has no `true \|\|` / `false &&` mutation left |

APPROVED

---

# Re-review R6 — quick pass 1

Scope: `git -C .claude/worktrees/agent-afc21ee6dc15573ca diff` (uncommitted, on top of 07efd46 + 5528056). Notes: `04_dev_R6.md` → `## Quick pass 1`.

## Files read
| File | Status |
|---|---|
| crates/vr-remote/src/session.rs | read (diff) |
| crates/vr-remote/src/error.rs | read (diff) |
| crates/vr-remote/tests/session.rs | read (diff: 6 new tests) |

## Earlier findings
| Finding | Result |
|---|---|
| minor 1 (cancelled stream → `Disconnected`) | fixed: session.rs:448-457 sends `Fail(Overflow)` when the stream overflowed, else `Fail(Cancelled)`. A timed-out stream is already `done`, so the extra item is drained on drop. Test `a_cancelled_stream_that_did_not_overflow_reports_cancelled` |
| minor 2 (early end → `Timeout(Starting)`) | fixed: `ended_error` (session.rs:1026-1039) is used on both the `open` and the `recv` paths: `Violated` → `Protocol(v)`, otherwise `Ssh { tail }`. Tests `marker_then_end_of_output…`, `marker_then_bad_bytes…` |
| minor 3 (Proto wording) | fixed: the text says "not the version this vr-ide expects (it reports protocol N)". Accepted |
| low 4 (Debug leaks pre-marker text) | fixed: the manual `Debug` (error.rs:231-261) prints `why_len` / `details_len` / `tail_len`. `HelperFileChanged` drops its (local) path; `Step`, `Violation` and `u16` carry no remote text. No remote string can reach `{:?}`. Test `debug_of_connect_errors_never_prints_remote_text` |
| minor 5 (caps count wire bytes) | documented, not changed. **Accepted**: memory stays bounded (about 128 MiB per session in the worst case) and SEC-R29 asks for a bound, not a figure |
| extra: `SHUTDOWN_DEADLINE` 10 s | accepted. The server's `procs::cleanup` is still a stub in the main tree (R11 sets its timing); 10 s ≥ the ~8 s noted by the R5 reviewer. The test pins ≥ 8 s |

Nothing else changed: the diff holds only these edits and their tests.

## New findings

[minor] crates/vr-remote/src/session.rs:1085 — the tail sent with "started" includes the start marker and any bytes after it
Scenario: the helper prints "cannot start" and then the marker, and the link ends. `tail` was extended with the whole chunk before `scanner.feed`, so `Ssh.tail` / Details shows `cannot start` and then `^@VRS1 <32-hex nonce>` plus sanitized frame bytes. The nonce is single-use and that launch is already dead, so nothing is exploitable; but the Details view shows protocol noise that was never shell output.
Fix: drop the last `rest.len() + start_marker(&nonce).len()` bytes from `tail` before sending it, at most `tail.len()`. A marker split across two chunks leaves only a partial line, which is acceptable.

[minor] 04_dev_R6.md `### Rule compliance (quick pass 1)` — several BASE rows give evidence that does not match the rule. Example: BASE-2 "each finding has a test", and BASE-3 / BASE-4 / BASE-9 are relabelled differently from the first table. The evidence itself (tests, red proofs, guard) exists, so this is a reporting defect, not a code defect.
Fix: reuse the rule meanings from the first table.

## Rule check R6 (quick pass 1)
| Rule | Result | Evidence |
|---|---|---|
| SEC-R26 | pass | manual `Debug` prints lengths only; no new `tracing::` line in the diff |
| SEC-R5 / SEC-R10 (tail) | pass | the handshake tail still goes through `error::details` (sanitized, 16 KiB cap); marker-in-tail filed as minor |
| SEC-R29 | pass | caps unchanged; the bound is documented |
| AC-R13 / AC-R22 | pass | error mapping: a violation stays `Protocol`, an EOF stays `Ssh`; one final state |
| BASE-1 | pass | diff only in vr-remote session.rs, error.rs, tests/session.rs (+ notes) |
| BASE-3 | pass | red proofs for all 6 new tests in the notes (mutation copies in qa-artifacts/R6q, `cmp` ok) |

APPROVED
