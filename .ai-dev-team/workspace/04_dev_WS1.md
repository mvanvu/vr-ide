# WS1 — Workspaces leave the Explorer and are listed on the welcome screen

Worktree `/home/vu-dev/DEV/vr-ide/.worktrees/ws1` (branch `team/ws1` from `team/ux4`, base 95e8819). Not committed.

## What changed
- Removed the Explorer WORKSPACES section: `crates/vr-ide/src/commands/explorer_ws.rs` deleted; `SshRowKind::{WsHeader, WsAddRow, Workspace, is_ws}`, `Explorer::{ws, ws_sync, set_ws, push_ws_rows}`, the section drawing in `ui/explorer.rs` (`ws_row`, `fit_detail`), the row menu (Open / Save current as… / Remove from list), the `SaveWorkspace` dialog action, `place_table::WORKSPACE_FILE` and its i18n, and the i18n keys `ws.section/add_row/section_folders/menu_*/save_*/changed_on_disk/saved/forgotten/missing_marker`, `explorer.add_one`.
- Kept the root-folder menu (Add Folder to Workspace… / Remove Folder from Workspace): now `MenuAction::{AddRoot, RemoveRoot}` and `remove_root` in `commands/explorer_menu.rs`.
- New `crates/vr-ide/src/commands/welcome_ws.rs`: the recent-workspaces view (`WsView`, `WsEntry`), the off-thread missing check (`WsSync`, `sync`), and `open(app, &RecentWorkspace)` for a click (carries the entry, finds it in the drawn list; the open one only gives the "already open" notice; a missing one is looked at again off-thread). State lives on `App` (`ws_list`, `ws_sync`); `App::tick` calls `welcome_ws::sync`.
- `ui/welcome.rs`: WORKSPACES block between START and RECENT: `● name  path` (accent `●`, open one bold and not clickable), path dim and cut from the left, missing one dim with `(missing)`, up to 5 lines and `+N more` on the label, only as many as the room allows. `WelcomeHit::Workspace(RecentWorkspace)` (the hit enum is no longer `Copy`). Click in `app.rs`. Keyboard: welcome rows have no keys in master (recent files and the Add button are click-only), so the same.
- `app_workspace.rs`: `report_add_failure`: adding a folder that is already a root shows an info notice and changes nothing (was an error notice); other refusals stay errors.
- `app.rs` `NO_FOLDER` + `app.no_folder` (en, vi) point to the welcome button instead of the removed `+`.
- `docs/usage.md`: the WORKSPACES section replaced by "Recent workspaces" (welcome); starting-without-a-folder lines updated.
- i18n: new `welcome.section_workspaces`, `welcome.missing` (en + vi); `ws.section_folders` replaced by the existing `welcome.folders`; `ws.missing_open` no longer says "remove it from the list".

