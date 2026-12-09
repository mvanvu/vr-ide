# GATE-FIX-2 Fix the 3 gate test failures on master 6009c19

## Progress
- started: read qc report (`## Batch gate WS2 rerun (master 6009c19)`, "Rerun continued"), the gate logs and qa-artifacts/GATE/snapnew/.
- AC-1 cause found: term-divider 09615f1 (merged 219b67d, before d9359b8) adds the one-row divider above the bottom terminal panel; the vi 80x24 link-prompt snapshot (last blessed 4712048, Dec 3) was not re-blessed. Status bar unchanged (row 23 identical). Intended render -> accept snapshot.
- AC-2 cause found: FU-TEAMF1 round 1 cdcb911 (D-WS2-31, user request 10:41) hides ssh.connect and the other SSH commands from F1; ssh_tests AC-S1 still asserted the palette row. Intended -> update the stale assertion, not the code.
- AC-3 cause found: FU-CALSUN 5e92aec makes x0+42 (Sunday's left edge) pink; no snapshot was updated on that branch. New render = left border column pink, aligned with the cell's border column -> accept snapshot.
- edits done in main tree and copied to qa-artifacts/GATE-FIX-2/src (clean `git archive 6009c19`); running filtered cargo test (background).
- run 1 (test1.log): 161 passed / 1 failed (welcome vi 120x56: the Edit tool dropped the trailing spaces of the edited style rows); snapshot rebuilt as committed header + .snap.new body, identical to the render.
- run 2 (test2.log): 161/1: the vi 120x40 style snapshot (next assertion in the same test) is stale for the same FU-CALSUN reason; collected every stale w1 snapshot with INSTA_FORCE_PASS + INSTA_UPDATE=new in the copy (test3.log).
- 5 more w1 style snapshots (synthwave vi 120x40, dark/light vi 120x56 and 120x40) were masked behind the first failing assertion; each differs only in column 44 (x0+42, Sunday's left edge), 13 rows (qa-artifacts/GATE-FIX-2/coldiff.py); accepted (committed header kept, assertion_line dropped).
- run 4 (test4.log) and run 5 (test5.log): green. No .snap.new left in the main tree or the copy.

## Per failure

### AC-1 `remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24`
- Cause: not FT-RMTEAM. The status bar did not change (row 23 ` SSH: devbox  Chưa mở thư mục nào` identical; the removed Monitor mark only drew while the team monitor was on and never changed the bar's height or row). What changed is the background behind the dialog: commit 09615f1 "Draw a top divider above the bottom terminal panel" (task term-divider, merged 219b67d on Dec 9 11:08, i.e. before d9359b8) makes the first row of a bottom terminal panel a `─` divider (ui/layout.rs `place_terminal`: `terminal_top` takes one of the panel's rows). The panel keeps its top, so its tab bar (` 1 SSH: … ctrl+` ẩn`) moved from row 13 to row 14 and row 13 is now the divider. That task updated the terminal snapshots but not this one (last blessed 4712048, Dec 3).
- Intended or regression: intended. The dialog is drawn at the same rows and columns as before (rows 8-14, cols 8-71), over the panel and divider, and above the status bar exactly like the other dialogs; only the panel underneath changed.
- Fix: snapshot `crates/vr-ide/src/snapshots/vr_ide__remote_file_tests__remote_file_link_prompt_vi_80x24.snap` rows 18-19 updated to the new render (identical to qa-artifacts/GATE/snapnew/…link_prompt_vi_80x24.snap.new apart from insta's assertion_line). No code change.
- Test: `remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24 ... ok`; all `remote_file_tests::` ok (test4.log); `terminal_tests::bottom_panel_has_a_top_divider ... ok`.

### AC-2 `ssh_tests::ac_s1_the_list_shows_open_sessions_recent_targets_and_config_hosts`
- Cause: not FT-RMTEAM (its palette.rs/registry.rs/completion.rs edits only drop the team ids and the `/team` words). The entry was hidden on purpose by FU-TEAMF1 round 1, commit cdcb911 "Hide SSH commands from the palette …" (Dec 9 10:57, before d9359b8), implementing D-WS2-31 — the user's request at 10:41 (02_tasks-ws2.md:246: "Bỏ các lệnh SSH trong F1 vì nó cũng chỉ là alias từ terminal …"): `remote.connect`, `remote.disconnect`, `remote.retry`, `remote.forget`, `ssh.connect` are in `PALETTE_HIDDEN` (commands/palette.rs), README/docs were updated to say so, and `dialog_tests::palette_hides_every_ssh_command_but_they_stay_registered` asserts that "Connect to Host" is NOT found. ssh_tests.rs:284 was missed by that task and still asserted the old palette row.
- Intended or regression: intended (user decision D-WS2-31). Restoring the entry as the brief suggested would reverse the user's decision and turn `palette_hides_every_ssh_command_but_they_stay_registered` red, so the code is unchanged. Leader: if you still want the entry back, that is a new user decision that supersedes D-WS2-31.
- Fix: `crates/vr-ide/src/ssh_tests.rs` — the palette step now asserts that no row contains "Connect to Host" (D-WS2-31); the rest of the test is unchanged and still proves the remaining entry paths: typing `ssh` + space in F1 gives `/ssh ` with the 3-row list, and `run_command("ssh.connect")` (registered for its keys) leads to the same list. Two comments reworded.
- Test: `ssh_tests::ac_s1_the_list_shows_open_sessions_recent_targets_and_config_hosts ... ok`; all `ssh_tests::` ok (test4.log); `dialog_tests::palette_hides_every_ssh_command_but_they_stay_registered ... ok`, `dialog_tests::palette_key_column_shows_the_one_key ... ok` (test5.log / test4.log).

### AC-3 `ui::tests::welcome_tests::w1_card_snapshots_at_120x56_120x40_and_80x24`
- Cause: FU-CALSUN, commit 5e92aec "Draw the Sunday border on all four sides of the cell" (merged 3be159c). It makes the vertical line at x0+42 (the line Sunday shares with Saturday, its left edge) and its junctions pink when a Sunday cell touches it. That branch changed only ui/welcome_calendar.rs and updated no snapshot.
- Intended or regression: intended. In every stale snapshot the only change is column 44 (= x0+42 with x0 = 2, the `┬`/`│`/`┼`/`┤` column of Sunday's left border) going from the line style to the Sunday style on 13 rows; the horizontal Sunday runs grow from 7 to 8 cells (x0+42..x0+49), the right edge stays at x0+49. That is "all four sides, left edge included", aligned with the cell's border column (no off-by-one); it matches the unit tests FU-CALSUN updated (`style_at(&grid.weeks[1], 44) == p.pink`, `sundays_pink_border_never_reaches_the_lines_of_other_days`: x0+42 pink only where a Sunday touches it). The "moves one cell left" in the qc report is the left edge turning pink, not a shift.
- Fix: six style snapshots in `crates/vr-ide/src/ui/tests/snapshots/` (the test stops at the first failing assertion, so the gate saw only the first): `welcome_w1_styles_synthwave_vi_120x56`, `…synthwave_vi_120x40`, `…dark_vi_120x56`, `…dark_vi_120x40`, `…light_vi_120x56`, `…light_vi_120x40`. Each is the committed header plus the new render body; per-file check (coldiff.py): `rows=13 cols=[44]` for all six. No code change in ui/welcome_calendar.rs. The text snapshots (welcome_w1_vi/en_*) and the 80x24 style snapshots did not change.
- Test: `ui::tests::welcome_tests::w1_card_snapshots_at_120x56_120x40_and_80x24 ... ok`; all `welcome_tests::` ok (test4.log); `ui::welcome::calendar::tests::` 36 ok incl. `sundays_pink_border_never_reaches_the_lines_of_other_days` (test5.log).

## Files changed (main tree, also applied to qa-artifacts/GATE-FIX-2/src; `cmp` identical)
- crates/vr-ide/src/ssh_tests.rs
- crates/vr-ide/src/snapshots/vr_ide__remote_file_tests__remote_file_link_prompt_vi_80x24.snap
- crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_120x56.snap
- crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_120x40.snap
- crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_120x56.snap
- crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_120x40.snap
- crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_120x56.snap
- crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_120x40.snap
- Not touched: team_data.rs, README.md, ai_switch_tests.rs (FT-RMTEAM round 2; meanwhile committed as 21d03d2), any production code.

## Commands run + result (trimmed)
All on the clean copy qa-artifacts/GATE-FIX-2/src (`git archive 6009c19`), `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/GATE/target`, `INSTA_UPDATE=no` unless noted.
- test4.log: `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=… cargo test -p vr-ide --lib -- ssh_tests:: remote_file_tests:: welcome_tests:: palette_hides_every_team_and_ssh_command palette_key_column_shows_the_one_key bottom_panel_has_a_top_divider welcome_calendar::tests::`
  ```
  test remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24 ... ok
  test ssh_tests::ac_s1_the_list_shows_open_sessions_recent_targets_and_config_hosts ... ok
  test ui::tests::welcome_tests::w1_card_snapshots_at_120x56_120x40_and_80x24 ... ok
  test terminal_tests::bottom_panel_has_a_top_divider ... ok
  test dialog_tests::palette_key_column_shows_the_one_key ... ok
  test result: ok. 208 passed; 0 failed; 0 ignored; 0 measured; 2177 filtered out; finished in 10.51s
  exit=0
  ```
- test5.log: `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=… cargo test -p vr-ide --lib -- ui::welcome::calendar::tests:: palette_hides_every_ssh_command_but_they_stay_registered`
  ```
  test dialog_tests::palette_hides_every_ssh_command_but_they_stay_registered ... ok
  test ui::welcome::calendar::tests::sundays_pink_border_never_reaches_the_lines_of_other_days ... ok
  test result: ok. 37 passed; 0 failed; 0 ignored; 0 measured; 2348 filtered out; finished in 0.41s
  exit=0
  ```
- Earlier rounds: test1.log / test2.log `161 passed; 1 failed` (welcome snapshots, see Progress); test3.log `INSTA_UPDATE=new INSTA_FORCE_PASS=1 … w1_card_snapshots…` `1 passed` and 5 `.snap.new` in the copy (reviewed, accepted, removed).
- `rustfmt --edition 2024 --check crates/vr-ide/src/ssh_tests.rs`: exit 0; `git diff --check -- crates/vr-ide/src/ssh_tests.rs`: clean.
- `find crates <copy> -name '*.snap.new' | wc -l`: 0.

## Deviations from the brief (with reason)
- AC-2: the brief said "fix the code, not the test". The cause is a user decision (D-WS2-31, commit cdcb911) and a test that asserts the opposite exists, so the stale ssh_tests assertion was updated instead; code unchanged. Flagged for the leader above.
- AC-1: the cause is term-divider 09615f1, outside the d9359b8..6009c19 range the brief named; the status bar did not change.
- AC-3: six snapshots, not one (the other five were hidden behind the first failing assertion in the same test).
- test3.log (snapshot collection, `--lib` one test, build already warm: 0.2 s compile) ran `timeout 300 env … cargo test` without `run-heavy.sh`. A second such command was refused by the classifier; it was rerun through `run-heavy.sh` (test5.log). All evidence runs (test4, test5) went through the wrapper.
- The snapshot edits for AC-3 were written as files (committed header + render body built in qa-artifacts/GATE-FIX-2/accepted/, then `cp`), not with the Edit tool: the Edit tool strips the trailing spaces that these style snapshots hold, which made run 1 fail.

## Out-of-scope issues noticed
- The term-divider task (09615f1) and FU-TEAMF1 (cdcb911) left these tests stale; the gate's earlier runs on those merges did not run the full suite.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| render to accept | qa-artifacts/GATE/snapnew/*.snap.new (gate output) | reused as the accepted bodies after review |
| clean build tree | brief: `git archive 6009c19` into qa-artifacts/GATE-FIX-2/src; shared target qa-artifacts/GATE/target | reused the gate's warm target (deps cached) |
| column check of snapshot diffs | none in capabilities.md for snapshots | small scratch script qa-artifacts/GATE-FIX-2/coldiff.py (not project code) |

## Self-review
- Every changed snapshot differs from 6009c19 only where the cause says: link prompt rows 18-19 (divider + tab bar under the dialog); welcome styles column 44 on 13 rows each.
- ssh_tests still covers both remaining entry paths (`ssh ` in F1, `ssh.connect` by id) and now guards D-WS2-31 from this side too.
- No production code changed; no `.snap.new` left; nothing staged; main tree files and the copy are `cmp`-identical.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: ssh_tests.rs + 7 snapshot files, all named in the brief's three failures; no production code |
| BASE-2 | pass | causes traced to commits 09615f1, cdcb911, 5e92aec (Per failure) |
| BASE-3 | pass | red first: gate test4.log/rerun3.log (3 failed); green test4.log/test5.log |
| BASE-4 | n-a | no contract or API touched |
| BASE-5 | n-a | no input boundary touched |
| BASE-6 | n-a | no data access |
| BASE-7 | pass | no commit made |
| BASE-8 | n-a | no dependency change |
| BASE-9 | n-a | no UI design change; renders accepted only after review |
| BASE-10 | pass | only the 3 tests and neighbours (test4.log 208, test5.log 37), not the suite (D-WS2-50) |
| BASE-11 | n-a | no config change |
| BASE-12 | n-a | no migration |
| BASE-13 | n-a | no security-sensitive path |
| BASE-14 | pass | every cargo run in background; turn ended; no sleep/poll loops |
| BASE-15 | pass | started no servers or watchers; stopped nothing of others |
| BASE-16 | pass | `## Reuse` table |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | notes created first, a progress line per step |
| BASE-20 | n-a | nothing removed from code |
| BASE-21 | n-a | no secrets in output |
| BASE-22 | n-a | no new names |
| BASE-23 | pass | ssh_tests keeps both remaining entry paths (`ssh ` in F1, `ssh.connect`) |
| BASE-24 | pass | nothing staged |
| BASE-25 | n-a | brief limits this fix to filtered cargo test (D-WS2-50); gate reruns guard/full suite |
| BASE-26 | n-a | no docs change needed (docs already say SSH is not in the palette) |
| BASE-27 | n-a | no i18n string change |
| BASE-28 | n-a | no accessibility surface changed |
| BASE-29 | n-a | no logging change |
| BASE-30 | n-a | no error handling change |
| BASE-31 | n-a | no concurrency change |
| BASE-32 | n-a | no persistence change |
| BASE-33 | n-a | no performance-sensitive change |
| BASE-34 | pass | classifier refusal of an unwrapped cargo run: reran through run-heavy.sh (the required path), not another bypass; rm refusal: used the check's own `${C:?}` form on scratch files |
| BASE-35 | n-a | no remote/SSH code changed |
| BASE-36 | n-a | no process spawning change |
| BASE-37 | n-a | no defect on the running app; test-expectation fix |
| BASE-38 | pass | rustfmt --check only on ssh_tests.rs (exit 0) |
| BASE-39 | n-a | no terminal handling change |
| BASE-40 | n-a | no keymap change |
| BASE-41 | n-a | no settings change |
| BASE-42 | n-a | no session format change |
| BASE-43 | n-a | no file I/O change |
| BASE-44 | n-a | no theme change |
| BASE-45 | n-a | no layout code change |
| BASE-46 | n-a | no AI panel change |
| BASE-47 | n-a | no workspace change |
| BASE-48 | n-a | no cleanup change |
| BASE-49 | n-a | no hook change |
| BASE-50 | n-a | no packaging change |
| BASE-51 | n-a | no mutation or debug edit of project files |
| BASE-52 | n-a | no fixture capture |
| BASE-53 | n-a | no worktree |
| BASE-54 | pass | scratch only in qa-artifacts/GATE-FIX-2/ (src, accepted, logs, coldiff.py) |
| BASE-55 | n-a | not exercised |
| COST-1 | pass | heavy runs through run-heavy.sh (test1,2,4,5) |
| COST-2 | n-a | not exercised |
| COST-3 | n-a | not exercised |
| COST-4 | n-a | not exercised |
| COST-5 | n-a | not exercised |
| COST-6 | n-a | not exercised |
| COST-7 | n-a | not exercised |
| COST-8 | pass | Edit tool for ssh_tests.rs and link-prompt snapshot; welcome style snapshots copied whole from reviewed files (Edit strips their trailing spaces, see Deviations) |
| COST-9 | pass | nothing left running: all background runs exited (exit=0/101 lines in logs) |
| COST-10 | pass | related set includes tests naming the changed areas: dialog_tests palette hide/key column, terminal divider, calendar unit tests |
| COST-11 | n-a | not exercised |
| COST-12 | n-a | not exercised |
| COST-13 | n-a | not exercised |
| COST-14 | n-a | not exercised |
| COST-15 | n-a | not exercised |
| COST-16 | n-a | not exercised |
| COST-17 | n-a | not exercised |
| COST-18 | n-a | not exercised |
| COST-19 | n-a | not exercised |
| COST-20 | n-a | not exercised |
| COST-21 | n-a | not exercised |
| COST-22 | n-a | not exercised |
| COST-23 | pass | one progress line per round in `## Progress` |
| COST-24 | n-a | not exercised |
| COST-25 | n-a | not exercised |
| COST-26 | pass | related tests only (filters in test4/test5) |
| COST-27 | n-a | not exercised |
| COST-28 | n-a | not exercised |
| COST-29 | n-a | not exercised |
| COST-30 | n-a | not exercised |
| COST-31 | pass | `## Self-review` section |
| COST-32 | n-a | not exercised |
| COST-33 | n-a | not exercised |
| COST-34 | n-a | not exercised |
| COST-35 | n-a | not exercised |
| COST-36 | n-a | not exercised |
| COST-37 | pass | evidence runs via run-heavy.sh with the shared target qa-artifacts/GATE/target; one unwrapped warm run (test3.log) recorded under Deviations |
| COST-38 | n-a | not batch mode: the brief allows filtered cargo test |
| COST-39 | pass | run-heavy reported no leftover processes (only a "slot busy, waiting" line in test4.log) |
| AC-1 | pass | remote_file_link_prompt_in_vietnamese_at_80x24 ok (test4.log); cause 09615f1, intended, snapshot updated |
| AC-2 | pass | ac_s1_the_list_shows_open_sessions_recent_targets_and_config_hosts ok (test4.log); cause cdcb911/D-WS2-31, intended, stale assertion updated (deviation flagged) |
| AC-3 | pass | w1_card_snapshots_at_120x56_120x40_and_80x24 ok (test4.log); cause 5e92aec, intended, 6 snapshots col 44 only |

DONE GATE-FIX-2
