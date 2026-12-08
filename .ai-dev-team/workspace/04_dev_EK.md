# EK — explorer keys (worktree ws2-ek)

## Changes
- crates/vr-config/defaults/keymap.toml: [explorer] ctrl+shift+s = explorer.search_folder, ctrl+shift+r = explorer.replace_folder (global keys unchanged; explorer context wins only while it has focus); header note on explorer `space space`.
- crates/vr-ide/src/commands/explorer.rs: scope_folder_under_cursor (folder, or a file row's parent) used by Search/Replace in Folder; new command explorer.goto_file (title "Explorer: Go to File in Folder").
- crates/vr-ide/src/app.rs: built-in `space space` in the explorer (explorer_space_pending; a single space does nothing as before; a keymap-bound space wins).
- crates/vr-ide/src/commands/palette.rs: Palette.files_folder, open_files_in; file_items filters by folder.
- crates/vr-fs/src/file_index.rs: shown_prefix, query_in (query delegates).
- place_table.rs, i18n en/vi (explorer.goto_file), docs/keymap.md.
- Tests: explorer_menu_tests.rs (7 EK tests), app_tests.rs KEYSET_V2, vr-fs query_in test.

## Reuse
| Reused | For |
|---|---|
| explorer.search_folder / replace_folder, open_folder_at | ctrl+shift+s / r |
| palette open_files / FileIndex::query | Go to File in folder |

## Decisions
- Reused existing explorer commands (menu "Search in Folder") rather than new ones; file rows fall back to the parent (menu still hides them on files).
- `space space` built in like the editor's (keys are single in keymap); f1 palette reaches all three.

## Commands (USER-20: no tests run)
`cargo check --workspace --all-targets` (run-heavy): Finished, 0 warnings/errors. Tests written, not run (batch mode). Target dir deleted.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-16 | pass | Reuse table: explorer.search_folder/replace_folder, palette open_files, FileIndex::query |
| BASE-19 | pass | this notes file |
| BASE-24 | pass | nothing staged or committed |
| COST-9 | pass | nothing left running; check target dir deleted |
| USER-5 "vr-ide's own window is the reference for keys; one key per command, no fallback keys; keys the user names are bound as named; --tui reaches keys its terminal cannot send through f1 (command palette), never an extra key" | pass | keymap.toml [explorer] ctrl+shift+s / ctrl+shift+r one key each; explorer.goto_file has no extra key; test explorer_keys_resolve_to_the_folder_commands_and_the_editor_keeps_save_as; KEYSET_V2 |
| USER-13 "vr-ide code is the primary decision maker" | pass | scope folder chosen by code (scope_folder_under_cursor), no model involved |
| USER-20 "batch mode: no cargo test/clippy; one compile check at the end" | pass | one cargo check --workspace --all-targets: Finished, 0 warnings, tests not run |
| AC-E1 | pass | (D-WS2-12) tests ctrl_shift_s_in_the_explorer_..., ctrl_shift_r_in_the_explorer_..., space_space_in_the_explorer_... (written, not run) |

n-a: BASE-1, BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-10, BASE-11, BASE-12, BASE-13, BASE-14, BASE-15, BASE-17, BASE-18, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55 (not exercised by this key-binding change)
n-a: COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39 (not exercised; no heavy runs beyond the single check)

## Fix round 1
- MAJOR: crates/vr-config/tests/config.rs: KEYSET_V2 got the two explorer entries (ctrl+shift+s / ctrl+shift+r); KNOWN got explorer.search_folder, explorer.replace_folder, explorer.goto_file (bound commands are validated against it). Other copies of the keyset table: grep of `explorer.paste` found only app_tests.rs and config.rs.
- minor: the scoped Go to File palette title shows the folder ("Go to File in <folder>", sanitized folder name): ui/palette.rs, i18n palette.title_files_in (en, vi).
- One `cargo check --workspace --all-targets`: Finished, 0 warnings/errors; target dir deleted. Tests not run.
