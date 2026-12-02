# M6a — Monitor state machine (developer notes)

Worktree: .claude/worktrees/m6a (branch team/m6a). Target dir: target-m6a (inside the worktree, removed with `cargo clean --target-dir target-m6a` at the end). File: `crates/vr-ide/src/orch/mon_run.rs`.

## Progress
- 2026-11-30 15:43 started; read plan-p3 rev 5 (M6a row, AC-M2, AC-M4, AC-M5, Architecture mon_run), threat model p3 (SEC-M11), D114, USER-8, USER-13, BASE §3 incl. BASE-55, notes 04_dev_M2.md / 04_dev_M3.md.
- 15:43–16:10 read the merged code (mon_model, mon_store, mon_collect, mon_detect, mon_digest, worker.rs MonitorSpec/WorkerExit, sched.rs, store::read_team_file). Tests first: mon_run.rs with the public API stubbed (tick → Off, run_facts/raw_lines empty, from_exit → Done) and 14 tests.
- red: `cargo test -p vr-ide --lib -- orch::mon_run` on the stubs → `test result: FAILED. 0 passed; 14 failed`.
- 16:20 implementation written (MonRun tick/ended/start_draft/spawn_stage/commit, verifier gate, row_done, raw_lines, run_facts with rule_counts through `store::read_team_file`, StageEnd::from_exit).
- first green run: 11 passed, 3 failed — test bugs only: two tests advanced the clock before the first tick (the machine arms on its first tick, so not yet due), one miscounted spawns (scan + draft + one draft retry = 3, not 4). Tests fixed, code unchanged.
- `rustfmt --edition 2024` on mon_run.rs only (BASE-38). green: `orch::mon_run` → `test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 2255 filtered out`. `cargo fmt --check`: clean (no output).
- clippy `-p vr-ide --all-targets -- -D warnings`: exit 0.
- lib: `run-heavy.sh cargo test -p vr-ide --lib` → `test result: FAILED. 2252 passed; 4 failed; 13 ignored` (416 s, other worktrees' builds holding both heavy slots). Failed: `ai_switch_tests::a_late_switch_answer_leaves_a_switch_in_another_phase_alone`, `blame_column_tests::a_file_over_the_cap_says_too_large_once`, `git_tests::git_never_runs_on_the_ui_thread`, `remote_ai_tests::remote_ai_server_session_reads_no_local_account_state` — not mine (BASE-10): timing / fake-server tests in modules this diff does not touch, the same set M2 and M3 recorded under load; no rerun chased (the child run `remote_ai_child_server_session_flow` that the last one spawns failed with it). All 19 `place_audit` tests ok (mon_run.rs has no audited call outside tests: the rule-violations read goes through `store::read_team_file`).
- remote_guard: `cargo test -p vr-ide --test remote_guard` → `test result: ok. 11 passed; 0 failed`.
- 17:27 `cargo clean --target-dir target-m6a` → `Removed 9047 files, 6.1GiB total`. `git status --short` in the worktree: ` M crates/vr-ide/src/orch/mon_run.rs` only.
- Known follow-ups not taken (not in M6a's files, both in `mon_collect.rs`, M2's file): the ~60 s `many_waiting_files_never_read_more_than_the_caps_in_one_pass`, and team files sharing the scan cap / `#wait` not ordering them first.

## Fix round 1 (review CHANGES_REQUESTED, leader decisions 1–6)
- 17:52 started. Changes in mon_run.rs:
  1. A digest write or spawn failure is a failed attempt like a stall: counted toward the hourly cap, retried once at the next due slot, the second failure gives one notice and skips the input (scan cursor committed), then quiet until new input or a toggle.
  2. A draft that cannot start after its scan (digest, spawn, gates) stays pending (`Pending { Draft }`), so accepted rules findings get their draft; retried once at the next due slot, then one notice.
  3. A draft's start passes the same NoVerifierSlot / VerifierWaiting gates as a scan; its first attempt skips only the hourly cap (it belongs to the scan that just ran) and the due wait.
  4. Attempt start times of the last hour, the pending stage (stage, scan time, failures, running) and a pending draft's scan `from` cursor are stored in the monitor store, as `mon_run:*` keys of its cursor map (the store's only free-form map; M1 types unchanged; the collector ignores and carries unknown keys; `collector_part` strips them before collecting). A stage the last instance left running counts as one attempt at the next start, so a poisoned input gets no extra attempt across a restart. After a restart a pending draft's lines are rebuilt from the stored scan `from` cursor (exact lines only within one instance).
  5. `store.reload()` on every tick (the store has no cheaper revision probe and mon_store.rs is not this row's file); an off written by another handle stops the stage and clears what is pending.
  6. Tests added/changed: the stalled-scan test now starts from a committed non-empty cursor and checks the retry digest holds the failed input but not the earlier committed one; `digest_and_spawn_failures_are_attempts_retried_once_then_skipped_and_capped`; `a_draft_that_cannot_start_stays_pending_behind_the_verifier_gates_and_its_retry` (gates, failed draft spawn, kept across a machine restart, retried); `off_written_by_another_handle_stops_the_stage_and_clears_a_pending_retry`; `run_facts_line_ids_follow_the_lines_kept_when_older_ones_were_dropped`; `a_restart_keeps_the_hourly_cap_of_the_last_stored_scan` now restarts after four scans; `a_stage_cut_short_by_a_restart_is_one_attempt_of_its_input`.
- green: `orch::mon_run` → `test result: ok. 19 passed; 0 failed; 0 ignored; 0 measured; 2255 filtered out` (rustfmt on mon_run.rs only first).
- red (BASE-51; round 0's code was edited in place, so the round's behaviours were taken out of a copy instead): copied to `qa-artifacts/M6a/mon_run.rs.r1`; mutations putting round 0 back — no start times or `running` persisted, no reload per tick, draft start past the verifier gates, a failed digest/spawn not counted as an attempt, line ids ignoring `dropped` → `test result: FAILED. 12 passed; 7 failed` (failed: digest_and_spawn_failures…, a_draft_that_cannot_start…, a_stage_cut_short_by_a_restart…, a_restart_keeps_the_hourly_cap…, a_row_done_or_a_high_lead… (cap now persisted), off_written_by_another_handle…, run_facts_line_ids…). Restored with `cp` from the copy; `cmp` identical (no output). `cargo fmt --check` clean.
- clippy `-p vr-ide --all-targets -- -D warnings`: exit 0. After the restore: `--lib -- orch::mon_run place_audit` → `test result: ok. 38 passed; 0 failed` (19 + 19); `--test remote_guard` → `test result: ok. 11 passed; 0 failed`. Full `--lib` not rerun this round (BASE-10: related tests + the guards; place_audit is the lib guard this file touches).
- 19:32 `cargo clean --target-dir target-m6a` → `Removed 9047 files, 6.1GiB total`; worktree `git status --short`: ` M crates/vr-ide/src/orch/mon_run.rs` only. Outside the worktree: these notes and `qa-artifacts/M6a/mon_run.rs.r1` (BASE-51 copy, identical to the final file).
- Also: the draft brief names its accepted findings by store id and evidence line id (`F-1 (L1)`), code text only — the digest itself carries no findings, so the draft would otherwise not know which findings to draft for.

## Quick pass (re-check APPROVED; leader change before merge)
- A stage cut short by vr-ide's own shutdown or re-exec is no longer a failed attempt (it replaces round 1's "a stage the last instance left running counts as one attempt"): the first tick only marks it not running, the input stays pending with the same count. Only real failures count (digest write, spawn, stall, wall, other exit). Test `shutdowns_during_a_stage_are_no_attempts_and_keep_the_attempt_count` replaces `a_stage_cut_short_by_a_restart_is_one_attempt_of_its_input`: two shutdowns during a scan, then the input is still scanned; a real failure's count survives a shutdown and the next real failure skips the input. Design section updated.
- green: `orch::mon_run` → `test result: ok. 19 passed; 0 failed`.
- red (BASE-51): copy `qa-artifacts/M6a/mon_run.rs.qp`; `p.failures += 1` put back → `FAILED. 18 passed; 1 failed` (the new test); restored with `cp`, `cmp` identical (no output).
- clippy `-p vr-ide --all-targets -- -D warnings` exit 0; `cargo fmt --check` clean; `cargo clean --target-dir target-m6a` → `Removed 8561 files, 4.0GiB total`.

