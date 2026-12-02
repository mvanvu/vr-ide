# Review M6b: CHANGES_REQUESTED (5 findings: 1 blocker, 1 major, 3 minor)

Scope: `git diff 59fe99c~1 59fe99c`, plus the merge commit 80133e5 checked for runtime.rs. M5c's `Orchestrator::start_leader_view` / `override_baseline` are intact after the auto-merge (identical to 530c68e; the M6b hunks sit beside them and do not overlap).

## Files read
- crates/vr-ide/src/orch/runtime.rs: read (diff + merge diff vs 530c68e, Drop, sweep_run_dir)
- crates/vr-ide/src/orch/runtime/monitor.rs: read (whole file)
- crates/vr-ide/src/orch/runtime/monitor_tests.rs: read (fixtures, cap/off, checkpoint, viewer, reconcile, restart tests)
- crates/vr-ide/src/orch/tools.rs: read (diff)
- crates/vr-ide/src/orch/worker.rs: read (diff + validate_monitor)
- crates/vr-ide/src/orch/mon_run.rs: read (diff + tick/stop/poll path)
- crates/vr-ide/src/place_audit_tests.rs: read
- Followed callees: tools/monitor.rs (Desk::view, fill_baseline, set_monitor, start_leader_view, open/close_monitor_stage, report_findings, monitor_status), mon_override.rs write_snapshot, ai/mod.rs leader_overrides/start_leader_view call site.

## Findings

[blocker] crates/vr-ide/src/orch/runtime/monitor.rs:345, :356 (called under the guard taken at :417) — lock-order inversion store→desk; deadlocks the UI thread
Scenario: the monitor thread holds the store mutex for the whole `run_tick` (`let mut g = lock(&self.store); run_tick(...)`). Inside `MonRun::tick`, `a.run.poll()` (stage ended) and `self.stop()` (monitoring off) call `MonStage::poll/stop` → `env.close_monitor_stage` → `lock(&self.monitor.0)` (the desk). The other order exists: `ToolEnv::start_leader_view` (tools/monitor.rs:389, called from the UI thread via ai/mod.rs:1457 and runtime.rs:416) and `monitor_status` take the desk, then `Desk::view` → `GrantView::fill_baseline` → `lock(store)` (tools/monitor.rs:228, taken whenever the store was published and the grant is new). A leader tab starting (or a leader checkpoint) while a scan/draft stage ends or the user switches monitoring off: monitor thread holds store and waits for desk, UI thread holds desk and waits for store. Both hang forever: the editor freezes, every monitor tool blocks, the stage is never reaped. The notes' "lock order desk→store respected" covered only `launch`.
Fix: never touch the desk while the store guard is held. E.g. `MonStage::poll/stop` only record the end/kill and push `(scan_id, stage)` onto a `to_close` list (like the launch queue), and `Ctx::step` calls `close_monitor_stage` for each after the guard is dropped (the report is already refused for a dead session; `report_findings` checks the slot under the desk anyway). Add a test that runs `start_leader_view` in a loop on another thread while stages end/turn off, with a timeout.

[major] crates/vr-ide/src/orch/runtime.rs:1027-1031 — the `-overrides.md` sweep has no test
Scenario: the M7b follow-up (sweep `<pid>.leader-<n>-overrides.md`) is a changed deletion rule, but `the_run_dir_sweep_removes_only_dead_owners_files` was not extended and no red proof covers it. A regression (e.g. matching `rest.ends_with("overrides.md")` on a live pid, or following a symlink) would go unnoticed. The code itself is right: `ft` comes from the dir entry (a link is not `is_file`), the uid check and `dead(pid)` apply, and only entries of the run dir are removed.
Fix: add to that test a dead-pid snapshot (removed), a live-pid and own-pid snapshot (kept), and a dead-pid `-overrides.md` symlink to a file outside (link and target kept); bump the count.

