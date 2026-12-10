# FT-RMTEAM Remove the ai-dev-team feature and the team monitor (D-WS2-47)

Status: **DONE (fix round 2)** — on 6009c19: R1-1 (move aside before the drain, leftover asides) and R1-2 (README, D-WS2-51) fixed, ai_switch_tests.rs blank line formatted; `cargo test -p vr-ide --lib -- team_data` 22 passed / 0 failed, `cargo clippy --workspace --all-targets -- -D warnings` exit 0 (see `## Fix round 2`). Round 1: review F1-F6 fixed on master 0861e99 + working tree; `cargo check --workspace --all-targets` and `cargo clippy --workspace --all-targets -- -D warnings` exit 0, `cargo test -p vr-ide --lib -- team_data slash_tests` 87 passed / 0 failed (see `## Fix round 1`). Not run here (outside D-WS2-50's allowed filter, for the gate): `ai::spawn::tests::path_and_env_are_cleaned` (F6), place_audit_tests, the rest of the gate list below.

## Progress
- read: brief, decisions D-WS2-47; surveyed orch/, ai/ team files, monitor, vr-git-write
- survey done. Plan:
  - delete: crates/vr-ide/src/orch (all but watchdog.rs + shim.rs, moved to src/supervise/, used by Disk Cleanup); the ai/ team files; src/{ai_team_cmds_tests,ai_team_tests}.rs; tests/no_vr_team.rs; ui/orch_{agent,board,monitor}.rs + ui/tests/orch_*; commands/team.rs; crate vr-git-write (only the orchestrator used it, "Typed git writes for the team orchestrator"); docs/team.md
  - keep (roots.rs / roots_tests.rs / hook_roots.rs are not mine): spawn::TEAM_TOOL, spawn::Kind (one variant `Ordinary`, no lifetime now), restart_in(app, i, Kind), usage::prepare_claude_granted 5-arg signature
  - Disk Cleanup janitor: keep (a)(b)(d) (the plugin's worktrees and qa-artifacts in repos still exist with the plugin), drop (c) `<state>/team` leftovers
  - AC-3: `<state>/team` and `<state>/ai-run-log`
- step 1 done: deletions; supervise/ move; team_data.rs (AC-3) + main.rs; lib.rs; cli.rs; event_loop.rs; app.rs; reload.rs + reload_tests.rs; commands/*; ui/*
- step 2 done: ai/{mod,spawn,usage,restore,restart,limits,history,picker,remote,auto_clear(+_tests),claude_screen}.rs; session.rs; Cargo.toml (root + vr-ide), Cargo.lock; CLAUDE.md away line; i18n `[team_data]` keys added (en, vi)
- rustfmt --edition 2024 run on leaf files only (restore, spawn, usage, team_data, cleanup_view, tabs). NOT on lib.rs / ai/mod.rs / main.rs: rustfmt follows `mod` into ai/roots.rs, which is not mine.
- HAND-OFF here.

## Note on ai/roots.rs
`git status` shows crates/vr-ide/src/ai/roots.rs modified (+310 −81, D-WS2-48 text). That is not from this task (no command of mine touched it); another agent works on it in the main tree. Leave it alone.

## Files deleted (rm, leader stages with `git rm`/`git add -A`)
- crates/vr-ide/src/orch/** except watchdog.rs, shim.rs (moved): accounts, board, board_md, heavy, lifecycle, mcp, mcp_proto, merge, migrate(+_tests), mod, mon_apply(+_tests, _m7a_tests), mon_collect, mon_detect, mon_digest, mon_model, mon_override(+_tests), mon_pr(+_tests), mon_run, mon_store, mon_task(+_tests), mon_validate, peer, runtime(+runtime/monitor(+_tests)), sched, store, stream, tools(+tools/monitor(+_tests)), worker, testdata/**
- crates/vr-ide/src/ai/: agent_tab, board_tab, monitor_tab, monitor_tab_tests, monitor_approve_tests, plugin_fixture, plugin_installs, plugin_installs_tests, plugin_installs_extra_tests, plugin_src, plugin_src_tests, run_log, run_log_tests, run_record, run_report, run_report_tests, team, team_cmds, team_start, team_update, team_native_tests, team_tests, usage_leader_tests (.rs)
- crates/vr-ide/src/ai_team_cmds_tests.rs, crates/vr-ide/src/ai_team_tests.rs, crates/vr-ide/tests/no_vr_team.rs
- crates/vr-ide/src/ui/orch_agent.rs, orch_board.rs, orch_monitor.rs, ui/tests/orch_agent_tests.rs, orch_board_tests.rs, orch_monitor_tests.rs
- crates/vr-ide/src/commands/team.rs
- crates/vr-git-write/** (whole crate)
- docs/team.md

## Files moved (mv; leader stages)
- crates/vr-ide/src/orch/watchdog.rs → crates/vr-ide/src/supervise/watchdog.rs
- crates/vr-ide/src/orch/shim.rs → crates/vr-ide/src/supervise/shim.rs (+ new supervise/mod.rs). Test re-exec names changed to `supervise::{shim,watchdog}::tests::…`. The CLI verb stays `orch-shim` (a running older vr-ide's children use it).

## Files changed so far
- src/lib.rs (orch → supervise, + team_data, − ai_team tests), src/main.rs (mcp-bridge dispatch gone; team_data::run before restore, notify after notices), src/cli.rs (mcp_bridge + its test gone), src/event_loop.rs (orch tick, board/monitor poll, team_start poll, run_report tick gone), src/app.rs (`orch` field gone), src/reload.rs (orchestrator-lock wait, LOCK_WAIT, wait_lock_free gone), src/reload_tests.rs (lock test gone, Recorder simplified)
- cleanup/{mod,prio,tests,janitor_tests}.rs, cleanup/cat/{mod,docker,tools,projects_tests,qc_tools_tests}.rs, commands/cleanup.rs, tests/cleanup_latency.rs: `orch::watchdog|shim` → `supervise::…` (perl, copies in qa-artifacts/FT-RMTEAM/pre)
- commands: registry.rs (team COMMANDS), mod.rs (`pub mod team`), palette.rs (hidden team ids), slash.rs (`/team`), completion.rs (`/team` words), dialog.rs (TeamAnswer, Monitor* actions)
- ui: mod.rs (orch_* mods/tests), tabs.rs (`truncate` moved here verbatim from orch_board), cleanup_view.rs (imports tabs::truncate), status_bar.rs (monitor mark gone), ai_view.rs (board/monitor views, team picker title gone)
- ai/mod.rs: team modules, team CommandSpecs (Start Team, Update Team Plugin, Hang Up, I'm Back), AiSession {team, restore_pos, team_grant, run}, AiPanel {plugin_install_warned, board, monitor, mon_watch, team_start, restore_kept, restore_view, plugin, team_update, run_report}, PendingAdd.team; spawn_kind/spawn_kind_in/start_program (start_run, grant, plugin dir, leader overrides, pin_workers gone; `Started` is a 4-tuple now), usage_files (no leader), open_new_in (no snapshot check), restart (no check; restart_checked gone), restart_in (Kind without lifetime), close, picker start/add-folder/start_new_* (team branches), uses_local_state + start_folder (dead, removed), shutdown/key/mouse board+monitor hooks, send_typed `/ai-dev-team:update` hook
- ai/spawn.rs: TEAM_PROMPT, PLUGIN_NAME, Kind::{Plugin,Team}, kind_args, TEAM_SERVER, TEAM_ALLOW, NATIVE_ENV, native_args, worker/override env stripping (internal_vars keeps only `VR_IDE_*`), leader test
- ai/usage.rs: SessionFiles.{overrides,team_run}, prepare_claude, prepare_leader, plugins_off_value, rule_path users; prepare_channel(allow, roots) only; prepare_claude_granted keeps 5 args (4th `_plugins` unused, for tests/hook_roots.rs)
- ai/restore.rs: capture without kind/run/team view; from_session without view; restore/reopen without the snapshot check (HeldView, Mark, capture_view, restore_view, is_team, waiting, reopened, reopen_saved, BUSY_TRIES gone)
- ai/restart.rs (start_again → restart_in), ai/limits.rs (run-log sample gone), ai/picker.rs (`team` field/param gone), ai/remote.rs (spawn `team` param gone), ai/auto_clear.rs (+_tests: Workers, Block::{Workers,Viewer}, TEAM_RESUME, resume_line team arg, 3 leader tests gone), ai/history.rs + claude_screen.rs (docs)
- session.rs: `[view]` TeamView (+VIEW_*), AiSession.{kind,run}, AI_KIND_TEAM, restored_view, take_restored_view gone (old files still load: serde ignores unknown keys; a saved team tab reopens as plain claude)
- Cargo.toml (member + workspace dep), crates/vr-ide/Cargo.toml (dep), Cargo.lock (package + vr-ide dependency line), CLAUDE.md (away-mode line)
- i18n/en.toml, vi.toml: `[team_data]` removed/failed added (team sections NOT yet removed)
- new: src/team_data.rs (AC-3), src/supervise/mod.rs

## AC-3 (done, untested)
src/team_data.rs: `run(state)` once per state folder, `notify(app, state, outcome)`.
- Removes exactly `<state>/team` (plugin src clone `team/src`, snapshots `team/snap/<commit>`, run records `team/runs`, orchestrator run dir fallback `team/run`, heavy logs `team/logs`, monitor `team/monitor` (monitor.json, digest), overrides `team/overrides.md`/`.idx`, `team/proposals`, work clone `team/work`) and `<state>/ai-run-log` (run report's event log). Paths taken from the removed code: orch/mon_override.rs TEAM_DIR, mon_apply.rs WORK_DIR, mon_store/mon_digest, runtime.rs Paths::for_state, mcp.rs run_dir, run_record.rs, plugin_src.rs, run_log.rs DIR.
- Not removed: `$XDG_RUNTIME_DIR/vr-ide` (old MCP sockets; outside the state folder, cleared at logout).
- Refuses a symlinked state folder, a symlinked or non-folder `team`/`ai-run-log`, another user's folder; empties folders with `cleanup::fsx::drain` (no recursion, no link followed, same device and mount, own entries only, read-only snapshot folders get u+rwx first). Marker `<state>/team-data-removed` (O_NOFOLLOW, create_new, 0600) only when nothing failed; a failure is a warning notice and is retried next start; success with something removed is one info notice listing the paths.
- Runs in main.rs before session restore (synchronously; sizes are small); its notice is shown after the start notices.

## REMAINING WORK (next agent)
1. **ai/switch.rs** (copy in qa-artifacts/FT-RMTEAM/pre/switch.rs): remove the promote ("AI: Start Team" in a plain tab): `IDLE_WAIT`, State.{owed,named}, `promoting()`, `ensure_tries()`, `owes_prompt()`, Pending.{team,owed}, Phase::Idle, Phase::Ensuring (+ `ending()` arms), `to_team`, promote wait/gave-up/back/failed fns (~1055-1215), `type_team_prompt` and every caller, `check_for`, `ensured` (copy-check answer, ~1300-1370), team branches in `run()` (~1380-1500: `kind: spawn::Kind<'_>` → `spawn::Kind`, `Started` destructuring is a 4-tuple now, team_grant/retire gone), `super::run_report::record(app, &ev)` + `logged()` (run_log Event::Switch) + `record_run`, the promoted-run fn (~1504-1560), TEAM_PROMPT typing (~1590-1760), test `a_failed_switch_of_a_team_tab_revokes_the_old_token` (~2091-2158). The old run's restart then goes straight to `run(...)` (the copy check `super::team_start::needs_check/check` is gone everywhere).
   - AC-2 codex bullet: check `move_on`/`on_limit`: a limit before codex's id is known must still switch to the next account with a new conversation, notice ending `; new conversation, the old one stays on codex@work`. Confirm the code does that (GATE-MINORS AC-1 says it does), then rewrite README's codex bullet "session id not known; not switching accounts".
2. **Tests that reference removed code** (grep below lists them): ai_switch_tests.rs (team tests ~3600-4710: `team_runs`, TEAM_PROMPT, team_start, team_grant, plugin_fixture, `ai::team::seam_set_lock_wait` at 3884-4376), ai_tests.rs (run_log/run_report), session_view_tests.rs (board/agent/monitor views, orch testdata), place_audit_tests.rs, place_tests.rs, remote_ai_tests.rs, dialog_tests.rs (team_update), commands/cleanup_tests.rs (run_report mention), session_tests.rs (view/kind/run), usage_tests.rs (plugins_off / enabledPlugins / prepare_claude), i18n_tests.rs, ui tests (team picker), tab_menu_remove_tests.rs, ai/changes_tests.rs etc. Command: `grep -rn "orch::\|team_start\|team_cmds\|team_update\|run_record\|run_report\|run_log\|plugin_installs\|plugin_src\|plugin_fixture\|board_tab\|monitor_tab\|agent_tab\|\.team\b\|team_grant\|TEAM_PROMPT\|PLUGIN_NAME\|TEAM_ALLOW\|TEAM_SERVER\|NATIVE_ENV\|kind_args\|native_args\|Kind<\|Kind::Team\|Kind::Plugin\|restore_pos\|AI_KIND_TEAM\|TeamView\|take_restored_view\|capture_view\|prepare_leader\|prepare_claude(\|team_run\|\.overrides\b\|wait_lock_free\|LOCK_WAIT\|Workers\|TEAM_RESUME\|mcp_bridge\|orch_board\|orch_monitor\|orch_agent\|vr_git_write\|\.orch\b\|monitor_set\|submit_answer" crates --include=*.rs` (exclude roots.rs/roots_tests.rs/hook_roots.rs).
3. **place_table.rs / place.rs**: team entries (`team.*`, `ai.start_team`, `ai.team_update`, `ai.team_hangs_up`, `ai.team_iam_back`, `f_ai_team`, `f_team_board`, `f_team_agent`, `f_team_monitor`, `team.agent` local-only rule).
4. **cleanup**: janitor.rs part (c) (`leftovers`, `use crate::ai::team`, `team::cleanup_by/running_plugin_dirs/now_secs/pid_alive/ASIDE_HOLD/TEAM_DIR`, ~lines 40, 100-110, 936-1000) and its tests in janitor_tests.rs (~1000-1130, ~1840-1870); procscan.rs doc line 3 (`ai::team::plugin_dirs_in`); cleanup/tests.rs ~350-373 cross-checks `probe::heavy_lock_paths` against `orch::heavy::HeavyConfig` → drop the cross-check lines, keep the probe assertions (`HEAVY_LOCK_NAME`, slots). Keep janitor (a)(b)(d).
5. **vr-config**: `[team]` section and defaults (`team.plugin_repo`, `plugin_branch`, monitor keys …), its tests, and any default keymap entries for team commands (grep `team` in crates/vr-config and assets/).
6. **i18n en/vi**: remove sections `[team]`, `[orch_board]`, `[orch_agent]`, `[orch_monitor]`, `[team_native]`, `[mon_apply]`, `[mon_pr]`, `[run_report]`, `[away_team]`, `[team_cmds]`; keys `cmd."ai.start_team"`, `"ai.team_hangs_up"`, `"ai.team_iam_back"`, `"ai.team_update"`, `"team.board"`…`"team.monitor_toggle"`, slash `"team"`, session `view_missing`, place `f_ai_team`, `f_team_board`, `f_team_agent`, `f_team_monitor`, auto_clear `cmd_workers`, `cmd_viewer`. Keep `welcome.monitor_linux_only` (resource monitor). Check i18n_tests for key-parity tests.
7. **Docs (AC-2)**: README "## Dev team" section (line ~1309) and every Monitor / plugin install / `/team` / away shortcut / `vr-ide-team` mention (grep README for team, Monitor, plugin, hangs-up, iam-back); codex bullet rewrite; docs/commands.md, docs/keymap.md, docs/cleanup.md (janitor (c)) mentions; README "workspace access" section is NOT ours (list leader-exemption lines under Merge points). .ai-dev-team/capabilities.md: mark removed lines (e.g. 264 vr_git_write PluginRepo, 291 MPR, every orch::/monitor/plugin_src/run_report/team_start entry) as `(removed, D-WS2-47)`; add `team_data::run` and `ui::tabs::truncate`, `supervise::{watchdog,shim}`.
8. Final zero-reference grep (code, i18n keys, settings keys, docs), then the rule table.

## Merge points (for the leader)
- crates/vr-ide/src/ai/roots.rs:15 doc names "the native team leader (D142, SEC-O9)" as not granted — stale after this task; reword when BUG-ROOTCWD merges.
- crates/vr-ide/src/ai/roots.rs:238 uses `super::spawn::TEAM_TOOL` — kept (now documented as claude's `ai_tools` name); can be renamed `CLAUDE_TOOL` after the merge.
- crates/vr-ide/src/ai/roots_tests.rs:21 imports `spawn::Kind`, :1577 calls `restart_in(&mut e.app, 0, Kind::Ordinary)` — so `spawn::Kind` (one variant, no lifetime) and the `kind` parameter stay; drop both after the merge.
- crates/vr-ide/src/ai/roots_tests.rs:486 path `../state/team/snap/s/run.sh` (test data only; fine).
- crates/vr-ide/tests/hook_roots.rs:299, 643, 678 call `usage::prepare_claude_granted(state, exe, &[], &[], grant)` — the 4th parameter (`_plugins`, unused) stays for them.
- README "workspace access" section: check for leader-exemption wording (not edited).

## Tests for the gate
- `cargo build --workspace` then `cargo test -p vr-ide --lib -- team_data supervise:: cleanup:: reload ai::auto_clear ai::spawn ai::usage session` and `cargo test -p vr-ide --test cleanup_latency --test hook_roots` (exact list to be completed by the next agent after the remaining edits).
- New tests (src/team_data.rs): removes_exactly_the_team_folders_and_keeps_accounts_and_siblings (AC-3 exact paths, accounts + sibling file + `team-notes` kept), runs_once (marker; a later `team` folder kept), a_fresh_state_folder_removes_nothing_and_is_marked, never_follows_a_linked_team_folder_and_tries_again_next_start (refuse + no marker + retry), never_follows_a_link_inside_the_team_folder, refuses_a_linked_state_folder, no_state_folder_is_nothing_to_do.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| no-follow recursive delete for AC-3 | capabilities.md, cleanup/fsx.rs | reused `cleanup::fsx::drain` (+ `fsx::euid`, `throttle::Unpaced`) |
| width-aware truncate (was in orch_board) | `grep -rn "fn truncate\|fn ellipsize"` | moved verbatim to `ui::tabs::truncate` (palette's `ellipsize` differs at width 0) |
| process supervision for Disk Cleanup | orch/watchdog.rs, shim.rs | moved to `crate::supervise` unchanged |
| fix 1: "is the team folder in use" | capabilities.md, cleanup/procscan.rs, d9359b8 ai/team.rs | reused `cleanup::procscan::scan` + `InUse::uses` (cwd, fds, maps, argv); the old `team/.lock` file, flags and mode re-created in `team_data::lock_team` (the `TeamLock` type was removed with the feature) |
| fix 1: background answer to the UI | event_loop `background_pass` pollers | `team_data::tick` like `ai::login_path_notice` / `restart::tick` |

## Rule table location
The rule table is at the end of these notes, rewritten in fix round 1.

## Developer 4
- removed-fn check: 133 names from `fn <word>` diff (scratch qa-artifacts/FT-RMTEAM/dev4/removed.txt, mostly comment noise); caller scan by name found no caller of a removed function (hits are other same-named fns or locals)
- zero-reference greps (code, i18n keys.pl, docs) rerun: only expected hits (cleanup.team, guard tests asserting ids gone, README Dev team section, history.rs test path)
- rustfmt --edition 2024 --check remote_lifecycle_tests.rs: clean; no file changed by developer 4
- no cargo, nothing left running

## Developer 2
- started: read notes; working REMAINING 1 (ai/switch.rs)
- REMAINING 1 done: ai/switch.rs promote/copy-check/run-log/team test removed; usable()/earliest_reset() (only orch::accounts used them) removed, test reworded to candidates_in_order_with_the_reasons; rustfmt ok
- REMAINING 5 done: vr-config [team] table retired (RETIRED_SETTINGS + carry_disk_floor → cleanup.disk_floor_gb), TeamSettings/DEFAULT_PLUGIN_*/valid_plugin_* gone, defaults toml, cleanup.rs field+test an_old_team_table_is_dropped_and_its_disk_floor_carried; users renamed (cleanup/mod.rs, commands/cleanup.rs, docs/cleanup.md); tests/remote_guard.rs: plugin download test + [team] settings write removed
- REMAINING 2 (part): ai_switch_tests.rs team sections + run-log test removed, CHECK_WAIT gone; ai_tests.rs run-log tests removed; session_view_tests.rs deleted (lib.rs mod gone) + session_tests a_session_file_with_team_tabs_and_views_still_loads
- remote_ai_tests.rs: team/plugin/board/report tests removed; local start now asserts no --plugin-dir; remote_ai_sessions_get_no_plugin_dir renamed remote_ai_sessions_start_only_on_their_server
- place_table/place.rs team entries + Where consts removed; place_tests team tests removed; place_audit_tests LOCAL_STATE/MARKED rows for deleted files removed, supervise/watchdog.rs, supervise/shim.rs, team_data.rs added, OTHER_MEANING emptied (test renamed place_audit_reload_counts_everywhere)
- dialog_tests palette test now SSH-only + asserts team commands unregistered; cleanup/tests.rs heavy cross-check now asserts paths directly (orch::heavy gone); probe.rs doc
- REMAINING 4 done: janitor (c) plugin leftovers removed (Env.plugin_tmp, RemoveOne, PluginTmp, LEFTOVERS_MIN, leftovers()), (d) renumbered (c); janitor_tests (c) tests + plugin_tmp lines removed; procscan doc
- REMAINING 6 (part): i18n en.toml/vi.toml: sections [team] [orch_board] [orch_agent] [orch_monitor] [team_native] [mon_apply] [mon_pr] [run_report] [away_team] [team_cmds] and keys cmd."ai.start_team|ai.team_hangs_up|ai.team_iam_back|ai.team_update|team.*", slash."team", session.view_missing, place.f_ai_team|f_team_board|f_team_agent|f_team_monitor, auto_clear.cmd_workers|cmd_viewer removed by qa-artifacts/FT-RMTEAM/rm_i18n.pl (copies: pre/en.step2.toml, pre/vi.step2.toml). KNOWN DEFECT to fix first: the script also dropped the header comment lines of three KEPT sections that followed a removed one: `# RL-1 (D116): "IDE: Reload" ...` above [reload], `# P4-6: the workspace grant ...` above [ai_roots], `# S15: Forget SSH target ...` above [rforget] (and their vi twins). Restore them from the pre copies (`diff pre/en.step2.toml en.toml | grep '^< #'`). Keys untouched; TOML still valid by construction (only whole lines removed).

### Developer 2 hand-off (context limit) — state per REMAINING item
1. DONE ai/switch.rs (promote, copy check, run log, team test; `usable()`/`earliest_reset()` removed, only orch used them; test `candidates_in_order_with_the_reasons`). AC-2 codex check: `move_on` (ai/switch.rs ~line 560) takes `id = s.session_id()` → None for codex without an id; `run()` then pushes `; new conversation, the old one stays on {from}` (switch.rs `if id.is_none()` in `run`). So a limit before codex's id is known still switches with a new conversation — README bullet rewrite still TODO (item 7).
2. Tests: DONE ai_switch_tests.rs, ai_tests.rs (run-log tests, CHECK_WAIT), session_view_tests.rs (deleted + lib.rs mod), remote_ai_tests.rs, place_tests.rs, place_audit_tests.rs, dialog_tests.rs, cleanup/tests.rs, cleanup/janitor_tests.rs, tests/remote_guard.rs (download test + `[team]` settings write). New test session_tests.rs `a_session_file_with_team_tabs_and_views_still_loads`. NOT CHECKED: i18n_tests.rs (key parity / every command has a cmd key), usage_tests.rs, tab_menu_remove_tests.rs, ai/changes_tests.rs, ui tests — rerun the grep below. tests/remote_guard.rs still carries harness allowances for `<state>/team` and git in the plugin folder (`TEAM` const ~line 93, Sweep.plugin_dir/team_remote/team_local ~1022-1034, plugin_git/own_plugin_git/plugin_child/seen_team_remote/own_team ~1275-1450, alarm tests ~3710-3760 and ~3915-4070): compile-safe, but dead for the removed feature; decide remove vs keep.
3. DONE place_table.rs / place.rs.
4. DONE cleanup janitor (c) + tests, procscan doc, probe doc.
5. DONE vr-config: `[team]` retired (RETIRED_SETTINGS + `carry_disk_floor` in settings.rs moves an old `team.disk_floor_gb` to `cleanup.disk_floor_gb`); TeamSettings, DEFAULT_PLUGIN_*, valid_plugin_*, valid_abs_path, team_tests gone; cleanup.rs `disk_floor_gb` field (default 20) + test `an_old_team_table_is_dropped_and_its_disk_floor_carried`; defaults/settings.toml; users renamed (cleanup/mod.rs:514, commands/cleanup.rs:625,1148, docs/cleanup.md:108). Keymap defaults (assets/, crates/vr-config keymap) for team commands NOT yet checked: `grep -rn "team\.\|ai\.start_team\|ai\.team_" crates/vr-config assets`.
6. PARTLY (see defect above). Still check `[status]` monitor mark, `[ai]`/`[welcome]` texts mentioning team/plugin: `grep -n "team\|plugin\|Monitor" crates/vr-ide/src/i18n/en.toml` (keep welcome.monitor_linux_only).
7. TODO docs: README "## Dev team" (~1309) + Monitor/plugin install/`/team`/away/hangs-up/iam-back/vr-ide-team mentions, README:1333 `team.plugin_repo`, codex bullet rewrite; docs/commands.md:253 (plugin update), docs/keymap.md, docs/cleanup.md janitor (c) text (now 3 steps: (a) targets, (b) qa-artifacts, (c) worktree) and `team.disk_floor_gb` → done; .ai-dev-team/capabilities.md removed lines + add team_data::run, ui::tabs::truncate, supervise::{watchdog,shim}, vr_config cleanup.disk_floor_gb.
8. TODO final zero-reference grep, then the rule table (`$TEAM_BIN/rule-checks.sh notes-table <notes> BASE-1..55 COST-1..39 AC-1 AC-2 AC-3 AC-4`). AC-3 re-read of team_data.rs NOT done yet.

Leftover-reference grep (exclude roots.rs, roots_tests.rs, hook_roots.rs):
`grep -rn "orch::\|team_start\|team_cmds\|team_update\|run_record\|run_report\|run_log\|plugin_installs\|plugin_src\|plugin_fixture\|board_tab\|monitor_tab\|agent_tab\|\.team\b\|team_grant\|TEAM_PROMPT\|Kind::Team\|Kind::Plugin\|restore_pos\|AI_KIND_TEAM\|TeamView\|prepare_leader\|team_run\|wait_lock_free\|mcp_bridge\|orch_board\|orch_monitor\|orch_agent\|vr_git_write\|\.orch\b\|to_team\|ensure_tries\|waits_for_idle\|IDLE_WAIT\|owes_prompt\|CHECK_WAIT\|DEFAULT_PLUGIN\|TeamSettings\|settings\.team\|plugin_tmp\|RemoveOne\|LEFTOVERS_MIN" crates --include=*.rs` — last run before i18n: only expected hits left (cleanup.team = Disk Cleanup category, `run_reported` usage field, limits/vr-server own LOCK_WAIT, `commands/cleanup_tests.rs` "after_run_report" name).

rustfmt --edition 2024 run on: ai/switch.rs, place_tests.rs, dialog_tests.rs, place_audit_tests.rs, remote_ai_tests.rs, session_tests.rs, ai_tests.rs, ai_switch_tests.rs, cleanup/janitor_tests.rs (janitor.rs, cleanup/tests.rs, procscan.rs already formatted). Not run on vr-config files (settings.rs, cleanup.rs, lib.rs) — run it.
Pre-edit copies: qa-artifacts/FT-RMTEAM/pre/ (switch.step1-3, ai_switch_tests.rs, ai_tests.rs, session_view_tests.rs, remote_ai_tests.rs, place_*.rs, dialog_tests.rs, janitor*.rs, cleanup_tests_inner.rs, remote_guard.rs, vr-config/*, *.step2 for cleanup/mod.rs, commands/cleanup.rs, docs/cleanup.md, en/vi.step2.toml).
Files deleted by developer 2: crates/vr-ide/src/session_view_tests.rs.

Tests for the gate (add to the list above): vr-config `cleanup::tests` (an_old_team_table_is_dropped_and_its_disk_floor_carried, a_user_table_is_applied_key_by_key, a_bad_key_warns_and_only_that_key_keeps_its_default, defaults_follow_the_d128_table), vr-ide `ai::switch::tests`, `ai_switch_tests`, `session_tests::a_session_file_with_team_tabs_and_views_still_loads`, `place_tests`, `place_audit_tests`, `dialog_tests::palette_hides_every_ssh_command_but_they_stay_registered`, `cleanup::tests::heavy_lock_paths_match_the_heavy_runner`, `cleanup::janitor_tests`, `remote_ai_tests`, `--test remote_guard`.

Merge point (new): none touching FU-HOOKLOW files; spawn::TEAM_TOOL, restart_in(app,i,Kind), 5-arg prepare_claude_granted untouched.
Nothing left running (no process started; no cargo run).

## Developer 3
- started: read notes; item 1 (i18n header comments)
- item 1 done: `[reload]`, `[ai_roots]`, `[rforget]` header comments restored in en + vi (copies qa-artifacts/FT-RMTEAM/en.dev3.toml, vi.dev3.toml)
- item 4 (part): i18n `[ai]` section (plugin_install_* keys, used nowhere after the plugin-install removal) removed in en + vi (copies en.dev3b.toml, vi.dev3b.toml); key-use scan qa-artifacts/FT-RMTEAM/keys.pl: 0 unused English keys (probe with an added `zz.nope` key is reported, so the scan works)
- item 6 done: spawn::TEAM_TOOL and spawn::Kind removed; spawn_kind / spawn_kind_in renamed spawn_start / spawn_start_in (no kind); start_program and restart_in lose `kind`; the tool checks compare `"claude"` (auto_clear.rs look, mod.rs start_program, roots.rs for_session; same as usage::reports_usage); roots.rs:15 doc no longer names the team leader; roots_tests.rs Kind import and restart_in call; `usage::prepare_claude_granted(state, exe, roots)` (dropped `_plugins` and the always-empty `allow`, also from prepare_channel); callers ai/mod.rs usage_files, usage.rs prepare, tests/hook_roots.rs 299/643/678. Copies in qa-artifacts/FT-RMTEAM/dev3/
- item 2 done: i18n_tests.rs (no team names; its `every_english_entry_is_used` test is why the `[ai]` keys had to go), usage_tests.rs, tab_menu_remove_tests.rs, ai/changes_tests.rs: no removed name left (grep). remote_ai_install_tests.rs keeps its installed_plugins.json / enabledPlugins fixture: it proves an SSH session reads no local account file, still true. tests/remote_guard.rs (D-WS2-49): TEAM const, Sweep.{plugin_dir, local_from, state, team_remote, team_local, pids_remote}, plugin_git / own_plugin_git / plugin_child / seen_remote / seen_team_remote / own_team removed; overlap, alarms, ssh_step_may_start exempt nothing now; seen_turn(before) and wait_left(label) -> Vec keep their waits (late work still lands in its own step; "left running past the bound" still reported); self-tests: plugin git rows now assert git in `<state>/team` is reported from a remote AND a local window; Home overlap: a name a local window writes under `<state>/team` is reported; the turned-local test uses a neutral `LATE = "late-work"` folder (labels renamed). Copy qa-artifacts/FT-RMTEAM/dev3/remote_guard.rs
- rustfmt --edition 2024: ai/mod.rs (tree; changed only mod.rs + switch.rs), tests/remote_guard.rs, tests/hook_roots.rs, src/lib.rs (tree; changed only lib.rs: `supervise` sorted); `--check` over every changed .rs in `git status`: clean; vr-config lib.rs tree: clean
- item 3 done: crates/vr-config/defaults/keymap.toml `"ctrl+f11" = "team.import_board"` (+ comment) removed; crates/vr-config/tests/config.rs default-key rows for it removed, `the_retired_away_settings_and_key_are_gone` also asserts no key for `team.import_board`. assets/monitor/monitor.md (the team monitor's prompt, only orch/worker.rs included it) deleted with `rm`, empty assets/monitor/ removed with `rmdir` (copy dev3/monitor.md)
- item 4 done: kept i18n sections carry no team / plugin / Monitor text of the removed feature (grep `team|plugin|monitor` en.toml + vi.toml: `welcome.monitor_linux_only` = system monitor; `cleanup.janitor_*`, `cleanup_view.run_busy`, `busy` = Disk Cleanup's janitor of the plugin's worktrees, which stays; `team_data.*` = AC-3 notice)
- item 5 done (AC-2): README — Contents keeps `[Dev team](#dev-team)`, the section now says the team is the Claude plugin, vr-ide has no team feature, and the one-time removal of `<state>/team` + `<state>/ai-run-log` (one notice, retried on failure, no link followed); feature bullets (Dev team, hang-up shortcuts) and "Built now" line gone; auto-clear text without team leader / workers; workspace access: `.claude/worktrees` wording, "native team leader" bullet gone; codex bullet: a limit before the id is known still switches with a new conversation, notice ending `; new conversation, the old one stays on codex@work` (code: switch.rs:1069; test ai_switch_tests.rs:2648). docs/commands.md: `/team` row (generated table; checked: 36 rows = 36 SLASH_COMMANDS descriptions, script qa-artifacts/FT-RMTEAM/doc_desc.txt) and "## The ai-dev-team commands" section removed. docs/keymap.md: 11 team / hang-up / import-board / answer rows removed, `ai.clear_context` row no longer mentions team workers. docs/remote.md: `/team` from the SSH not-available list. docs/cleanup.md: janitor steps (a)(b)(c) spelled out (from janitor.rs docs), `cleanup.disk_floor_gb` default and carry-over. .ai-dev-team/capabilities.md: 21 lines + 1 header marked `(removed, D-WS2-47)`, one new FT-RMTEAM line (team_data, supervise, ui::tabs::truncate, spawn_start*, prepare_claude_granted, cleanup.disk_floor_gb). Copies in qa-artifacts/FT-RMTEAM/dev3/
- AC-3 re-read of src/team_data.rs: pass — REMOVED = ["team", "ai-run-log"] joined to the state folder only (accounts, other names, anything outside never named); symlink_metadata everywhere: a linked or non-folder state folder → Failed, a linked / non-folder / other-uid `team` or `ai-run-log` → Failed (left as is); `fsx::drain(path, dev, ino)` re-checks identity, no recursion, no link followed, stops at another uid or mount; marker written (O_NOFOLLOW, create_new, 0600) only when nothing failed; `notify` gives one info (paths) or one warning; Failed writes no marker → retried next start (test never_follows_a_linked_team_folder_and_tries_again_next_start); main.rs:172 runs it before restore, main.rs:213 notifies once
- item 7 (part): zero-reference greps run (commands below): code — only expected hits (Disk Cleanup's `cleanup.team` category, guard tests dialog_tests.rs:1279-1330 and vr-config tests/config.rs:1013-1018 asserting the team ids are gone, `team.vr-workspace` file names, history.rs `/w/.team` path); i18n — 0 unused English keys (keys.pl), en and vi both 1049 keys / 44 sections, vi ⊆ en; docs/README/scripts/packaging/.github — only the intended mentions (README Dev team section, docs/cleanup.md carry-over, vr-config retired-settings tests). Extra fixes found by it: crates/vr-ide/Cargo.toml signal-hook comment → `supervise/shim.rs`; cleanup/probe.rs:62,216 docs no longer name `orch/heavy.rs`; 22 orphan insta snapshots `crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_{agent,board,monitor}_tests__*.snap` deleted with `rm` (list: qa-artifacts/FT-RMTEAM/orch_snaps_removed.txt); session_tests.rs: the two SEC-T9 tests that used the removed `AiSession.kind` (`the_ai_kind_loads_only_as_team_or_ordinary_and_no_path_is_read`, `a_team_tab_is_saved_with_its_kind_only`) replaced by `old_team_tab_fields_are_read_past_and_never_written_back`; remote_lifecycle_tests.rs:1232 `PendingAdd { team: false }` field dropped. Signature scan (qa-artifacts/FT-RMTEAM/sigs.pl over `git diff --name-only HEAD -- crates`): 15 functions changed arity; call-site scan (calls.pl) finds no caller with the old count.
- HAND-OFF (coordinator: context past 230k). No edit after this line.

### Developer 3 hand-off — state per brief item
1. DONE i18n header comments.
2. DONE test leftovers + remote_guard exceptions (D-WS2-49).
3. DONE keymap default `team.import_board`, config tests, rustfmt (every changed .rs passes `rustfmt --edition 2024 --check`; re-check session_tests.rs, remote_lifecycle_tests.rs, cleanup/probe.rs after the last edits — session_tests.rs and probe.rs checked ok, remote_lifecycle_tests.rs not re-checked).
4. DONE i18n kept-section text.
5. DONE README, docs/commands.md, docs/keymap.md, docs/remote.md, docs/cleanup.md, .ai-dev-team/capabilities.md.
6. DONE merge points (TEAM_TOOL, Kind, restart_in, prepare_claude_granted, roots.rs:15 doc, README workspace-access team-leader bullet).
7. LEFT:
   a. The removed-function check was cut off: list every `fn` name present in HEAD but gone from each changed file and grep crates for callers. My attempt failed only on `comm` sort order (set `LC_ALL=C` for both `sort` and `comm`). Command, from the repo root: `git diff --name-only HEAD -- crates | grep '\.rs$' | while read f; do [ -f "$f" ] || continue; git show "HEAD:$f" | grep -o "fn [a-z_0-9]*" | LC_ALL=C sort -u > /tmp/o; grep -o "fn [a-z_0-9]*" "$f" | LC_ALL=C sort -u > /tmp/n; LC_ALL=C comm -23 /tmp/o /tmp/n | sed 's/^fn //'; done | LC_ALL=C sort -u` (use the scratchpad instead of /tmp), then `grep -rnw <name> crates --include=*.rs` for each name. Also struct fields removed by developers 1-2 (ai::AiSession, AiPanel, session::AiSession, SessionFiles, PendingAdd): my grep `grep -rn -A10 "AiSession {" crates/vr-ide/src --include=*.rs | grep -E "^\S+-[0-9]+-\s+(kind|run|team|restore_pos|team_grant|view):"` and the same for `AiPanel {|PendingAdd {|SessionFiles {` with (board|monitor|mon_watch|team_start|restore_kept|restore_view|plugin|team_update|run_report|plugin_install_warned|team|overrides|team_run) are now clean.
   b. Rerun the code grep: `grep -rn "orch::\|crate::orch\|team_start\|team_cmds\|team_update\|run_record\|run_report\|run_log\|plugin_installs\|plugin_src\|plugin_fixture\|board_tab\|monitor_tab\|agent_tab\|\.team\b\|team_grant\|TEAM_PROMPT\|PLUGIN_NAME\|TEAM_ALLOW\|TEAM_SERVER\|TEAM_TOOL\|NATIVE_ENV\|kind_args\|native_args\|spawn::Kind\|Kind::Ordinary\|restore_pos\|AI_KIND_TEAM\|TeamView\|take_restored_view\|capture_view\|prepare_leader\|prepare_claude(\|team_run\|wait_lock_free\|TEAM_RESUME\|mcp_bridge\|orch_board\|orch_monitor\|orch_agent\|vr_git_write\|vr-git-write\|\.orch\b\|monitor_set\|submit_answer\|to_team\|IDLE_WAIT\|owes_prompt\|DEFAULT_PLUGIN\|TeamSettings\|plugin_tmp\|RemoveOne\|plugins_off\|restart_checked\|plugin_install\|spawn_kind\|own_team\|plugin_git\|MONITOR_PROMPT\|vr-ide-team\|team::" crates Cargo.toml --include=*.rs --include=*.toml | grep -v "cleanup\.team\|run_reported\|after_run_report\|ROOT_CHECK_WAIT"`; i18n: `perl .ai-dev-team/workspace/qa-artifacts/FT-RMTEAM/keys.pl crates/vr-ide/src/i18n/en.toml crates/vr-ide/src` (must print nothing); docs: `grep -rn "plugin_repo\|plugin_branch\|/team\b\|ai\.start_team\|ai\.team_\|team\.board\|team\.monitor\|hangs-up\|iam-back\|Monitor ON\|vr-ide-team\|docs/team" README.md docs scripts packaging .github CLAUDE.md Cargo.toml`. The hook refuses relative globs with a slash (`docs/*.md`, `crates/*/Cargo.toml`): use `grep -r` with `--include`.
   c. Finish the `## Rule compliance` table below (still developer 1's 4 rows; each of BASE-1..55, COST-1..39, AC-1..AC-4 once) and run `$TEAM_BIN/rule-checks.sh notes-table <notes> BASE-1..55 COST-1..39 AC-1 AC-2 AC-3 AC-4` until it prints ok. Evidence for my part: AC-2 = item 5 lines above; AC-3 = the AC-3 re-read line above (pass by reading); AC-1 = greps a/b; AC-4 = gate only (no cargo, D-WS2-41).

Files changed by developer 3: crates/vr-ide/src/i18n/{en,vi}.toml; crates/vr-ide/src/ai/{spawn,mod,restore,switch,restart,remote,auto_clear,usage,roots,roots_tests}.rs; crates/vr-ide/tests/{hook_roots,remote_guard}.rs; crates/vr-ide/src/lib.rs (rustfmt only); crates/vr-ide/src/session_tests.rs; crates/vr-ide/src/remote_lifecycle_tests.rs; crates/vr-ide/src/cleanup/probe.rs; crates/vr-ide/Cargo.toml; crates/vr-config/defaults/keymap.toml; crates/vr-config/tests/config.rs; README.md; docs/{commands,keymap,remote,cleanup}.md; .ai-dev-team/capabilities.md. Deleted (rm): assets/monitor/monitor.md (+ empty folder assets/monitor via rmdir); the 22 snapshots in qa-artifacts/FT-RMTEAM/orch_snaps_removed.txt. Pre-edit copies: qa-artifacts/FT-RMTEAM/dev3/.

Tests for the gate (add to the lists above): `cargo test -p vr-ide --lib -- ai:: session_tests::old_team_tab_fields_are_read_past_and_never_written_back session_tests::a_session_file_with_team_tabs_and_views_still_loads i18n_tests slash_tests::docs_table_matches_the_registry remote_lifecycle_tests team_data`; `cargo test -p vr-ide --test hook_roots`; `cargo test -p vr-ide --test remote_guard` (self-tests changed: `remote_guard_alarms_catch_local_writes_spawns_and_children` now expects git in `<state>/team` reported from a local window too and a local write under `<state>/team` reported; `remote_guard_reports_what_a_window_left_running_when_it_turned_local` uses `LATE = "late-work"`); `cargo test -p vr-config --test config` (`the_retired_away_settings_and_key_are_gone`, default-key table without ctrl+f11). The insta snapshots of the deleted orch view tests are gone; if CI checks unreferenced snapshots it stays clean.

Merge points (current): none left open. spawn::TEAM_TOOL and spawn::Kind removed; `restart_in(app, i)`; `usage::prepare_claude_granted(state, exe, roots)` (roots_tests.rs, tests/hook_roots.rs updated); roots.rs:15 doc reworded. roots_tests.rs:486 `../state/team/snap/s/run.sh` is test data only.

Nothing left running: no process, server or watcher started; no cargo run.
- note: a Bash `echo >> notes` with this text was refused by the session hook ("this folder was removed from the workspace"); notes are written with the Edit tool from here on (the prescribed tool), no shell write retried

## Fix round 1
Findings: review_FT-RMTEAM.md F1-F6 (brief items 1-6). Scratch: qa-artifacts/FT-RMTEAM/fix1/.

### Progress
- read: review, notes, team_data.rs, main.rs, procscan.rs API, fsx::drain, d9359b8 ai/team.rs TeamLock + spawn.rs internal_vars, slash_tests.rs leftovers
- pre-edit copies: qa-artifacts/FT-RMTEAM/fix1/pre/ (team_data.rs, main.rs, app.rs, event_loop.rs, slash_tests.rs, spawn.rs)
- code: team_data.rs rewritten (lock + scan + no marker + gone-is-removed + thread/tick), app.rs field, event_loop.rs tick, main.rs start; slash_tests.rs 3 leftovers; spawn.rs RETIRED_TEAM_VARS; README Dev team paragraph + capabilities.md line; rustfmt --edition 2024 on team_data.rs, --check clean on the others
- check1: `cargo check --workspace --all-targets` → `Finished dev profile … rc=0` (no error, no warning; fix1/check1.txt)
- test1: 86 passed, 1 failed `slash_tests::render_slash_mode` — insta snapshot `render_slash_list_80x24`: the palette is one row shorter (its detail area is as tall as the longest description, which was `/team`'s). Expected consequence of the removal: snapshots taken with `INSTA_UPDATE=new INSTA_FORCE_PASS=1` (test2), both `.snap.new` diffs read (80x24, 120x40: one row less, the calendar row behind shows), moved over the `.snap` files; no `.snap.new` left. Pre copies of both snapshots in fix1/pre/.
- test1 + test2: run-heavy reported `stopped 1 process(es) the command left running: sleep 60` (COST-39) — my test `a_live_process_started_with_a_snapshot_keeps_everything` spawned `sh -c 'sleep 60; :'` and killed only the shell. Fixed: the shell waits in the builtin `read` on a pipe (no child of its own). Later runs (test3-6) report no leftover.
- live tests made exact: the host's /proc scan is often incomplete (a hidden foreign process), which kept the folders for that reason alone; the two live tests now take the real scan, assert their own child was read, and set the host's unread processes aside (`real_scan_of`, as cleanup/tests.rs does), and assert `Kept("… is in use")`.
- red runs (BASE-51, copies in fix1/mut/, restored with cp, `cmp` → `restored-cmp-ok` after each): test3, test4, test5 (below)
- test6 green + clippy: 87 passed / 0 failed; clippy exit 0
- notes: rule table rewritten; `rule-checks.sh notes-table … BASE-1..55 COST-1..39 AC-1..AC-4` → `BASE notes-table ok`. Nothing left running.

### Per finding
**F1 [blocker] fixed** — crates/vr-ide/src/team_data.rs `run(state, scan)`: (1) checks each of `team`, `ai-run-log` (not a link, a folder, this uid); nothing there → `Nothing` without reading /proc; (2) when `team` is there, opens it `O_DIRECTORY|O_NOFOLLOW`, checks it is still the same dev/inode, opens `team/.lock` `O_RDWR|O_CREAT|O_NOFOLLOW|O_CLOEXEC` 0600 (a regular file of this uid) and takes `flock(LOCK_EX|LOCK_NB)` — the same lock, file and mode the removed `ai::team::TeamLock` used in d9359b8 (older launches take it shared); busy → `Kept`, nothing removed, /proc not read; (3) with the lock held, `scan()` = `cleanup::procscan::scan("/proc", euid, DEADLINE)` (cwd, root, exe, argv incl. `--flag=<path>`, open fds, maps); this process's own lock fd is taken out of `paths` (given and canonical form); incomplete → `Kept`; `uses(team)` or `uses(ai-run-log)` → `Kept`; (4) only then `fsx::drain` each, lock held until the end. `Kept` shows no notice (logged with `tracing::info!`), so a later start retries. Off the UI thread: `team_data::start(state)` spawns `vr-team-data` (detached; main.rs, where `run` used to be called), `App.team_data: Option<Pending>`, `team_data::tick(app)` in `event_loop::background_pass` shows the notice once it answers.
- red→green: test3 (mutations M1 no lock, M2 in-use check off for argv, M3 incomplete check off): `a_held_team_lock_keeps_everything_for_a_later_start` FAILED (panicked at team_data.rs:348, the never-called scanner was called), `a_linked_lock_file_is_refused` FAILED, `a_folder_in_use_keeps_everything` FAILED (`in use, must be kept: InUse { … arg_paths: [".../team/snap/0123abcd"] …}`), `an_incomplete_scan_keeps_everything` FAILED; test5 (only argv/cmdline use off): `a_live_process_started_with_a_snapshot_keeps_everything` FAILED (`a folder in use must be kept: Removed(["team", "ai-run-log"])`) and `a_folder_in_use_keeps_everything` FAILED; test4 (own-lock filter off): `its_own_lock_is_not_a_use` FAILED (`left: Kept(".../vr-ide/team is in use")`). All green in test6. `a_live_process_working_in_a_snapshot_keeps_everything` (cwd of a live `sleep` inside `team/snap/x`, real /proc) is green; its red was not isolated by a mutation (paths use stays covered by `a_folder_in_use_keeps_everything` case 1).
**F2 [major] fixed** — no marker: `MARKER` and `write_marker` gone; every start removes what is there when unused (cheap when gone: two `symlink_metadata`, no /proc read — test `a_fresh_state_folder_removes_nothing_and_never_reads_proc` uses a scanner that panics); the 0-byte `team-data-removed` an earlier build may have written is removed silently (`drop_old_marker`, plain file only). `runs_once` replaced by `every_start_removes_what_an_older_window_wrote_again`. Notice only for `Removed(non-empty)` or `Failed`.
- red→green: test3 (M6: the old marker behaviour put back): `every_start_removes_what_an_older_window_wrote_again` FAILED (team_data.rs:421 `left == right`), `the_mark_of_an_earlier_build_is_dropped_silently` FAILED (`!state.join(OLD_MARKER).exists()`); green in test6.
**F3 [major] fixed** — crates/vr-ide/src/slash_tests.rs: `"team"` removed from `registry_has_the_phase_1_commands_once`, `te` matches now `["/term right", "/term bottom"]`, `team_completion_lists_its_words` deleted; snapshots `vr_ide__slash_tests__render_slash_list_{80x24,120x40}.snap` updated (see Progress).
- red→green: test3 ran the pre-fix slash_tests.rs (copy fix1/pre/slash_tests.rs): `registry_has_the_phase_1_commands_once` FAILED (`slash_tests.rs:108 … failed: team`), `slash_lists_matching_commands_with_arguments_and_descriptions` FAILED (:181), `team_completion_lists_its_words` FAILED (:1508); test6: all slash_tests green (render_slash_mode included).
**F4 [major] fixed** — status line updated; rule table rewritten below with evidence; `rule-checks.sh notes-table` output below.
**F5 [minor] fixed** — a drain that fails on a folder that no longer exists (`symlink_metadata` → NotFound) counts as gone: not listed as removed by this start (the window that removed it lists it), not a failure.
- red→green: test3 (M4: gone-check off): `a_folder_another_window_removed_meanwhile_is_no_failure` FAILED (team_data.rs:602, `Failed` instead of `Removed(["team"])`); green in test6.
**F6 [minor] fixed** — crates/vr-ide/src/ai/spawn.rs `RETIRED_TEAM_VARS = ["AI_DEV_TEAM_WORKER", "VR_TEAM_OVERRIDES", "AI_DEV_TEAM_NATIVE"]` (the names d9359b8 stripped: `orch::worker::WORKER_ENV`, `mon_override::ENV`, `spawn::NATIVE_ENV`); `internal_vars` returns them besides `VR_IDE_*`, so every user of it (ai/mod.rs start_program + remote start, ai/login.rs, remote/connect.rs) strips them. Test `path_and_env_are_cleaned` extended (exact names only: `AI_DEV_TEAM_WORKERS`, `VR_TEAM_OVERRIDES_X` kept).
- red→green: not run — `ai::spawn::tests` is outside the allowed filter (`team_data slash_tests`, D-WS2-50); compiled (check + clippy exit 0); for the gate: `cargo test -p vr-ide --lib -- ai::spawn::tests::path_and_env_are_cleaned`.
Docs: README "Dev team" paragraph now says the removal runs at start only while nothing uses the folders, a later start retries without a notice; .ai-dev-team/capabilities.md FT-RMTEAM line updated (`run(state, scan)`, `start`, `tick`, no marker).

### Files changed (round 1)
crates/vr-ide/src/team_data.rs, crates/vr-ide/src/app.rs (`team_data` field), crates/vr-ide/src/event_loop.rs (`team_data::tick` in `background_pass`), crates/vr-ide/src/main.rs (`start` instead of `run`; `app.team_data = …` instead of `notify`), crates/vr-ide/src/slash_tests.rs, crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_80x24.snap, crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_120x40.snap, crates/vr-ide/src/ai/spawn.rs, README.md, .ai-dev-team/capabilities.md.

### Commands (trimmed, full output in qa-artifacts/FT-RMTEAM/fix1/)
```
check1.txt  cargo check --workspace --all-targets          Finished `dev` profile … ; rc=0
test1.txt   cargo test -p vr-ide --lib -- team_data slash_tests
            test slash_tests::render_slash_mode ... FAILED (snapshot)  86 passed; 1 failed; rc=101
            run-heavy: stopped 1 process(es) the command left running (COST-39): sleep 60
test2-snapnew.txt (INSTA_UPDATE=new INSTA_FORCE_PASS=1)   rc=0; run-heavy: stopped 1 process: sleep 60
test3-red.txt  (mutations M1-M6 + pre slash_tests.rs)      77 passed; 11 failed; rc=101
test4-red2.txt (own-lock filter off + argv use off)        85 passed; 2 failed (a_folder_in_use_keeps_everything, its_own_lock_is_not_a_use)
test5-red3.txt (argv use off)                              85 passed; 2 failed (a_folder_in_use_keeps_everything, a_live_process_started_with_a_snapshot_keeps_everything)
test6-green.txt cargo test -p vr-ide --lib -- team_data slash_tests
            test result: ok. 87 passed; 0 failed; 1 ignored; … 2297 filtered out; rc=0 (no leftover process)
clippy.txt  cargo clippy --workspace --all-targets -- -D warnings   Finished … ; rc=0
rustfmt --edition 2024 team_data.rs; --check clean: slash_tests.rs ai/spawn.rs app.rs event_loop.rs main.rs
```
team_data tests (18, all ok in test6): removes_exactly_the_team_folders_and_keeps_accounts_and_siblings, every_start_removes_what_an_older_window_wrote_again, a_fresh_state_folder_removes_nothing_and_never_reads_proc, the_mark_of_an_earlier_build_is_dropped_silently, a_held_team_lock_keeps_everything_for_a_later_start, a_folder_in_use_keeps_everything, an_incomplete_scan_keeps_everything, its_own_lock_is_not_a_use, a_live_process_working_in_a_snapshot_keeps_everything, a_live_process_started_with_a_snapshot_keeps_everything, a_folder_another_window_removed_meanwhile_is_no_failure, never_follows_a_linked_team_folder_and_tries_again_next_start, never_follows_a_link_inside_the_team_folder, a_linked_lock_file_is_refused, refuses_a_linked_state_folder, a_linked_state_folder_without_old_data_is_silent, no_state_folder_is_nothing_to_do, the_notice_comes_once_and_only_for_a_removal_or_a_failure.

### New states (round 1)
- **Start thread `vr-team-data` + `App.team_data: Option<Pending>`**. Quit while it runs: the process ends, the thread with it, possibly between two unlinks; the folder is half emptied, nothing else touched, and the next start (no marker) removes the rest. Cancel/Esc: no UI, nothing to cancel. Error halfway: `Failed` → one warning, next start retries. Thread could not start: `start` returns `None`, next start retries. Thread panics: the channel disconnects, `tick` drops `Pending`, no notice. Answer before the app exists: the bounded channel (1) keeps it until the first `background_pass`.
- **Team lock held during /proc read and drain**. Second window starting at once: its non-blocking exclusive lock fails → `Kept`, silent; `ai-run-log` (no lock of its own) raced → gone counts as removed (F5 test). An older window launching a snapshot meanwhile: its shared lock waits up to its 2 s and then reports busy (the same as with its own cleanup in d9359b8); an older window holding it shared → we keep everything (test). Lock file replaced by a link → refused, `Failed` (test); a FIFO or device as `.lock`: `O_RDWR` does not block on a FIFO, the fstat check refuses anything not a regular file.
- **Input changing**: `team` replaced between the check and the open → dev/inode check fails → `Failed`, retried; replaced during the drain → `fsx::drain` re-checks identity, mount and owner per folder. An older window writing again after a removal → next start removes it (test).
- **A call that never returns**: `/proc` read bounded by `procscan::DEADLINE` (2 s; late → incomplete → `Kept`); a drain stuck on a hung file system blocks only the detached thread, never the UI; the lock is released when the process ends.

### Self-review (COST-31)
- Data loss: removal happens only after lock + complete scan + no use; all-or-nothing on use (one folder in use keeps both). Refusals (links, other uid, non-folder) unchanged from round 0 and still tested.
- The scan sees this process's own lock fd: filtered by exact path (given and canonical); no other path of this process is under `<state>/team` (the new version never runs a session from it).
- `Kept` is silent by design (brief: no notice); it is logged at info level for diagnosis.
- No new dependency: `rustix` (fs feature) and `tracing` were already dependencies of vr-ide.
- Not covered by a run here: F6 test and the gate list (place_audit_tests lists team_data.rs as a local-state file; no new `state_dir` call added in it).

## Fix round 2
Base 6009c19. Findings: review_FT-RMTEAM.md `## Round 1` R1-1 [blocker], R1-2 [minor] (D-WS2-51). Scratch: qa-artifacts/FT-RMTEAM/fix2/.

### Progress
- read: review Round 1, D-WS2-51, team_data.rs (6009c19), fsx::aside / drain / rename_noreplace
- pre-edit copies: fix2/pre/{team_data.rs, README.md}
- design: own aside rename (not `fsx::aside`: that one lists the folder in Disk Cleanup's trash list, whose `finish_pending` drains it without the in-use check)
- coordinator item: `rustfmt --edition 2024 crates/vr-ide/src/ai_switch_tests.rs` (copy fix2/pre/ai_switch_tests.rs); `git diff` shows only the stray blank line before `/// Session \`i\` shows its limit line…` (line 182 of HEAD) removed
- code: team_data.rs (aside rename, leftover asides, `Outcome::Removed(Vec<String>)`, `run_with` test seam, 4 new tests); README Dev team paragraph (R1-2 + aside); capabilities.md line. Two call sites switched to `.as_str()` with one `sed -i` (mechanical; every other edit with Edit)
- test1 green 22/0; test2 red (mutations); restored, cmp ok; test3 green 22/0 + clippy rc=0; rustfmt --check clean

### Per finding
**R1-1 [blocker] fixed** — crates/vr-ide/src/team_data.rs. With the team lock held and the scan saying nothing uses them, each present folder is renamed in one step inside the state folder (`move_aside`: `renameat2(RENAME_NOREPLACE)`, falling back to a checked-free `renameat` where the file system has no NOREPLACE) to `<name>.removing-<pid>-<16 hex>` (`ASIDE_MARK`); the moved inode is checked to be the one seen (dev/ino); only then the aside paths are drained, the lock fd held until every drain ended. `.lock` moves with the folder, so an older window that starts a tab afterwards creates a new `team` (new lock inode, new snapshot) that nothing here touches; a later start removes it once unused. Leftover asides (`team.removing-*`, `ai-run-log.removing-*`, exact prefix) are found by one `read_dir` of the state folder at every start and go through the same checks (not a link, a folder, this uid; scan complete; not in use) before they are drained where they are. A rename that finds the name gone (another vr-ide moved it first) counts as gone. Not `fsx::aside`: it lists the folder in Disk Cleanup's trash list, whose `finish_pending` would drain it without the in-use check.
- red→green (test2, mutations from copy fix2/team_data.green.rs: M1 no rename, M2 no leftover lookup; restored with cp, `cmp` → `restored-cmp-ok`): `a_window_starting_a_tab_during_the_removal_keeps_its_new_folder` FAILED (`team_data.rs:757 … both folders are moved aside before anything is emptied; left: 0`), `an_aside_folder_a_quit_left_is_removed_at_the_next_start` FAILED (`left: Nothing`), `an_aside_folder_in_use_is_kept` FAILED, `a_linked_aside_folder_is_refused` FAILED (:837); test3: 22 passed, 0 failed. The writer test failed at its first assertion (asides exist when the writer runs); its "new folder survives" assertions were not separately proven red.
**R1-2 [minor] fixed (D-WS2-51, README only)** — README "Dev team": the data stays, without a notice, while vr-ide cannot read all processes in `/proc` (a process the kernel hides, or `/proc` unreadable); also says each folder is renamed `<name>.removing-…` first and a renamed folder left by a quit goes at a later start. No code change for R1-2.
**Coordinator item** — crates/vr-ide/src/ai_switch_tests.rs: rustfmt removed only the stray blank line at 182 (`git diff` checked).

### Files changed (round 2)
crates/vr-ide/src/team_data.rs, crates/vr-ide/src/ai_switch_tests.rs (blank line), README.md, .ai-dev-team/capabilities.md.

### Commands (trimmed; full logs in qa-artifacts/FT-RMTEAM/fix2/)
```
test1.txt       cargo test -p vr-ide --lib -- team_data   test result: ok. 22 passed; 0 failed; … rc=0
test2-red.txt   (M1 + M2)                                   18 passed; 4 failed; rc=101
test3-green.txt cargo test -p vr-ide --lib -- team_data   test result: ok. 22 passed; 0 failed; … rc=0 (no leftover process)
clippy.txt      cargo clippy --workspace --all-targets -- -D warnings   Finished … rc=0
rustfmt --edition 2024 --check team_data.rs ai_switch_tests.rs → clean
```

### New states (round 2)
- **Aside folder `<name>.removing-<pid>-<n>`**. Quit between the rename and the end of the drain: the aside stays; the next start drains it after the same lock-free/scan/in-use checks (test). Error halfway: `Failed` notice, the aside stays, retried. Second window at once: the team lock makes it `Kept`; for `ai-run-log` (no lock) the second rename gets ENOENT → gone, not a failure. Concurrent writer: an older window making `team/…` after the rename gets a new folder that survives (test); an older launcher that opened the old `team` before the rename finds the held lock inode and gets busy after its 2 s. Input changing: the moved inode is checked against the one seen, and the drain checks it again (dev/ino, mount, owner). A name already taken: NOREPLACE fails with EEXIST, another fresh name is tried (4 tries). A link or a non-folder with an aside name: refused with a notice (test), never followed.
- Residual: a launcher that opened the old `team` folder fd before the rename and calls `openat(".lock", O_CREAT)` only after the drain unlinked the old `.lock` would lock a new file inside the aside folder; the older code opens the lock right after the folder, so this needs it to stall for the whole scan and rename. Not covered by a test.

### Self-review (round 2)
- Rename stays inside the state folder (same file system, one directory fd opened `O_DIRECTORY|O_NOFOLLOW`), never replaces an entry, and the leftover pattern is an exact `<removed name>.removing-` prefix (test keeps `team.removing` and `teamwork.removing-1-1`).
- The notice lists `team` / `ai-run-log` for folders moved now and the aside name for a leftover.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | /team gone from code and tests: slash_tests leftovers fixed (F3, red in test3, green in test6); `grep -rn '"/team\b\|"/team \|/team \['` over crates → 0 hits; earlier zero-reference greps (developers 3-4) |
| AC-2 | pass | README "Dev team" paragraph matches round-2 behaviour (removal when unused; incomplete /proc read keeps the data without a notice, D-WS2-51; rename aside first; later start retries); capabilities.md line updated |
| AC-3 | pass | team_data.rs: exactly `<state>/team` + `<state>/ai-run-log` (+ their own `.removing-` asides), accounts and siblings kept (removes_exactly_…, aside-pattern test keeps `team.removing`, `teamwork.removing-1-1`), no link followed (4 link tests), not while in use (lock + procscan tests), moved aside before the drain so a concurrent older window's new folder survives (a_window_starting_a_tab_during_the_removal_…); 22 tests green (fix2/test3-green.txt) |
| AC-4 | pass | round 2: clippy exit 0 on the workspace (all targets), team_data 22/0; round 1: team_data + slash_tests 87/0; the remaining gate list is for the gate (D-WS2-50) |
| BASE-1 | pass | round-2 diff only: team_data.rs, README.md, capabilities.md, and ai_switch_tests.rs (the one blank line the coordinator asked for); round 1: team_data.rs, app.rs, event_loop.rs, main.rs, slash_tests.rs, 2 slash snapshots, ai/spawn.rs (`git status --short`) |
| BASE-2 | pass | no external contract: `team_data` API is internal (callers main.rs, event_loop.rs only; grep `team_data::`); `internal_vars` signature unchanged |
| BASE-3 | pass | round 2: fix2/test2-red.txt 4 new tests FAILED under M1/M2, test3 green; round 1: per finding red→green above: test3/test4/test5 FAILED under mutations, test6 green; F6 compiled, its run is for the gate (not in the allowed filter) |
| BASE-4 | pass | trimmed outputs in `### Commands`; full logs qa-artifacts/FT-RMTEAM/fix1/*.txt |
| BASE-5 | pass | every cargo command through `$TEAM_BIN/run-heavy.sh` with the brief's CARGO_TARGET_DIR |
| BASE-6 | pass | English; comments say why (own lock fd, gone counts as removed, the shell waiting in `read`); no bug history in code |
| BASE-7 | n-a | no commit asked |
| BASE-8 | n-a | no dependency change (rustix fs, tracing, libc already in crates/vr-ide/Cargo.toml) |
| BASE-9 | pass | paths only `state.join("team"/"ai-run-log"/".lock")`; `O_NOFOLLOW` on team dir and lock, dev/inode re-check, regular-file + uid check of the lock, drain re-checks identity/mount/owner; tests a_linked_lock_file_is_refused, never_follows_* |
| BASE-10 | pass | related set: `cargo test -p vr-ide --lib -- team_data slash_tests` (the allowed filter); spawn tests, place_audit_tests and the guard's fmt are listed for the gate |
| BASE-11 | pass | no stash/checkout/reset/branch switch |
| BASE-12 | n-a | nothing written to another repository |
| BASE-13 | pass | deletes exactly `<state>/team` and `<state>/ai-run-log` of the user's state and only when unused (lock + complete /proc scan); tests use tempdirs only, never the real state folder; no untracked repo file deleted (snapshot `.snap.new` files moved over their own `.snap`) |
| BASE-14 | pass | every cargo run as a background task, turn ended; no sleep/until loops |
| BASE-15 | pass | test children killed by their own `Child` handle (`Live` drop); no pkill/killall; the leaked `sleep 60` was stopped by run-heavy (reported under COST-39) |
| BASE-16 | pass | reused `cleanup::procscan::scan`/`InUse::uses`, `cleanup::fsx::{drain, euid}`, the old TeamLock file/mode; `## Reuse` table + capabilities.md line |
| BASE-17 | n-a | no SDK or tool installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | `## Fix round 1` → `### Progress` line per step |
| BASE-20 | pass | removed `MARKER`/`write_marker`/`Outcome::Done`/`notify` call: `grep -rn "team-data-removed\|team_data::MARKER\|team_data::run\|team_data::notify"` over crates, README, docs → 0 hits outside team_data.rs; removed `/team` command's test leftovers + snapshots fixed (F3); README and capabilities.md updated |
| BASE-21 | n-a | no secret in any output |
| BASE-22 | pass | `start`/`tick`/`Pending` like other background pollers (`ai::restart::tick`, `usage_sync::tick`); tests named as sentences like the module's existing ones; `RETIRED_TEAM_VARS` like `cli::RETIRED_HOOK_FLAGS` |
| BASE-23 | pass | entry paths: start (main.rs → `start` → `run`) and the answer path (`background_pass` → `tick` → `notify`); tests for `run` (17) and for `tick`/notice (the_notice_comes_once_…) |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard parts allowed here run as written: `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `cargo fmt --all --check` is not in D-WS2-50's allowed list → rustfmt --check on every changed .rs clean; full guard at the gate |
| BASE-26 | n-a | no rewrite of history |
| BASE-27 | n-a | no shared database |
| BASE-28 | n-a | no third-party code |
| BASE-29 | n-a | no browser session |
| BASE-30 | n-a | no shared app data touched by tests (tempdirs only) |
| BASE-31 | n-a | no container |
| BASE-32 | pass | D-WS2-47 (remove all team data) now holds even with an older window running (every start until gone); D-WS2-49 untouched |
| BASE-33 | n-a | no other system's state relied on |
| BASE-34 | pass | one grep refused by the roots hook (a relative `docs/*.md` glob with a slash); re-run with absolute paths as the brief prescribes, not another way around the refusal |
| BASE-35 | n-a | no USER pack in this brief |
| BASE-36 | n-a | no app scope change |
| BASE-37 | n-a | not replayed on the running app: the brief forbids touching the real state folder; replayed in tempdirs with real processes and the real /proc (two live tests) |
| BASE-38 | pass | rustfmt --edition 2024 only on team_data.rs (rounds 1-2) and ai_switch_tests.rs (round 2, coordinator's item; diff = one blank line); --check on the other changed files |
| BASE-39 | n-a | no schema |
| BASE-40 | n-a | no outward write |
| BASE-41 | n-a | no credential |
| BASE-42 | n-a | no test-runner setting changed (INSTA_UPDATE/INSTA_FORCE_PASS set for one command only, to take the snapshots) |
| BASE-43 | n-a | no access rule |
| BASE-44 | n-a | no client fake adapter |
| BASE-45 | n-a | ACs from the board row and review; spec text is the leader's |
| BASE-46 | pass | after the last red run only the restore by cp (cmp identical); round 2: test3-green + clippy ran on the final code (round 1: test6 + clippy) |
| BASE-47 | pass | readers of the changed values: `team_data::Outcome` read only by `team_data::notify`; `App.team_data` only by `team_data::tick` (grep `team_data` in crates/vr-ide/src: team_data.rs, app.rs, event_loop.rs, main.rs, lib.rs, place_audit_tests.rs file list) |
| BASE-48 | pass | flock semantics proven by a real held shared lock (a_held_team_lock_…), /proc by real child processes, not assumed |
| BASE-49 | n-a | no external tool behaviour learned from help text |
| BASE-50 | n-a | not a verifier |
| BASE-51 | pass | mutations from copies fix1/mut/{team_data.green.rs, team_data.green2.rs, slash_tests.green.rs}; restored with cp, `cmp` → `restored-cmp-ok` (3 times); round 2 from fix2/team_data.green.rs, `restored-cmp-ok` |
| BASE-52 | n-a | no request closed by a decision |
| BASE-53 | pass | the stored "done" marker is gone (F2): every start reads the disk afresh; a leftover marker is removed |
| BASE-54 | pass | scratch only in qa-artifacts/FT-RMTEAM/fix1/ and fix2/; build output in the brief's qa-artifacts/GATE/target |
| BASE-55 | pass | the one screen change (slash palette one row shorter without `/team`) is covered by the project's screen test `render_slash_mode` with its updated snapshots |
| COST-1 | pass | cargo through run-heavy.sh |
| COST-2 | n-a | no UI check in a browser |
| COST-3 | pass | no polling; background tasks with notifications |
| COST-4 | pass | no full-suite run |
| COST-5 | n-a | no browser |
| COST-6 | n-a | no browser |
| COST-7 | n-a | no audit |
| COST-8 | pass | Edit tool for the edits (notes included); team_data.rs written whole once in round 1; round 2: one mechanical `sed -i` turned two rename call arguments into `.as_str()` (recorded in Progress), everything else with Edit |
| COST-9 | pass | nothing left running: all background tasks completed; test children killed by handle; no leftover after test3-6 |
| COST-10 | pass | `grep -rln "team_data\|internal_vars"` over src/tests: team_data.rs (run), place_audit_tests.rs and ai::spawn tests listed for the gate (outside the allowed filter) |
| COST-11 | n-a | no e2e |
| COST-12 | n-a | leader rule |
| COST-13 | pass | test fixtures only in tempdirs; logs in fix1/ |
| COST-14 | n-a | no CI wait |
| COST-15 | pass | goldens (2 insta snapshots) taken once after reading their diffs, from a test run of the final slash code |
| COST-16 | pass | full outputs in fix1/*.txt; only summaries read |
| COST-17 | pass | same snapshot update as COST-15; no `.snap.new` left |
| COST-18 | n-a | no full run |
| COST-19 | n-a | qc rule |
| COST-20 | n-a | qc rule |
| COST-21 | n-a | qc rule |
| COST-22 | n-a | leader rule |
| COST-23 | n-a | no long verification run |
| COST-24 | n-a | qc rule |
| COST-25 | n-a | no load generator |
| COST-26 | pass | related tests only (allowed filter) |
| COST-27 | n-a | leader rule |
| COST-28 | n-a | no flake: the one failure was a snapshot change, explained |
| COST-29 | n-a | leader rule |
| COST-30 | n-a | reviewer rule |
| COST-31 | pass | `### Self-review (COST-31)` above |
| COST-32 | n-a | leader rule |
| COST-33 | n-a | leader rule |
| COST-34 | n-a | leader rule |
| COST-35 | n-a | leader rule |
| COST-36 | n-a | leader rule |
| COST-37 | pass | every compiler command through run-heavy with the brief's target dir |
| COST-38 | pass | only D-WS2-50's allowed commands; tests left for the gate listed (F6, place_audit_tests, gate list) |
| COST-39 | pass | run-heavy reported a leftover `sleep 60` after test1 and test2 (my sh-based test child); cause fixed (shell waits in builtin `read`); test3-6 report none |
