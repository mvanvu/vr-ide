# Review WS2

No blocker or major found.

[minor] crates/vr-ide/src/commands/explorer.rs:956-969 (rebuild) - the cursor lands on the WORKSPACES header when no previous row exists (first rebuild with the sections already drawn, or a row that vanishes at index 0)
Scenario: explorer focused, cursor on the header, N / F2 / paste -> the warning "on a section row" and nothing happens, where before the cursor sat on the root. Normal start-up keeps the root because the cursor key is the root path before the section appears.
Fix: optional; when `keep` is None, start the cursor on the first non-section row if there is one.

Checked, no defect:
- Cursor kept by (place, header, path); the "ws-header"/"ws-add" rows are NUL-marked, so file commands refuse them (usable()).
- Collapsing the only root: the row stays and Right/Enter expands it, so there is no dead end. Left on a root with no parent row falls through safely.
- Git tints: the root rows are the same Row model (ssh None), covered by the new git test.
- Start-up A11: show_section is now called before the cursor search, so the SSH header exists; the fallback of 0 is harmless.
- hint_rows is gone from code, tests and ui. `welcome.no_folder` is still used legitimately (welcome, status bar, the explorer without a state folder).
- Snapshots: the 116 changed ones are only the explorer column (WORKSPACES header row added, SSH rows and menus moved down one line); the tab bar and terminal columns right of the separator are unchanged in the samples compared (s2_enter_menu, ssh_strip, s1h_menu). The 8 new ones show header, root and tree.

## Files read
git show 92a68a70 (all non-snap files), explorer.rs (rebuild, own_rows, usable, new_file, activate), app_workspace.rs add_workspace_action, ui/explorer.rs, session.rs, workspaces_section_tests.rs (headers), snap samples.

## Rule check
| rule | verdict | evidence |
|---|---|---|
| REAL | pass | header uses the shared section_header; the add row is dim text; calm graphite |
| EASE | pass | one add action in the header and the add row, same as SSH; the tree folds like a connection |
| GOLDEN | pass | 116 changed and 8 new snapshots differ only in the explorer column / menu offsets |
| USER-5 | pass | no new key bindings |
| USER-13 | pass | Enter/click/menu action is chosen by the row kind in code |
| USER-21 | pass | no foreign names in the diff |
| USER-22 | pass | no hint_rows leftovers in code, tests, i18n or docs |
| USER-25 | pass | docs/usage.md: two plain one-line bullets, no IDs |
| design_taste | pass | one extra header line, no new colour |

APPROVED WS2

## Re-check QP1
Diff b917d902 (explorer.rs, workspaces_section_tests.rs) read with the context of `rebuild`, `ssh_row`, `ensure_loaded`.

Original finding (cursor on WORKSPACES header after ctrl+e / empty rows fallback): closed.

Findings:
[minor] crates/vr-ide/src/commands/explorer.rs:968 - cursor on a vanished SSH-section row jumps to the workspace root
Scenario: folder open, cursor on an SSH connection/status row; that row disappears (connection removed or status line gone) and the clamped old index lands on another SSH row -> `leave_section_row` sends the cursor to the top (workspace root) instead of the neighbouring SSH row.
Fix: optional: call `leave_section_row` only when `keep` was None (no previous row at all, i.e. empty rows / first load), not when a kept row merely vanished.

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| Original finding closed | pass | `rebuild` and `ensure_loaded` call `leave_section_row`; both new tests assert `ssh.is_none()` and the root row index |
| Previous row kept | pass | the call is under `kept.is_none()`; a found row is never moved |
| Deliberate header cursor | pass | `ssh_row` paths are unique NUL-marked ids, so a cursor on the header/add row is found by identity (kept = Some) and not moved by later rebuilds; `ensure_loaded` returns early once `loaded` is set, so its call runs only at first load |
| No folder open | pass | `roots.is_empty()` returns early; unchanged |
| SSH section rows / remote roots | pass | own rows have `ssh: None`, so remote roots count as folder rows; SSH rows are only left when the cursor falls back (see minor) |
| NUL-marked rows / index 0 fallback | pass | the first non-section row is searched; if none exists the cursor is left unchanged, no panic (`get` / `is_none_or`) |
| Tests fail without the fix | pass | developer's red proof (restored 92a68a70: both failed); logic confirms: rows cleared -> old 0 -> header |
| BASE-9 | pass | no new failure path; only bounded `get` and `position` |
| GOLDEN | pass | diff touches 2 files, no snapshot files; developer notes "Snapshots changed: none" |
| USER-22 | pass | no stub, retired-name list or mention added |
| USER-21 | pass | no other project, host or account named |
| design_taste | n-a | |
| D-UX4-23 | pass | section built like SSH; same row kinds, no new path |

APPROVED
