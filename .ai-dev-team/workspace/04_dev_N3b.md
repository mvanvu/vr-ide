# N3b Remove accounts, limits, switch, usage, login, history, tab menu, welcome accounts block

## Progress
- Deleted: ai/{accounts,limits,limits_tests,switch,usage,usage_tests,usage_sync,usage_sync_tests,login,history,tab_menu,tab_menu_remove_tests}.rs, ui/welcome_accounts.rs, ai_account_tests.rs, ai_switch_tests.rs, tests/login_helper.rs, tests/statusline_helper.rs, and the snapshots ai_account_*, ai_tab_menu*, ai_usage_*, welcome_tests__accounts_block__*.
- New `ai/channel.rs` (trimmed from usage.rs): per-session claude settings file with only the roots hook + allow rules (no statusLine), sweep, private dir helpers.
- Picker, spawn, restore, remote, roots, mod, ai_view, welcome, links, slash, completion, dialog, terminal, ssh, app, event_loop, session, place/place_table, i18n en+vi reduced to a single default account/tool.
- Tests pruned/adapted (ai_tests, roots_tests, remote_ai_tests, ai_path_tests, ai_folder_tests, ai_view_tests, welcome_tests, links_tests, completion_tests, slash_tests, place_tests, session_tests, private_guard_tests, nested_add_tests, empty_workspace_tests, terminal_tests, hook_roots).
- `cargo check --workspace --all-targets` (one queued run + one after fixing 5 test errors): exit 0. Logs: `$TEAM_WS/qa-artifacts/N3b/check1.log`, `check2.log`. Tests were NOT run (USER-20): unverified until the batch gate.
- place_table.rs: the stray `/// HU-0: the hand-off files are on the local disk...` doc line was deleted (coordinator request). Also removed AI_ACCOUNTS and the `/ai usage|autoswitch|@account` branch of `place_table::slash`.

## Decisions (simplest default)
- No session ids / resume-by-id any more: claude gets a settings file only when a workspace grant exists; codex gets none. Restart/restore: claude continues, codex starts New (`spawn::restart_mode`).
- `commands::slash::in_accounts` kept as a thin wrapper over `vr_core::private::is_private` (vr_core::private stays). Saved session files still load: old `account`/`session_id` keys are read past.
- Login-shell PATH probe moved from login.rs into `ai/spawn.rs`.

## For the N2 merge (main.rs / cli.rs)
- main.rs: login launcher branch -> `exit(0)` when argv0 file name starts with `vr-ide-login.`; `cli::ai_statusline(&args).is_some()` -> `exit(0)`; `cli::ai_codex_notify(&args).is_some()` -> `exit(0)`; `accounts::protect` call removed.
- cli.rs: removed `LoginLauncher`, `LauncherCall`, `login_launcher` and test `login_launcher_name_form`; consts/fns `AI_STATUSLINE_FLAG`, `ai_statusline`, `AI_CODEX_NOTIFY_FLAG`, `ai_codex_notify` and their tests are still there (N2 can drop them with the main.rs stubs).
- app.rs lost `history::configure`/`stray_warnings`; commands/terminal.rs lost the `login` field, `release_login_holds`, `without_stray_vars` (two tests removed from terminal_tests.rs).

## Snapshots
Deleted (listed above). Altered but NOT regenerated (N8): welcome_* (all, left column no longer reserves accounts rows), i18n_view welcome_*_vi_*, palette_* / render_palette_* / render_slash_* (`/ai` description and completions), ai_view `ai_panel*`, `ai_picker*`, `ai_hidden_notify_*`, `ai_empty`, `ai_exited`, `ai_picker_folder_step` (session 2 is now `aider`, rows without accounts/`del remove`), remote_ai picker frames.

## Tests to run at the gate
`cargo test -p vr-ide` (esp. i18n_tests::every_english_entry_is_used, place_audit_tests, session_tests, links_tests, ai_tests, roots_tests, ai_path_tests, ai_folder_tests, remote_ai_tests, completion_tests, private_guard_tests, welcome_tests, ai_view_tests, hook_roots), `cargo test -p vr-config`. i18n unused-key scan (script over en.toml) showed no unused non-cmd/slash key after the edit.

## Left for later (not in N3b)
- vr-config `ai_auto_switch`, `ai_auto_switch_prompt`, `ai_auto_clear*` fields/validation/tests/docs; README/docs mentions; retired keymap list.
- Dead-code warnings now in lib: `TermTab::hang_up`/`force_kill` (commands/terminal.rs), `time::to_utc`, `links::OPENER`, `places::test_set_live` (callers deleted).
- The strace child tests in remote_ai_tests (ignored, run by parents) assert an `ai-usage` access by the local start; they depend on the grant setting and are unverified.
- SEC-30 "typed" assertions in links_tests were removed (the flag went with switch.rs).

## Failure cases
- Old session file with `account`/`session_id`: test session_tests::a_session_file_with_team_tabs_and_views_still_loads (keys read past).
- Private folder still guarded without accounts.rs: test private_guard_tests, nested_add_tests, empty_workspace_tests, slash_tests (`vr_core::private::protect`).
- Server (SSH) session gets no local channel files: remote_ai_tests::remote_ai_sessions_get_no_workspace_grant.
- n-a: no new network/queue/ownership surface; the change only removes features.

## Self-review
Removal only; no new behaviour except restart_mode (codex New) and settings-file-only-with-grant. Compile-checked, not test-run. Risk: tests with layout assumptions (welcome, picker row counts, label text) may need adjustment at the gate.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| session settings/sweep code | usage.rs (git show HEAD) | moved into ai/channel.rs |
| login-shell PATH probe | login.rs | moved into ai/spawn.rs |
| private folder guard | vr_core::private | reused as is |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker" | pass | restart mode, grant-only settings file and default tool are chosen by code, no model decision added |
| USER-20 "Rust builds never run in parallel and never per task" | pass | one queued cargo check + one re-check after errors, both via run-heavy.sh, no tests/clippy/build |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | notes and code name none |
