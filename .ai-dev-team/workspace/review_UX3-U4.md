# Review UX3-U4 (commit ceda0de, worktree .worktrees/u4)

## Findings
[minor] crates/vr-ide/src/commands/explorer_menu.rs:open_ws / explorer_ws.rs:run (Open(i), Forget(i)) — menu items carry a list index, not the entry
Scenario: the WORKSPACES menu of row 2 is open, and an async add/open job finishes in the same moment (`remember_workspace` moves the open workspace to the front of the recent list, `sync` rebuilds `ws.entries`) → the user presses Enter on "Remove from List" / "Open" and it acts on whatever entry now sits at index 2. Forget only edits the list (no disk data lost) but removes the wrong entry.
Fix: carry the `RecentWorkspace` (or look the entry up by `same()`) in `WsAction::Open/Forget`, and ignore the action when it is gone.

[minor] crates/vr-ide/src/ui/welcome.rs:workspace_rows — with a one-row block and more than one listed workspace, the rest is not announced
Scenario: calendar page forces `place(…, 1)` and 4 workspaces are saved → one workspace is drawn, the old `WORKSPACES · +N more` rule hint is gone (plain rule now), `+N more` is skipped because shown == n == 1 → the other 3 workspaces are invisible with no cue.
Fix: when `shown < listed.len()` and no row is free for `+N more`, put the count on the rule (as `section_rule` does for RECENT).

[minor] crates/vr-ide/src/i18n/vi.toml (app.no_folder) — REAL-6 copy not short
Scenario: "hãy thêm thư mục vào không gian làm việc trước (+ ở mục KHÔNG GIAN LÀM VIỆC của cây thư mục)" is about 100 columns: cut in a status-bar notice at 80 columns.
Fix: shorten, e.g. "hãy thêm thư mục trước (+ ở KHÔNG GIAN LÀM VIỆC)" and mirror in `app::NO_FOLDER`'s en text (en has the same shape, also long).

Note (no finding, user decision): a click on a welcome workspace row adds its folders to this window (D-WS2-1), while a click on the same workspace in the explorer opens it in place of the current one. Both are as the notes state; the two lists behave differently for the same entry.

Checked, no defect: the `/ws`, `workspace.*`, `shift+f1` removal is complete in code, tests, i18n (en and vi have the same 19 added and 22 removed keys), docs; no dead helpers left (`open_folder_or_workspace`, `from_folder_or_file`, `NotAWorkspace`, `ADD_WORKSPACE_COMMAND`, `IGNORED_MARK`, `Filter` gone; `Workspace::single` still used). Row hit-testing reuses the SSH path (rows index into `ex.rows`, `hint_rows` same on draw and mouse). The remove-folder menu uses `RootId`, not an index. Forget never touches disk (`RecentWorkspaces::remove` + list save; open entry cannot be forgotten); Remove Folder only edits the workspace definition and keeps the last root. Duplicate pick is an info notice with the row revealed (D-UX3-1); the welcome button is not drawn with a folder open and listed workspaces exclude fully open ones.

## Rule check U4
| Rule | Status | Evidence |
|---|---|---|
| BASE-4 scope | pass | 42 files all in workspace/explorer/welcome-workspaces/i18n/docs/tests; Palette block of welcome.rs untouched; `completion.rs` Filter and `slash.rs` ArgKind removals only served the removed commands |
| BASE-6 comments | pass | new comments describe current behaviour; no bug-history narration seen in the diff |
| USER-22 removed ids | pass | grep outside `.ai-dev-team/` and `*.snap`: 0 hits for `workspace.(add_workspace\|add_folder\|remove_folder\|save_as\|open_recent\|open)`, `/ws`, `"ws add/remove/save/open/recent"`, `open_folder_or_workspace`, `from_folder_or_file`, `NotAWorkspace`, `ADD_WORKSPACE_COMMAND`, `IGNORED_MARK`, `explorer.add_one`, `welcome.recent_add`, `wserr.not_workspace`, `ws_*` slash keys. `shift+f1` matches only `shift+f12` (different key). Only `.snap` files still hold old text: `ssh_s1d_*` ("shift+f1: add one") and the other listed ones, regenerated at the gate |
| USER-5 hotkeys | pass | shift+f1 removed from keymap.toml, docs/keymap.md and tests; no new key added; menu items have empty key |
| USER-13 code decides | pass | actions are plain functions (`explorer_ws::run`); no model involved |
| USER-21 no other projects | pass | no names of other projects/hosts in diff; "/srv/ws", "/qc/ws" are test paths |
| REAL-6 copy short, en+vi | partial | en/vi keys in parity; vi/en `app.no_folder` long (minor above) |
| EASE-1 Enter and click | pass | header/add row: Enter and click add; entry: Enter opens menu, click opens (open one: menu), right click menu; menu items by Enter/click |
| EASE-3 no guaranteed error | pass | no welcome button with a folder open; fully open workspaces not listed; duplicate pick is an info notice; Open/Forget dimmed on the open one; Remove Folder dimmed on the last root |
| GOLDEN-1 snapshots | unverified | dev lists the changed snapshots and why; 10 snapshot-only failures in the dev's run are not hand-edited, regenerate and compare at the gate. The dev list names a few (remote_file_tests, terminal_tests palette) the dev run did not cover |
| AC data safety | pass | `forget_recent_workspace` and `RecentWorkspaces::remove` only edit the list file; `remove_root` is the workspace definition only (notice says nothing on disk changed); tests `remove_from_list_forgets_the_entry_and_never_touches_its_files` and `add_folder_and_remove_folder_change_the_open_workspace_only` cover it |

## Files read
Diff of ceda0de for: commands/explorer_ws.rs (whole), commands/explorer.rs, commands/explorer_menu.rs, commands/dialog.rs, ui/explorer.rs, ui/welcome.rs (workspace parts), app_workspace.rs, app.rs, workspace.rs, vr-config recent.rs, i18n en.toml and vi.toml; ui/welcome.rs lines 1028-1092; dev notes 04_dev_U4.md; grep of the worktree for removed ids. Tests, docs and snapshots not read line by line.

## Re-check quick pass 1 (merge c7a9024)
1. Index-based menu actions: fixed. `WsAction::Open/Forget` carry `RecentWorkspace`; `entry()` re-finds with `same()`, `run` ignores a gone entry; Forget still filtered to not-open. `click` takes the entry from the row it hit. `MenuAction` lost `Copy`, `choose` clones. All callers in tests updated (grep: no `Open(i)`/`Forget(i)` left). New reorder test covers it.
2. One-row workspace block: fixed. `shown_w == 1` puts the hidden count on the rule through `section_rule` (as RECENT); blocks of 2+ rows keep the `+N more` line; Palette block untouched (the Palette colour edits in the merge diff come from the integration parent, not from U4).
3. `app.no_folder`: en "add a folder first (+ in WORKSPACES)", vi "hãy thêm thư mục trước (+ ở KHÔNG GIAN LÀM VIỆC)"; both well under 80 cols; `NO_FOLDER` equals the en text.
4. Docs conflict resolution: 0 conflict markers in the tree; docs/commands.md and docs/keymap.md hold no `/ws`, `workspace.*`, `shift+f1` or `calendar.*` command rows; the diff against the integration parent removes only the /ws rows, workspace.* rows and shift+f1 row (nothing else lost); the `/theme` row stays as told.
No new finding. Snapshots (9 more in welcome_tests plus the earlier list) stay for the gate; GOLDEN-1 stays unverified until regenerated and compared.

APPROVED (blocker 0, major 0, minor 0)
