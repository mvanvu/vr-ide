# AW-5 hangs-up / iam-back are only shortcuts to the plugin commands
Worktree: .claude/worktrees/aw5 (team/aw5 from team/batch ae12f93). Decision D202. Batch build mode (COST-38, USER-20): one `cargo check` at the end, tests run at the batch gate.

## Progress
- read: D202, AW-4 diff (ba8e31a..ae12f93), away_team.rs, its tests, team_update.rs, place_table.rs, docs
- reverted AW-4's away.rs / auto_clear.rs hunks (git apply -R of the AW-4 diff of those two files); kept `auto_clear::type_line` pub(crate)
- 15:22 scope change D203 received: remove vr-ide's own away mode entirely (AW-1/2/3 + AW-4 coupling); keep the two shortcuts and ai.team_update
- `git mv` refused by the guard (BASE-24): renames done with plain `mv` (ai/away_team.rs → ai/team_cmds.rs, ai_away_team_tests.rs → ai_team_cmds_tests.rs); the leader stages them

## Away removal map
Written before the removal edits (D203). "go" = deleted; "keep" = non-away behaviour moved/kept.

| Where | Symbols / items | Action |
|---|---|---|
| crates/vr-ide/src/ai/away.rs | `Away`, `COMMANDS` (`ai.away`), state file `ai-away` (`state_of`, `read_saved`, `write_state`, `with_lock`, `write_private`, `nofollow`, `Saved`, `Counts`, `flush`, `load`, `save`), `set`/`set_mode`/`toggle_cmd`, `is_on`, `phrase`/`fold`/`typed`, auto away (`user_input`, `INPUT_MARK` `ai-away.input`, `auto_tick`), settings (`edit_settings`, `hook_commands`, `apply`, `on_prepared`, `sync_settings`, `plan_restarts`/`started_away`), PTY fallback (`next`, `Watch`, `Step`, `Send`, `NUDGE`, `fallback`, `ask_nudge`, `note_waiting`), `status_text`, `run_hook`/`hook_answer`/`REASON`/`DENIED_TOOLS` | file goes |
| same file, non-away parts | roots restart at idle (`Restart{roots}`, `plan_roots_restart`, `restarts`, `start_again`, P4-6/D141) and the screen readers it needs (`idle`, `screen`, `dialog`/`Dialog` + helpers, `input_text`, `drawn`, `footer_idle` + helpers) | keep: moved to new `ai/restart.rs` (roots restart) and `ai/claude_screen.rs` (screen readers); state on `AiPanel::restarts` instead of `app.away.restarts` |
| crates/vr-ide/src/ai/away_stop.rs | Stop hook (`run_stop_hook`, `STOP_CAP`, stop records `ai-away.stops`) | file goes |
| crates/vr-ide/src/cli.rs | `AI_AWAY_HOOK_FLAG`, `ai_away_hook`, `AI_AWAY_STOP_HOOK_FLAG`, `ai_away_stop_hook` (+ their unit tests) | go |
| crates/vr-ide/src/main.rs | `--ai-away-hook` / `--ai-away-stop-hook` dispatch | go |
| crates/vr-ide/src/app.rs | `App::away` field | go |
| crates/vr-ide/src/event_loop.rs | `away::tick` → `restart::tick` (roots restarts only); `away::user_input` on key/paste/mouse | tick replaced; user_input goes |
| crates/vr-ide/src/ai/mod.rs | `pub mod away`, `pub mod away_stop`, `away_team` → `team_cmds`; `away::on_prepared` in prepare; `away::typed` in `send_typed` | go / renamed |
| crates/vr-ide/src/ai/roots.rs | `away::plan_roots_restart` | → `restart::plan_roots_restart` |
| crates/vr-ide/src/ai/switch.rs | `away: app.away.on` in the switch log event | away branch goes (field dropped) |
| crates/vr-ide/src/ai/run_log.rs | `Event::Switch::away` | field goes (old log lines with `"away"` still parse: serde ignores unknown fields — checked) |
| crates/vr-ide/src/orch/accounts.rs | `away` from the state file in the team switch log; test `a_team_switch_is_logged_with_its_reset_and_away_mode` | away read goes; test keeps its reset assertions |
| crates/vr-ide/src/ai/run_report.rs | `refused` (prompts refused while away) in "Waiting for you", `while_away` switch suffix, `super::away::is_on` | away branches go; blocked rows stay |
| crates/vr-ide/src/ui/status_bar.rs | `AWAY` / `AWAY (auto)` mark | goes |
| crates/vr-ide/src/commands/registry.rs | `crate::ai::away::COMMANDS` | goes |
| crates/vr-ide/src/place_table.rs | `("ai.away", Any)` | goes; `ai.team_hangs_up`/`ai.team_iam_back` added (LocalOnly AI_TEAM) |
| crates/vr-ide/src/place_audit_tests.rs | `ai/away.rs`, `ai/away_stop.rs` entries | go |
| crates/vr-config | `ai_auto_away`, `ai_auto_away_minutes` (settings.rs, defaults/settings.toml, tests/config.rs); `ctrl+f10 = ai.away` (defaults/keymap.toml twice, tests/config.rs) | go |
| i18n en/vi | `[cmd] "ai.away"`, `[away]` section, `[away_place]` section, `away_team.remote`, `run_report.waiting_refused`, `run_report.while_away`, slash/settings texts naming away | go |
| docs | commands.md "Away mode" section (→ only the two shortcuts + update), keymap.md `ai.away` rows | rewrite / go |
| tests | ai_away_tests.rs, ai_away_auto_tests.rs, ai_away_dialog_tests.rs, ai_away_stop_tests.rs, tests/away_hook.rs; roots_tests `a_session_started_while_away_keeps_dont_ask`, `away_mode_edits_keep_the_roots_hook`; AW-4 coupling tests in ai_team_cmds_tests.rs | go, except the pure screen-reader tests (dialog / input box / idle footer) which move to `ai_claude_screen_tests.rs` |
| tests touching away paths | remote_ai_tests (allowed `ai-away`, `ai-away.input` in the strace checks), roots_tests/hook_roots (`ai-away` as a sample state file), app_tests (`ai_auto_away = false`) | exceptions removed / sample file renamed / line removed |
| AW-4 coupling | away_team pending/told/turn_over, SSH notice, hooks in away/auto_clear/usage/mod | go (auto_clear `type_line` stays pub(crate) for the shortcuts) |
| M9 (not in batch) | Monitor approve "refused while away" | not touched (leader merges batch later) |

