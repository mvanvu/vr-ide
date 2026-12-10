# AI-tools removal — inventory (read-only survey of master 2439fa0, 2026-12-10)

Source: Explore agent report, saved by the leader. Line numbers are from master 2439fa0 and drift as tasks land; search by name.

## 0. Findings that shape the plan
1. vr-ide never writes `~/.claude/settings.json`, `~/.claude.json`, `~/.codex/config.toml` or any user-level hook/statusLine entry. statusLine, the PreToolUse hook and allow rules go into a per-run file `<state>/ai-usage/<stem>.json` passed as `--settings` (`ai/usage.rs::prepare_channel` ~1043-1140, `ai/roots.rs::hook_entry` 333). Codex notify is passed only as `-c notify=[...]`. The upgrade undo is state-dir cleanup plus stub helper subcommands for claude processes started by an old vr-ide.
2. `monitor.rs` is NOT AI (welcome-screen resource monitor). Keep.
3. `supervise/` (`watchdog.rs`, `shim.rs`, `orch-shim` subcommand) is NOT AI (Disk Cleanup child supervision). Keep. No `orch/` dir exists.
4. `team_data.rs` is already an uninstaller for `<state>/team`, `<state>/ai-run-log` (lock, procscan in-use check, rename aside `<name>.removing-<pid>-<n>`, `fsx::drain`, notice `i18n [team_data]`). Generalize it into the new upgrade cleanup.
5. Generic helpers live in AI modules — hoist first (§2).
6. The core cut cannot be split by compile unit: ai/* ↔ ui/*, commands/*, `App.ai` everywhere → sequential steps.
7. Wire protocol: `vr-proto` `Program::Agent`, `AgentTool{Claude,Codex}`, `Request::Which`/`Response::Found` serve only AI starts; removal = `PROTO` bump (now 2), goldens, `dist/server` rebuild (helper sha256 compiled into vr-remote).

## 1. Delete entirely
- 1a `crates/vr-ide/src/ai/` whole dir (28,981 lines): mod, changes(+tests), roots(+tests), limits(+tests), switch, usage(+tests), accounts, history, spawn, review, tab_menu(+remove tests), picker, remote, claude_screen, auto_clear(+tests), login, attention, restore, restart, usage_sync(+tests). Only after the §2 hoists.
- 1b `crates/vr-ide/src/`: ai_tests.rs, ai_switch_tests.rs, ai_account_tests.rs, ai_changes_tests.rs, ai_claude_screen_tests.rs, ai_folder_tests.rs, ai_path_tests.rs, remote_ai_tests.rs, remote_ai_install_tests.rs (check where declared); their `mod` lines in lib.rs.
- 1c UI: ui/ai_view.rs, ui/ai_changes.rs (hoist `utc_offset`, `clock`, `parse_tzif` first), ui/welcome_accounts.rs, ui/tests/ai_view_tests.rs, ui/tests/ai_changes_view_tests.rs; snapshots `*ai_view_tests__*` (~33), `*ai_changes_view_tests__*` (7), `*welcome_tests__accounts_block__*` (6).
- 1d crates/vr-ide/tests/hook_roots.rs, login_helper.rs, statusline_helper.rs (auto-discovered; trim to stub checks in T2, delete or keep as stub tests).
- 1e cleanup/janitor.rs, cleanup/janitor_tests.rs (rest of cleanup/ stays).
- 1f team_data.rs → replaced by the generalized upgrade cleanup.
- 1g Docs: README sections "AI panel" (~722) … "Agent notifications" (~1150), "Dev team" (1315-1337), retitle "Links in terminal and AI tabs" (699-721), scattered mentions (9, 36-42, 50, 55, 293-305, 354-365, 392-393, 413-420, 435-438, 452-453, 619-620, 682-689, 719, 1228-1245, 1360, 1512-1522, 1544-1546); docs/keymap.md ai.* rows, [ai] context; docs/commands.md /ai; docs/remote.md AI sessions; docs/cleanup.md team janitor; repo CLAUDE.md line 2 examples ("switching accounts, clearing context") — reword only, attribution rules stay.
- 1h Packaging: cosmetic — crates/vr-ide/Cargo.toml recommends comment, packaging/get/RELEASING.md:57, .github/workflows/test.yml:85,100 comments (strace stays).

## 2. Coupling points in files that stay
### Hoist list (T0, while ai/ still exists)
| Item in ai/ | Used by | Move to |
|---|---|---|
| `AiPanel.state_dir` | commands/cleanup.rs:95,1141, cleanup/mod.rs:507, reload.rs:169, commands/ssh.rs:555, commands/slash.rs:748, commands/terminal.rs:1345, app_workspace.rs:113, links.rs:469, app.rs:488 | `App.state_dir` |
| `ai::remote::host(app, place)` | app_workspace.rs:45, commands/workspace.rs:139, commands/explorer.rs:3150, place_jobs.rs:648, remote/mod.rs:675, remote/lifecycle.rs:133, remote/forget.rs (5 calls; forget.rs only on branch team/remote-forget, not master — check) | remote/ or places.rs |
| `ai::usage::{days_from_civil, civil_from_days, now_secs}`, `ai::limits::Zone`, `ui::ai_changes::{utc_offset, clock, parse_tzif}` | ui/welcome_calendar.rs, ui/welcome.rs:1022, cleanup/cat/docker.rs:230,1007, cleanup/mod.rs:254, commands/cleanup.rs:1299 | new small time module |
| `ai::login::{OPENER, opener_command}` | links.rs:751,781 | links.rs |
| `ai::spawn::internal_vars` | remote/connect.rs:235 | remote/ or terminal |
| `engine::janitor::size_label` | commands/cleanup.rs | elsewhere in cleanup/ |
| i18n `ai_place.not_connected` | app_workspace.rs:46, commands/workspace.rs:145 | generic key |

### vr-ide crate
- app.rs: fields `ai` (262), `team_data` (298), `settings_ai_width` (353); init 411, 426; setup 466-499 (changes_dir, changes::sweep, history::configure, stray_warnings, CLAUDE_CONFIG_DIR/CODEX_HOME); keys 1692 `ai::handle_key`, 1821 `Focus::Ai => ai::paste`, 1897 `ai::handle_mouse`; `Focus::Ai` 56, 1920. `monitor` field stays.
- event_loop.rs: 169 ai::shutdown; 205-216 quit guard "agents running"; 291-332 ai ticks (refresh, read_usage, usage_sync, roll_over, limits::check, picker::sync, login_path_notice, team_data::tick, restart, switch, auto_clear); 377-418 attention_marks (keep `Frontend::request_attention`, generic).
- main.rs 15-52 helper dispatch (login_launcher, ai_statusline, retired_hook, ai_roots_hook, ai_codex_notify; keep orch_shim); ~150 accounts::protect; ~172 team_data::start; ~175 LoginPath; ~206 restore::from_session. cli.rs 124-245 helper parsers + tests 574-696. lib.rs `pub mod ai; pub mod team_data;` + test mods.
- session.rs: 513-515, 548-560, 616-623, 1111, 1162, 1181, 1281, 1349, 1391, 1405-1416, `AiSection`/`AiSession` (295-320), i18n session.ai_elsewhere/ai_not_kept. No deny_unknown_fields → old [ai] tables ignored, no migration.
- app_workspace.rs: 45-46, 113-117, 172, 268, 348, 407, 732, 953, 979-984.
- commands/: registry.rs:44-45; slash.rs 255, 748-776, /ai handler 1194-1218, 1766; completion.rs:350-454; terminal.rs field `login` (132) + release_login_holds (1515; callers 1492, 164, 379, 1156), ai_holds (920-953), covers_editor/has_keys (977), without_stray_vars (1345, 1428-1440), app.ai.running() (2429); commands/terminal/remote.rs:45-46,92,109,125 `agent` flag; dialog.rs:128,242-248; file.rs:205; explorer.rs:3150,3627-3639; workspace.rs:139; ui/tabs.rs:92.
- ui/: mod.rs 3-4, 55, 83-84, 108-132, 163-164; layout.rs ai_sep, place_ai, AI_MIN_COLS, ai_tests (229-263); status_bar.rs 33, 144-154, 192-196; editor_view.rs 255-362 (diff decor); welcome.rs ai_session_action (80-109), 1018-1040; theme.rs 76-114 ai_accent (1087-1100); welcome hint_ai.
- links.rs: Pane::Ai, ai_grid, 308, 443, 469-473, 516, 751-781. places.rs:538-541. place_table.rs rows 131-142, 170, 192-215. place.rs:18,27,29 + i18n place.f_ai_*. remote/lifecycle.rs 408, 593-597, 869-876 (rleave.agent*, rlife "agent" wording). remote/mod.rs:675, remote/connect.rs:235.
- cleanup/: mod.rs janitor_pass (~210-250), unattended pass 575-605 (JANITOR_IDLE, janitor_next, full_due, recheck_until, Event::Janitor); probe.rs:62-241 heavy_busy/heavy_locks/HEAVY_LOCK_NAME "ai-dev-team-heavy.lock"/AI_DEV_TEAM_LOCK; cat/mod.rs:41,53,79 Owner::Janitor + ("team", Owner::Janitor); setting cleanup.team (vr-config/src/cleanup.rs 23,48,80,107,129-130, tests 189,238-300); commands/cleanup.rs:111 text. CAREFUL: registry write, input stamp and throttle in tick are gated on cleanup.team != Off (526-535) but also serve the manual view — decouple, don't delete. i18n cleanup.janitor_*, run_busy/busy text.
- i18n en/vi: `i18n_tests::every_english_entry_is_used` fails on unused keys — delete keys with their callers. Sections: [remote_ai], [ai_switch], [auto_clear], [ai_roots], [team_data] (replace), [ai_place] (rename not_connected first). Keys: welcome ai_session/section_accounts/acct_*/hint_ai; cmd ai.*; slash "ai"; ws count_ai_*; quit quit_ai_*; terminal ai_holds; tabs usage_*; session ai_*; place f_ai_*; rleave agent*; cleanup janitor_*; cfgw unknown_context text; [picker] (check).
- vr-config: settings.rs fields ai_width_percent, ai_auto_switch, ai_auto_switch_prompt, ai_auto_clear, ai_auto_clear_context_left, ai_edit_all_workspaces, ai_tools (134-164), struct AiTool (38-55), validation 581-621, 341-342, ai_presets alias 259-261, tests 676, 727-754 → add all + ai_presets to RETIRED_SETTINGS (line 16). defaults/settings.toml 53-78, [[ai_tools]] 135-173. Keymap defaults 92-103, 180-200, [ai] table; keymap.rs Context::Ai (43,53,112), ALL; lib.rs:45 error text; add a retired keymap list (old ai.* commands / [ai] table skipped silently). tests/config.rs (~115 AI lines).
- vr_core::private: only ever given <state>/accounts; generic guard used by vr-fs tree.rs, file_index.rs, vr-search project.rs, slash.rs:754, private_guard_tests.rs. Keep in the core cut (optional T8).
- vr-term attention.rs/alt.rs: generic (claude only in a test string/comments) — keep; optional comment reword.
- vr-proto/vr-server/vr-remote AI-only protocol: Program::Agent, AgentTool (msg.rs:185-198), Request::Which/Response::Found (129, 308), limits.rs 135-139,158-159,307,342,398, server pty.rs 99,343-353 find_tool, vr-remote pty.rs 30,355-367 try_which, session.rs 139,178,213, vr-server dispatch.rs:321; tests golden.rs 227-233,311,442-449, codec.rs 955-982,1459-1462, vr-server tests pty.rs/drop.rs, vr-remote tests pty.rs/e2e_drop.rs/common. Program::Shell stays.
- Cargo: vr-ide drops `similar`, `ignore` (only ai/changes.rs); workspace keeps them.

