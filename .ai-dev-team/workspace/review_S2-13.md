# Review S2-13 (6033af51 vs 6149217b) — reviewer

Tools available: Read, Bash (read-only), Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/explorer_tests.rs:3310 — sanitise guard is asserted at a seam that cannot fail
Scenario: `name_and_host_are_sanitised_in_the_drawn_row` reads the drawn buffer and asserts only that ESC / U+202E are absent. ratatui's `set_stringn` drops control and zero-width graphemes itself, so the buffer never holds them, with or without `safe_text::sanitize(&c.name)` / `sanitize(&c.target())` in `ui/explorer.rs` `ssh_line` (Connection arm). Removing either call (SEC-S2-3 / UI spec truncation rule 4) leaves the test green (the dev's mutation result). A regression would then draw `la[2Jb` with the bidi char silently hidden, not the visible placeholder the spec requires.
Fix: assert the placeholder, not the absence. Keep the same row and require `text.contains("^[")` and `text.contains("<U+202E>")` for the name, and `text.contains("^[")` for the host (give the host its own bidi char so `<U+202E>` appears twice). Those strings only exist when `sanitize` ran, so the mutation turns it red. Do the same for the folder-error line: a `list_errors` reason containing ESC must draw `^[` (the sanitise is in `Explorer::expand`, which has no test today).

[minor] crates/vr-ide/src/explorer_tests.rs:3113 — `file_keys_do_nothing_on_ssh_rows` only covers Header, AddRow and an idle Connection row, and four commands
Scenario: Status, StoreError and FolderError rows, and a connected Connection row, have no check. A regression there would go unnoticed (all use `header = true` except the connected one).
Fix: loop over every `SshRowKind` present in a view with a busy/failed connection and a store-refused view, and add `explorer.copy`, `explorer.cut` and `explorer.open` to the command list.

## Checked, no finding
- plan() and status_forms() match the UI spec S1 table (click, Enter-highlight, item 1, forms and their order, invalid entry Connect dimmed). Store-refused view has no connections, no Add (`+` dimmed), so no Connect is offered.
- File keys: `usable()` refuses header rows first; shift-select drops SSH rows; `move_cursor` selection filter skips them.
- USER-22: grep over crates for `explorer.disconnected`, `reconnect_hint`, `reconnect_short`, `place_offline`, `on_header` returns nothing.
- Status line pick: `pick_status` width from `Span::width`, cut with `fit` only when no form fits; 17/37-cell forms have a test. Rendering at 80x24 / 160x48 / 60x24 is qc's measurement.
- SEC-S2-1: refused text is a fixed reason per `Refused` variant, never the file's words.

## Files read
crates/vr-ide/src/commands/explorer_ssh.rs; the ui/explorer.rs diff; commands/explorer.rs (expand, rebuild FolderError arm, usable, move_cursor); ui/safe_text.rs; explorer_tests.rs mod ssh_rows (sanitise, file keys, rows, Enter, click); 04_dev_S2-13.md; UI spec S1 table.

## Rule check S2-13
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | rows and states per S1 table |
| AC-6 | pass | `plan()` matches the table; no accept path |
| AC-7 | pass | Details/Retry/Edit by state |
| AC-10 | pass | add row, `+` dim when refused |
| SEC-S2-1 | pass | fixed store_refused texts, error row, no Add |
| SEC-S2-3 | fail | sanitise present in code, its test cannot catch removal (major above) |
| SEC-S2-25 | pass | file commands refused on SSH rows (coverage minor above) |
| USER-13 | pass | actions decided by `plan()`, no model |
| USER-22 | pass | grep clean |
| REAL | pass (code); render check is qc's | |
| EASE | pass | Enter highlights the main action; New Terminal on connected |

CHANGES_REQUESTED

## Re-check fix round 1 (637f21d3)
- Major (sanitise guard) fixed. `name_and_host_are_sanitised_in_the_drawn_row` now asserts the placeholders `a^[[b<U+202E>` (name) and `^[<U+202E>` (host), which exist only when `sanitize` ran. New `folder_error_reason_with_control_characters_is_drawn_visibly` asserts `a^[[2Jb<U+202E>` on the error row. The draw now sanitises the reason (idempotent over the already-visible text). Red proof is in the notes. `list_errors` is now `pub(crate)`, which is test-only widening and acceptable.
- Minor (file keys) fixed. The test covers every SSH row kind in idle, busy/failed, store-refused and live-with-folder-error views, plus copy, cut and open (no dialog, at most one notice, no SSH request).
- Connected Connection row excluded: I agree with the leader. It is the server root, and root rename and delete are refused by the existing `explorer.root_refused` rule.
- No new finding.

| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-3 | pass | placeholders asserted at name, host and folder-error reason |
| SEC-S2-25 | pass | file keys refused on every SSH row kind in 4 views |
| AC-1, 6, 7, 10 | pass | unchanged from the first round |
| SEC-S2-1 | pass | unchanged |
| USER-13, USER-22 | pass | unchanged |
| REAL, EASE | pass | unchanged; the render check is qc's |

APPROVED

## Re-check quick pass 1 (60b3f3cc)
Files read: the diff 62e83feb..60b3f3cc; explorer.rs (reveal_section, push_ssh_rows, cursor_place), places.rs (active_place), remote/mod.rs:330 caller.

1. explorer_ssh.rs is behaviour-neutral. Every `t(k)` became `i18n::t(lang, "same literal")`; the `store_refused_text` match now yields the same eight keys in the same arms. Vec order, `with`/`only` pieces and the rustfmt line breaks are unchanged. The i18n literal-key guard is met.
2. Rewritten tests keep their intent; no oracle is weakened.
   - place_tests: the spec removed the per-place `SSH: <target>` header. The SSH Header row is built with the window's own place (`own`, explorer.rs:996), so LOCAL is correct. The test would go red if the header carried a server place. The SSH-place cursor and LOCAL-row assertions are untouched, so the "cursor row decides the active place" intent still holds.
   - remote_connect (both): `show_connection` installs a connection row and calls the real `reveal_section`. In the long-tree test the SSH rows come after 60 local files at height 30, so `bob@h` shows only if reveal scrolled. It goes red if reveal_section stops scrolling or the AC-4 tree does not load. The no-folder test checks that the explorer shows the connection and the `src` child (AC-1). `src` is a server-tree child, not in the local dir, so it is not a false positive. The assertions are as strong as before, but they are now on the new row model.
3. Open point (the handover's call at remote/mod.rs:330 has no direct test): a test-coverage gap for S2-17/S2-18, not a defect now. With no owner feeding the view, that call finds no connection row and returns early, so no user can reach it. The real function is covered through `show_connection`. A change that deletes the handover call would still pass these tests, so S2-17/S2-18 must add one test that runs the connect through the owner and asserts the row is in view. This is a hand-off, not a finding for S2-13.

No findings.

| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | no-folder window shows the connection row and its folder after reveal |
| AC-4 | pass | long local tree: the connection row is scrolled into view; goes red without the reveal |
| i18n literal-key guard | pass | all keys literal; same keys and order |
| USER-22 | pass | no retired-name list or stub; the comments name the current model only |

APPROVED
