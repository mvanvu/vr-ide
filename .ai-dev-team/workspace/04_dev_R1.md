# R1 — run report (usage/switch log + report builder)

Worktree: .claude/worktrees/r1 (branch team/r1, base master a7548f7). Target dir: .claude/worktrees/r1/target-r1.

## Progress
- step 0: read plan row R1, spec item 13 / AC-T15, D145, D125, USER-13. Free disk 37 GB.
- step 1: wrote ai/run_log.rs (+ run_log_tests.rs), ai/run_report.rs, store::team_file_stamp / write_team_file, hooks in switch::run, limits::on_report, orch/accounts move_workers; team.report command, `/team report`, event-loop tick, i18n [run_report] (en+vi), place table row, place audit LOCAL_STATE row. Next: run_report_tests.rs + AC-T15 switch test, then build.
- step 2: wrote ai/run_report_tests.rs (5 tests) and ai_switch_tests::both_switches_of_a_run_reach_the_run_log_and_the_report; docs/commands.md /team row. Building lib tests (bg, log qa-artifacts/R1/build1.log).
- step 3: build clean; related run 1 found: slash parse needs leading `/` in tests; switch test state dir 0775 (umask) → chmod 0700 in the test; `/team [@account|report]` widened the slash list (snapshot) → usage kept `[@account]`, description mentions `/team report`. Related run 2: 476 passed. Red proofs A (all-done) and B (cap) done, restored, cmp clean. fmt fixed by hand (no fmt writes), check clean. Clippy running (bg).
- step 4 (hand-over on leader request): clippy FAILED with one error, see below. No edit made after it.

## Hand-over state

### Done, file by file (all in .claude/worktrees/r1, unstaged)
- crates/vr-ide/src/ai/run_log.rs (new): append-only `<state>/ai-run-log/events.jsonl`, JSONL `Event::{Usage, Switch}`, Reason {Limit, User}, flags team/away, limited_until, from_* usage; CAP 512 KiB with rotation to events.1.jsonl under a dir flock; LINE_MAX 1024; bounded read (cap + LINE_MAX per file); no-follow, 0700 dir / 0600 file, owner checks through ai/team.rs open_state/check_root; every field validated on write and read.
- crates/vr-ide/src/ai/run_log_tests.rs (new): 4 tests (append/read order + modes, rotation at the cap, bounded read + bad lines skipped, links and out-of-bounds refused).
- crates/vr-ide/src/ai/run_report.rs (new): `all_done`, `build` (markdown: tasks table with status/rounds/review/QC/merge from board runtime, left to do, usage per account with last/peak 5h/weekly and first/last reading, switch timeline with time/from/to/reason/usage of account left), `write`, `command` (`/team report` + Team: Run Report: rebuild then open the file in a tab), `tick` (every 5 s, stat of the main board files of each local root; when they changed, board all done and report missing or older → write + warn notice), `record` (log append, one warning per window on failure). Remote window: no-op.
- crates/vr-ide/src/ai/run_report_tests.rs (new): 5 tests (report content en+vi, missing data + escaping, all_done rules, trigger by code incl. no rewrite + `/team report` + team.report open the file, board finished earlier + no board).
- crates/vr-ide/src/ai/mod.rs: `pub mod run_log; pub mod run_report;`, field `AiPanel::run_report: run_report::Watch`.
- crates/vr-ide/src/ai/switch.rs: in `run()` (switch started) logs a Switch event via new `logged()` (reason User when manual, else Limit; away from app.away.on; from-account usage from account_usage; limited_until = p.until).
- crates/vr-ide/src/ai/limits.rs: `on_report` logs a Usage sample where the changed windows are already recorded (dedup by shown %); re-borrow of `s` at the end.
- crates/vr-ide/src/orch/accounts.rs: `move_workers` logs a team Switch (reason Limit, team true) when workers resumed and from != to; failure → notice.
- crates/vr-ide/src/orch/store.rs: new `team_file_stamp(repo, name)` and `write_team_file(repo, name, body)` (no-follow, temp + rename under the workspace flock, size cap).
- crates/vr-ide/src/event_loop.rs: `run_report::tick` in background_pass.
- crates/vr-ide/src/commands/slash.rs: `/team report` branch in `team()`; description mentions it (usage kept `[@account]` so the slash list snapshot does not change).
- crates/vr-ide/src/commands/team.rs: command `team.report` ("Team: Run Report").
- crates/vr-ide/src/place_table.rs: row `("team.report", TEAM_BOARD)`.
- crates/vr-ide/src/place_audit_tests.rs: `ai/run_log.rs` added to LOCAL_STATE.
- crates/vr-ide/src/i18n/en.toml, vi.toml: new `[run_report]` block (own), `cmd."team.report"`, `slash.team` text.
- crates/vr-ide/src/ai_switch_tests.rs: `both_switches_of_a_run_reach_the_run_log_and_the_report` (AC-T15 fake run: limit switch + user switch, log fields, report lists both).
- docs/commands.md: `/team` row text.

