# S8b The rest of the AI features per place
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s8b (team/s8b from master 653099d), target dir target-s8b.

## Progress
- step 1: notes created; read plan rows S8b/B5/SEC-S, 04_dev_S8a.md. Free disk 36 GB.
- step 2: read the sites (away.rs, auto_clear.rs, limits.rs, tab_menu.rs, board_tab.rs, team_start.rs, orch/runtime.rs), places.rs, S8a helpers (`session_place`, `start_place`), team.rs import_board (S9 pattern). Code: away fallback skips sessions whose tab's place is not live + one `away_place.waiting` notice; auto_clear `look.local` and `tick` by session place; limits `check` skips non-LOCAL sessions; tab menu by session place; board `show` and `team_start::start` refuse while the active place is SSH (place table notice); runtime stops only for the window's own place. i18n block `[away_place]`. Building.
- step 3: build exit 0. Tests written: ai_away_tests `away_skips_place_not_live` (+ `a_remote_session_gets_the_screen_fallback_and_a_place_notice` now uses a live place, since a disconnected one gets nothing by m5), auto_clear_tests `auto_clear_follows_the_session_place`, team_native_tests `team_refused_when_ssh_active`, ai_switch_tests `limits_skip_a_session_of_an_ssh_place`, remote_ai_tests `remote_ai_tab_menu_follows_the_session_place`, `remote_ai_board_refused_while_ssh_place_active`. First run: 7 passed, 0 failed.
- step 4: red proofs done (see Red proofs); all files restored, cmp/diff identical.
- step 5: related set, full lib, remote_guard, guard: all green (see Commands).

## Status: DONE. Changes unstaged in the worktree; nothing committed.

## Files changed (crates/vr-ide/src/)
- ai/away.rs: `place_live` (LOCAL, or an SSH place that is live); `fallback` sends nothing to a claude session whose tab's place is not live, drops its watch, and `note_waiting` gives one `away_place.waiting` notice per newly waiting set (a session leaves the set once live, so a later drop is said again); `Away.waiting` cleared on every toggle.
- ai/auto_clear.rs: `look.local` = `session_place(..).is_local()`; `tick` skips (and forgets the tab state of) every session that is not LOCAL before any hand-off path is looked at.
- ai/limits.rs: `check` skips every session whose place is not LOCAL.
- ai/tab_menu.rs: account/usage rows by `session_place`, not the window.
- ai/board_tab.rs: `show` refuses while the active place is SSH, with the place table's `team.board` notice (same pattern as S9's `team.import_board`).
- ai/team_start.rs: `start` refuses while the active place is SSH (`ai.start_team` rule, "The AI team" notice), before any picker or check.
- orch/runtime.rs: `tick` stops the runtime only for the window's own place (`window_place()`), never because an SSH place beside a local window is active.
- i18n/en.toml, vi.toml: own block `[away_place]` with `waiting` (D137).
- Tests: ai_away_tests.rs (`live_state` helper, `away_skips_place_not_live`, existing remote-session test now on a live place), ai/auto_clear_tests.rs (`auto_clear_follows_the_session_place`), ai/team_native_tests.rs (`team_refused_when_ssh_active`), ai_switch_tests.rs (`limits_skip_a_session_of_an_ssh_place`), remote_ai_tests.rs (`remote_ai_tab_menu_follows_the_session_place`, `remote_ai_board_refused_while_ssh_place_active`).