## 3. What vr-ide wrote outside the repo for AI tools (state dir = $VR_IDE_STATE_DIR or $XDG_STATE_HOME/vr-ide, default ~/.local/state/vr-ide)
| What | Path under state dir | Written by | Recognize |
|---|---|---|---|
| per-run claude/codex settings | ai-usage/<stem>.json (0600) | ai/usage.rs prepare_channel/prepare_codex | stem `<pid>-<serial>-<32 hex>` |
| report/roots | ai-usage/<stem>.report, .roots (`vr-ide-roots 1`…`end`), .tmp | usage::run_helper, roots::RootsFile::create | |
| accounts | accounts/ (0700), accounts/<name>/ (claude login data incl .credentials.json), accounts/.<name>.lock | ai/accounts.rs::create (485-518) | name `[a-z0-9][a-z0-9_-]{0,31}`, not `default`; in-use protocol accounts::in_use (344-366) |
| account index | ai-accounts, ai-accounts.lock, .ai-accounts.<pid>-<n>.tmp | accounts.rs write_index | |
| account state | ai-account-state, ai-account-state.lock | ai/limits.rs | |
| history link | accounts/<name>/projects or /sessions → symlink to shared history | ai/history.rs | NEVER follow when deleting (fsx::drain does not follow links) |
| change store | ai/ (index, lock, used, per-session), .vr-ide-reverted-*, .new-* | ai/changes.rs | |
| auto-clear hand-off | ai/handoff/<id> | ai/auto_clear.rs | |
| old login data | ai-login/bin/vr-ide-login.<tool>.<account>, ai-login/<tool>-<account>/, .lock | removal logic accounts.rs::remove_login_data (532-590) | |
| old team data | team/, ai-run-log/, marker team-data-removed | team_data.rs | |
Outside the state dir: ai/history.rs::shared_folder creates ~/.claude/projects / ~/.codex/sessions and migrate moves conversations there — NOT undone (they belong to the user's default history).
Upgrade cleanup design: remove the table's paths; never while a claude started by an old vr-ide window is alive (it holds --settings <state>/ai-usage/<stem>.json; its hook calls `vr-ide hook-roots <stem>.roots`; a missing .roots → BROKEN, exit 2, blocks the session). Use account flocks and procscan (argv --settings); procscan does not see CLAUDE_CONFIG_DIR env. Keep stubs for one release: `vr-ide hook-roots <path>` → exit 0 silently; `--ai-statusline <report>` → drain stdin, exit 0; `--ai-codex-notify …` → exit 0; `vr-ide-login.*` launcher name → exit 0 (or system opener); --ai-away-hook already stubbed by cli::retired_hook.

## 4. Non-AI tests referencing AI
remote_guard.rs (~58: names list 109-110, /ai rule table 1849-1860, ai::shutdown 828, tests save_terminal_and_ai_start 2371, mixed_window 3313/3212-3290, 2454-2469, 2635-2646 → "save and terminal start"); place_audit_tests.rs (~35: LOCAL_STATE ai/* + team_data rows 99-127, MARKED ai/*.rs 194-203, counts); slash_tests (25), completion_tests (44), links_tests (42), nested_add_tests (23), terminal_tests (15), private_guard_tests (24), place_tests (13), session_tests (11), remote_lifecycle_tests (10), empty_workspace_tests (8), remote_connect_ws_tests (7), reload_tests (5), app_tests (2), ime_paste/explorer (1); ui/tests/welcome_tests.rs (84), i18n_view_tests, palette_detail, preview; cleanup/tests.rs (15: team category, heavy probe 315-372); commands/cleanup_tests.rs:2506; vr-config/tests/config.rs (~115); i18n_tests (unused keys).
Snapshots with AI content (~65 besides the 44 deleted): welcome_* (~40), i18n_view welcome_*_vi_*, palette_vi_*, render_palette_*, render_empty_project_*, render_notice_and_read_only_status_*, terminal_tests render_*, terminal_right_tests render_terminal_panel_right_*, slash_tests render_slash_*, remote_file_link_prompt_vi_80x24, completion_tests palette_* (10).

## 5. Shared files (sequence): app.rs, event_loop.rs, commands/slash.rs, commands/dialog.rs, commands/terminal.rs, ui/mod.rs, ui/layout.rs, ui/status_bar.rs, i18n/en.toml, i18n/vi.toml, place_table.rs, place_audit_tests.rs, session.rs, lib.rs, ai/mod.rs.
