# Review EK (3e4e139 over team/ws2b d1caaf9)

Tools available: Read, Write, Bash (read-only git/grep), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-config/tests/config.rs:21,315-324 — second KEYSET_V2 table not updated; `defaults_load_without_user_file` fails
Scenario: the diff adds `[explorer] ctrl+shift+s` and `ctrl+shift+r` to the default keymap and only extends `vr-ide/src/app_tests.rs` KEYSET_V2. The vr-config test has its own copy of the table (explorer rows at lines 88-93, no search_folder/replace_folder) and asserts "Nothing is bound that the table does not list" over `km.bindings()`. The two new default bindings are unlisted, so the test fails. Not run (USER-20), but the reading is unambiguous.
Fix: add `("explorer", "ctrl+shift+s", "explorer.search_folder")` and `("explorer", "ctrl+shift+r", "explorer.replace_folder")` after line 93 of vr-config/tests/config.rs.

[minor] crates/vr-ide/src/commands/palette.rs:470 — scoped Go to File gives no sign of its scope
Scenario: `space space` on `src` opens the same palette as ctrl+p; the user cannot tell the list is limited to `src`, and an empty result reads "no files" rather than "none under src". Fix: show the folder in the placeholder/title or the empty text.

## Checked, no defect
- Precedence: terminal/AI handlers run first; the explorer branch runs only when focus == Explorer; the editor context keeps `file.save_as` / `search.replace_workspace_folder`; globals still run in the explorer for every other key (`binds("explorer", k)` filter in the keyset test).
- `space space`: needs empty modifiers and no explorer binding of space; dialog (rename/new) and the explorer menu are handled before the explorer branch, so they never see it; the pending flag is cleared on a dialog/menu/focus change, on paste and on mouse; any other key in the explorer takes (clears) it; a single space still does nothing.
- query_in: `Path::starts_with` compares components, so `src` does not match `srcx/` (test covers it); the root gives an empty prefix; multi-root gives `name/rest`; workspace roots are canonicalized (workspace.rs:688) and `scoped_folder` canonicalizes the folder, so strip_prefix agrees. Remote: the active place follows the cursor row and the index is built from that place's roots, so the server path matches.
- Palette: `files_folder` lives on the `Palette`, which `close` takes and `open` recreates with `None`; ctrl+p after a scoped palette is unscoped (test covers it). No mode switch inside the palette keeps it stale.
- `explorer.goto_file` does not collide with `file.goto`; place_table, en/vi i18n and docs updated.

## Files read
keymap.toml read; file_index.rs read; app.rs read; app_tests.rs read; commands/explorer.rs read; commands/palette.rs read; explorer_menu_tests.rs read; i18n en/vi read; place_table.rs read; docs/keymap.md read.

## Rule check EK
| Rule | Result | Note |
|---|---|---|
| BASE-16 (reuse) | pass | reuses search_folder/replace_folder, open_folder_at, palette Files mode, FileIndex::query |
| BASE-19 (notes) | pass | 04_dev_EK.md present with Rule compliance |
| BASE-24 | pass | one commit on the task branch, as briefed |
| BASE-50 | pass | no stray files in the diff |
| AC-E1 | fail | behavior is right, but the vr-config default-keyset test breaks (finding 1) |
| USER-5 | pass | one key per command, goto_file has no key and is reached through f1, explorer keys named by the user bound as named |
| USER-13 | pass | scope chosen by code |

CHANGES EK — 0 blocker, 1 major, 1 minor

## Re-check (fix round 1)
Diff read: 7490645 (vr-config/tests/config.rs, en/vi i18n, ui/palette.rs).
- Major fixed: both explorer rows are in the vr-config KEYSET_V2, so the "nothing unlisted" and one-key-per-command checks hold. The KNOWN list now has explorer.search_folder, explorer.replace_folder and explorer.goto_file, which `km.validate(KNOWN)` (config.rs:442) needs for the new default bindings.
- Minor fixed: the scoped palette title is "Go to File in {folder}", using the folder's last component (the full path for a root), passed through `safe_text::sanitize`. The key exists in en and vi, and `i18n::tf` takes the args as written. The unscoped title is unchanged.
- No new defect found.

APPROVED EK — 0 blocker, 0 major, 0 minor