## Decisions (user away)
- Liveness in away mode is read from the tab's own place (`tab.place()`), not `session_place`: a LOCAL leftover tab in an old remote window is a program on this machine and stays reachable (B5).
- The existing test `a_remote_session_gets_the_screen_fallback_and_a_place_notice` used a disconnected test place; by m5 a disconnected place gets nothing, so it now uses a live place (testkit helper). Its assertions are unchanged.
- Team start and the board are refused while an SSH place is active (plan §3), not started locally on the side; the local runtime keeps running.
- Window-level checks that guard the local state folder in an old remote window (away `state_path`, auto_clear `tick`/`command` entry, limits `check` entry, team_start `needs_check`/`plugin_source`/`local_repo`, board `poll`) stay on `is_remote()` (B5, SEC-R19); S10a deletes them with the old window.
- `away::start_again` gets no place check: restarts are planned only for tabs whose own place is LOCAL (`plan_restarts`, `plan_roots_restart`).
- The limits test lives in ai_switch_tests.rs (its limit-screen fixture); tab menu and board tests in remote_ai_tests.rs (S8a's `local_ai_app_with_place`). Reuse instead of new fixtures.
- Not done, for S10a: `agent_tab::show` (Team: Show Agent) has the same active-place gap as the board; it was not in this row's files.

## Red proofs (backups in the scratchpad `orig/`, each restored with cp, then cmp/diff identical)
Batch 1 (one mutation per file, each caught by its own test):
- away.rs `place_live` → `true || …`: `away_skips_place_not_live` red at ai_away_tests.rs:685 "nothing is sent to a session of a place that is not live".
- auto_clear.rs tick skip → `false && …`: `auto_clear_follows_the_session_place` red at auto_clear_tests.rs:901 "the session is not looked at".
- limits.rs skip → `!local[i] && false`: `limits_skip_a_session_of_an_ssh_place` red at ai_switch_tests.rs:334 `!limit_seen`.
- tab_menu.rs → `app.is_remote()`: `remote_ai_tab_menu_follows_the_session_place` red at :1347 (rows list `work`, `alt`).
- board_tab.rs → `allowed_at(rule, app.window_place())`: `remote_ai_board_refused_while_ssh_place_active` red at :1375 `board.is_none()`.
- team_start.rs → `allowed_at(rule, app.window_place())`: `team_refused_when_ssh_active` red at team_native_tests.rs:552 (left Ok(()), right Err("The AI team is not available in an SSH workspace yet")).
Batch 2:
- away.rs `note_waiting(app, &waiting[..0])`: red at ai_away_tests.rs:695 "listed once, by its label" (left []).
- auto_clear.rs `look.local: !app.is_remote()`: red at auto_clear_tests.rs:909 (no cmd_remote notice; the command went on).
- runtime.rs `!app.active_place().is_local()`: red at team_native_tests.rs:556 "an SSH place beside the window never stops the local team's runtime".

## Commands (heavy ones through run-heavy.sh, `--manifest-path …/s8b/Cargo.toml --target-dir …/target-s8b -p vr-ide`)
- `--lib --no-run`: exit 0.
- New tests: `test result: ok. 7 passed; 0 failed`.
- Related set (`ai_away_tests auto_clear team_native remote_ai_tests place ai_switch_tests board tab_menu limits team_start i18n orch::runtime`): `test result: ok. 556 passed; 0 failed; 4 ignored; finished in 26.72s`.
- `--lib`: `test result: ok. 2554 passed; 0 failed; 15 ignored; finished in 66.78s`.
- `--test remote_guard`: `test result: ok. 15 passed; 0 failed; finished in 215.30s`.
- Guard: `cargo fmt --all --check` listed reflows in auto_clear_tests.rs, away.rs, ai_switch_tests.rs, fixed by hand; clippy then flagged `cloned_ref_to_slice_refs` in ai_away_tests.rs:695, fixed (`std::slice::from_ref`), fmt reflow fixed; final `cargo fmt --all --check` empty, then `cargo clippy --workspace --all-targets -- -D warnings`: `Finished dev profile … in 25.14s`, exit 0. No edit after it.
- Tests of the files edited after the full run: `test result: ok. 54 passed; 0 failed`.
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty.
- Disk: 36 GB free at start, 32 GB at the end (floor 25 GB).
- Nothing left running: every background run ended; no server, watcher or browser started.

## Rule compliance
| ID | Rule | Status | Evidence |
|---|---|---|---|
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | Code decides per place: away skips not-live places and lists them (`place_live`, `note_waiting`); auto-clear, limits and the tab menu by the session's place; team start and board refused while the active place is SSH; the runtime by the window's place. No model or user choice. Tests and red proofs above. |
| USER-11 | "while away no step may stop on a permission prompt … single simple commands, no chains, pipes, heredocs" | pass | Read/Edit/Write and single commands only; the one pipe is the allowed grep. |
| USER-4 | "vr-ide stays self-contained — never change other applications or system settings" | pass | No system or settings file touched. |
| D125 | "QC and reviewers never read the user's real vr-ide account, credential or state stores; they use tests, fixtures or a throwaway HOME" | pass | Tests use tempdir state folders and the testkit helper; the accounts folder, ~/.claude and ~/.ssh were never read or listed (run-heavy.sh only run). |
| D137 | own i18n block per task | pass | `[away_place]` in en.toml and vi.toml. |
| B5 | "S1–S9 go to master and must be behaviour-neutral there" | pass | On master the only SSH place is the old window's, always `Live` while it exists, so the away skip never fires there; `session_place` equals the old `!is_remote() && !tab.is_remote()` (window place exists iff `is_remote()`); team/board refusals add to the old window's own refusal only beside a local window. Old-window tests (`a_remote_window_*`, `team_start_in_a_remote_window_*`, `remote_ai_tab_menu_says_accounts_are_not_available`) green; `tests/remote_guard.rs` unchanged, 15 passed; place_tests green. |
| SEC-S1 | place confusion (blocker) | pass | Decisions read the session's/tab's place, not the window; red proofs (tab_menu, auto_clear look, limits). |
| SEC-S2 | cross-place keys (blocker) | pass | Away waiting set and watches are per session serial; a session of one place never affects another's (auto_clear forgets only that serial). |
| SEC-S3 | local-only features (blocker) | pass | Team start and board refused while SSH active (`team_refused_when_ssh_active`, `remote_ai_board_refused_while_ssh_place_active`); local accounts/limits never act for a server session (`limits_skip_…`, `remote_ai_tab_menu_follows_…`). |
| SEC-S4 | lifetime (blocker) | n-a | S10b. |
| SEC-S5 | restore | n-a | restore.rs untouched; a restored (disconnected) place gets nothing from away mode (`away_skips_place_not_live`). |
| SEC-S6 | spawn cwd (blocker) | n-a | No spawn path changed; team start refused before any start on an SSH place. |
| SEC-S7 | master isolation | n-a | S10a/S10b. |
| SEC-S8 | displayed names | pass | The waiting notice names sessions by `ai.label` only, never server text. |
| SEC-S9 | defence in depth (merge gate for team/ssh-ws) | n-a | S8b lands on master; remote_guard green. |
| m5 | "away mode sends nothing to sessions of a place that is not Live; lists them as 'waiting for reconnect'; resumes when Live again" | pass | `away_skips_place_not_live` (nothing written, one notice, answers once live). |
| BASE-10 | related tests and mapped guards only | pass | |
| BASE-14 | no sleep/poll loops; long commands in background | pass | |
| BASE-15/COST-9 | stop only what you started; nothing left running | pass | |
| BASE-16 | reuse | pass | `local_ai_app_with_place`, `fake_session(_on)`, `local_accounts`, `setup`/`limit` of ai_switch_tests, `prompt_app`, auto_clear `Env`, team `Env`, S9's import_board pattern, existing place-table notices. |
| BASE-17 | no SDK install | pass | |
| BASE-19 | notes kept current | pass | |

Counts: pass 18, n-a 5.

## QC adoption, minors and merge check
Logs: .ai-dev-team/workspace/qa-artifacts/S8b/merge/ (clippy.log, lib.log, tests.log, changed.txt).

QC tests adopted (ignore removed, `qc_` prefix dropped, every assertion kept; the two hand-built Live blocks in the switch and auto-clear tests now use the new helper): `s8b_away_drop_and_reconnect_beside_a_local_session` (ai_away_tests.rs), `s8b_limit_on_a_live_ssh_place_switches_nothing_local` (ai_switch_tests.rs), `s8b_auto_clear_never_hands_off_a_live_ssh_session` (ai/auto_clear_tests.rs). All three pass.

Review minors:
1. Active-SSH refusal moved from `board_tab::show` to `team.board` and `team.agent` in commands/team.rs (`refused_while_ssh_active`, which also closes the view; the agent gap is closed). New tests: `session_view_restore_keeps_the_view_while_an_ssh_place_is_active` (session_view_tests.rs; Board and Agent views restored with an SSH document active, no "team view" notice, `capture_view` keeps it) and `remote_ai_agent_refused_while_ssh_place_active` (remote_ai_tests.rs). Red proof: copied board_tab.rs to scratchpad, put `if !app.active_place().is_local() { return close(app); }` back into `show`, the restore test went red at session_view_tests.rs:176 (notice "The saved team view was not restored..."), `cp` back, `cmp` identical. (A first attempt went red in setup instead; the test was reordered so the red is at the restore assertion.)
2. `[away_place].waiting` reworded, list last: en "Away mode: waiting for the SSH workspace to reconnect: {sessions}; nothing is sent to them until then"; vi "Treo máy: đang chờ workspace SSH kết nối lại: {sessions}; vr-ide không gửi gì cho các phiên này cho tới lúc đó". Tests use `tf`/"reconnect", so none pinned the old text.
3. `Places::test_set_live(id) -> (TempDir, ServerHandle)` (`#[cfg(test)]`, places.rs, next to `test_add`); ai_away_tests.rs `live_state` removed and replaced by it. Other files left as they are.
4. `away_skips_place_not_live` extended: after the answer, state back to Disconnected, 10 passes, exactly 2 waiting notices in total (one more, not one per pass), live again, 10 passes, input still exactly one answer, denied still 1, still 2 notices. Deviation: "then answered" is checked as "not answered twice" for the second cycle, because PROMPT_AGENT clears its prompt after the first answer; the first cycle proves the answer after live.

Merge check:
- `cargo fmt --all --check`: empty, exit 0 (run after the last edit).
- `cargo clippy --workspace --all-targets -- -D warnings`: Finished, exit 0.
- `cargo test -p vr-ide --lib`: 2557 passed, 2 failed (`ai::plugin_installs::tests::extra::two_accounts_two_marketplaces_files_untouched`, `...::hostile_files_never_stop_the_start`, "the start never answered", under full-suite load). Rerun alone 3 times each: 3/3 pass each. changed.txt has no plugin_* file, so flake (not in ai_away, auto_clear, ai_switch, team or remote_ai).
- `--test hook_roots`: 9 passed. `--test no_vr_team`: 2 passed. `--test remote_guard`: 15 passed (207 s).
- Related set before the full run (s8b, away_skips, session_view_, remote_ai_board, remote_ai_agent): 19 passed.
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty.
- Disk: 31 GB free at the end (floor 25). Nothing left running. Changes unstaged.
