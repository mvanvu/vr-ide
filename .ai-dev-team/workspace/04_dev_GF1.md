# GF1 gate fix (TM + host disk notice)
Tree: .claude/worktrees/ws2-int (team/ws2). Side fe. No cargo in this task (USER-20); the gate reruns.

## Progress
- read gate report `05_qc_report.md ## GATE-WS2` and `qa-artifacts/GATE-WS2/ide_rerun.log` (assertion texts of the 10 failures in scope)
- A: traced the notice: `commands/cleanup.rs::floor_notice` (called from `cleanup::poll` in `App::tick`) reads `app.monitor.reading.disk`, which `Monitor::tick` fills from `disk_usage` (real statvfs) of the active workspace folder while the welcome is drawn
- A: compared with master (git grep / git log, no cargo)
- B: traced each of the 3 TM failures to its cause (below)
- C: found `app.info(app.t(note))` with `note` a variable at ai/switch.rs:1067
- code + tests edited; rustfmt --check on the 4 files: rc 0
- capability index line added; notes written

## Files changed
- `crates/vr-ide/src/monitor.rs` — `Monitor::default()` under `cfg(test)` installs `roomy_disk` (4 TiB, 3 TiB free) as the disk probe; new test `a_test_windows_monitor_never_reads_the_host_disk`.
- `crates/vr-ide/src/ai/switch.rs` — `to_team`: literal i18n keys (`app.t("team.in_place")` / `app.t("team.in_place_wait")`) instead of a key held in a variable.
- `crates/vr-ide/src/ai/team_start.rs` — `start(app, arg)` now calls `start_at(app, arg, Instant::now())`; `start_at` passes its `now` to `switch::to_team` (it used `Instant::now()` inline). Production behaviour unchanged.
- `crates/vr-ide/src/ai_switch_tests.rs` — `Env::start_team()` (Start Team on the loop's clock) and `Env::user_limit(i, line, then_box)`; the 3 TM tests use them.

## A. Low-disk notice in tests (5 tests)
Source: `cleanup.rs::floor_notice` -> `app.info(tf("cleanup.low_space"))` when `monitor.reading.disk.free < team.disk_floor_gb` (20 GiB), once per session, only with a state folder and LOCAL active. The monitor samples `disk_usage(<active workspace folder>)`; the test workspaces are `tempfile` folders under `/tmp`, a 16 GiB tmpfs on this host (`df -h /tmp`: `tmpfs 16G 275M 16G`), so every team/AI test App with `ai.state_dir` set and the welcome drawn got the notice.

Master: same code path. `git grep floor_notice master` -> `commands/cleanup.rs:965` (added in 0634806 "Add the Disk Cleanup view"), and master's `Monitor::new` also uses the real `disk_usage` probe (since 4c0ab54). 4 of the 5 tests exist on master (`a_replayed_limit_line_after_the_resume_list_is_no_event`, `a_saved_team_tab_whose_check_stays_busy_is_kept_for_the_next_start`, `restore_of_a_team_tab_with_an_unsafe_copy_gives_one_notice`, `start_team_while_cleanup_holds_the_lock_gives_one_busy_notice`; `a_limit_before_the_team_prompt_…` is new in TM). Reading of the code: master fails those 4 the same way on this host whenever the test temp folder is on the 16 GiB `/tmp`; the 3054/0 baselines must have run with the temp folder on a filesystem with >= 20 GiB free (`/` has 45 GiB). Not proven by a run (USER-20).

Fix: test windows never read the host's free space. `Monitor::default()` (what `App::new` uses) gets the `roomy_disk` probe under `cfg(test)`. Tests that want a reading already set `Monitor::fixed` or `set_disk_probe` (welcome_tests, cleanup_tests' low-space test, monitor tests), so they keep it. `empty_workspace_tests::the_disk_row_follows_the_home_folder_without_a_folder` asserts `reading.disk.is_some()`: it still holds (the probe returns `Some`). `cleanup.rs` was not changed.

`ai_tests::usage_warning_expires_and_returns_only_for_a_new_window` (listed under B) has the same cause: the disk notice is pushed first (timed, in front); the usage warning lands behind it, and `App::tick` gives every timed notice that is not in front a whole TTL again (`app.rs` "does not age while another one is in front"), so at `USAGE_WARN_TTL + 2` the warning is still there. Without the disk notice it is in front and expires. Test and code are right; fixed by A.

