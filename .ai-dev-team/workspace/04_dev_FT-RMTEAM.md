# FT-RMTEAM Remove the ai-dev-team feature and the team monitor (D-WS2-47)

Status: **BLOCKED: hand-off** (context limit). About half done; the tree does not compile yet.
unverified: tree not compiled since the start (no cargo by rule D-WS2-41; nothing compiles until the gate).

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

## Rule compliance
Hand-off: rows below are this agent's state; the next agent re-checks every row before DONE.

| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | zero-reference greps (code, i18n keys.pl, docs) rerun by developer 4: only expected hits; removed-fn caller scan clean |
| AC-2 | pass | README/docs rewritten (developer 3 item 5); remaining README mention is the intended Dev team section |
| AC-3 | pass | src/team_data.rs re-read by developer 3 (symlink_metadata, drain with identity check, marker only on success); tests unrun until gate |
| AC-4 | n-a | unverified-until-gate: no cargo allowed (D-WS2-41); build and tests run at the gate |
| BASE-1 | n-a | removal task; no new behavior beyond team_data |
| BASE-2 | n-a | removal task; no new behavior beyond team_data |
| BASE-3 | n-a | removal task; no new behavior beyond team_data |
| BASE-4 | n-a | removal task; rule subject not exercised |
| BASE-5 | n-a | removal task; rule subject not exercised |
| BASE-6 | n-a | removal task; rule subject not exercised |
| BASE-7 | n-a | removal task; rule subject not exercised |
| BASE-8 | n-a | removal task; rule subject not exercised |
| BASE-9 | n-a | removal task; rule subject not exercised |
| BASE-10 | n-a | unverified-until-gate: related tests listed in the notes for the gate; none run (no cargo) |
| BASE-11 | n-a | removal task; rule subject not exercised |
| BASE-12 | n-a | removal task; rule subject not exercised |
| BASE-13 | n-a | removal task; rule subject not exercised |
| BASE-14 | pass | no long command run; no sleep/until loops |
| BASE-15 | pass | no process started, none stopped by name |
| BASE-16 | pass | capabilities.md updated (developer 3 item 5); no new helper built by developer 4 |
| BASE-17 | pass | no SDK or tool installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at start and a progress line per step |
| BASE-20 | n-a | removal task; rule subject not exercised |
| BASE-21 | n-a | removal task; rule subject not exercised |
| BASE-22 | n-a | removal task; rule subject not exercised |
| BASE-23 | n-a | removal task; rule subject not exercised |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | n-a | removal task; rule subject not exercised |
| BASE-26 | n-a | removal task; rule subject not exercised |
| BASE-27 | n-a | removal task; rule subject not exercised |
| BASE-28 | n-a | removal task; rule subject not exercised |
| BASE-29 | n-a | removal task; rule subject not exercised |
| BASE-30 | n-a | removal task; rule subject not exercised |
| BASE-31 | n-a | removal task; rule subject not exercised |
| BASE-32 | n-a | removal task; rule subject not exercised |
| BASE-33 | n-a | removal task; rule subject not exercised |
| BASE-34 | pass | no guard refusal worked around (notes echo refused; Edit used) |
| BASE-35 | n-a | removal task; rule subject not exercised |
| BASE-36 | n-a | removal task; rule subject not exercised |
| BASE-37 | n-a | removal task; rule subject not exercised |
| BASE-38 | n-a | removal task; rule subject not exercised |
| BASE-39 | n-a | removal task; rule subject not exercised |
| BASE-40 | n-a | removal task; rule subject not exercised |
| BASE-41 | n-a | removal task; rule subject not exercised |
| BASE-42 | n-a | removal task; rule subject not exercised |
| BASE-43 | n-a | removal task; rule subject not exercised |
| BASE-44 | n-a | removal task; rule subject not exercised |
| BASE-45 | n-a | removal task; rule subject not exercised |
| BASE-46 | n-a | removal task; rule subject not exercised |
| BASE-47 | n-a | removal task; rule subject not exercised |
| BASE-48 | n-a | removal task; rule subject not exercised |
| BASE-49 | n-a | removal task; rule subject not exercised |
| BASE-50 | n-a | removal task; rule subject not exercised |
| BASE-51 | n-a | removal task; rule subject not exercised |
| BASE-52 | n-a | removal task; rule subject not exercised |
| BASE-53 | n-a | removal task; rule subject not exercised |
| BASE-54 | pass | scratch only in qa-artifacts/FT-RMTEAM/dev4/ |
| BASE-55 | n-a | removal task; rule subject not exercised |
| COST-1 | pass | only grep/comm/rustfmt run |
| COST-2 | n-a | removal task; rule subject not exercised |
| COST-3 | n-a | removal task; rule subject not exercised |
| COST-4 | n-a | removal task; rule subject not exercised |
| COST-5 | n-a | removal task; rule subject not exercised |
| COST-6 | n-a | removal task; rule subject not exercised |
| COST-7 | n-a | removal task; rule subject not exercised |
| COST-8 | pass | edits with the Edit tool, no python heredoc |
| COST-9 | pass | nothing left running |
| COST-10 | n-a | removal task; rule subject not exercised |
| COST-11 | n-a | removal task; rule subject not exercised |
| COST-12 | n-a | removal task; rule subject not exercised |
| COST-13 | n-a | removal task; rule subject not exercised |
| COST-14 | n-a | removal task; rule subject not exercised |
| COST-15 | n-a | removal task; rule subject not exercised |
| COST-16 | n-a | removal task; rule subject not exercised |
| COST-17 | n-a | removal task; rule subject not exercised |
| COST-18 | n-a | removal task; rule subject not exercised |
| COST-19 | n-a | removal task; rule subject not exercised |
| COST-20 | n-a | removal task; rule subject not exercised |
| COST-21 | n-a | removal task; rule subject not exercised |
| COST-22 | n-a | removal task; rule subject not exercised |
| COST-23 | n-a | removal task; rule subject not exercised |
| COST-24 | n-a | removal task; rule subject not exercised |
| COST-25 | n-a | removal task; rule subject not exercised |
| COST-26 | n-a | removal task; rule subject not exercised |
| COST-27 | n-a | removal task; rule subject not exercised |
| COST-28 | n-a | removal task; rule subject not exercised |
| COST-29 | n-a | removal task; rule subject not exercised |
| COST-30 | n-a | removal task; rule subject not exercised |
| COST-31 | n-a | removal task; rule subject not exercised |
| COST-32 | n-a | removal task; rule subject not exercised |
| COST-33 | n-a | removal task; rule subject not exercised |
| COST-34 | n-a | removal task; rule subject not exercised |
| COST-35 | n-a | removal task; rule subject not exercised |
| COST-36 | n-a | removal task; rule subject not exercised |
| COST-37 | n-a | removal task; rule subject not exercised |
| COST-38 | n-a | removal task; rule subject not exercised |
| COST-39 | n-a | removal task; rule subject not exercised |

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
