# M6b Monitor runtime wiring
Worktree: /home/vu-dev/DEV/vr-ide/.claude/worktrees/m6b (branch team/m6b from master e1d47dc)

## Progress
- read: plan row M6b, spec ACs, architecture
- tools.rs hooks (feed, flags, caps, nudge, latest pin), mon_run StageRequest.lines, worker.rs digest pin + test
- runtime.rs + runtime/monitor.rs (MonitorLoop, reconcile_at_start, real stage spawner) — compiled
- runtime/monitor_tests.rs: 7 tests, fake python claude, green
- red proofs 4/4, guard green, related/full/integration green

## Files changed
- crates/vr-ide/src/orch/runtime.rs — `mod monitor`, Orchestrator.monitor/workers, start_monitor/start_monitor_with/monitor_store/monitor_running/set_monitor_leader, tick hooks (ask events, notices, board), Drop stops monitor first, sweep of `-overrides.md`, Runtime monitor_cfg + with_monitor at both start sites, leader session id. M5c's `start_leader_view` area untouched.
- crates/vr-ide/src/orch/runtime/monitor.rs (new) — MonitorLoop thread: reconcile_at_start first, then publishes the Owner store to tools/window; MonRun with the real spawner (Worker::spawn_monitor), stage opened in tools BEFORE spawn (M5b carry-over), init check reader thread, launch deferred until the store guard is released (desk->store lock order), draft targets from the pinned snapshot, flags for cap/nudge.
- crates/vr-ide/src/orch/runtime/monitor_tests.rs (new) — 7 tests.
- crates/vr-ide/src/orch/tools.rs — MonitorFeed trait (stream tap + heavy/merge outcomes), CHECKPOINT_NUDGE, monitor flags, caps() = max_verifiers-1 while a stage runs (scheduler uses it; sched.rs unchanged), checkpoint field in agent_status/wait_agents, latest_pinned_run; wait_agents test extended.
- crates/vr-ide/src/orch/mon_run.rs — StageRequest.lines (digest lines the report is checked against).
- crates/vr-ide/src/orch/worker.rs — validate_monitor pins the digest to canonical `<run>/monitor/<scan id>-<stage>` (0700, our uid) (M5a carry-over) + test.
- crates/vr-ide/src/place_audit_tests.rs — `orch/runtime/monitor.rs` on LOCAL_STATE.

## Tests added
- monitor_tests: a_full_scan_runs_the_real_spawner_then_the_draft_on_the_runs_snapshot; the_verifier_cap_drops_only_while_a_stage_runs_and_off_kills_its_group; the_leaders_checkpoint_replies_name_monitor_status_while_monitoring_is_on (real bridge); a_viewer_runs_no_monitor_and_spawns_nothing; the_orchestrator_settles_an_interrupted_landing_before_it_hands_out_the_store; a_viewer_start_leaves_an_interrupted_landing_and_its_branch_untouched; a_restart_resumes_the_pending_scan_and_shutdown_stops_the_stage
- worker: a_monitor_digest_folder_is_pinned_to_this_stages_folder_under_the_run_dir
- tools: wait_agents_is_bounded_and_returns_what_finished (+ checkpoint on/off)