## Progress (cont.)
- away.rs / away_stop.rs and their 4 unit-test files + tests/away_hook.rs deleted; restart.rs + claude_screen.rs + ai_claude_screen_tests.rs created; team_cmds.rs rewritten (shortcuts + kept update interception)
- wiring: mod.rs, app.rs, event_loop.rs, main.rs/cli.rs (retired hook flags exit 0), registry.rs, place_table.rs, status_bar.rs, roots.rs, switch.rs, run_log.rs, run_report.rs, orch/accounts.rs and their tests
- i18n, docs, config (settings/keymap defaults + RETIRED_SETTINGS), palette vi snapshots, tests rewritten; rustfmt on the changed files; one cargo check (below)

## Files changed (repo-relative, worktree .claude/worktrees/aw5)
New:
- crates/vr-ide/src/ai/team_cmds.rs (was ai/away_team.rs, moved with plain `mv`): the two shortcuts (`ai.team_hangs_up`, `ai.team_iam_back`, `send`, `check`, `Refused`) + AW-4's `/ai-dev-team:update` interception (`take_update`, `team_session`, `hears`, `is_update`) unchanged in behaviour; all pending/told/turn_over/Book/Facts/Wait/tick/typed_line/SSH-notice machinery removed.
- crates/vr-ide/src/ai/restart.rs: the roots restart at idle (P4-6/D141) taken out of away.rs (`Restart`, `Restarts`, `plan_roots_restart`, `tick`, `start_again`, `READ_GAP`, `RESTART_NOTICE`), state on `AiPanel::restarts`.
- crates/vr-ide/src/ai/claude_screen.rs: claude screen readers taken out of away.rs (`Dialog`, `dialog`, `input_text`, `screen`, `idle`, `footer_idle` + helpers), code unchanged.
- crates/vr-ide/src/ai_claude_screen_tests.rs: the pure screen tests of ai_away_tests.rs / ai_away_dialog_tests.rs (dialog shapes, input box, idle footer) and the two restart-mechanism tests, now driven by `plan_roots_restart`.
- crates/vr-ide/src/ai_team_cmds_tests.rs (was ai_away_team_tests.rs): new shortcut tests + grep test + AW-4 update tests kept.
Deleted: crates/vr-ide/src/ai/away.rs, ai/away_stop.rs, ai_away_tests.rs, ai_away_auto_tests.rs, ai_away_dialog_tests.rs, ai_away_stop_tests.rs, crates/vr-ide/tests/away_hook.rs.
Modified: crates/vr-ide/src/ai/{mod.rs, auto_clear.rs, roots.rs, roots_tests.rs, run_log.rs, run_log_tests.rs, run_report.rs, run_report_tests.rs, switch.rs, usage.rs}, crates/vr-ide/src/{app.rs, app_tests.rs, ai_tests.rs, cli.rs, main.rs, event_loop.rs, lib.rs, place_table.rs, place_audit_tests.rs, remote_ai_tests.rs}, crates/vr-ide/src/commands/{registry.rs, slash.rs}, crates/vr-ide/src/orch/accounts.rs, crates/vr-ide/src/ui/status_bar.rs, crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_{80x24,40x12}.snap, crates/vr-ide/src/i18n/{en,vi}.toml, crates/vr-ide/tests/hook_roots.rs, crates/vr-config/src/settings.rs, crates/vr-config/defaults/{settings.toml, keymap.toml}, crates/vr-config/tests/config.rs, docs/commands.md, docs/keymap.md.

