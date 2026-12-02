# FX-R Gate 1 fix round 1 — remote_guard + remote_lifecycle
Task: FX-R (fix mode, be). Worktree .claude/worktrees/fx-r, branch team/fx-r from a68c8b2. Task diff = `git -C <wt> diff a68c8b2`.
Logs: `$TEAM_WS/qa-artifacts/fx-r/` (red/green logs, sweeps.txt, full_rg.log, final.txt + final_*.log). Progress lines of the run: qa-artifacts/fx-r/progress-lines.md.

- Files changed (test files only, no product file):
  - crates/vr-ide/tests/remote_guard.rs
  - crates/vr-ide/src/remote_lifecycle_tests.rs
  - crates/vr-ide/src/place_audit_tests.rs
- Tests added: `remote_guard_unguarded_step_reports_the_other_mark_without_its_tab` (new); a "ssh in the home" step inside `remote_guard_alarms_catch_local_writes_spawns_and_children`.
- Not touched: remote/forget.rs, remote_forget_tests.rs, vr-remote ssh/scripts.rs, i18n, ai/monitor_tab.rs, orch/**, snapshots.

## Findings

### 1. Four remote_guard sweeps "hang" — slow, not hung (+ one real alarm in the home sweep)
Root cause (diag with per-step timings, temporary DIAG lines in `Sweep::step_in`/`wait_left`, copy + restore): no step hung; every step after a window whose SSH place was active paid ~1.83 s in `Sweep::wait_left`, waiting for the thread `vr-server-procs` (diag_slash2.log: `DIAG left threads ["vr-server-procs"] pids []`, 26 of 29 steps). That thread is the in-process test helper's PTY process-record ticker (crates/vr-server/src/procs.rs `ticker`, sleeps `TRACK_EVERY` = 2 s and ends after the last server terminal closed). Each window opens the SSH place's server tab, so each step left it running and the next step waited for it. It is a server thread like `vr-server-req`/`vr-watch` (reads /proc, reaps and signals the server's own terminals; writes no local file, starts no program).
Fix: `SERVER_THREADS` gains `vr-server-procs` (remote_guard.rs, doc comment says why). `keep_left` stops keeping it; nothing else changes.
Evidence (each sweep alone, `--test-threads=1 --exact`, under `timeout`):
| sweep | before (gate: TIMEOUT at 120 s) | diag before fix | after fix | steps |
|---|---|---|---|---|
| sweep_every_slash_command | TIMEOUT | ok 238.56 s (109 of 111 steps with wait_left 1.82–1.84 s, ~110 s total) | ok 38.45 s | 111 |
| sweep_every_registered_command | TIMEOUT | – | ok 80.23 s | 315 |
| home_overlap_sweep | TIMEOUT | – | ok 118.17 s (final_home.log) | 428 |
| mixed_window_sweep | TIMEOUT (also at 300 s) | – | ok 269.85 s | 852 |
Per-step time after the fix: ~0.2–0.33 s (slash: max 0.40 s; commands max 0.33 s; mixed 269.85/852 ≈ 0.32 s). These sweeps are legitimately long because of their step counts, not hung. Proposal (no coverage cut): the gate's per-test `timeout 120` must allow ≥ 400 s for mixed_window_sweep and ≥ 200 s for home_overlap_sweep on this 8-thread machine; the whole target takes 728 s.

1b. With the wait gone, home_overlap_sweep ran to the end and was red (sw_remote_guard_home_overlap_sweep.log): `/ssh 1: started ssh -G 1 in the server folder's local path /tmp/.tmpOMED2W/home` and `ssh -o ControlMaster=no 1`, both with and without a tab. Root cause: since S10a3 a plain `/ssh` is `Any` (place_table.rs `PLAIN_SSH`, "its folder is LOCAL"); with no LOCAL folder its base is the local home (`commands::ssh::active_base` → `work_dir` → home, AC-3). Layout::Home makes the local home the server folder's path, so the R35 F5 alarm cannot tell LOCAL's ssh in its home from a server folder taken as the base. Not a product bug (the base never came from the server folder).
Fix: `Machine::home_ssh` — in Layout::Home only, an `ssh` started exactly in the local home is not reported; ssh in any folder beneath it and every other program there still are. The Plain-layout sweeps keep the full check (there a server folder taken as the base resolves to `LOCAL-ONLY-shop`, not the home). Self-test step "ssh in the home" in `remote_guard_alarms_catch_local_writes_spawns_and_children`: `ssh -V` in the home passes, `ssh -G x` in `home/src` and `curl -V` in the home are reported. LEADER: this is an oracle narrowing for one layout; please confirm (alternative: a product decision that plain /ssh with no LOCAL folder runs elsewhere than the home).

### 2. remote_guard_spawn_cwd_per_place: OTHER-PLACE on screen
Root cause: test/harness, not product. Steps 4 and 5 open the second SSH place's `a.txt` on purpose (`open_on(app, b, …)`), so its bytes are on screen in that tab; the sweep was made with `guard_other = true`, which reports the second place's mark on screen for every step. S13a ran in batch mode, so this test had never run before gate 1.
Fix: in `Sweep::step_in`, the second place's mark is not reported only for an unguarded step (`mixed_window_any`, no `StepGuard`) while a tab of that place is open; guarded steps (the mixed sweep, explorer/save self-tests) and unguarded steps without such a tab still report it; the folder-change guard of the second place is unchanged.
Red → green: gate rg_remote_guard_spawn_cwd_per_place.log FAILED at :3019 (`terminal.new (the second SSH place's tab open, …): the other SSH place's content on screen: … OTHER-PLACE`) → sw_remote_guard_spawn_cwd_per_place.log `ok … 21.55s`. New self-test `remote_guard_unguarded_step_reports_the_other_mark_without_its_tab`: mutation (rule back to `guard_other` only, red_mark.log) → FAILED `its tab: the other SSH place's content on screen: 1 server b a OTHER-PLACE`; restored with cp + cmp; green in full_rg.log.

### 3. remote_lifecycle x2
The merge did not lose anything: `git diff a68c8b2^2 a68c8b2 -- remote_lifecycle_tests.rs` is only the 10 s → 30 s settle deadline; remote_connect_* tests are identical to ssh-ws; batch changed no remote/terminal product file. Red reproduced with the reporter's command (lifecycle_red.log: 25/27, same two failures).
- 3a `enter_on_an_ended_login_tab_opens_the_place_login_again` (:1044 login empty). Root cause: a test race. The test reads `/proc/<pid>/cmdline` right after the fork; probe (copy + cp back, cmp clean): `PROBE 0 cmd "" stat "(sh) R … vsize 143360 … arg range 0"`, 100 ms later `PROBE 1 cmd "/bin/sh -c sleep 31"`. The product opened the right login. Fix: wait (bounded 10 s, while the pid lives) for the command line to show, then the same assert (`contains("sleep 31")`).
- 3b `retry_on_a_closed_link_connects_again_into_the_same_place` ("timed out waiting for the picker"). Root cause: test went stale with S11 (9bc6278): `remote::reconnect` sends the place's own folders, so `start_handover` opens them and no picker shows (by design, plan ssh-ws §2 Restore). Fix: no picker wait/pick; the test now asserts no picker appears while it waits for the same place connected, one place on bob@h, and the place keeps `/home/bob/proj`.
Green: final_lifecycle.log `test result: ok. 27 passed; 0 failed … finished in 4.09s`.

### 4. clippy type_complexity (remote_guard.rs:2876)
Fix: `type FocusPick<'a> = dyn Fn(&mut App, [PlaceId; 3], [usize; 3]) + 'a;` used by `save_all`. final_clippy.log: `cargo clippy -p vr-ide --all-targets -- -D warnings` → `Finished … in 38.91s`, rc=0.

### 5. fmt hunks
`rustfmt --edition 2024` (the workspace edition; rustfmt.toml says 2024) on the three files. final_fmt.log: `cargo fmt --all --check` rc=1 with 13 hunks, none in my files: ai/monitor_tab.rs (3), orch/runtime/monitor.rs (2), orch/runtime/monitor_tests.rs (5), orch/watchdog.rs (2), vr-term/tests/pty.rs (1) — other tasks' files.

### Leader request: place_audit row
place_audit_tests.rs: `("remote/forget.rs", "local-state", 4)` with its S15 comment, between `places.rs` and `ui/ai_changes.rs`. final_audit.log: 20/22, red only `place_audit_marked_rows_match_the_marked_lines` (`remote/forget.rs local-state: 0 marked lines, row 4`) and `place_audit_every_audited_line_is_marked` (forget.rs:281, :295 unmarked) — both turn green when FX-F's forget.rs markers merge; not chased.

## Commands run + result (trimmed)
- `run-heavy cargo test -p vr-ide --lib remote_lifecycle`: before `25 passed; 2 failed` (lifecycle_red.log) → after `27 passed; 0 failed; finished in 4.09s` (final_lifecycle.log).
- `run-heavy timeout … cargo test -p vr-ide --test remote_guard -- --test-threads=1 --exact <name>` per sweep: see the table (sweeps.txt).
- whole target once: `run-heavy timeout 2400 cargo test -p vr-ide --test remote_guard -- --test-threads=1` → `test result: ok. 25 passed; 0 failed; 0 ignored … finished in 728.43s`, rc=0 (full_rg.log).
- `cargo clippy -p vr-ide --all-targets -- -D warnings` rc=0; `cargo fmt --all --check` rc=1, hunks only in other tasks' files (above).
- All cargo commands after the leader's note ran with `INSTA_WORKSPACE_ROOT=<fx-r worktree>`; `git status --untracked-files=all` shows no `*.snap.new` (none deleted).

## Deviations
- The brief says `rustfmt --edition 2021`; the workspace is edition 2024, so 2024 was used (2021 would reformat let-chains wrongly).
- Finding 1b (home_ssh) is an oracle narrowing for Layout::Home, flagged above for the leader.

## Out-of-scope issues noticed
- None new; place_audit forget.rs reds belong to FX-F.

## New states (round 1)
None in product code; the harness has no new thread, wait or cached value (one more thread name in a constant, one layout field).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| step harness, alarms, run_in, has, open_on, place_of | tests/remote_guard.rs | reused |
| bounded wait in lifecycle test | remote_lifecycle_tests.rs `wait_until`, `alive` | reused `alive`; inline loop to keep the cmdline in the assert text |

## Self-review
- Diff touches only the three owned test files; no product file changed. Comments say why, no bug history.
- No oracle removed; the timeout fix removes a wait on a server thread, not an assertion; the two narrowings (2, 1b) each have a self-test proving what is still reported.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout/restore/reset run; `git status` shows 3 modified files, nothing staged |
| BASE-24 | pass | nothing staged; leader commits |
| BASE-37 | pass | reds replayed with the reporter's commands before (lifecycle_red.log 25/27; gate rg_*.log; diag_slash.log) and after (final_lifecycle.log, full_rg.log) |
| BASE-51 | pass | probe and DIAG copies: remote_lifecycle_tests.rs.orig and remote_guard.rs.fixed/.final in qa-artifacts/fx-r, restored with cp, `cmp` silent ("restored") |
| COST-8 | pass | edits batched per file; notes kept current; scripts sweeps.sh/one.sh/final.sh in qa-artifacts/fx-r |
| COST-21 | pass | each red probed once with a targeted diag, no repeated reruns |
| COST-38 | pass | related tests only: lib remote_lifecycle, lib place_audit, remote_guard target; no full suite |
| USER-20 "Rust builds never run in parallel and never per task. Developers write code and tests without running cargo (no build, test, check or clippy); reviewers and qc review by reading. Once every task of the batch is done, ONE build + test gate runs on the integrated tree (one cargo process at a time, heavy_slots 1); its failures go back as sequential fix rounds, each verified by that single gate. Overrides USER-16's parallel builds (parallel coding/reviewing without builds stays)." | pass | (amended: heavy_slots 1, one compiler process at a time): this is a gate fix round; only the cargo commands the leader's brief named, each through run-heavy.sh, strictly one after another (sweeps.sh / final.sh run steps in sequence) |

## Quick pass 1
- progress: test renamed to remote_guard_unguarded_step_reports_the_other_mark_by_guard_and_tab, third step (guarded, Active::Ssh, B's tab open) added; copy remote_guard.rs.qp1; running qp1.sh (red mutation, restore, green, clippy)
- Reviewer minor (remote_guard.rs:1875-1876, the guarded step with a tab of the second place was not pinned): fixed. `remote_guard_unguarded_step_reports_the_other_mark_without_its_tab` renamed to `remote_guard_unguarded_step_reports_the_other_mark_by_guard_and_tab`; third step "guarded, its tab" (`make = || sweep.mixed_window(Active::Ssh)`, `open_on(app, place_of(app, OTHER_TARGET), &file)`) asserts `has(&guarded, "guarded, its tab: the other SSH place's content on screen")`. Doc comment says a guarded step reports the mark even from a tab of that place.
- Red (qp1_red.log): copy remote_guard.rs.qp1, rule simplified to `guard_other && !other_tab` at :1876 → `test result: FAILED … finished in 5.78s`, panic at remote_guard.rs:3096 (the guarded assert) with `[]` (the guarded step reported nothing). Restored with cp, `cmp` clean.
- Green (qp1_green.log): `cargo test -p vr-ide --test remote_guard -- --test-threads=1 --exact remote_guard_unguarded_step_reports_the_other_mark_by_guard_and_tab` → `test result: ok. 1 passed; 0 failed … finished in 5.74s`.
- Clippy (qp1_clippy.log): `cargo clippy -p vr-ide --all-targets -- -D warnings` → `Finished … in 1.02s`, rc=0. rustfmt --edition 2024 on remote_guard.rs only.
- Every cargo command went through run-heavy.sh, one at a time, with INSTA_WORKSPACE_ROOT set to the fx-r worktree. Changed in this pass: crates/vr-ide/tests/remote_guard.rs only. Nothing left running.
