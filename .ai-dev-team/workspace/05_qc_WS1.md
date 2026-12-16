# QC WS1 (Verify mode)

Branch team/ws1 (ce728fbb + 1cce4faa on 95e8819b); worktree clean (Quick pass 1 is committed).

## Checks
| What | Command / evidence | Result |
|---|---|---|
| Related tests | `run-heavy.sh cargo test -p vr-ide -- welcome workspace explorer` (log: qa-artifacts/WS1-qc/test.log) | pass: 309 lib + 3 integration, 0 failed |
| Removed names (USER-22) | grep whole worktree (excl. target/.git/.ai-dev-team) for explorer_ws, WsHeader, WsAddRow, ws.section/add_row/menu_, missing_marker, explorer.add_one, save_current, SaveWorkspace, WORKSPACE_FILE, save_workspace, Remove from list, ws.saved/forgotten/save_ | pass: zero hits (only the new welcome label "WORKSPACES", RECENT_WORKSPACES* constants, MAX_WORKSPACE_FILE, all current) |
| Keys/docs | docs/keymap.md and keymaps: only `search.workspace_folder` / `replace_workspace_folder` (unrelated); no removed key | pass |
| docs/usage.md | diff read: "Recent workspaces" section, short lines, no IDs; no-folder lines point to `+ Add workspace` | pass |
| i18n | en/vi in step: section_workspaces, missing, no_folder, missing_open; vi `+ Không gian làm việc` matches add_workspace label | pass |
| Explorer has no section | test `the_welcome_lists_..._marked` asserts explorer rows have no ssh rows; `the_workspace_commands_are_gone` green | pass |
| Open one marked, not clickable; click opens; missing one marked and opens nothing; already-open add gives Info notice | tests in workspace_ui_tests.rs (all green in the run) | pass |
| `+ Add workspace` only with no folder | actions() unchanged from master (D-UX4-9); diff has no new path showing it | pass |
| Render 80x24 / 120x40, en + vi | scratch copy with a render test (qa-artifacts/WS1-qc/src, output welcome_{En,Vi}_{80x24,120x40}.txt): list of 8 incl. a 100-char path, a missing one, a 2-folder one | pass, see below |

Render at 80x24 (en):
```
 WORKSPACES  +4 more
 ● api  /tmp/.../api
   web  /tmp/.../web
   backend-api-gateway  …ly_nested_directory/services/backend-api-gateway
   gone (missing)  /tmp/.../gone
```
120x40 shows 5 lines and `+3 more` (`short, web  2 folders`). vi: `KHÔNG GIAN LÀM VIỆC  +4 mục khác`, `gone (không còn)`, `2 thư mục`. Long path is cut from the left with `…` and never overflows or wraps; the name stays whole; the single accent is the `●`. Density is nvim-like, one line per workspace, no extra chrome. The section drops lines first when the screen is short (RECENT files / SYSTEM keep their room).

## Findings
1. LOW (EASE) ui/welcome.rs `workspace_rows`, app.rs click handling: the list is mouse-only. The brief asks for keyboard access too; the developer notes say welcome rows (recent files, Add button) have no keys in master either, and USER-5 forbids fallback keys, so a new key needs a leader decision. Not a regression.
2. LOW (EASE) ui/welcome.rs: with more than 5 recent workspaces (list max is 10) the rest only show as `+N more` and cannot be reached from the screen. Same cause as 1; decide together.
No other findings. No snapshots changed (GOLDEN-1: no changed snapshot to explain; new behaviour is covered by assertions in tests).

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| USER-22 | pass | grep zero hits across code, tests, i18n, docs; keymap has no removed key |
| USER-25 | pass | docs/usage.md section is plain, one line per feature, no IDs |
| USER-5 | pass | no key added or removed; no fallback key (see finding 1) |
| REAL | pass | real names and dim paths, `(missing)` marker, no placeholder text |
| EASE | pass with notes | already-open add is an info notice, plain wording; findings 1 and 2 |
| GOLDEN-1 | pass | 0 snapshots changed |
| design_taste | pass | one accent mark, dim paths, calm density |
| BASE-50 | pass | no file added to the project tree; scratch copy under qa-artifacts/WS1-qc |

QC_PASS WS1