## Design (for M6b)
- `MonRun<C: Clock, S: Spawner>::new(clock, spawner, run_dir)`; the runtime calls `tick(&mut MonitorStore, &Tick)` with the one Owner store handle it holds. `Tick` = collector `Sources` (its `now` replaced by the clock), `running` tasks + `max_verifiers` (verifier gate), `extras: BTreeMap<row, RowExtra>` (review classes, spawned model, idle checkpoints — runtime knowledge, not on the board), `targets: &dyn Fn(&[Finding]) -> Vec<TargetText>` (destination base texts for a draft). Returns `Step` (Off / Busy / Started / Ended / Wait(Hold)). `running()` → the runtime passes `max_verifiers - 1` to the scheduler; `stop()` on shutdown / re-exec; `take_notices()`.
- `Spawner::spawn(&StageRequest {scan_id, stage, digest, brief})` → `Box<dyn StageRun>` (`poll`, `stop`); M6b wraps `Worker::spawn_monitor` and maps `WorkerExit` with `StageEnd::from_exit` (stalled → Stalled, 124 → Wall, 0 → Done, else Failed). The model comes from the stage in `MonitorSpec::model` (scan sonnet, draft opus).
- Order per tick: `store.reload()`; the first tick sweeps leftover digest folders and marks a stage the last instance left running as not running (same attempt count); off → stop the stage, drop what is pending; a running stage is polled; then gates in order: ≤ 4 attempt starts per rolling hour (stored; a scan's first draft is exempt), a free verifier slot, no review/qc row waiting without a worker (both also for a draft); a pending draft starts at once (first attempt) or at the next due slot (retry); else at most one collector pass per 60 s, new events, due (30 min since `last_scan`, or since this instance first saw monitoring on when there is none; a row reaching done; a High lead).
- Attempt: the start time is stored (hourly cap) and, for a scan, `last_scan`; digest written → spawn (a failed spawn removes the folder). Cursor committed only when the scan stage ends Done; then the draft is pending iff the store holds `rules` findings of that scan (M5b writes them), with the scan's `from` cursor stored. Draft digest = same lines and leads + target base texts + every rejected proposal's reason; its brief names the findings by id and line id.
- Failure = a digest that cannot be written, a failed spawn, a stall, the wall limit or any other exit (never vr-ide's own shutdown or re-exec): the first is retried once at the next due slot (scan: from the same stored cursor; draft: same lines, or rebuilt from the stored scan cursor after a restart); the second → one notice and the input is skipped (a scan's cursor committed), quiet until new input or a toggle. Every attempt except a scan's first draft counts toward the hourly cap.
- Row done: from the collector's cursor keys (`board.row:<id>` fingerprint `status << 32 | rounds`): done now and a different status in the cursor the pass started from (or a new row once the board was seen). Pinned by `a_row_done_or_a_high_lead_starts_a_scan_early_and_the_hourly_cap_holds`, which runs the real collector.
- RunFacts: rows from the board (+ extras; a row whose status does not parse is left out), line = the last board event naming the row; heavy facts from `heavy` events (`exit <n>` as the collector writes it); `ask_user` facts with the event's time; `rule_counts` = `count_rule_ids` of the whole `.vr-team/workspace/rule-violations.md` via `store::read_team_file` (no-follow, capped; missing → empty).
- In-memory only: the probe time, the armed time, and the exact lines of a pending draft (rebuilt from the stored scan cursor after a restart). The hourly start list and the pending stage (stage, scan time, failures) are stored (fix round 1). A stage cut short by shutdown or re-exec is not an attempt: it stays pending with its count (quick pass, leader decision: frequent /reload must never skip an input); the stored hourly cap bounds the restarts' cost.

## Reuse
| Need | Looked in | Result |
|---|---|---|
| events since a cursor | orch/mon_collect.rs | reused `collect`, `Sources`, `Collected` |
| numbering, digest folder, cleanup, sweep | orch/mon_digest.rs | reused `number_lines`, `write`, `cleanup`, `sweep` |
| leads, rule id counts | orch/mon_detect.rs | reused `detect`, `count_rule_ids`, `RunFacts` types |
| no-follow team file read | orch/store.rs | reused `read_team_file` (keeps mon_run free of disk calls, no place_audit entry needed) |
| running task roles | orch/sched.rs | reused `Running`, `Role` |
| worker exit | orch/worker.rs | reused `WorkerExit` |
| clock / spawner abstraction | orch (grep `trait Clock`, `trait Spawner`) | new — none in orch; small traits in mon_run |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only `crates/vr-ide/src/orch/mon_run.rs` (+ these notes) |
| BASE-2 | pass | M1/M2/M3 types and APIs used unchanged |
| BASE-3 | pass | red: 0 passed; 14 failed on the stubs |
| BASE-4 | pass | Progress lines 11–15 hold the outputs |
| BASE-5 | pass | every cargo test/clippy through run-heavy.sh; nothing left running |
| BASE-6 | pass | English code, comments, notes |
| BASE-9 | pass | digest/spawn through mon_digest (0700/0600, no-follow); team file through the store's no-follow reader; brief text is code-only |
| BASE-10 | pass | related tests + mapped guards; 4 lib failures reported as not mine, not chased |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-14 | pass | heavy runs in background, turn ended while waiting |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | this file from the start, line per step, times from `date` |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | fmt --check clean, clippy -D warnings exit 0, lib incl. place_audit (failures not mine), remote_guard ok |
| BASE-38 | pass | rustfmt only on mon_run.rs |
| BASE-54 | pass | target-m6a in the worktree, removed with cargo clean (6.1 GiB) |
| BASE-55 | pass | cadence, gates, draft decision, retries, skip, cleanup all in code |
| COST | pass | related test runs + the guard runs only |
| AC-M2 | pass | `a_scan_then_a_draft_with_the_cursor_committed_after_the_scan`, `the_cursor_is_not_committed_when_the_digest_write_fails`, `a_restart_resumes_from_the_stored_cursor_and_last_scan` |
| AC-M4 | pass | `no_scan_without_new_input`, `a_waiting_verifier_row_or_a_full_verifier_cap_blocks_a_scan`, `a_row_done_or_a_high_lead_starts_a_scan_early_and_the_hourly_cap_holds`, `a_restart_keeps_the_hourly_cap_of_the_last_stored_scan`; `running()` for M6b's `max_verifiers - 1` |
| AC-M5 | pass | one stage at a time, cwd = digest folder in `StageRequest`; argv/tools are M5a's spawn (M6b wires it) |
| SEC-M11 | pass | hourly cap, one retry then skip (`a_stalled_scan_is_retried_once…`, `a_stalled_draft_is_retried_once…`), stop on off, folders removed |
| USER-8 | pass | folders gone after every stage end / stop; leftover swept on the first tick (restart test) |
| USER-13 | pass | draft only from stored rules findings (`no_draft_without_an_accepted_rules_finding`); model by stage in code |

n-a: BASE-7 (no commit) · BASE-8 (no dependency) · BASE-12, 13, 15, 17, 18, 20..23, 26..37, 39..53 (no removal, UI, data, remote, runtime or outward work in this task)