## Decisions
- D? (WS1): Save-as and Remove-from-list were part of the section's menu, so they went with it. `App::save_workspace` stays as model code with its own tests (`workspace_tests`, `slash_tests::open_entry_reads_a_saved_workspace_file`, `saving_the_workspace_replaces_its_folder_only_entry`); nothing in the UI reaches it now.
- D? (WS1): explorer no-folder hint keeps its two lines (second blank) so no explorer snapshot changes.
- D? (WS1): the welcome Add button stays only for a window without a folder (master's behaviour).

## Tests
Added (`workspace_ui_tests.rs`): `the_welcome_lists_the_recent_workspaces_with_the_open_one_marked`, `a_long_recent_workspace_list_is_cut_with_a_count`, `a_missing_recent_workspace_is_marked_and_does_not_open`, `a_click_on_a_recent_workspace_line_opens_it`, `a_click_after_the_list_changed_opens_the_drawn_entry_or_nothing`, `adding_a_folder_that_is_already_open_only_shows_a_notice`; kept/adapted `the_root_menu_adds_a_folder_through_the_picker`, `the_workspace_commands_are_gone`, `an_empty_explorer_shows_only_the_no_folder_hint`. Adapted in `slash_tests.rs` (open/sync/missing/recheck tests now on `welcome_ws`), `place_tests.rs`, `place_audit_tests.rs`, `picker_add_refuses_late_as_it_does_in_time` (Info). Removed: the section's row/menu/save-prompt tests and `save_current_*` tests.
Red proof: `picker_add_refuses_late_as_it_does_in_time` failed with Info vs Error before the expectation was updated for the new notice; the removed-section tests have no counterpart to turn red (the code they covered is gone).
Run: `cargo check --workspace --all-targets` clean (no warnings); `cargo test -p vr-ide -- welcome explorer workspace session place i18n nested slash recent empty`: 663 passed, 0 failed (lib), the other test binaries ok.
Snapshots changed: none (no welcome/explorer snapshot is altered; recent list is empty in the existing welcome snapshots).

## USER-22 grep (whole repo, excluding target/.git/.ai-dev-team)
`explorer_ws|WsHeader|WsAddRow|WsAction|WORKSPACES section|ws.menu_|ws.section|ws.add_row|missing_marker|add_one|save_current|Save current|SaveWorkspace|WORKSPACE_FILE|push_ws_rows|set_ws|Remove from list|SshRowKind::Workspace|is_ws` — zero hits (only unrelated `vr-server add_one`, `MAX_WORKSPACE_FILE`).

## Self-review
- Click carries the entry, not an index; a vanished entry opens nothing (test).
- No removed command stays in `keymap.toml` / `docs/keymap.md` (none was bound to the section; `the_workspace_commands_are_gone` green).
- Draw reads only `app.ws_list` (filled by the tick); no file-system access in render.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to explorer/welcome/workspace code, i18n, docs/usage.md, tests |
| BASE-6 | pass | comments describe what code does; no history |
| BASE-14 | pass | cargo runs were background tasks, no polling loops |
| BASE-38 | pass | rustfmt run only on the changed files |
| BASE-51 | pass | no mutation experiments |
| BASE-54 | pass | build output only in `$TEAM_WS/qa-artifacts/WS1/` |
| COST-5 | pass | nothing left running |
| COST-15 | pass | no snapshot regenerated; none changed |
| REAL-4 | pass | list shows real recent entries, name + dim path, no placeholder text |
| EASE-5 | pass | already-open folder gives a plain info notice, not an error |
| GOLDEN-1 | pass | tests `a_click_after_the_list_changed_opens_the_drawn_entry_or_nothing`, `adding_a_folder_that_is_already_open_only_shows_a_notice` |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys" | pass | no key added or removed; welcome rows are click-only like master's |
| USER-13 "vr-ide code makes every decision it can" | pass | `welcome_ws::open` picks open / notice / recheck from state |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | only generic names (api, web) in tests and docs |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | grep above: zero hits |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | `docs/usage.md` "Recent workspaces" |

n-a: design_taste (nothing beyond the one accent mark; see REAL-4 row) · BASE-2, BASE-3, BASE-4, BASE-5, BASE-7, BASE-8, BASE-9 (no dependency, data or contract change) · BASE-24, BASE-34, BASE-35 (no git, network or UA use) · COST-6, COST-26, COST-31 (no audit, no long context) · REAL-2, REAL-10, REAL-11, REAL-13 (no new asset or copy beyond the two catalog lines) · all other BASE/COST/REAL/EASE/GOLDEN IDs not listed (not exercised by this task).

DONE WS1

## Quick pass 1
Removed `App::save_workspace` (app_workspace.rs) and what only it used: `Workspace::set_file_with_version` (workspace.rs), i18n key `ws.not_written` (en, vi), its imports. Tests removed: `save_workspace_round_trips_and_never_overwrites_an_unseen_version`, `saving_a_workspace_through_a_linked_folder_keeps_relative_roots`, `saving_the_workspace_replaces_its_folder_only_entry`; the save check dropped from `a_root_with_a_non_utf8_name_is_refused_for_folders_and_lists` (renamed). `open_entry_reads_a_saved_workspace_file` now writes the file with `to_toml`. `place_audit_tests.rs` marked count for `app_workspace.rs` local 7 -> 1. Welcome "+ Add workspace" unchanged (only with no folder open).
Run: `cargo check --workspace --all-targets` clean, no warnings; `cargo test -p vr-ide -- welcome explorer workspace session place i18n nested slash recent empty`: 660 passed, 0 failed.
USER-22 grep (`save_workspace|set_file_with_version|ws.not_written|saving_a_workspace|save_workspace_round`): zero hits. Nothing left running.
Commit: not made; the BASE-24 guard refuses `git add` for the developer. Files are changed in the worktree for the leader to stage: crates/vr-ide/src/{app_workspace,workspace,workspace_tests,workspace_ui_tests,slash_tests,place_audit_tests}.rs, crates/vr-ide/src/i18n/{en,vi}.toml.