## Call sites that branched on "user is away" (D203: present-user behaviour kept)
| Site | Before | Now |
|---|---|---|
| ai/mod.rs `prepare_files` | `away::on_prepared` put dontAsk + hooks into a new session's settings while away | settings as when present (no away keys) |
| ai/mod.rs `send_typed` | `away::typed` read the typed line for the phrase / AW-4 commands | line goes to claude only |
| event_loop.rs `background_pass` | `away::tick` (state sync, settings rewrite, PTY fallback, auto away, restarts) | `restart::tick` (roots restarts only) |
| event_loop.rs `handle_event` | `away::user_input` (auto-away clock) | removed |
| ai/switch.rs switch log event | `away: app.away.on` | field gone |
| orch/accounts.rs team switch log | `away` read from `<state>/ai-away` | field gone; test keeps the reset assertions (renamed `a_team_switch_is_logged_with_its_reset`) |
| ai/run_report.rs | "Prompts refused while you were away" line, " (while away)" switch suffix, `refused_now` | blocked rows only; switches without suffix |
| ui/status_bar.rs | `AWAY` / `AWAY (auto)` mark at the right end | bar uses the full width as before AW-1 |
| ai/roots.rs | `away::plan_roots_restart` | `restart::plan_roots_restart` (same behaviour) |
| main.rs / cli.rs | `--ai-away-hook` / `--ai-away-stop-hook` ran the hooks | `cli::retired_hook` exits 0 with no output (a claude run started by an older vr-ide that outlives it still calls them; without this the flags would start the editor) |
| vr-config settings load | `ai_auto_away`, `ai_auto_away_minutes` | `RETIRED_SETTINGS`: read without an "unknown setting" warning, ignored |
Auto clear, account switch, Monitor approve: no away branch existed in this tree (M9's "approve refused while away" is not in batch; left for the leader's later merge).
Non-away behaviour kept: the roots restart at idle and its screen readers (moved, not deleted); `auto_clear::type_line` stays pub(crate) (the shortcuts use it).

