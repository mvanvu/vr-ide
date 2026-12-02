# Review P2-6 — orch MCP server core and stdio bridge (round 1)

Scope: `git -C .claude/worktrees/p2-6 diff master...HEAD` (ce15b13 + merge a2ebf75).
Tools available: Read, Bash (read-only use), Write (this file only), Skill.

## Verdict: CHANGES_REQUESTED

Counts: high 1, medium 1, low 2 (code: major 2, minor 2 — the same findings).

Test run (merge check): `cargo test -p vr-ide --lib -- orch::mcp orch::peer orch::mcp_proto cli::tests::mcp_bridge place_audit` (run-heavy, target-rev deleted after) → 43 passed, 1 failed, 1 ignored. All P2-6 tests pass. The failure is `place_audit_no_file_rises_above_its_baseline`, which lists only `orch/heavy.rs` (28 lines, row 0) and `orch/store.rs` (57 lines, row 0). Those files come from master (P2-5 and P2-2), so master is broken too and P2-6 did not cause it. The leader or the next merger must add BASELINE/MARKED rows for them. `orch/mcp.rs` and `orch/peer.rs` pass both place-audit tests, and the branch already contains master 8ecd497.

## Findings

### F1 [high / major] crates/vr-ide/src/orch/mcp.rs:550,561-562 — CWE-367 SO_PEERCRED pid checked after a client-controlled delay: a worker can pass the tree check as the leader through pid reuse (SEC-O5 fail)
Data path: `peer_cred` at accept (pid W) → the client chooses when to send the auth line (and with F2 can hold it open indefinitely) → `authorize` → `peer::check` reads `/proc/W/stat` only then.
Exploit: code running in a worker tree (prompt-injected worker, or a test it runs through run_heavy) reads the leader token (from the leader's `--mcp-config` or `/proc/<bridge>/environ`, both same uid — the replay case SEC-O5 names). Process W connects, hands the fd to its child and exits; its parent reaps it. The child burns pids until the pid allocator reaches W, watches `/proc/W` until a process of the leader tree (the leader spawns bash/bridge processes constantly) takes pid W, then sends `{"vr_ide_auth":"<leader token>"}`. The walk now starts at a leader-tree process and returns `Role::Leader` for a connection owned by the worker (merge_task, spawn_agent, board_* ...). Root pinning by start time protects only the root, not the peer.
Impact: privilege escalation worker → leader; high effort (pid wrap) but nothing in the code bounds the window.
Fix: capture the peer at accept, not at auth: read the peer's `ProcStat` (start time) right after `peer_cred`, and in `authorize` re-read `/proc/<pid>/stat` and refuse unless the process still exists with the same start time (or hold a pidfd from `pidfd_open`/SO_PEERPIDFD and check it is not yet readable after the walk). Add a test with a fake `ProcTable` whose peer pid changes start time between accept and auth → refused.

### F2 [medium / major] crates/vr-ide/src/orch/mcp.rs:52,58,522-525,543-544,558 — CWE-400 the 5 s auth timeout is per read and unauthenticated connections take the 32 slots: the leader's bridge can be locked out
Data path: any same-uid process → connect ×32 → each sends one byte of the auth line every < 5 s.
Exploit: `SO_RCVTIMEO` restarts on every byte, and `read_auth` accepts an auth frame up to `MAX_FRAME` (1 MiB), so one slow connection can stay in the auth phase for weeks; 32 of them fill `MAX_CONNECTIONS`. Every later connection — the leader's bridge after a restart or `/mcp` reconnect, a new worker — is accepted and closed at once (no event), and the bridge exits 3 "the server refused this session". Authenticated connections are not capped per root either, so one worker tree can also hold all 32. Reachable by worker code (same uid as above).
Impact: the native team channel stops working for the leader and new workers until vr-ide restarts; the refusal is misreported.
Fix: a total auth deadline (`Instant` checked in the auth read loop, or close from a timer), an auth-line cap of ~128 bytes instead of 1 MiB, a per-root connection cap (e.g. 4) checked after authorize, and keep slots for authenticated sessions (count unauthenticated connections separately, e.g. ≤ 8). Emit `ServerEvent::Refused { reason: "connection limit" }` when dropping. Test: 32 idle connections then a valid leader connect still succeeds; a byte-per-second auth line is closed after 5 s total.

### F3 [low / minor] crates/vr-ide/src/orch/mcp.rs:479-482,492-494 — revoke and Drop leave connections open
`revoke` closes an open connection only at its next message, and Drop shuts down only authenticated connections in `live`; connections still in the auth phase (or idle revoked ones) keep their thread, slot and `Arc<Shared>`. With F2's fix this shrinks to seconds; otherwise tag `live` entries with the token and shut them down in `revoke`, and register the stream in `live` before the auth read.

### F4 [low / minor] crates/vr-ide/src/orch/mcp.rs:671-690 — timed-out call threads are unbounded
Each call that passes `call_limit` leaves its thread running; a tool that hangs (e.g. waiting on the app thread) leaks one thread per retry, and the model is told to retry. Calls are serial per connection, so the growth is one per 50 s per connection — minor, but count running call threads and refuse new calls of a tool above a small cap with a clear error.

## Checked, no finding
- Run dir: lstat leaf, real dir, owner euid, mode exactly 0700, never re-moded; created 0700; checked before bind; socket 0600 inside; path ≤ 107 bytes; stale socket unlinked only on ECONNREFUSED, non-socket and live socket refused. Parents of the leaf are followed (same uid only) — acceptable.
- Token: 256 bits from getrandom, strict 64-hex parse, constant-time compare, Debug redacted, refusal reasons and events never carry it. Env transport: readable by the same uid like the 0600 config; acceptable under SEC-O5 because the tree binding is the guard — but see F1.
- Tree walk: tgid from SO_PEERCRED, fields after the last `)`, depth 64, loop/gap/init stop, root start-time pinned; reparented or exited parents fail closed; leader token refused from a worker tree nested in the leader tree; worker token refused outside its root.
- Frames: cap checked before extend (≤ cap + 8 KiB buffer); serde_json recursion limit 128, big numbers become f64, invalid UTF-8 → parse error; ids limited to string/integer; error echoes clipped to 64 chars; schema check depth 16; arguments validated before the call.
- Bridge: token from env only, argv form exactly 3 args with an absolute path, no shell, exits 0 when either side closes, 2/3/1 codes; dispatch in main.rs before the panic hook and session.
- Place markers: `// place: local-state` with "local-only (SEC-O13)" comments on the two import lines; MARKED rows match. The remote-window refusal is P2-0 (row says so).

## Rule check P2-6
| Rule | Status | Evidence |
|---|---|---|
| BASE (scope, tests inside, notes) | pass | 6 files, all in the row (place_audit row leader-approved, step 7); tests inside each module |
| BASE-10 related tests | pass | notes Evidence + reviewer rerun |
| COST (run-heavy, nothing left running) | pass | notes; bridge children reaped by watchdog |
| SEC-O4 | fail | dir/token/frame/path/stale rules pass; bounded resource use of the endpoint fails (F2) |
| SEC-O5 | fail | tree binding bypassable through peer pid reuse after a client-chosen delay (F1) |
| SEC-O13 | pass (partial by design) | markers present; refusal belongs to P2-0 |

## Files read
- crates/vr-ide/src/orch/mcp.rs — read (non-test part line by line; test names)
- crates/vr-ide/src/orch/mcp_proto.rs — read (non-test part)
- crates/vr-ide/src/orch/peer.rs — read (whole)
- crates/vr-ide/src/cli.rs — read (diff)
- crates/vr-ide/src/main.rs — read (diff)
- crates/vr-ide/src/place_audit_tests.rs — read (diff + MARKERS)

## Round 1 (a018864)

### Verdict: CHANGES_REQUESTED (1 new major; F1–F4 fixed)

Test run: `cargo test -p vr-ide --lib -- orch::mcp orch::peer orch::mcp_proto cli::tests::mcp_bridge place_audit` (run-heavy, target-rev deleted after) → 53 passed, 1 failed, 1 ignored. All P2-6 tests pass. The one failure is the same baseline failure as in round 1. It comes from master: `orch/heavy.rs` has 28 lines and `orch/store.rs` 57, both with no row. mcp.rs and peer.rs pass both place-audit tests.

### Earlier findings
- F1 fixed. `Peer::pin` reads pid and start time right after accept. `peer::classify` decides the tree before any token is read: a peer inside one worker's tree is only that worker, two worker trees → Ambiguous, otherwise the leader sessions whose tree holds it. The start time is checked again after the walk, and `grant_for` checks it again after the token (mcp.rs:447-457). The client can no longer choose when the check runs. Tests: `pid_reuse_between_connect_and_token_is_refused`, `worker_tree_client_replaying_the_leader_token_is_refused`.
- F2 fixed. The auth deadline is absolute and the auth line is capped at 4 KiB (mcp.rs:663-699). A tree may hold at most 4 connections, authenticating or not. At most 4 connections from no known tree may wait for a binding. Over the global cap the client gets "refused" and an event is emitted. A worker tree can no longer fill the slots the leader needs.
- F3 fixed. `revoke` shuts down the connections of the revoked session (mcp.rs:575-590). Every connection is in `live` from accept on, and Drop shuts all of them down.
- F4 fixed. A call thread holds its slot until it ends, so a hanging tool gets no new threads past the cap. This fix causes R1-1 below.

### Residual gap: start time read after accept, not at connect
The gap is acceptable now; no fix is needed in this task. Why:
1. The attacker needs a full pid wrap, about 4.2 M pids by default.
2. Its connecting process must exit and be reaped before the serve thread runs `pin`, and a leader-tree process must take exactly that pid in the same window. That window lasts microseconds to milliseconds and the attacker cannot widen it: accepting needs no client input, and the auth line now comes after the pin.
3. Each failed try costs another full wrap.

So a confused-deputy worker cannot do this in practice. An attacker with real control of the same uid is out of scope (it could already ptrace or read the leader's memory).
The suggested "check again after the auth line" adds nothing: `grant_for` already checks again, but against a start time that was itself read after accept. Only a kernel-pinned identity closes the gap.
Follow-up for the decisions log, not blocking: switch to SO_PEERPIDFD (`getsockopt(SOL_SOCKET, SO_PEERPIDFD=77)`, Linux 6.5+) once rustix wraps it or the project accepts a `libc` dependency. With it, refuse when the pidfd's pid differs from the pinned pid, or when the pidfd says the process has exited.

### New findings
R1-1 [major] crates/vr-ide/src/orch/mcp.rs:72-74, 869-881 — the running-call cap is global per tool, so the third concurrent worker's `run_heavy` is refused.
Scenario: plan "Control channel" lets `run_heavy` (and `wait_agents`) block for up to 50 s before returning a handle, and `ask_leader` waits for an answer. `MAX_RUNNING_PER_TOOL = 2` counts every call of that tool across all sessions. Say three workers call `run_heavy` within the same 50 s, the normal case when several tasks run their tests. The third gets "earlier calls are still running; try again later" instead of a queued heavy run, and the model retries in a loop. `MAX_RUNNING = 16` likewise limits all sessions together. Calls on one connection are already serial (`session_loop` handles one frame at a time), so only threads left behind by a timeout need a cap.
Fix: count only the threads still running after their caller got the timeout result. For example, move the slot from the call to a "leaked" counter when `recv_timeout` times out. Refuse a new call only when its tool has ≥ 2 leaked threads or the total leaked is ≥ 16. Or make the cap per (session, tool). Test: three sessions each call a tool that sleeps 200 ms; all three succeed. Keep `a_hanging_tool_gets_no_new_threads_past_its_cap`.

R1-2 [low] crates/vr-ide/src/orch/peer.rs (classify) + mcp.rs:419 — a worker whose root is not bound yet is not excluded from the leader tree.
Scenario: a worker's processes count as a worker tree only once `bind_root` has run for that worker. If a worker is ever spawned inside the leader's PTY tree, it is classified as the leader tree between spawn and `bind_root`, and it would be accepted with the leader token. The plan spawns workers from vr-ide, not from the leader tree, so this cannot happen today.
Fix: in P2-8, call `bind_root` right after spawn, before the child can exec claude (or spawn it stopped). Note in the `bind_root` doc that a worker must be bound before it runs. Or refuse the leader token while any worker grant is unbound and the peer's tree is not the leader root itself.

R1-3 [low] mcp.rs:419-429 — a worker can hold the 4 waiting slots.
Scenario: a worker escapes its tree by double-forking (re-parented to init or a subreaper), so it counts as ForeignTree. While any grant is unbound it can keep the 4 waiting slots full by reconnecting every 5 s. A new worker's bridge that connects before its `bind_root` then gets LIMIT and exits 3.
Fix: P2-8 binds the root before claude starts its MCP servers, which also covers R1-2. If that is guaranteed, the waiting path can simply refuse at once.

### Rule check P2-6 (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | only mcp.rs and peer.rs changed; tests inside |
| COST | pass | run-heavy used; target deleted; no children left |
| SEC-O4 | pass | absolute auth deadline, 4 KiB auth cap, caps per tree and for waiting connections, dir/token/frame checks unchanged |
| SEC-O5 | pass | tree decides before the token; start time pinned and checked again; residual gap accepted as above |
| SEC-O13 | pass (partial by design) | unchanged |

### Files read (round 1)
- crates/vr-ide/src/orch/mcp.rs — read (non-test part of the new version; test names from the notes)
- crates/vr-ide/src/orch/peer.rs — read (diff)

## Round 2 (c4fba8e, master merged in 3db7410)

### Verdict: APPROVED

Test run: `cargo test -p vr-ide --lib -- orch::mcp orch::peer orch::mcp_proto cli::tests::mcp_bridge place_audit` (run-heavy, target-rev deleted after) → 55 passed, 0 failed, 1 ignored. The place_audit baseline test passes now that master is merged in.

### Earlier findings
- R1-1 fixed (mcp.rs:72-75, 873-942). Calls that finish within their limit are never counted. The count is kept per (session key, tool) and covers only threads still running after their caller got the timeout result: at most 2 per session and tool, 16 overall. The handover through `CallState` has no race: the call thread and the caller lock `state` and then `overdue` in the same order. When the thread ends after the caller marked it overdue, it removes its count; when the caller times out after the thread finished, nothing is counted. Tests: `three_sessions_calling_one_tool_at_once_are_all_served`, and the hanging-tool test now also shows another session is not held back.
- R1-2 / R1-3 (low): the doc comment on `bind_root` states the spawner contract (bind right after spawn). P2-8 / P2-12a must follow it; they need to be checked against it in their own reviews.

### New
None blocking. Note: once 16 threads are past their limit, every session's calls are refused, the leader's included. That happens only when tools break the "return within the limit" contract, so it is acceptable.

### Rule check P2-6 (round 2)
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | only mcp.rs changed this round, plus the master merge |
| COST | pass | run-heavy used; target deleted |
| SEC-O4 | pass | unchanged since round 1 |
| SEC-O5 | pass | unchanged; SO_PEERPIDFD follow-up still open |
| SEC-O13 | pass (partial by design) | unchanged |

### Files read (round 2)
- crates/vr-ide/src/orch/mcp.rs — read (diff of c4fba8e)

## Flake fix (team/p2-6-flake 8be46d6, orch/mcp.rs bridge())

### Verdict: APPROVED

- The cause is right. The server refuses a peer outside every tree before it reads the token line, then shuts the socket down. The bridge's token write can then fail with EPIPE even though the refusal is already queued. Data queued on a Unix socket stays readable after the peer closes, so reading before reporting the failed write gets "refused" → exit 3. Rust ignores SIGPIPE in the main binary, so EPIPE comes back as an error and does not kill the process.
- No new hang. The read uses the same `read_frame` with the same socket read timeout as before (`AUTH_TIMEOUT + 1 s`, set before the write). If the server neither answers nor closes, the read times out and the bridge returns the write error if the write failed, else the I/O error (exit 1). Only the order of reporting changed, so blocking is the same as before. The frame cap is still 1 MiB. A server that sends one byte at a time could stretch the timeout, but only a process able to bind inside our 0700 run dir could do that, so this is out of scope.
- Outcomes: "ok" with a failed write → error (correct, the session cannot be used). Any other answer → Refused. Closed with no answer → the write error if there was one, else Refused (same as before). A partial write that fails while the server stays up would show as Refused after the server's 5 s deadline instead of as I/O. That is only a different exit code and practically unreachable — no finding.
- Tests: no test changed. The existing `bridge_with_a_foreign_or_missing_token_exits_refused` covers the race; the developer saw 20 of 20 runs pass. Not rerun here (code read only; the brief asked for none).

### Files read (flake fix)
- crates/vr-ide/src/orch/mcp.rs — read (diff of 8be46d6)
