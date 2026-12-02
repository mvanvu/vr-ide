# P2-0b Wire the tools into the runtime — developer notes

Worktree: .claude/worktrees/p2-0b (branch team/p2-0b, from master e647494).
Master merged in at the leader's request: `git merge --ff-only master` to 1e98f02 (P2-13). No conflicts.
- How: my uncommitted diff was saved as a patch in the scratchpad and reverse-applied (`git apply -R`; no stash, reset or checkout). Then the fast-forward ran and the patch was re-applied cleanly (`git apply`).
- Nothing is staged or committed.

## Changes
- `orch/runtime.rs`
  - `Paths` gains `state_dir`. `for_state` sets it to `<state>`.
  - At server start, `start_with` builds one `ToolEnv`:
    - `ToolConfig::new(repo, MAIN_FEATURE)`, `Access::Owner(lock)` and the runtime's `Heavy` (a clone);
    - `registry(env)` → `tools::register` (every leader and worker tool);
    - `McpServer::start`, with the server kept as `Arc<McpServer>`;
    - `set_agent_events(tx)`, keeping `agent_events: Receiver<AgentEvent>` (exposed through `agent_events()`, never drained here: P2-14 consumes it);
    - `set_workers(worker_env(..))`.
  - `worker_env`:
    - `resolve_claude(PATH)` and `current_exe`;
    - canonical repo, `state_dir` and `run_dir` from `Paths`;
    - `base_env = vars_os` (child_env filters it at spawn);
    - the runtime's watchdog, default `Limits`, its own `live` set.
    - When there is no claude or exe, there are no workers (warn), so spawn_agent refuses while every other tool works.
  - `ServerSessions` implements `worker::Sessions` with a `Weak<McpServer>` plus the socket path. A strong ref would form a cycle: server → registry → ToolEnv → WorkerEnv → server. With the weak ref, the server still stops (socket removed) when the runtime drops it. The existing drop test still passes.
  - New accessors: `tools()` and `agent_events()`. `server()` is unchanged (`as_deref`).
  - `tick` forwards ToolEnv notices.
  - `runtime::tick(app)` feeds the Agent pane (P2-13, leader rider): `ai::agent_tab::set_views(app, env.agent_views())`. This runs only while the Board view is open. With no orchestrator it sends an empty list.
- `orch/tools.rs`
  - `has_workers()` accessor.
  - F1: Result decrements `outstanding` and closes input under the worker lock (order: worker, then run) and sets `run.closed`. agent_send counts and writes under that same lock. After the close it refuses with "is finishing its last turn (its input is closed)".
  - F2: `AgentBook::reserve` checks and takes a pending (task, agent) slot under the state lock. The slot is held from the check until the entry is inserted, and dropped on failure. It refuses:
    - the same role on the task;
    - a reviewer/qc while the task's developer runs;
    - a developer while a reviewer/qc runs.
    - reviewer + qc together are allowed.
    - Not done: the optional row-status check.
  - F3: report_done moves a row only on the board of this server's own AgentBook entry. With no entry, it adds a `status_note` ("row not moved …") and never falls back to the default board.
  - F4: `MAX_AGENT_WAIT = CALL_LIMIT − 5 s` (45 s). The schema maximum is `MAX_AGENT_WAIT_MS`. `ToolEnv::new` caps `cfg.wait` with it. Docs say 45 s.
