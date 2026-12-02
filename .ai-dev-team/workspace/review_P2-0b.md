# Review P2-0b: wire the tools into the runtime (+ riders F1/F2/F3/F4/F6 of review_P2-12b)

Reviewer: opus (read-only). Branch team/p2-0b at bd80648. master eedc737 is an ancestor (merge check ok). Diff: `git diff master...HEAD` (runtime.rs, tools.rs, store.rs, team_native_tests.rs).

## Verdict: CHANGES REQUESTED (1 high, 0 medium, 2 low, 3 info)

The wiring, the role scoping, the server lifetime and the riders hold. One problem blocks merge: the new per-frame Agent pane feed takes a mutex that the pump thread of every live worker holds almost all the time. The UI thread then stalls for about 45 ms per live agent on each background pass while the Board view is open.

## Tests (reviewer run)
- `run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit team_start orch_agent agent_tab board_tab`, CARGO_TARGET_DIR=<wt>/target-rev:
  - `test result: ok. 282 passed; 0 failed; 4 ignored` (33 s).
  - target-rev deleted afterwards.
- No real claude was started. ~/.local/state/vr-ide and pid 3409833 were not touched.
- The worktree is clean (everything committed).

## What holds (checked)
- **SEC-O5, end to end.**
  - The e2e test goes through the real path: `write_leader_config` → token and socket read back from the config → `mcp::bridge` over a socket pair → the real Unix socket → the server's auth, its SO_PEERCRED check and its bound-root check. The root bound is the test pid, which is the bridge thread's peer. There is no shortcut around the registry.
  - The leader sees exactly the 16 leader tools.
  - A worker token sees exactly `ask_leader, heavy_status, report_done, run_heavy`. Leader tools are refused for it.
  - The registry is one shared registry. The role filter stays in the tools, as before.
- **SEC-O13.**
  - The ToolEnv is built only after `o.lock` is Some (`Access::Owner`). A viewer gets no tools.
  - `step(remote)` stops the orchestrator, so `tick` sends an empty view list.
- **Lifetime / no cycle.**
  - `ServerSessions` holds a `Weak<McpServer>`. The server is held strongly only by `Orchestrator.server` (outside tests). `Drop` sets it to None before `dog.shutdown`.
  - A spawn in flight then fails at `issue` or at `bind_root` (worker.rs:994 kills the child when the bind fails). No worker can outlive the runtime through a tool call that was in flight.
  - The socket is unlinked on drop, and the test asserts it.
  - The pump threads hold `Arc<ToolEnv>` (and so the lock `Arc`) only until their worker is reaped, which `dog.shutdown` forces. Once it lets go, the viewer retry takes the lock over.
- **F1.**
  - The pump's Result handler and agent_send both run under the worker lock, then the run lock. Every lock site follows that order: `view` drops the worker guard before it takes the run lock.
  - The race is closed: a message either counts before the decision or sees `closed`. The test proves it with the `hold` mode.
- **F2.**
  - `reserve` checks and pushes under one state lock. The reservation is dropped only after `agents.insert` (the entry is then non-finished and visible), and it is dropped automatically on every early return.
  - The policy holds: same role refused, a verifier refused while the developer runs, a developer refused while a verifier runs, reviewer + qc allowed together.
  - The concurrent test shows exactly one of two spawns winning, and `pending` empty at the end.
- **F3.** report_done moves a row only through `entry.board`. With no entry it never touches `cfg.feature` and adds a `status_note`. The test covers the case where the session was not spawned by this server.
- **F4.**
  - `MAX_AGENT_WAIT = CALL_LIMIT − 5 s` = 45 s.
  - The schema maximum is derived from it, `ToolEnv::new` caps `cfg.wait` with it, and the module doc says 45 s.
  - The remaining "50 s" mentions (mcp.rs:41, worker.rs:69) are the server call limit, which is correct.
- **F6.**
  - append_team_file takes the same workspace flock as `BoardStore::lock`, on a fresh fd per call, so threads in one process exclude each other too.
  - Its only caller (report_done) appends before `mark_row`, never nested inside a store lock, so the same process cannot deadlock on its own flock.
  - The test runs 8 threads × 15 appends and keeps all 120.

## Findings