## B. TM ai/switch (2 tests wrong; no code behaviour change)
1. Mixed clocks (`start_team_makes_the_focused_plain_claude_tab_the_leader_on_its_own_conversation`, and the start of the two below). The tests move a loop clock `e.t` ahead of real time (`idle_now` = quiet second on `e.t`), but `team_start::start` passed `Instant::now()` to `to_team`. `claude_screen::idle(s, real now)` then saw the last output (`output_at` on `e.t`) less than a second ago -> not idle -> `in_place_wait`; the second Start Team then found a promote waiting for idle -> `team.in_place_waiting`, the exact gate text ("…becomes the team leader once it is idle…"). The gate log of `a_limit_before_…` shows the same (`once its current turn is over`). In production the loop's `now` and `Instant::now()` are the same clock, so behaviour was right; the test was wrong. Fix: `start_at(app, arg, now)` seam, the tests call it with `e.t` (`Env::start_team`). Other TM tests that call `start` were passing and are left as they are.
2. A limit printed into a resumed run with no line sent (`a_limit_before_the_team_prompt_gives_it_to_the_next_accounts_team_run`, `a_tab_that_still_owes_its_team_prompt_is_saved_as_the_plain_session_it_was`). The promoted team run starts with `Start::Id` (`--resume`), so `AiSession::started` sets `limit_watch.resumed = true`, and `limits::act` ignores every limit line until a line was sent through vr-ide (`typed_input`): a resumed run shows the conversation's tail, and a limit line there is the earlier run's (USER-7 replay rule, tests `a_replayed_limit_line_after_the_resume_list_is_no_event`, `the_old_limit_line_redrawn_after_the_switch_is_no_new_limit`). The tests wrote `limit` / `bare` straight into the pty (`say`, which bypasses vr-ide's input path), so the limit was correctly ignored: gate log `got work limit` then `got work /ai-dev-team:dev-team`, `seen [false]`, and `assertion failed: sessions[i].limit_seen` (:784 in `limit_until`). The code is right: before the team prompt, a run can only meet a fresh limit in answer to a line the user typed. Fix: the tests type the line through vr-ide (`Env::user_limit`: focus the tab, key presses + Enter, wait for the limit line (and the box for `bare`), quiet second). `limits::check` runs before `switch::tick` in `background_pass`, so the limit is handled (`pending.take()` carries `owed`, `switch.typed` reset) before `watch` could read the typed line as "the user typed first". Doc comments of both tests now say the user typed the line.

## C. i18n (2 tests)
`ai/switch.rs:1067` `app.info(app.t(note))` with `note` a variable -> both `app.t` calls now take the literal key. Keys `team.in_place` / `team.in_place_wait` exist in en.toml:1035/1040 and vi.toml.

## Tests for the gate
All in crate vr-ide, `--lib`:
- `monitor::tests::a_test_windows_monitor_never_reads_the_host_disk` (new): a default (test) monitor pointed at a path no filesystem holds still reads the roomy disk; the roomy disk is far above a 20 GiB floor.
- Cause A, expected green now: `ai_switch_tests::a_replayed_limit_line_after_the_resume_list_is_no_event`, `ai_team_tests::a_saved_team_tab_whose_check_stays_busy_is_kept_for_the_next_start`, `ai_team_tests::restore_of_a_team_tab_with_an_unsafe_copy_gives_one_notice`, `ai_team_tests::start_team_while_cleanup_holds_the_lock_gives_one_busy_notice`, `ai_tests::usage_warning_expires_and_returns_only_for_a_new_window`.
- Cause B, changed tests: `ai_switch_tests::start_team_makes_the_focused_plain_claude_tab_the_leader_on_its_own_conversation`, `ai_switch_tests::a_limit_before_the_team_prompt_gives_it_to_the_next_accounts_team_run`, `ai_switch_tests::a_tab_that_still_owes_its_team_prompt_is_saved_as_the_plain_session_it_was`.
- Cause C: `i18n_tests::every_english_entry_is_used`, `i18n_tests::every_key_a_call_site_names_has_an_english_entry`.
- Related set to rerun at the gate: `monitor::tests`, `empty_workspace_tests`, `ui::tests::welcome_tests`, `commands::cleanup::tests::cleanup_view_low_space_notice_shows_once_per_session`, `ai_switch_tests`, `ai::usage_leader_tests` (calls `team_start::start`), `ai_team_tests`, `ai_tests`, `i18n_tests`.

## Commands run
- `rustfmt --edition 2024 --check src/ai/switch.rs src/ai/team_start.rs src/monitor.rs src/ai_switch_tests.rs` -> `rc=0`
- No cargo (USER-20): nothing compiled or run. `unverified: tree not compiled since the GF1 edits` (the gate compiles and runs it).

## Deviations
- `team_start.rs`: a `start_at` seam (production `start` unchanged in behaviour). Needed so the tests drive Start Team on their loop clock; `switch::to_team` already takes `now` the same way.
- `monitor.rs` is the owner of the free-space probe (the brief's "test harness / App helper that owns the probe"); `cleanup.rs` untouched.

## Out-of-scope issues noticed
- Other TM tests still call `team_start::start` (real clock) after `idle_now`; they passed at the gate, but whether their promote takes the idle or the wait path depends on how far the loop clock is ahead of real time. Candidates for `Env::start_team()` if they turn flaky.
- `Monitor::fixed` still samples the real disk if a test ticks it while the welcome is drawn (its doc says it never samples); no current test relies on that.
- Design question for TM (not changed): when the plain run met a limit and the promote hangs it up at that point, the team run resumes on the same limited account; the tail's limit line is ignored as replayed, the team prompt is typed and answered with a limit, and the next account then gets the continue prompt, not the team prompt (owed is already cleared once the prompt was typed).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| Disable host free-space probe in tests | capabilities.md (monitor.rs line), `grep -rn set_disk_probe src` | reused `Monitor::set_disk_probe`; added the `cfg(test)` default in `Monitor::default` |
| Start Team at a given time | `switch::to_team(app, i, now)` already takes `now` | `team_start::start_at` passes it through |
| Typing a line into a session in tests | `Env::user_says`, `ai_tests::press` | reused `press`; `user_says` waits for `GOT:` which a limit answer never prints, so `Env::user_limit` |

## Self-review
- Correctness: `start_at` is the old body with `now` threaded to the one `to_team` call; other `Instant::now()` uses in team_start (copy-check deadlines on the check thread's clock) unchanged on purpose. `app.t` returns `&'static str`, so `app.info(note)` borrows nothing.
- Test validity: `user_limit` waits for the full answer before the quiet second, so a late box line cannot make the read not quiet; `typed_has` (echoed input filter) does not match `limit`/`bare` against the limit text.
- Scope: only the files the brief lists (+ monitor.rs as the probe owner); no change to cleanup.rs, links*, nested_add_tests, welcome_tests, app_workspace.rs, cleanup_tests.rs.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: ai/switch.rs, ai/team_start.rs, ai_switch_tests.rs, monitor.rs only |
| BASE-3 | pass | no cargo allowed (USER-20): red evidence is the gate log `qa-artifacts/GATE-WS2/ide_rerun.log` for all 10 tests; new test listed under Tests for the gate |
| BASE-4 | pass | rustfmt --check rc 0 above; tests/compile left to the gate per USER-20, noted as unverified |
| BASE-6 | pass | comments in English, explain why (monitor.rs default, start_at doc), no bug history |
| BASE-10 | pass | no test run at all (USER-20); related set listed for the gate |
| BASE-11 | pass | no stash/checkout/reset used; edits by Edit tool and one line-addressed perl |
| BASE-16 | pass | Reuse table; capabilities.md line "GF1 test seams" |
| BASE-19 | pass | notes created before the first edit, Progress section |
| BASE-23 | pass | Start Team entry paths: palette `command` and `/team` both call `start` -> `start_at`; tests use `start_at` |
| BASE-24 | pass | no git add/commit/stash run |
| BASE-32 | pass | D-WS2-6 / AC-T2 kept: promote in place on the same conversation unchanged; only tests and the clock seam changed |
| BASE-35 | pass | USER-13 and USER-20 rows below |
| BASE-38 | pass | rustfmt run only on the 4 changed files (`--check`, rc 0) |
| BASE-51 | pass | no experiment or mutation on project files |
| BASE-54 | pass | no build output written anywhere |
| COST-3 | pass | no sleep/pgrep loops |
| COST-8 | pass | batched reads; one pass per edited file |
| COST-9 | pass | nothing started, nothing left running |
| COST-31 | pass | Self-review section |
| COST-38 | pass | batch mode: no check run (USER-20 forbids cargo); tests listed under Tests for the gate |
| USER-20 "batch mode, gate fix round: NO cargo at all in this task; touch only the files named" | pass | no cargo command run; files touched are the brief's list plus monitor.rs (owner of the probe) |
| USER-13 "vr-ide code is the primary decision maker" | pass | no decision moved to the model or user; Start Team still decides idle/wait itself on the loop clock |
n-a: BASE-2 (no API contract) · BASE-5, COST-1, COST-4, COST-26, COST-37, COST-39 (no heavy command or test run, USER-20) · BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-9 (no input boundary, query or auth change) · BASE-12 (nothing outside the repo; team files under $TEAM_STATE) · BASE-13 (no untracked file deleted) · BASE-14, BASE-15, COST-14 (no background task started) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new config/env names) · BASE-25 (guard is a cargo command; the gate runs it, USER-20) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (own code only) · BASE-29, BASE-40, BASE-41 (no outside system or browser) · BASE-31 (no container) · BASE-33 (no external system state relied on) · BASE-34 (no step blocked) · BASE-36 (no app scope change) · BASE-37 (no runtime-defect replay; test-only host dependence) · BASE-39 (no schema) · BASE-42 (no test settings change) · BASE-43 (no access rule) · BASE-44 (no fake data adapter flow) · BASE-45 (no new criterion) · BASE-46 (no runtime evidence produced) · BASE-47 (no computed value changed) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (developer, not verifier) · BASE-52 (no request closed) · BASE-53 (no stored value with reset added) · BASE-55 (no screen flow change) · COST-2 (developer role only) · COST-5, COST-6, COST-7, COST-11, COST-13, COST-19, COST-20, COST-25 (no browser, sweep, e2e, script or load run) · COST-10 (no run; related set listed for the gate) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-15, COST-17 (no snapshot change) · COST-16 (no long output) · COST-18 (no full run) · COST-21, COST-24 (qc rules) · COST-23 (no long run) · COST-28 (no flake rerun) · COST-30 (reviewer rule)

DONE GF1