[minor] crates/vr-ide/src/orch/runtime/monitor.rs:427-433 with tools.rs `caps()` — the verifier slot is not reserved atomically
Scenario: `MonRun` checks the free verifier slot against `running_tasks` + `configured_caps`, but `monitor_busy` goes up only after `launch` returns. A `next_tasks` call in that window sees the full `max_verifiers` and starts a reviewer/qc. Both then run for the whole stage, so there is one verifier more than AC-M4 allows.
Fix: set the busy flag in `StageSpawner::spawn` (before the tick returns), clear it when the stage ends/fails.

[minor] crates/vr-ide/src/orch/runtime/monitor.rs:394-402 — a panic in `step` leaves the flags set
Scenario: if a tick panics (the thread has no catch), `set_monitor_flags(false,false)` is never called: the scheduler keeps `max_verifiers - 1` and the leader keeps getting the checkpoint nudge until the runtime restarts. Nothing restarts the monitor and no notice is shown.
Fix: a drop guard in `Ctx::run` that resets the flags and `running`, and pushes a notice, on unwind.

[minor] crates/vr-ide/src/orch/runtime/monitor.rs:665-673 — draft targets are chosen by substring match
Scenario: `f.text.contains(r)` makes `rule_ref` `BASE-1` match files that only mention `BASE-12`/`BASE-10`, and `.take(3)` keeps the first three in tree order. The file that really defines the rule can be left out of the draft's base, so the draft cannot edit it (M9 re-validation does not fix the choice).
Fix: match the rule id with a word boundary (the next character is not a digit or alphanumeric), and rank files that define the rule (heading/table row) before files that only mention it.

## Checked, no finding
- Drop order: the monitor is stopped first, up to 2 s wait, then `lock.release()`. A detached thread's later store writes are refused, and the stage is in the watchdog's group (`dog.shutdown`).
- Reconcile runs before `set_monitor` / store publication; a stop during reconcile returns before publishing. Viewer: there is no lock, so no Owner store, no reconcile, no spawn.
- M5b carry-over: `open_monitor_stage` comes before `spawn_monitor`, and it is closed on every failure path.
- M5a carry-over: `validate_monitor` pins the parent to `canonicalize(run_dir)/monitor` (0700, euid, `symlink_metadata`) and the name to `folder_name(scan, stage)`. The digest itself must equal its canonical path. Tested with red proof.
- Worker env: a clone of the runtime's `WorkerEnv` with only `run` replaced by the leader's pin.
- Tests use only the fake claude (`ai_tests::script`) and a temp HOME/PATH.

## Rule check M6b
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to declared files + carry-overs |
| BASE-3 | pass | red/{viewer,reconcile,off,pin}.log; no red proof for the sweep (finding 2) |
| BASE-10 | pass | notes: related 334/0, full lib 2964/0 |
| BASE-16 | pass | reuses MonRun, spawn_monitor, reconcile, d2_base, Tap |
| BASE-21 | pass | no tokens in notices or logs in the diff |
| BASE-22 | pass | runtime/monitor.rs + monitor_tests.rs follow the neighbours |
| BASE-23 | pass | both start sites go through `with_monitor` |
| BASE-25 | pass | guard exit 0 in notes |
| COST-1 | pass | run-heavy.sh per notes |
| AC-M1 | pass | off → `MonStage::stop` kills the group; test + red/off.log (but see blocker: off under the store guard can deadlock) |
| AC-M4 | pass | `caps()` -1 only while busy; test; reservation race is a minor (finding 3) |
| AC-M5 | pass | argv/tools/cwd asserted in the full-scan test; digest pin test |
| SEC-M10 | pass | viewer tests, red/viewer.log |
| SEC-M11 | pass | reconcile before publication, slow-git test, red/reconcile.log |
| USER-13 | pass | pin, targets, cap, reconcile and stop are decided by code; the nudge is the plan's chosen mechanism (plan-p3 l.19/63) |
| Lock order desk→store (brief) | fail | finding 1 |

## Re-check (fix round 1, 80133e5..071647f): APPROVED

