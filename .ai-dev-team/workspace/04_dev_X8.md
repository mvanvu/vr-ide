# X8 — Remove READ/EDIT mode (worktree .worktrees/x8, branch team/x8 from team/ux4)

## Result
Every editor tab is always editable. No mode state, toggle command or key, status badge, hint, mode colours, session field, i18n keys, docs lines or mode tests remain.

## Files changed
Code: crates/vr-ide/src/app.rs (View.edit, edit_mode, enter_edit_mode, enter_read_mode, read_mode_hint, read_mode_key, wants_bar_cursor, palette_dismissed, refocus_editor_in_read_mode, editor_seen, space_pending, SPACE_HINT removed; `sync_mode` became `sync_place`, which only keeps the active place), app_workspace.rs, place_jobs.rs, place_table.rs, event_loop.rs (cursor is always a bar), session.rs (TabState.edit, Keeper.edit_seen, remember_edit_mode removed; an old file with the field loads because serde ignores unknown keys), commands/{edit,find,palette,explorer,dialog,search,slash}.rs, ui/status_bar.rs (badge gone, one cell margin before the path), ui/mod.rs, theme.rs, theme/palette.rs (mode_read, mode_edit, READ, EDIT removed; mode_term kept), i18n/en.toml + vi.toml (status.mode_*, editor.edit_mode, editor.read_mode, app.space_hint, app.read_mode_hint), crates/vr-config/defaults/keymap.toml.
Docs: README.md, docs/usage.md, docs/keymap.md, docs/commands.md, docs/troubleshooting.md.
Deleted: crates/vr-ide/src/mode_tests.rs (+ `mod mode_tests;` in lib.rs); 16 orphan snapshots vr_ide__remote_lifecycle_tests__remote_lifecycle_{connected,reconnecting,q_leave,q_not_same}_{en,vi}_{80x24,120x40}.snap (no test produced them; they carried READ/ĐỌC).
Tests edited: app_tests, blame_column_tests, config_reload_tests, context_keys_tests, dialog_tests, explorer_tests, find_tests, git_tests, i18n_tests, nested_add_tests, place_tests, remote_connect_tests, remote_git_tests, search_tests, session_tests, slash_tests, slash2_tests, syntax_tests, terminal_tests, window_frontend_tests, workspace_tests, ui/tests/{preview,i18n_view_tests}.rs, tests/ssh_e2e.rs, crates/vr-config/tests/config.rs, crates/vr-window/src/input/key/tests.rs. Removed tests: the read-mode/edit-mode ones in context_keys_tests (space space, ctrl+i, legacy tab, hint), session_tests (3 edit-mode-kept tests), syntax_tests read_mode_and_edit_mode_draw_the_same_colours; text_commands_need_edit_mode_and_a_file became text_commands_need_a_file; theme test mode_badges_have_distinct_colours became the_term_badge_has_its_own_colours.

## Read-mode-only keys removed
- `ctrl+i` (editor.edit_mode) and `escape` (editor.read_mode) bindings and both commands.
- Editor `space` then `space` (Go to File), `space` then another key (hint): space now types. Go to File stays on `ctrl+p`.
- Editor `tab` as focus.cycle: tab now only indents (shift+tab outdents). focus.cycle has no key (palette only); the explorer's `space space` is unchanged.
- Esc in the editor no longer collapses the selection or leaves a mode; it still dismisses notices, closes the find box and the palette.

## Refusals kept on their own reason
editable_doc refuses only for `doc.read_only` (non-UTF-8, generated `/keys` tab) with the existing read-only warning; find's in-file replace row is refused for read-only docs with the same warning (`replace_allowed`). OS read-only label `[read-only]`, changed/deleted-on-disk labels, search and find behaviour untouched.

## Decisions
D? (X8): status bar keeps a one-cell left margin where the badge was, so the path does not touch the edge.
D? (X8): no test of an old session file carrying the removed field (USER-22: no mention of the retired name); serde's unknown-field skip is what makes it load.