## Commands run + result
All with CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/M6b/target CARGO_PROFILE_DEV_DEBUG=0, through run-heavy.sh.
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: exit 0, `Finished dev profile` (first run found 2 clippy lints in monitor.rs, fixed)
- related `cargo test -p vr-ide --lib -- orch::runtime orch::mon orch::worker orch::tools place_audit`: `test result: ok. 334 passed; 0 failed`
- full `cargo test -p vr-ide --lib`: `test result: ok. 2964 passed; 0 failed; 15 ignored` (80 s)
- `cargo test -p vr-ide --test hook_roots --test no_vr_team`: `ok. 9 passed` / `ok. 2 passed`
- red proofs (qa-artifacts/M6b/red/red.sh, diffs in red/*.diff, logs red/*.log), each `restored: cmp ok`:
  - viewer (viewer branch reconciles + reports started): 2 viewer tests FAILED ("assertion failed: !v.start_monitor_with(setup)", "the viewer removed nothing")
  - reconcile (store published before reconcile): FAILED "MrRecord { .. phase: Committed .. }"
  - off (stage stop leaks the worker instead of killing): FAILED "timed out waiting for the fake to die"
  - pin (digest pin disabled): FAILED, spawn returned Ok(Worker ..)

## Deviations from the plan (with reason)
- Files beyond runtime.rs: tools.rs (feed/flags/caps/nudge hooks live where heavy/merge/stream and the scheduler are), mon_run.rs (StageRequest.lines needed by the stage desk), worker.rs (M5a carry-over), place_audit_tests.rs (new fs file), new submodule runtime/monitor.rs (keeps runtime.rs edits small and away from M5c).
- No watchdog "checkpoint nudge" existed: the nudge is a `checkpoint` field (CHECKPOINT_NUDGE, names monitor_status and monitor_ack) on the leader's agent_status / wait_agents replies while monitoring is on.
- Monitor pin = newest leader grant's pinned run; no stage starts before a leader pinned a run.

## Out-of-scope / limitations (for M9/M8)
- RowExtra is empty; identifiers exclude crate and account names.
- Draft base comes from the pinned snapshot; M9 re-validates against the D1 origin. D172 (closing earlier-run run-fixes) left to M9.
- M8 view should take `Orchestrator::monitor_store()` (one Owner handle) — wiring is M9's.
- In-memory taps (streams/outcomes) do not survive a restart; the stored pending/cursor/attempt state does.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| stage spawn | worker.rs | reused Worker::spawn_monitor, StageEnd::from_exit |
| state machine | mon_run.rs | reused MonRun/Tick/Spawner, added StageRequest.lines |
| reconcile | mon_apply.rs | reused WorkConfig/open_work/reconcile/abandoned |
| draft base | mon_validate.rs | reused d2_base / TreeBase |
| collector input | mon_collect.rs | reused Tap, StreamItem::from_event, Outcome |
| fake claude / test scripts | ai_tests.rs, plugin_fixture | reused ai_tests::script, plugin_fixture::pinned |
| MCP client in tests | mcp.rs | reused mcp::bridge + mcp_proto frames |

## New states
- monitor thread "vr-monitor": quit/Drop -> stop sender dropped, waits STOP_WAIT, stage killed (restart test); off -> group killed (cap test); reconcile hung in git -> Drop does not wait past STOP_WAIT, store not published so nothing approves; second start -> refused (`monitor.is_some()`); launch failure -> stage closed, Failed(127) counted by MonRun; init check failure -> tracker killed + notice.

## Self-review
- Lock order desk->store respected (launch after guard release). Store published only after reconcile. Viewer has no lock so no Owner store, no monitor, no reconcile. Digest pin canonicalizes run_dir and checks owner/mode/name. Tokens never logged. Remaining risk: wait-time-based tests use generous timeouts (10–30 s).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the M6b files + carry-overs (see Files changed / Deviations) |
| BASE-2 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-3 | pass | round 0: red/{viewer,reconcile,off,pin}.log; round 1: expected reds listed in ## Fix round 1 (not-run under USER-20, proven by the leader's batch gate) |
| BASE-4 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-5 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-6 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-7 | n-a | no commit (leader did not ask) |
| BASE-8 | n-a | no dependency change |
| BASE-9 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-10 | pass | related run `-- orch::runtime orch::mon orch::worker orch::tools place_audit` 334 passed + mapped hook_roots/no_vr_team |
| BASE-11 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-12 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-13 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-14 | pass | guard, related/full runs started as background tasks, turn ended, no sleep loop |
| BASE-15 | pass | no pkill/killall; leftover check red/leftover.sh kills by pid only fake-claude children of my red runs (none found) |
| BASE-16 | pass | ## Reuse table |
| BASE-17 | n-a | no SDK/tool installed |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | notes created at start, progress lines per step |
| BASE-20 | n-a | nothing removed |
| BASE-21 | pass | team tokens never logged; fake reads token from its own mcp config, notes hold no secrets |
| BASE-22 | pass | runtime/monitor.rs + runtime/monitor_tests.rs follow the `<mod>/x.rs` + `x_tests.rs` neighbours |
| BASE-23 | pass | both start paths (Runtime::with_monitor at both start sites) go through start_monitor -> start_monitor_with; viewer path tested |
| BASE-24 | n-a | no merge conflict, nothing staged |
| BASE-25 | pass | guard run exactly: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0 (guard.log) |
| BASE-26 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-27 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-28 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-29 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-30 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-31 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-32 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-33 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-34 | pass | one guard denial (python heredoc edit, COST-8) -> switched to Edit tool / saved scripts, no workaround |
| BASE-35 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-36 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-37 | n-a | not a bug fix |
| BASE-38 | pass | rustfmt only on files I changed |
| BASE-39 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-40 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-41 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-42 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-43 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-44 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-45 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-46 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-47 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-48 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-49 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-50 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-51 | pass | red.sh copies to red/<name>.orig, mutates, runs, copies back, `cmp` ok (4/4 'restored: cmp ok') |
| BASE-52 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-53 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-54 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| BASE-55 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-1 | pass | builds/tests through $TEAM_BIN/run-heavy.sh |
| COST-2 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-3 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-4 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-5 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-6 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-7 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-8 | pass | new files written whole, edits batched |
| COST-9 | pass | no server/watcher/browser left; fake-claude scan after red runs found none |
| COST-10 | pass | related set includes worker, tools (wait_agents test changed), place_audit (list changed) |
| COST-11 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-12 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-13 | pass | throwaway scripts only in qa-artifacts/M6b/, nothing written to $TEAM_TOOLS |
| COST-14 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-15 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-16 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-17 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-18 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-19 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-20 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-21 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-22 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-23 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-24 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-25 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-26 | pass | per-change runs named only monitor_tests / single tests; full lib once at the end |
| COST-27 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-28 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-29 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-30 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-31 | pass | ## Self-review section |
| COST-32 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-33 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-34 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| COST-35 | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-1 "Keybindings follow VS Code's default Linux keybindings" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-2 "vr-ide is a terminal editor" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-3 "no mockup/design-option round for vr-ide UI work" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-4 "vr-ide stays self-contained" | pass | tests use temp dirs, temp HOME for git, no system/app changes |
| USER-5 "vr-ide has its OWN hotkey set, one key per command" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-6 "when the user approves a proposal" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-7 "when a Claude/Codex session in vr-ide hits a usage limit" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-8 "the team (ai-tool / vr-team) checks for and cleans leftover build output" | pass | target dir in qa-artifacts/M6b/target removed at hand-off |
| USER-9 "once the user says" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-10 "every status message to the user carries one overall ETA" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-11 "while away (USER-9) no step of the leader or of any agent may stop on a permissi" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-12 "while away (USER-9) the leader asks nothing and proposes nothing" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-13 "vr-ide code is the primary decision maker" | pass | code decides: pin = newest leader grant, draft targets chosen by code (draft_base), cap reduction, reconcile, nudge text; the model only judges digest lines |
| USER-14 "disk cleanup is done by vr-ide code itself while the IDE runs" | n-a | no cleanup watcher change |
| USER-15 "every status message to the user carries the current ETA table" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-16 "every row whose dependencies are met starts at once, in parallel" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-17 "while the machine is left running, a rejected or denied tool call is a refusal" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-18 "anything to remember for this project" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-19 "while the machine is left running (away), vr-ide itself must catch any AI sessio" | n-a | not exercised by this server-side Rust task (no UI, deps, e2e, commit, away flow or ETA report) |
| USER-20 "Rust builds never run in parallel" | pass | fix round 1 ran no cargo command; the single build+test gate is the leader's at the end of the batch |
| AC-M1 | pass | off kills the group: the_verifier_cap_drops_only_while_a_stage_runs_and_off_kills_its_group (red: red/off.log) |
| AC-M4 | pass | cap -1 only while running (same test); full scan a_full_scan_runs_the_real_spawner_then_the_draft_on_the_runs_snapshot; restart a_restart_resumes_the_pending_scan_and_shutdown_stops_the_stage |
| AC-M5 | pass | sonnet/opus argv, --tools Read,Grep,Glob, cwd <run>/monitor/<scan>-<stage> asserted in the full-scan test; digest folder pin a_monitor_digest_folder_is_pinned_to_this_stages_folder_under_the_run_dir (red: red/pin.log) |
| SEC-M10 | pass | viewer runs none: a_viewer_runs_no_monitor_and_spawns_nothing, a_viewer_start_leaves_an_interrupted_landing_and_its_branch_untouched (red: red/viewer.log) |
| SEC-M11 | pass | reconcile before the store is handed out: the_orchestrator_settles_an_interrupted_landing_before_it_hands_out_the_store with slow git (red: red/reconcile.log); pending state kept in the store, restart test |

## Fix round 1
Base: HEAD 80133e5 (59fe99c + master M5c). USER-20: no cargo run in this round (no build, test, clippy, fmt, red-proof run); code and tests written by reading, rustfmt style kept by hand. The leader's single gate at the end of the batch runs the build, guard and tests; failures come back as a fix round. A `cargo check` started before USER-20 was killed with no output.

Per finding (review_M6b.md), all `fixed`:
1. [blocker] lock order store→desk — fixed. `crates/vr-ide/src/orch/runtime/monitor.rs`: `MonStage::poll/stop` no longer call `close_monitor_stage`. They push `(scan_id, stage)` onto a shared `Closes` list. `Ctx::close_stages` closes them after the store guard is dropped: in `step`, after `run_tick` and before the launches (an ended scan's slot is shut before its draft's opens), and in `run` after `mon.stop()`. Desk→store is now the only order. `MonStage` holds no `ToolEnv`.
   - Test: `runtime::monitor_tests::leader_views_starting_while_stages_stop_never_deadlock_the_monitor`. One thread calls `start_leader_view(n, None)` in a loop (a new grant each time, so desk→store via `fill_baseline`). Meanwhile 4 cycles each turn monitoring on, let a hang-mode stage run, then turn it off (the stop path under the old guard). Store access goes through `lock_within` (try_lock with a deadline), and the views thread must finish within 15 s.
   - Red on old code: the monitor thread holds the store and waits for the desk while the views thread holds the desk and waits for the store. The test fails with "the stage to stop (no deadlock)" / "the monitor store stayed locked" / "the leader views deadlocked…" instead of hanging.
2. [major] `-overrides.md` sweep untested — fixed. `crates/vr-ide/src/orch/runtime.rs` test `the_run_dir_sweep_removes_only_dead_owners_files` adds:
   - dead-pid `<pid>.leader-4-overrides.md`: removed
   - own pid `-5-` and live pid `-6-`: kept
   - dead-pid `-7-overrides.md` symlink to a file in another temp dir: link and target kept
   - count 4 → 5
   - Red: on code without the `SNAPSHOT_SUFFIX` arm (master before M6b), or with that arm but no `ft.is_file()`, the count is 4 / the link is gone.
3. [minor] verifier slot not reserved atomically — fixed.
   - `tools.rs` `ToolEnv::reserve_monitor_slot()` sets `monitor_busy`. `StageSpawner::spawn` calls it before it returns to `MonRun`, so the slot is taken before the launch.
   - `launch` returns false on every failure path (no pin, no session id, no reader thread, spawn error). `step` then publishes `running = mon.running() && started`, so a stage that did not start gives the slot back in the same step. `run` exit and `RunGuard` also clear it.
   - Test: `the_verifier_slot_is_reserved_when_a_stage_is_asked_for_and_freed_when_it_fails_to_start`.
     - Unit part: `StageSpawner::new(env).spawn(&req)` → `caps().max_verifiers == cap - 1` with no launch. Red on old code: cap unchanged.
     - Then a monitor with `claude` = a missing path: wait for `mon_run:failures == 1`, then `caps() == cap`, with no fake run. This part is a regression guard, since old code also gave the slot back one tick later.
4. [minor] panic in `step` left the flags set — fixed. A `RunGuard` in `Ctx::run` (after reconcile/publication) resets the flags and `Shared::running` on unwind (`std::thread::panicking()`). It posts the notice "monitor: stopped after an internal error; restart vr-ide to resume it". The unwind drops `MonRun`, whose active stage's `Worker` drop kills the group.
   - Test hook: `#[cfg(test)] Shared::panic_next`, checked at the top of `step`.
   - Test: `a_panicking_tick_gives_the_slot_back_and_posts_a_notice`: while a hang-mode stage runs, set `panic_next`; wait for `caps() == cap`, `!monitor_running()`, the "internal error" notice and the fake's death.
   - Red on old code: caps stay `cap - 1` (timeout on "the slot back") and no notice.
5. [minor] draft targets by substring — fixed. New `pick_targets(files, refs)` in `monitor.rs`, used by `draft_base`:
   - It matches on a word boundary (no alphanumeric or `_` right before or after), so BASE-1 ≠ BASE-12 / BASE-1x.
   - Files that define the rule (a heading, table row or list item whose text starts with the id, emphasis and backticks skipped) come first, then files that only mention it, both in tree order. Then truncate to 3.
   - Test: `draft_targets_match_the_rule_id_as_a_word_and_put_its_definition_first`: the table row file first, then b and d. a (BASE-12/10), c (BASE-1x) and e (fourth) are left out. Also heading and `- **BASE-1**:` definitions, and BASE-12-only → empty.
   - Red on old code (`contains` + tree order + take(3)): `[agents/a.md, agents/b.md, agents/c.md]`.

Files changed this round:
- crates/vr-ide/src/orch/runtime/monitor.rs
- crates/vr-ide/src/orch/runtime/monitor_tests.rs: 5 new tests, plus `lock_within`, which `turn_on_due` now uses
- crates/vr-ide/src/orch/runtime.rs: sweep test only
- crates/vr-ide/src/orch/tools.rs: `reserve_monitor_slot`

## New states (round 1)
- `Closes` queue (monitor thread only, Rc): filled during a tick, drained right after the guard drops and at thread exit. A panic mid-tick leaves it undrained: the tools slot then stays open, but its session is dead (`MonRun` drop killed it), so no report can be taken.
- `RunGuard`: acts only on unwind. A normal exit resets the flags itself.
- Reservation: `monitor_busy` is set at `spawn`. It is cleared by the step's publish (`started` false), by the next poll of an ended stage, by `run` exit, or by `RunGuard`.

Commands this round: none with cargo (USER-20). `rule-checks.sh notes-table` only.
- not-run: build, guard, related tests and red-proof runs. Each test's expected red on old code is listed above.

## Re-check follow-up (qp)
- `leader_views_starting_while_stages_stop_never_deadlock_the_monitor`: the views thread reuses 8 tab numbers (`1000 + n`, `n = (n + 1) % 8`), so the grant map stays bounded. Each start still inserts a fresh grant, so its baseline takes the store again. A `std::thread::yield_now()` per round keeps the thread from starving the monitor of the desk. Only monitor_tests.rs changed; no cargo run (USER-20).