Read only (USER-20, nothing built). Files read: runtime/monitor.rs, runtime/monitor_tests.rs, runtime.rs (sweep test), tools.rs (`reserve_monitor_slot`). Followed: tools/monitor.rs `fill_baseline`/`view`, worker.rs `Drop for Worker`, recovery.rs panic hook (a non-main thread panic does not exit the editor, so `RunGuard` really runs).

| # | Finding | Status | Evidence |
|---|---|---|---|
| 1 | store→desk deadlock | fixed | `MonStage::poll/stop` only push onto the `Closes` Rc list (no `ToolEnv` left in `MonStage`). `close_stages` runs after the guard drops in `step` and after `mon.stop()` in `run`. Paths checked: under the store guard (`run_tick`: reload, poll/stop, targets/git, `team_live`, the taps/view leaf locks) nothing takes the desk. `launch` holds the slot lock and then the desk with no store guard held; the early-return in `step`, `run` exit, `RunGuard`, `MonitorLoop::drop` and the test `turn_on_due` (`lock_within`, store only) take no nested lock. Desk→store (`set_monitor`, `view`→`fill_baseline`) is now the only nesting. The test would go red on the old code: the views loop puts a new grant in each round, so it goes desk→store every time, against the off path's stop→close under the guard. `lock_within` turns the hang into a failure. |
| 2 | sweep untested | fixed | dead `-4-` removed; own `-5-` and live `-6-` kept; dead `-7-` symlink to a file outside the run dir kept, target unchanged; count 4→5. Red on code without the `SNAPSHOT_SUFFIX` arm (count 4, file left). |
| 3 | slot not reserved | fixed | `StageSpawner::spawn` → `reserve_monitor_slot()` before the tick returns; `launch` returns false on every failure path, and `step` publishes `mon.running() && started`. The unit part (cap-1 after `spawn`, no launch) is red on the old code; the "freed on failure" part is only a regression guard (as the notes say). |
| 4 | panic leaves flags | fixed | `RunGuard` is declared before `spawner`/`mon`, so it drops after them: the active `Worker` is dropped (`Drop for Worker` kills the group), then the flags and `running` are reset and the notice is posted. `done_tx` drops on unwind, so `MonitorLoop::drop` does not wait. The test is red on the old code (caps stay cap-1, no notice). |
| 5 | substring targets | fixed | `pick_targets`: word boundary, definitions first, then mentions, truncated to 3. The test case gives `[rules.md, b, d]` vs the old `[a, b, c]`. |

Compile reading: no blocker seen. Things checked: `#[cfg(test)] if …` as a statement; the `fail` closure now returns `bool` on every arm; `Vec<String> == [&str; N]`; `pub(super)` `StageSpawner`/`pick_targets` reached from the sibling `runtime::monitor_tests`; the `StageRequest` fields complete; `[char; N]` patterns. The `flags` method is still used by the early return.

New, minor (does not block):
- [minor] monitor_tests.rs `leader_views_starting_while_stages_stop_never_deadlock_the_monitor`: the views thread spins with no pause and a new `n` every round. `grants` grows without bound for the whole test (one `GrantView` plus an overrides `list` read per round), and the spinning thread can starve the monitor's `close_stages` on the unfair desk mutex, which could make "the stage to stop" flaky under load (D190). Fix: `n = 1000 + (n + 1) % 8` (re-inserting resets `landed_baselined`, so every round still goes desk→store) and a `std::thread::yield_now()` or a 1 ms sleep per round.

## Rule check M6b (re-check)
| Rule | Status | Evidence |
|---|---|---|
| Lock order desk→store (brief) | pass | finding 1 row above |
| AC-M1 | pass | off → kill; the close is moved after the guard |
| AC-M4 | pass | reserved at spawn, freed when the start fails |
| BASE-3 | pass | red-on-old-code reasoning per test; the runs belong to the batch gate (USER-20) |
| USER-20 | pass | no cargo run by the developer or the reviewer |
| SEC-M10, SEC-M11, AC-M5, USER-13 | pass | unchanged since round 0 |