## Tests
`cargo test --workspace --lib` and `-p vr-config -p vr-window`: all ok (vr-ide lib 1827 passed, 0 failed, 12 ignored). `cargo test -p vr-ide` earlier: lib 1827 ok; the integration binary ssh_e2e failed 6 tests that need a real sshd (vr-remote/tests/common/mod.rs:85, environment, not-run); the remaining integration tests passed. Log: qa-artifacts/X8/test2.log, test3.log.
Red proof: removal task; the previous run (qa-artifacts/X8/test.log) failed tests on the old assertions/snapshots until updated.

## Snapshots changed
139 snapshots changed plus 16 orphan deletions (the reviewer count). Only the status row lost its READ/EDIT/ĐỌC badge (verified: every changed line is a status-bar line). In crates/vr-ide/src/snapshots: blame_column_tests render_blame_column_120x40, completion_tests palette_tab_prefix_80x24, explorer_tests ssh_sections_120x40 and the ssh_snapshots ssh_s1_busy, s1ab_mixed, s1c_empty, s1e_reconnecting, s1f_folder_error, s1g_restored, s1h_menu_offline_kept, s1i_mismatch_password, s1k_link, s2_cursor_on_header (en_80x24), find_tests render_replace_dialog_80x24, git_tests render_git_gutter_status_and_blame_120x40, terminal_tests render_close_terminal_dialog_80x24, workspace_ui_tests render_multi_root_explorer_120x40. In crates/vr-ide/src/ui/snapshots: render_confirm_dialog, render_explorer, render_explorer_menu, render_explorer_narrow, render_file_with_selection, render_find_bar, render_find_box_empty, render_long_line_horizontal_scroll, render_notice_and_read_only_status, render_palette, render_replace_preview, render_search_panel, render_tabs_long_place_tag, render_tabs_modified, render_wide_chars. Stray .snap.new files deleted.

## USER-22 grep (crates docs README.md), zero hits
`Mode::Read`, `mode_read`, `mode_edit`, `[Rr]ead mode`, `[Ee]dit mode`, `toggle_edit`, `ctrl\+i\b`, `edit_mode`, `read_mode`, `enter_edit`, `enter_read`, `space_hint`, `read_mode_hint`, `D145`, `status\.mode`, `mode_tests`, `ctrl_i`, `Enter Edit`, `ĐỌC`, `SỬA`: 0 hits each. `\bREAD\b`/`\bEDIT\b`: only an unrelated test constant `EDIT` in vr-remote/tests/e2e_drop.rs. `space space` remains only for the explorer's own built-in key.

## Self-review
Design taste: badge removed, one-cell margin only.
Checked that sync_place keeps note_active_place on every input/watch event (place tests pass); status bar width tiers still pick the right detail; palette/find/dialog focus returns no longer depend on a mode. Risk: users used to Tab cycling focus from the editor now get an indent; focus moves with the explorer/terminal keys.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-24 | pass | no git add/rm/stash/checkout used; files removed with plain rm |
| BASE-38 | pass | rustfmt run only on changed .rs files |
| BASE-14 | pass | cargo runs were background tasks, read once after completion |
| COST-5 | pass | no background process left running |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | docs/keymap.md table updated; app_tests default_keymap_obeys_user_5 ok |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | no model involvement; sync_place stays code-driven |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no such names added |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | grep list in the USER-22 section above, 0 hits |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | docs/keymap.md "Editing" section is two short sentences |
| REAL-1 | n-a | removal task |
| GOLDEN-1 | n-a | removal task |

n-a: BASE-1..BASE-13, BASE-15..BASE-23, BASE-25..BASE-54 except those above (no dependency, commit, or environment change in this task) · COST-1..COST-4, COST-6..COST-31 (no audit, no extra tooling) · REAL and GOLDEN rules (removal of a mode, no new screen)
DONE X8

## Quick pass 1
- crates/vr-ide/src/commands/explorer.rs: Tab comment now says only what the explorer's Tab does.
- crates/vr-ide/src/dialog_tests.rs: dropped the "read-mode built-ins" clause from the doc comment.
- Grep for read-mode wording outside team notes: 0 hits.
- Snapshot count corrected: 139 changed snapshots plus 16 orphan deletions.
- `cargo check -p vr-ide --all-targets`: finished clean.