### Half-done
- Clippy `-D warnings` fails once: `clippy::type_complexity` at crates/vr-ide/src/ai/run_report.rs:44 (`seen: BTreeMap<PathBuf, [Option<(u64, i64, i64)>; 2]>`). Fix: add `type Stamp = [Option<(u64, i64, i64)>; 2];` and use it for `Watch::seen` and `board_stamp`'s return type. Not applied (leader said no new edits).

### Left
- Apply the clippy fix above, rerun clippy.
- `cargo test -p vr-ide --lib` (full), `--test remote_guard`, `--test hook_roots`, `--test no_vr_team` — not run yet.
- `git diff -U0 | grep -nE '\|\| true|&& false'` — not run yet.
- Per-ID rule table (AC-T15, USER-13, D125, BASE ids) — not written yet.

### Test status
- Lib build: OK (qa-artifacts/R1/build1.log).
- Related lib run 2 (`run_log run_report ai_switch_tests limits usage place_audit i18n docs_table place_ orch::accounts slash`): 476 passed, 0 failed (qa-artifacts/R1/related2.log). Note: hand fmt edits after that run changed layout only.
- `cargo fmt --all --check`: clean after hand edits (qa-artifacts/R1/fmt.log empty).
- Clippy: 1 error (qa-artifacts/R1/clippy.log).

### Red proofs (copy to scratchpad, mutate, run, cp back, cmp = identical)
- A, all-done trigger: `all(finished)` → `any(finished)` in run_report.rs `all_done`: 2 FAILED (`run_report_all_done_needs_every_row_finished_and_one_done`, `run_report_is_written_by_code_when_the_board_becomes_all_done` "not all done: no report"). qa-artifacts/R1/red_alldone.log. Restored, cmp clean.
- B, log cap: `> cap` → `> cap.saturating_mul(1000)` in run_log.rs `append_capped`: FAILED `run_log_rotates_at_the_cap_and_keeps_two_files` ("events.jsonl is 396 bytes after line 3, cap 297"). qa-artifacts/R1/red_cap.log. Restored, cmp clean.

### Builds?
- `cargo test --no-run` lib: yes. `cargo clippy -D warnings`: no (one type_complexity lint).