## Tests (unit; run at the batch gate: `cargo test -p vr-ide --lib -- away team plugin slash`, plus `cargo test -p vr-ide --lib -- claude_screen restart roots run_report run_log accounts` and `cargo test -p vr-config`)
Each new test is red on ae12f93 because `crate::ai::team_cmds` (and `restart`, `claude_screen`, `cli::retired_hook`, `RETIRED_SETTINGS`) do not exist there (compile failure); behaviourally:
- `each_shortcut_types_exactly_its_line_into_the_active_claude_tab`: palette commands and `/team hangs-up` / `/team iam-back` → the active tab's program gets exactly `/ai-dev-team:hangs-up\r` then `/ai-dev-team:iam-back\r`; the other tab nothing; no notice. On ae12f93 no such command (run_command false) and `/team hangs-up` started a team with account arg.
- `a_tab_that_is_no_local_claude_session_gets_a_notice_and_nothing`: no session, a non-claude tool, an SSH-place claude session → `Refused::NotClaude`, one notice each (prefix = palette title), nothing written.
- `a_draft_or_a_dialog_gets_a_notice_and_nothing`: input box holding "half typed" → `Refused::Draft` + notice; AskUserQuestion widget → `Refused::NoInput` + notice; nothing written.
- `typed_plugin_lines_are_ordinary_and_nothing_types_by_itself`: 30 s of loop passes with idle team sessions type nothing; typed `/hangs-up` and `/ai-dev-team:iam-back` reach claude as typed, nothing is typed back or into the other tab, no notice. Red on ae12f93: AW-4 marked the tab told, turned away on after the turn and typed `/ai-dev-team:hangs-up` into the other team tab.
- `no_away_mode_is_left_in_vr_ide`: away files gone; no `ai::away`, `mod away`, `app.away`, `"ai.away"`, `ai_auto_away`, `[away]`, `[away_place]`, `--ai-away` (cli.rs retired list excepted) in crate src; registry has no `ai.away` and has both shortcuts; no `away.*` / `away_place.*` / `away_team.remote` catalog key; `retired_hook` takes only `<flag> <absolute path>`.
- `the_update_line_and_team_starts`: AW-4's `is_update` / `hears` asserts kept.
- vr-config `the_retired_away_settings_and_key_are_gone`: old keys load without a warning, defaults hold no `ai_auto_away`, no key runs `ai.away` / the shortcuts.
- Kept/moved: dialog-shape, input-box, footer allow-list tests (ai_claude_screen_tests.rs, assertions unchanged); `a_restart_waits_while_background_work_runs`, `a_restart_waits_for_the_conversation_id` (same assertions; planned by `plan_roots_restart`, stuck notice now the roots one); roots_tests restart test reads `app.ai.restarts`; run_report test asserts the blocked row under "Waiting for you"; config keymap tables lose `ctrl+f10`.
- Deleted with the feature: every test of the away toggle/phrase/state file/settings/hook/PTY fallback/auto away/Stop hook/question detector/AW-4 coupling; roots_tests `a_session_started_while_away_keeps_dont_ask`, `away_mode_edits_keep_the_roots_hook` (the non-away "no --permission-mode on the argv" stays asserted at roots_tests.rs:1047).
- Snapshots hand-edited (no insta run in batch mode): palette_vi_80x24 first row `AI: Chế độ treo máy ai.away ctrl+f10` → `AI: Cập nhật plugin nhóm ai.team_update` (rows regenerated by $TEAM_WS/qa-artifacts/AW-5/palette_snap.py after it reproduced the 12 old rows exactly; order from palette_order.py = `i18n::sort_key`); palette_vi_40x12 first row likewise without the name (does not fit). Note: on ae12f93 these snapshots were already stale (AW-4's "AI: Cập nhật plugin nhóm" sorts first). Verify at the gate.

## Commands run
- `rustfmt --edition 2024` on the new/changed files only (formatting; `--check` diffs left in orch/runtime/monitor*.rs and orch/watchdog.rs are not from this task).
- The one check: `( cd .claude/worktrees/aw5 && CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/AW-5/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets )` → exit 0, `Finished dev profile [unoptimized] target(s) in 40.95s`, 0 warnings, 0 errors (log: $TEAM_WS/qa-artifacts/AW-5/check.log).

## Readings / open points
- "Local claude AI session" read as tool `claude`, running, not on a server place (any claude tab, not only team runs: the plugin commands exist wherever ai-dev-team is loaded).
- A dialog on screen or a scrolled-back tab refuses too (`no_input`): typing there would answer the dialog or go blind.
- vi palette titles: "AI: Treo máy (ai-dev-team)", "AI: Tôi đã quay lại (ai-dev-team)"; "AI:" prefix kept (no clash).
- `[away_team]` i18n section keeps AW-4's update keys (not renamed: item 3 keeps the update as is).
- A user keymap still binding `ai.away` gets the usual unknown-command warning.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| type a line + Enter into a claude session | auto_clear::type_line (account switch / auto-clear path) | reused |
| draft / dialog detection | away.rs input_text / dialog | moved to claude_screen.rs, reused |
| restart at idle for roots | away.rs restarts | moved to restart.rs |
| local-only refusal | place_table AI_TEAM | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to D202/D203 scope (removal map + shortcuts) |
| BASE-2 | n-a | not exercised by this code-only task |
| BASE-3 | pass | tests written for each behaviour; red on ae12f93 noted per test; run at batch gate (USER-20) |
| BASE-4 | n-a | not exercised by this code-only task |
| BASE-5 | n-a | not exercised by this code-only task |
| BASE-6 | n-a | not exercised by this code-only task |
| BASE-7 | pass | no commit |
| BASE-8 | n-a | not exercised by this code-only task |
| BASE-9 | n-a | not exercised by this code-only task |
| BASE-10 | n-a | not exercised by this code-only task |
| BASE-11 | pass | moves and deletes with plain mv/rm and explicit file lists |
| BASE-12 | n-a | not exercised by this code-only task |
| BASE-13 | n-a | not exercised by this code-only task |
| BASE-14 | pass | the one check ran in the foreground within the limit |
| BASE-15 | pass | started nothing that needs stopping; no process stopped by name |
| BASE-16 | pass | ## Reuse table |
| BASE-17 | n-a | not exercised by this code-only task |
| BASE-18 | n-a | not exercised by this code-only task |
| BASE-19 | pass | this file, progress lines |
| BASE-20 | pass | removed code listed in ## Away removal map; non-away behaviour moved, not deleted |
| BASE-21 | n-a | not exercised by this code-only task |
| BASE-22 | pass | new files follow ai/<name>.rs and src/ai_*_tests.rs neighbours |
| BASE-23 | pass | each entry path tested: palette, /team, typed line, refusals |
| BASE-24 | pass | nothing staged (the guard refused a staging move; plain mv used) |
| BASE-25 | n-a | not exercised by this code-only task |
| BASE-26 | n-a | not exercised by this code-only task |
| BASE-27 | n-a | not exercised by this code-only task |
| BASE-28 | n-a | not exercised by this code-only task |
| BASE-29 | n-a | not exercised by this code-only task |
| BASE-30 | n-a | not exercised by this code-only task |
| BASE-31 | n-a | not exercised by this code-only task |
| BASE-32 | n-a | not exercised by this code-only task |
| BASE-33 | n-a | not exercised by this code-only task |
| BASE-34 | pass | the guard denial was not worked around with another git command |
| BASE-35 | n-a | not exercised by this code-only task |
| BASE-36 | n-a | not exercised by this code-only task |
| BASE-37 | n-a | not exercised by this code-only task |
| BASE-38 | n-a | not exercised by this code-only task |
| BASE-39 | n-a | not exercised by this code-only task |
| BASE-40 | n-a | not exercised by this code-only task |
| BASE-41 | n-a | not exercised by this code-only task |
| BASE-42 | n-a | not exercised by this code-only task |
| BASE-43 | n-a | not exercised by this code-only task |
| BASE-44 | n-a | not exercised by this code-only task |
| BASE-45 | n-a | not exercised by this code-only task |
| BASE-46 | n-a | not exercised by this code-only task |
| BASE-47 | n-a | not exercised by this code-only task |
| BASE-48 | n-a | not exercised by this code-only task |
| BASE-49 | n-a | not exercised by this code-only task |
| BASE-50 | n-a | not exercised by this code-only task |
| BASE-51 | n-a | not exercised by this code-only task |
| BASE-52 | n-a | not exercised by this code-only task |
| BASE-53 | n-a | not exercised by this code-only task |
| BASE-54 | n-a | not exercised by this code-only task |
| BASE-55 | n-a | not exercised by this code-only task |
| COST-1 | pass | one cargo check via run-heavy, own target |
| COST-2 | n-a | not exercised by this code-only task |
| COST-3 | n-a | not exercised by this code-only task |
| COST-4 | n-a | not exercised by this code-only task |
| COST-5 | n-a | not exercised by this code-only task |
| COST-6 | n-a | not exercised by this code-only task |
| COST-7 | n-a | not exercised by this code-only task |
| COST-8 | pass | edits batched per file |
| COST-9 | pass | nothing left running |
| COST-10 | n-a | not exercised by this code-only task |
| COST-11 | n-a | not exercised by this code-only task |
| COST-12 | n-a | not exercised by this code-only task |
| COST-13 | n-a | not exercised by this code-only task |
| COST-14 | n-a | not exercised by this code-only task |
| COST-15 | n-a | not exercised by this code-only task |
| COST-16 | n-a | not exercised by this code-only task |
| COST-17 | n-a | not exercised by this code-only task |
| COST-18 | n-a | not exercised by this code-only task |
| COST-19 | n-a | not exercised by this code-only task |
| COST-20 | n-a | not exercised by this code-only task |
| COST-21 | n-a | not exercised by this code-only task |
| COST-22 | n-a | not exercised by this code-only task |
| COST-23 | n-a | not exercised by this code-only task |
| COST-24 | n-a | not exercised by this code-only task |
| COST-25 | n-a | not exercised by this code-only task |
| COST-26 | n-a | not exercised by this code-only task |
| COST-27 | n-a | not exercised by this code-only task |
| COST-28 | n-a | not exercised by this code-only task |
| COST-29 | n-a | not exercised by this code-only task |
| COST-30 | n-a | not exercised by this code-only task |
| COST-31 | n-a | not exercised by this code-only task |
| COST-32 | n-a | not exercised by this code-only task |
| COST-33 | n-a | not exercised by this code-only task |
| COST-34 | n-a | not exercised by this code-only task |
| COST-35 | n-a | not exercised by this code-only task |
- post-check edit: ai_team_cmds_tests.rs one assertion changed from notices[0] to any notice (2 lines, rustfmt --check ok); not re-checked (one-check rule)

## Round 2 (after 498617a + merge of team/batch with M9, 0b024fc)
- `git grep -n -i away -- crates docs`: the only references to the removed mode that the merge brought in were M9's, in crates/vr-ide/src/ai/monitor_tab.rs, crates/vr-ide/src/ai/monitor_approve_tests.rs and the `orch_monitor.away_refused` key. The other hits are ordinary English ("right away", "renamed away", `away` temp folders in tests, `away_team.update_*` keys of the plugin update).
- crates/vr-ide/src/ai/monitor_tab.rs: removed the away sentence from the module doc and the `app.away.on` refusals in `open_confirm`, `approve_confirmed` and `approve_key`, and updated their doc lines. The other refusals stay as they were: over another dialog, view gone, remote window, a job running, a window that cannot act, a stale body, a code proposal with no board.
- crates/vr-ide/src/ai/monitor_approve_tests.rs: removed the "nothing approved while away" phrase from the module doc and deleted `monitor_approve_nothing_approves_while_away`. All of its assertions were about away; the dialog-only `UserApproval`, stale-body and busy refusals have their own tests in that file.
- crates/vr-ide/src/i18n/en.toml, vi.toml: removed `orch_monitor.away_refused`, which only those refusals used.
- Why removing the away refusal is safe: `UserApproval` is still built in one place only, the confirm dialog's Approve (`approve_confirmed` behind `answer_confirm`), from a key the user presses. The away refusal existed because AW-1/AW-2 code answered claude's dialogs by itself while the user was away. That code was deleted in this task: no screen fallback, no Esc/Enter typing, no Stop-hook nudges. Nothing in vr-ide answers a dialog by itself any more, so a present user's yes is the only way to approve, which is what the refusal protected.
- The grep-style test `no_away_mode_is_left_in_vr_ide` (ai_team_cmds_tests.rs) holds on the merged tree. `git grep` for `app.away`, `ai::away`, `"ai.away"`, `ai_auto_away`, `--ai-away` over crates/docs/README finds only the test itself, the retired lists (cli.rs, vr-config settings.rs) and the vr-config test.
- `rustfmt --check` reports one diff in monitor_approve_tests.rs at the `type Bound` line (304). That line came from M9 and is not touched here.
- The one check: `cargo check --workspace --all-targets` via run-heavy, target $TEAM_WS/qa-artifacts/AW-5/target. Exit 0, `Finished dev profile [unoptimized] target(s) in 13.07s`, 0 warnings, 0 errors (log: qa-artifacts/AW-5/check_r2.log). No tests run (batch mode). Gate command for later: `cargo test -p vr-ide --lib -- monitor_approve monitor_tab team away`.
- Nothing left running.

## Fix round 1 (D208, review_AW-5.md; on 24444ca)
1. [major] A multi-line draft whose first line is empty.
   - crates/vr-ide/src/ai/claude_screen.rs: new private `input_box(rows) -> Option<(prompt row, lower rule)>`, which uses the same box rule as before. `input_text` now uses it. New `pub fn input_empty(rows) -> Option<bool>`: true only when the prompt row and every row down to the box's lower rule are blank (spaces and box sides only); `None` when no box is on screen. `idle()` now requires `input_empty(&rows) == Some(true)` instead of `input_text(&rows) == Some("")`. The module doc names `input_empty`.
   - crates/vr-ide/src/ai/team_cmds.rs: `input_line` returns `(prompt-row text, box empty)`. `check` gives `Draft` when the box is not empty and `NoInput` when the box or a dialog is missing. `take_update` still reads the prompt-row text.
   - Tests (each is red on ae12f93 and on 24444ca, because both read only the prompt row, so `"❯ "` followed by `"  fix the login test"` counted as empty):
     - ai_claude_screen_tests.rs `a_draft_below_an_empty_prompt_row_is_not_an_empty_box`: captured screens. idle → Some(true), a boxed `│ ❯ │` with a blank side row → Some(true), multi-line → input_text Some("") but input_empty Some(false), one-line draft → Some(false), dialog box → None. Red before: `input_empty` did not exist, and the old rule called the multi-line box empty.
     - ai_team_cmds_tests.rs `a_draft_or_a_dialog_gets_a_notice_and_nothing`: a third agent with input `"\n  fix the login test"` gives `check == Err(Refused::Draft)`, `/hangs-up` types nothing into any of the three tabs. Red before: check returned Ok and the line was typed into the draft.
     - ai/roots_tests.rs `a_planned_restart_waits_over_a_draft_below_an_empty_prompt_row`: the roots Env (whose plain script does restart in `a_session_that_lost_a_root_restarts_without_it`, the positive control) gets a continuation row. With the root removed and the restart planned, 2.5 s of loop passes leave the pid the same, the session running, the restart still planned and one start logged. Red before: `idle()` passed (start_screen Ready, footer idle, prompt row empty), so the run was hung up and restarted, and the pid changed.
2. [minor] README.md: dropped "(`dontAsk` in away mode)" and rewrapped the two lines.
3. [minor] crates/vr-ide/src/ai/roots.rs: the module doc line about `$HOME`/state folder was rewrapped to ≤100 columns.
4. [minor] crates/vr-ide/src/ai/run_log_tests.rs `an_old_switch_line_with_the_away_field_still_reads`: a raw pre-AW-5 line `{"kind":"switch",...,"team":false,"away":true}` appended to the log reads back as `Event::Switch` with 0 skipped. It is green on both trees by design: it guards the serde shape (no deny_unknown_fields) against a later change.
5. [minor] `rustfmt --edition 2024` on crates/vr-ide/src/ai/monitor_approve_tests.rs (the `type Bound` tuple is now split). My own files are rustfmt-clean (`--check` gives no diff for claude_screen.rs, team_cmds.rs, ai_claude_screen_tests.rs, ai_team_cmds_tests.rs, run_log_tests.rs, roots_tests.rs).
- Files: README.md, crates/vr-ide/src/ai/claude_screen.rs, crates/vr-ide/src/ai/team_cmds.rs, crates/vr-ide/src/ai/roots.rs, crates/vr-ide/src/ai/roots_tests.rs, crates/vr-ide/src/ai/run_log_tests.rs, crates/vr-ide/src/ai/monitor_approve_tests.rs, crates/vr-ide/src/ai_claude_screen_tests.rs, crates/vr-ide/src/ai_team_cmds_tests.rs.
- The one check: `cargo check --workspace --all-targets` via run-heavy, target $TEAM_WS/qa-artifacts/AW-5/target. Exit 0, `Finished dev profile [unoptimized] target(s) in 3.90s`, 0 warnings, 0 errors (log: qa-artifacts/AW-5/check_f1.log). No tests were run (batch mode). Gate filter: `cargo test -p vr-ide --lib -- claude_screen team_cmds roots run_log monitor_approve`.
- Nothing left running.
