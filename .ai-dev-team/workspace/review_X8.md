# Review X8 - Remove READ/EDIT mode

## Findings
[minor] crates/vr-ide/src/commands/explorer.rs:2083 - mention of the removed mode left in a comment (USER-22)
Scenario: "Tab moves the focus on, as in the reading editor (T21)" names the retired read-mode Tab.
Fix: reword to say only what the explorer's Tab does.

[minor] crates/vr-ide/src/dialog_tests.rs:1298 - doc comment still says "the read-mode built-ins show theirs" (USER-22)
Scenario: the test no longer has read-mode built-ins; only edit.indent `tab` is asserted.
Fix: drop that clause.

No blocker or major.

## Checks
- 16 deleted remote_lifecycle snapshots: no assert_snapshot / insta call in remote_lifecycle_tests.rs and no `remote_lifecycle_{connected,reconnecting,q_leave,q_not_same}` name anywhere in `git grep HEAD` (rs files): orphans, deletion correct.
- Changed snapshots: 139 modified (not 36; the dev list is partial). All 139 -/+ pairs differ only by the READ/EDIT/ĐỌC/SỬA badge removal on the status row (plus one `assertion_line` metadata line); nothing else changed.
- Keys: ctrl+i / escape were [editor] read-mode bindings only; space space, space hint, editor Tab focus cycle and Esc selection collapse were read-mode built-ins (diff shows them removed from handle_read_key-style code). ctrl+p -> file.goto is still in KEYSET_V2 (app_tests.rs:743); focus.cycle stays a palette command (place_table, explorer.rs:121, dialog_tests asserts no key). Explorer space space unchanged.
- OS/non-UTF-8 read-only: doc.read_only still drives editable_doc refusal + warning (app.rs:1063), find replace refusal (find.rs:474), status `[read-only]` flag (status_bar.rs:252); snapshot render_notice_and_read_only_status kept.
- Old session files: TabState and Session have no deny_unknown_fields (grep zero hits), so a stale `edit` key is ignored; restore path no longer reads it. No crash path. D-UX4-10 accepts no test.
- Docs/keymap: keymap.toml, docs/keymap.md, usage.md, commands.md, troubleshooting.md, README consistent; the keymap table matches the toml (edit_mode/read_mode rows gone, ctrl+i dropped from the --tui list, 3 keys count correct). Docs wording plain and short.
- Grep of crates/docs/README for read mode, edit mode, mode_read/mode_edit, ĐỌC/SỬA, space_hint, edit_seen, `.edit`: only the two minors above. mode_term kept (terminal badge).
- Status bar: one-cell margin replaces badge; width tiers unaffected.

## Files read
git diff HEAD for keymap.toml, docs/*, README.md, session.rs, status_bar.rs, commands/edit.rs, ui/mod.rs, ui/terminal_view.rs, app.rs (key parts); snapshot diffs; dialog_tests.rs:1292-1335; app.rs:1055-1100; 04_dev_X8.md.

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| USER-22 | fail (minor) | two leftover comments naming the removed mode: explorer.rs:2083, dialog_tests.rs:1298; code, i18n, docs, keymap otherwise zero hits |
| USER-25 | pass | docs lines short, plain, no decision IDs |
| USER-5 | pass | keymap.toml has one key per command; ctrl+i/escape bindings removed, no fallback added; KEYSET_V2 test |
| GOLDEN-1 | pass | 139 snapshot changes all explained: status-row badge removed; 16 deletions orphans |
| BASE correctness | pass | no reader of removed field; read_only refusals intact; old session file loads |

CHANGES_REQUESTED X8