### Decisions (developer, for the leader)
- D-R1-1: the automatic trigger writes the report and gives a warning notice (kept while away); it does not open a tab by itself (it would take focus from the user's editing). `/team report` and Team: Run Report open it.
- D-R1-2: the report lists every event in the bounded log (no per-run time filter: md-only boards have no start times).
- D-R1-3: a run-log write in a state folder that is group/other-writable is refused (same root rule as `<state>/team`); one warning per window.
- D-R1-4: no cleanup/janitor records exist on master, so the report has no "disk cleaned" section; merge data comes from board runtime when vr-ide orchestrated.
- Reasons logged: limit, user (spec also names "away": recorded as the `away` flag on a limit switch).

## Gate

Fix applied: `type Stamp = [Option<(u64, i64, i64)>; 2];` in ai/run_report.rs, used by `Watch::seen` and `board_stamp`.

### Commands (logs in .claude/worktrees/r1/qa-artifacts/R1/, all through run-heavy.sh)
- `cargo fmt --all --check`: rc 0, empty (fmt2.log).
- `cargo clippy --workspace --all-targets -- -D warnings`: Finished, 0 warnings (clippy2.log).
- `cargo test -p vr-ide --lib` full: 2598 passed, 4 failed, 15 ignored (lib_full.log). Failures classified below.
- `--test remote_guard --test hook_roots --test no_vr_team`: 9 + 2 + 15 passed, 0 failed (guards.log).
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty. The same grep on the 4 untracked files (run_log.rs, run_log_tests.rs, run_report.rs, run_report_tests.rs): empty.

### Failure classification (full lib run)
Baseline = unmodified HEAD a7548f7 in a scratch worktree with a copy of the warm target (baseline.log): `ai_switch_tests` + the blame test.
- `ai_switch_tests::a_late_switch_answer_leaves_a_switch_in_another_phase_alone`: fails the same way on baseline (wait_for timeout at ai_tests.rs:84, new run's continue prompt never seen). FL4 family (leader: fixed on master 8c13b34). Passes alone on R1 (1 run).
- `ai_switch_tests::a_team_tab_switches_with_the_plugin_dir_and_resumes_without_the_first_prompt`: same as above, fails on baseline. FL4 family.
- `ai_switch_tests::both_switches_of_a_run_reach_the_run_log_and_the_report` (R1's own test): passed in the full lib run and in one group run (ai_switch_a.log), failed in 4 later group runs with `Env::until` timeout in `switched` ("switch under way", log stops at "start personal", the prompt step not reached): the same wait as the FL4 family. It does not exist on baseline, so no direct baseline proof; with the R1 switch hook disabled (temporary edit, restored, cmp clean) and with the tick disabled (same) the two baseline-failing tests still failed, so those hooks are not the cause. Not proven fixed: re-run after master (8c13b34, Until_screen/CHECK_WAIT) is merged into team/r1.
- `blame_column_tests::a_file_over_the_cap_says_too_large_once`: 100 ms real-time wait for a git blame result; passes on baseline and passes on R1 in a module run (blame_alone.log); no R1 file touches git blame. Load flake.
- `remote_lifecycle_tests::remote_lifecycle_drop_and_reconnect_*`: passed in the rerun (rerun_fails.log), R1 does not touch remote lifecycle. Load flake.
- Every run_log, run_report, ai_switch hook, slash and limits test other than the above passed in the full run.
- Note: the earlier hand-over logs (related2.log etc.) were not present in qa-artifacts/R1/ when this round began; only this round's logs exist.

### Rule compliance
| ID | Rule (as given in the brief / prompt) | Status | Evidence |
|---|---|---|---|
| AC-T15 | "after the last row is done, run-report.md exists and lists every row, each account's recorded usage and every switch with its time; a fake run with two switches (one at a limit, one by the user) shows both with times and reasons; `/team report` rebuilds it on demand." | pass (one test see caveat) | run_report_tests.rs (5), ai_switch_tests::both_switches_of_a_run_reach_the_run_log_and_the_report (green in the full run; flaky under load, see above), `/team report` + team.report tests. |
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically ... is made by vr-ide code, not left to the model or the user." | pass | Report built and triggered by code (tick, all_done), no model asked; log, reasons, thresholds decided in code (D152). |
| D125 | "QC and reviewers never read the user's real vr-ide account, credential or state stores; they use tests, fixtures or a throwaway HOME." | pass, with one note | Tests use temp state dirs. One Bash command of this round (a read of the plugin rule file under the accounts folder) was refused by the classifier; nothing was read. |
| BASE-10 | related tests of the changed files and the mapped guards | pass | related runs + full lib once + 3 guard tests. |
| BASE-14 | long commands run as background tasks, no sleep/until/Monitor wait | pass | every heavy command was a background task, waited on by completion notice. |
| BASE-15 | stop only what you started, never pkill/killall or a shared-daemon stop | pass | nothing killed; scratch baseline worktree and its target removed (cargo clean + worktree remove). |
| BASE-16 | check capabilities / reuse before building; record a `## Reuse` table | pass | reused ai/team.rs open_state/check_root, board store, usage::civil_from_days, i18n; no new duplicate helper. |
| BASE-17 | never install or upgrade an SDK or shared tool | pass | none installed. |
| BASE-18 | never start agents of your own | pass | none. |
| BASE-19 | create the notes file at the start and add a progress line after each step | fail (partial) | this round's progress lines are in this Gate section only; round-1 hand-over logs were absent. |

Nothing left running: every background task has completed, no server/watcher/browser started.

## Fix round 1

Brief: review_R1.md (2 major, 5 minor), D154. Logs: .ai-dev-team/workspace/qa-artifacts/R1/fix1/.

### Progress
- step 0: read review_R1.md, notes, D145/D152/D154. Free disk 30 GB. Worktree head 94d98d2, clean (R1 committed).
- step 1: major 2 applied (until_screen GOT:PROMPT after the first switch). Designing Run event, scope, transition notice, team-switch fields, start/finish columns, waiting section.
- step 2: run_log Event::Run {at, repo key} added with validation. Next: run_report Input/scope/waiting/columns/transition, tests.
- step 3: run_report Input/Since scope, waiting section, Started/Merged-at columns, transition-only notice, log error kept out of the report (notice only), record_run on team start (team_start::start_new), accounts.rs record() returns the known reset + away from the state file; i18n en+vi. Next: tests.
- step 4: tests written: run_report_tests (scope D154, row times + waiting, transition-only notice + report>=board branch, local paths kept out, record_run key), ai_team_tests slash_team_starts... asserts the Run event, orch/accounts a_team_switch_is_logged_with_its_reset_and_away_mode, orch/store write_team_file_replaces_a_link_and_refuses_a_linked_workspace, run_log_tests Run key bounds. Building (fix1/build1.log).
- step 5: build OK (fix1/build1.log). Related run: 131 passed, 0 failed (fix1/related1.log), all new tests green. Red proofs running with both mutations in one build (scope filter -> true; became -> true), original saved in scratchpad.
- step 6: red proofs done: scope mutation -> run_report_covers_the_events_from_this_folders_latest_team_start FAILED ("claude@old is another run's"); notice mutation -> run_report_notice_comes_only_when_the_board_becomes_all_done FAILED (left 2, right 1) (fix1/red_scope_notice.log). Restored, cmp identical. fmt fixed by hand, fmt --check clean (fix1/fmt2.log). Clippy running.
- step 7: clippy -D warnings: Finished, 0 warnings (fix1/clippy.log). Switch test x5 alone + ai_switch_tests at 26 threads running (fix1/switch5.log, script in scratchpad).
- step 8: switch test alone x5: 5/5 ok; ai_switch_tests at --test-threads=26: 85 passed 0 failed (fix1/switch5.log). Full lib: 2608 passed, 1 failed (orch::watchdog stall_tick_kills_only_the_silent_child_and_leaves_others, 100 ms real-time window; module rerun 10 passed, fix1/watchdog_rerun.log; R1 does not touch orch/watchdog.rs: load flake). Guards 9+2+15 passed (fix1/guards.log). diff grep empty.

### Findings, one by one
- Major 1 (D154): `run_log::Event::Run { at, repo }` (repo = `orch::mon_store::repo_key`, 16 hex digits, validated on write and read; never the path). Logged by `run_report::record_run` from `team_start::start_new` once a team tab started. `run_report::build` now takes `Input { board, log, repo, refused, now }`; `since()` picks the latest Run of this repo key, else the earliest board `started_at`, else all events with the line "No start time of this run is known; this report lists every event in the log, which may include other runs." Every report says "The log holds data from <time>." (or "The log holds no data yet.").
- Major 2: `both_switches_of_a_run_reach_the_run_log_and_the_report` uses `e.until_screen(i, &format!("GOT:{PROMPT}"))` after the first switch. 5/5 alone, module at 26 threads 85/85.
- Minor, state path: the report says only "vr-ide's usage and switch log could not be read; a notice in vr-ide says why."; `write` returns `Written { path, log_error }` and the error goes into a warning notice (`run_report.log_read_failed`).
- Minor, notice: `Watch::done` keeps the all-done state per folder; the notice comes only when it turns true (or at the first look: finished while vr-ide was closed); a later change rewrites quietly. A write failure is always said.
- Minor, team switches: `TeamAccounts::record` returns the known reset, passed into `move_workers(.., limited_until, ..)`; the wait-ended path passes None (the reset has passed). `away` is read from vr-ide's away state file (`ai::away::state_of`, no-follow), since the orchestrator thread has no window.
- Minor, spec item 13: new columns "Started" (`runtime.started_at`) and "Merged at" (`runtime.merge.at` when phase is merged); blank for md-only rows. New section "Waiting for you": prompts refused in the away period under way (`app.away.denied` while away is on) and blocked rows; else "Nothing waits for you."
- Minor, tests: `orch::store::tests::write_team_file_replaces_a_link_and_refuses_a_linked_workspace`, `orch::accounts::tests::a_team_switch_is_logged_with_its_reset_and_away_mode`, `run_report_notice_comes_only_when_the_board_becomes_all_done` (covers the `report >= newest` branch with set mtimes), plus `run_report_covers_the_events_from_this_folders_latest_team_start`, `run_report_shows_row_times_and_what_waits_for_the_user`, `run_report_keeps_local_paths_out_of_the_report`, `run_report_record_run_logs_the_folders_key`, the Run assertion in `ai_team_tests::slash_team_starts_claude_with_the_plugin_dir_and_the_prompt_once`, Run key bounds in `run_log_refuses_links_and_out_of_bounds_events`.

### For a D entry (leader)
- D-R1-5 (proposed): vr-ide keeps no per-prompt record of confirmations the user still owes; "Waiting for you" shows what code knows: the count of prompts refused in the away period under way, and rows whose status is blocked. A per-prompt list would need away mode to log each refused prompt (out of R1 scope).
- D-R1-6 (proposed): a row's "done time" is when its gated merge landed (`merge.at`, phase merged); a row closed without a vr-ide merge (md-only board) shows none.
- Note: Usage/Switch events carry no repo; two runs in different folders at the same time still share events in the window. The window is per run start (D154), not per folder.

### Files changed (this round, unstaged)
crates/vr-ide/src/ai/run_log.rs, ai/run_log_tests.rs, ai/run_report.rs, ai/run_report_tests.rs, ai/team_start.rs, ai_switch_tests.rs, ai_team_tests.rs, i18n/en.toml, i18n/vi.toml, orch/accounts.rs, orch/store.rs

### Gate (fix round 1)
- `cargo fmt --all --check`: clean (fix1/fmt2.log; the first check failed on test layout, fixed by hand).
- `cargo clippy --workspace --all-targets -- -D warnings`: 0 warnings (fix1/clippy.log).
- Full `cargo test -p vr-ide --lib`: 2608 passed, 1 failed, 15 ignored (fix1/lib_full.log). The failure `orch::watchdog::tests::stall_tick_kills_only_the_silent_child_and_leaves_others` (watchdog.rs:533, a 100 ms stall window against real spawn time) passed in its module rerun (10 passed, fix1/watchdog_rerun.log); R1 does not touch orch/watchdog.rs: load flake.
- `--test remote_guard --test hook_roots --test no_vr_team`: 9 + 2 + 15 passed (fix1/guards.log).
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty.
- Red proofs (copy, mutate, run, cp back, cmp identical), one build with two independent mutations: scope filter set to always true failed `run_report_covers_the_events_from_this_folders_latest_team_start`; `became` set to always true failed `run_report_notice_comes_only_when_the_board_becomes_all_done` (2 notices, want 1). fix1/red_scope_notice.log.

### Rule compliance (fix round 1)
| ID | Status | Evidence |
|---|---|---|
| AC-T15 | pass | run_report_tests (10), two-switch test 5/5 alone and 85/85 module at 26 threads |
| D154 | pass | Run event + since(); scope test and its red proof |
| USER-13 | pass | scope, notice transition, waiting section and team switch fields decided by code |
| D125 | pass | no account or credential store read; tests use temp state; run-heavy.sh only run |
| BASE-10 | pass | related run + full lib once + 3 guards |
| BASE-14 | pass | heavy runs as background tasks, no polling |
| BASE-15 | pass | nothing killed |
| BASE-16 | pass | reused mon_store::repo_key, away::state_of, MergeState.at, PHASE_MERGED |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | progress line after each step above |

Nothing left running.

## QC adoption and merge check

- Adopted 5 QC tests (ignore and qc_r1_ prefix dropped, assertions kept): ai_tests.rs usage_samples_reach_the_run_log, group_writable_state_gets_no_log_write, damaged_line_skipped_and_cap_holds_with_real_cap; remote_ai_tests.rs ssh_place_gets_no_report, remote_window_gets_no_report (plus the QC_BOARD const). No Cargo.toml bump.
- Adapted to the current API only: run_report::write now takes `refused` (passed 0) and returns Written (read p.path); one assert! wrapped as rustfmt wants.
- D1 fix present in ai/limits.rs on_report (`let s = &mut app.ai.sessions[i];` before works_saved).
- run_report.waiting_refused (en) now "Prompts refused while you were away: {n}; check what was refused."; run_report_tests.rs:279 updated. vi ("Có {n} yêu cầu ...") needs no change (no plural).
- fmt --check ok; clippy --workspace --all-targets -D warnings ok; lib 2613 passed, 1 failed: blame_column_tests::a_file_over_the_cap_says_too_large_once, a flake per gate 34 (3/3 pass alone, diff does not touch blame); remote_guard 15, hook_roots 9, no_vr_team 2 passed; grep for `|| true`/`&& false` empty; changed.txt saved.
- Logs: .ai-dev-team/workspace/qa-artifacts/R1/merge/. Nothing left running.

### Merge check 2 on bfa8c94 (master with DC1 merged in)
- fmt ok; clippy --workspace --all-targets -D warnings ok; lib 2681 passed, 4 failed under load (dialog_tests::save_as_to_own_path_never_loses_a_concurrent_write, orch::watchdog stall_tick_kills_only_the_silent_child_and_leaves_others, remote_lifecycle_disconnect_ends_terminals_helper_and_master_and_goes_local, ssh::tests::sec_s11_hostile_configs_neither_hang_nor_flood): gate 34 flakes, 3/3 pass alone, modules not in the diff; no run_log/run_report/ai_switch R1/slash failure.
- remote_guard, hook_roots, no_vr_team: see integ.log in merge2 (results above); grep for `|| true`/`&& false` over master...HEAD empty; changed.txt saved. Logs: qa-artifacts/R1/merge2/.