- `orch/store.rs`, F6: `append_team_file` takes the workspace flock (the board writers' lock, fresh fd per call) around read + rename.
- `ai/team_native_tests.rs`: disclosed, outside the row's file list. Its two `Paths { .. }` literals gain `state_dir`, the minimum needed to compile.

## Tests (new / changed)
- `runtime::the_runtime_serves_the_leader_and_worker_tools_over_the_real_bridge`
  - Starts the runtime on a temp repo. Issues a leader token, binds it to the test pid and writes it with P2-9's `write_leader_config`.
  - The fake client reads the token and socket back from the config and talks through `mcp::bridge` with a socket pair as stdio:
    - tools/list returns the 16 leader tools;
    - board_list returns rows T1, T2 of `main`;
    - board_set_status lands in the runtime's own board view;
    - spawn_agent reaches the row check ("names no crates/") when claude is on PATH, else "cannot be started". Nothing is spawned.
  - A worker token (after the leader's is revoked: one tree per process) lists only `ask_leader, heavy_status, report_done, run_heavy`, and leader tools are refused.
  - The socket is gone after drop.
- `runtime::a_worker_spawned_through_the_runtime_shows_in_the_agent_pane`
  - Uses the real app (`ai_app`) and `Runtime::for_test`, with a fake-claude `WorkerEnv` on the runtime's ToolEnv and its real server sessions.
  - The leader spawns a reviewer over the bridge. `runtime::tick` puts it in `app.ai.board.agents` (T3, reviewer, Running, model from init). `Team: Show Agent` opens the pane on it.
  - After the runtime stops, the pane list is empty.
- tools: `agent_send_after_the_last_turn_is_refused_as_finishing` (F1; fake mode `hold`) and `spawn_agent_takes_one_slot_per_task_and_keeps_verifiers_off_a_live_developer` (F2; two concurrent spawns → exactly one).
  - `report_done_…only_a_spawned_developers_row_to_review` (F3; the non-spawned developer's row stays in progress).
  - wait_agents schema bound 45001 refused (F4).
- store: `concurrent_appends_to_one_team_file_keep_every_block` (F6; 8 threads × 15 appends, all 120 kept).

## Evidence
- `run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit team_start orch_agent agent_tab board_tab` (CARGO_TARGET_DIR=<wt>/target-p20b, after the master merge) → `test result: ok. 278 passed; 0 failed; 4 ignored`.
  - Before the merge: `orch:: place_audit team_start` → 265 passed.
- The new tests were repeated: 3× (5 tests) before the merge and 2× (`agent_pane real_bridge`) after. All green.
- Guard (after the merge): `run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` → Finished, rc=0.
- target-p20b deleted. No real claude started (fake sh only). pid 3409833 and ~/.local/state/vr-ide untouched. No pkill/killall. Nothing staged or committed.

## Rule compliance
| Rule | Status | Note |
|---|---|---|
| BASE scope | pass (disclosed) | runtime.rs, tools.rs (accessor + riders), store.rs (F6), team_native_tests.rs (Paths literal only) |
| BASE-10 | pass | related suites above |
| SEC-O5 | pass | one registry; role filtering by the tools; e2e proves leader vs worker lists over the real bridge |
| SEC-O13 | pass | the tools are built only in the lock-holding local runtime; remote/viewer get none; the pane gets an empty list |
| COST / USER-8 | pass | run-heavy.sh; target deleted |

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Round 1 (review_P2-0b: 1 high, 2 low)
- **High: the UI tick no longer waits on the worker lock.**
  - `worker.rs`:
    - `Worker::take_lines()` moves the stream Receiver out.
    - `Worker::input()` returns a new shareable `worker::Input` handle (stdin send/close); `Worker::send` and `close_input` delegate to it.
    - `Worker::tracker()` returns the watchdog handle.
  - `tools.rs`:
    - The pump owns the Receiver and blocks in `recv()` with no lock held. The worker lock is now taken only for kill and the short exit wait.
    - `AgentEntry` keeps `input` and `dog` (Tracker) beside the worker. `view()` reads the stall flag from the Tracker and never locks the worker.
    - New `ToolEnv::agent_stamp()` (generation, agent count, open leader asks; `AgentStamp` alias).
  - `runtime.rs`:
    - `Orchestrator::agent_views_changed(always)` rebuilds the views only when the stamp or the watchdog stall count changed.
    - `runtime::tick` asks for them only while the Board view is open, and forces a rebuild while the pane list is empty (view just opened).
- **Low 1: the watchdog refuses spawns after shutdown.** `watchdog.rs` gains a `stopping` flag.
  - `shutdown` sets it under the tracked-map lock.
  - `spawn_as` refuses before the spawn when it is set, and checks again under the lock after the spawn. A child spawned during shutdown is SIGKILLed and reaped, never left untracked.
- **Low 2: agent_send writes stdin outside our locks.**
  - The F1 decision now lives only under the run lock: Result decrements and sets `closed`; agent_send checks `closed` and counts.
  - The write and the close go through `Input`, with no AgentEntry lock held.
  - A failed send that leaves no turn outstanding closes input, as after a last turn.
- **Tests:**
  - New: `tools::agents::agent_views_never_wait_for_a_reader_or_a_send`.
    - With an idle worker, the median `agent_views` call over 21 calls must be under 10 ms. Under the old locking every call took 41 ms or more.
    - The stamp must stay unchanged.
    - A send and a view must both go through while the test holds the worker lock; the old code would block forever.
  - New: `watchdog::nothing_is_spawned_after_shutdown`.
  - Updated: the agent-pane runtime test also checks that a settled runtime does not rebuild the views.
- **Evidence:**
  - `run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit team_start orch_agent agent_tab board_tab` (CARGO_TARGET_DIR=<wt>/target-p20b) → `test result: ok. 284 passed; 0 failed; 4 ignored`, twice in a row on the final tree.
  - Guard rc=0. target-p20b deleted.
- **Flaky tests outside this round's changes, seen under the parallel suite. They passed on rerun; none were touched:**
  - `orch::runtime::tests::the_periodic_reload_never_waits_for_a_writer` ("picked up on the next pass") and `a_write_right_after_a_reload_is_seen_on_the_next_pass`. Both are the file-stamp reload family already queued for FL1 (P2-8b #13).
  - `ai::team_start::native_tests::team_start_unbound_leader_restarts_on_the_prose_path_with_one_notice`, team_native_tests.rs:196. `parse()` unwraps the JSON of a `SET|` line that the killed native run may have half-written. The test reads the log before checking it is complete. Suggested FL1 fix: skip unparsable CFG/SET lines in `parse`. It passed 4/4 standalone.
  - My own new test thresholds were made robust to load (median instead of max; a 1 s bound where the old code deadlocked). My agent-pane assertion now tolerates the reader's post-line generation bump.
- No real claude started. Nothing staged or committed. No stash, reset, merge or apply.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