1. **High: the Agent pane feed blocks the UI thread on every live worker's pump lock** (runtime.rs:621 → tools.rs:2138 `agent_views` → tools.rs:2105 `lock(&self.worker).stalled()`; contended by tools.rs:2483-2491).
   - **The cause.** `pump` holds `e.worker` across `w.lines().recv_timeout(PUMP_POLL)` (50 ms). It drops the guard and takes it again at once (`continue`) on every idle poll, which is most of a worker's life. std's futex mutex has no hand-off, so a waiter mostly gets in only when a poll times out.
   - **Measured.** A scratch program with the same pattern (thread loops `lock` → `recv_timeout(50ms)`; the main thread locks every 7 ms) gives: min 41 ms, median 43 ms, max 404 ms per `lock()`.
   - **The cost.** `runtime::tick` runs in `background_pass` on every event-loop pass while the Board view is open. It calls `view()` for every non-finished agent, so k live workers cost about k × 45 ms per pass, with spikes of 400 ms. The UI becomes visibly sluggish (typing, scrolling) whenever the board is shown during a team run.
   - **Not visible before this row.** The pattern is from P2-12b, but only tool threads (agent_status) took this lock until now. P2-0b puts it on the UI thread, against the row's "tick stays cheap" requirement.
   - **Why the tests miss it.** They pass because they only loop until the view appears.
   - **Fix:**
     - (a) Do not hold the worker lock while waiting. Move the `Receiver<String>` out of `Worker` into the pump (for example `Worker::take_lines()` at spawn, or keep it in `AgentEntry` behind its own mutex that only the pump uses). The worker lock is then held only for short sends, kills and closes.
     - (b) `view()` must not block on `e.worker`. Read the stall flag from the shared `Tracker` (it is already an `Arc`, cloned through `Supervised::tracker()`), or store it in the entry.
     - (c) Optional but cheap: rebuild the views only when `agents.generation` changed, or the watchdog reported a stall, since the last tick. Today every pass clones each agent's feed (up to 64 agents) and compares it with `PartialEq`.
     - Add a test: one fake worker idle in `hold`, then a bound on the time `agent_views()` takes, for example < 10 ms over 20 calls.

2. **Low: Drop's "no new tool call may start a child" is not true for heavy runs** (runtime.rs:471-477, mcp.rs:637).
   - `McpServer::drop` shuts the streams down but does not join connection threads. A `run_heavy` (or a merge_task git child) already inside its call keeps its `Arc<ToolEnv>` and can register a child after `dog.shutdown` has iterated. Nothing kills that child: no tick runs any more. This matters in a remote-window switch (SEC-O13) or at exit.
   - Workers are safe, through the weak sessions (see above). Heavy children are still bounded by their own wall limit.
   - **Fix:** a `stopping` flag on `Watchdog`, set by `shutdown` under its map lock, with `spawn_shimmed` / `spawn` refusing once it is set. Or reword the comment and track this as a follow-up.

3. **Low: agent_send writes to stdin while holding the worker lock, and the pump now needs that lock on every line and every Result** (tools.rs:2580-2590, 2530).
   - A blocking `write_all` (claude not reading stdin, with several 16 KiB messages queued past the 64 KiB pipe) now freezes the pump. Since finding 1 puts `view()` on the UI thread, it would also freeze the UI.
   - It is unlikely: claude drains stream-json input continuously, and the lines channel is unbounded, so there is no cycle through stdout. It is still a new coupling.
   - **Fix:** after finding 1 (a), only the F1 decision needs the worker lock. Alternatively, make the F1 serialisation a dedicated `input` mutex (count + close + write), separate from the lock that kill and recv use.

4. **Info: F2 has no row-status check, and that is acceptable.**
   - The book covers every live worker of this process. Workers do not survive a vr-ide restart (`dog.shutdown` on drop). Only one orchestrator per repo exists (the flock).
   - So "a reviewer while the developer edits" cannot happen through spawn_agent. Gating a reviewer on the `review` status would be leader policy, not a safety boundary. Leave it for P2-14 or later.

5. **Info:** `ToolConfig::new(repo, ..)` takes the repo as given, while `WorkerEnv.repo` is canonicalised (runtime.rs worker_env). The runtime root is canonical in practice. Canonicalising once in `start_with` for both would keep worktree comparisons symmetrical.

6. **Info: team_native_tests.rs is outside the row's file list.** It is disclosed, and the change is limited to the `state_dir` field in two `Paths` literals.

## Process
- Tests: 282 passed, 0 failed, 4 ignored.
- target-rev deleted. No git writes. The only file written is this review.

## Round 1

Commits reviewed:
- b7987b6, the round-1 fix.
- b8c8d05, the merge of master 3a7aad2 into the branch. master is an ancestor of HEAD.

The round-1 code is correct, but the branch does not compile its lib tests after the master merge.

### Verdict: CHANGES REQUESTED (1 blocker: the merged tree does not build its tests; a one-line fix)

### Fixes checked
- **#1 High: fixed.**
  - The pump now owns the stream: `Worker::take_lines` (tools.rs:2515) blocks in `recv()` with no lock held.
  - `view()` reads the stall flag through `Tracker::is_stalled`, which takes the watchdog map lock. Every holder of that lock holds it only briefly (insert, tick, signal).
  - Probe re-run: `agent_views_never_wait_for_a_reader_or_a_send` passed 3/3 in a loop (0.31-0.33 s per run). Its median-under-10-ms bound replaces my scratch probe: the old pattern measured a 43 ms median.
  - Views are rebuilt only when the stamp changes (runtime.rs:321: generation, agent count, open leader asks, watchdog stall count). The stamp is read before the views are built, so a change in between causes one extra rebuild, never a missed one.
  - While the pane list is empty, the views are always rebuilt. That rebuild is cheap: there are 0 agents or no tools.
- **#2 Low: fixed.**
  - `shutdown` sets `stopping` under the tracked-map lock.
  - `spawn_as` checks the flag before spawning, and again under the same lock after spawning (watchdog.rs:177/185). A child that raced in is SIGKILLed through its group and reaped.
  - The watchdog belongs to each Orchestrator (runtime.rs:208), so a restarted runtime is not left refusing every spawn.
  - Test: `nothing_is_spawned_after_shutdown`.
- **#3 Low: fixed.**
  - The F1 decision is made only under the run lock: Result decrements and sets `closed`; agent_send checks `closed` and counts.
  - The write and the close go through `worker::Input`, with no AgentEntry lock held.
  - Still race-free:
    - A counted message keeps `outstanding` at 1 or more until its own Result, so input cannot close before its write.
    - A message after the decision sees `closed`.
    - Writes from concurrent sends are serialised by the Input mutex.
  - A failed send that leaves 0 outstanding now closes input. That is correct.

### Findings (round 1)
R1-1. **Blocker: the merged tree does not compile `vr-ide --lib` tests.** The error is `crates/vr-ide/src/ai/switch.rs:1656: E0063 missing field state_dir in initializer of runtime::Paths`.
  - The cause is a semantic conflict. Master's P2-14 (b7d32b8) added a `Paths { run_dir, log_dir }` literal, and this row adds `state_dir`.
  - The developer's "284 passed" predates the merge.
  - Fix: add `state_dir: d.path().join("state"),` at switch.rs:1658, then re-run the row's verify command on the merged tree.
  - I checked the rest of the round with exactly that one line applied, in a throw-away `git archive` copy in my scratchpad. The project tree was not touched. Running `orch:: place_audit team_start orch_agent agent_tab board_tab switch` gave 400 passed, 1 failed, 4 ignored (failure in R1-2). No P2-0b test failed, and the switch tests pass with the fix.

R1-2. **Info, from master and not this row: `place_audit_every_audited_line_is_marked` fails.**
  - The flagged line is `orch/accounts.rs:518 [metadata(] if dir.symlink_metadata().is_err() {`, which is unmarked.
  - accounts.rs and place_audit_tests.rs are identical on master and on this branch, so master 3a7aad2 fails the same way. P2-14 (or whoever owns master) must mark the line or count it in MARKED.
  - It also turns this row's verify command red until it is fixed. The leader should route it to P2-14, or take it as a one-line rider here.

R1-3. **Info:** `Input::send` still writes while holding the Input mutex, and `Input::close` takes the same mutex.
  - If a write ever blocks (claude stops reading stdin with more than 64 KiB queued), the pump's close after the next Result waits behind it.
  - Only that worker's reader is affected. The UI and other agents are not. It is acceptable.

### Tests
- Verify command on the branch as committed:
  - `run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit team_start orch_agent agent_tab board_tab` (CARGO_TARGET_DIR=<wt>/target-rev) → compile error E0063 (R1-1). rc=101.
- With the one-line fix in the scratch copy: 400 passed, 1 failed (R1-2, from master), 4 ignored.
- The two new tests: 3/3 green.
- target-rev and the scratch copy were deleted. No git writes. No real claude started.
