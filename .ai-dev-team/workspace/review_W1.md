# Review W1 (reviewer, by reading; no cargo run per USER-20)

Tools available: Read, Bash (read-only git/grep), Write, Skill, SendMessage, SubagentHandback.

## Verdict: APPROVED W1 (0 blocker, 0 major, 3 minor, 1 nit)

## Findings
[minor] crates/vr-ide/src/workspace.rs:438,450 - `overlapping` / `replace_nested` are dead in product code
Scenario: after this diff nothing outside tests calls them (grep: only workspace.rs tests, remote_git_tests, workspace_tests). The docs on both still describe a replace nobody can reach (D-WS2-2 says the window never replaces).
Fix: delete both and move their test setup to `add`/`add_checked`, or mark them `#[cfg(test)]` and say so in the doc.

[minor] crates/vr-ide/src/app_workspace.rs:506-545 (`finish_add_all`) - roots of a recent entry skip the accounts-folder check
Scenario: a recent `.vr-workspace` entry (or folder list) naming the AI accounts folder is added as a root while sessions run. `ai::roots::sync` grants every running session the new root. Before the diff the same entry went through `open_workspace_from`, which had no `in_accounts` check either, so this is not a regression; the explicit pick path (PickFor::AddWorkspace, line 165) keeps SEC-16.
Fix: in `finish_add_all`, skip a path with `slash::in_accounts` and warn with `WorkspaceError::Private`. The same one-line guard belongs in `add_root_checked`, which also closes `/ws add` (below).

[minor] crates/vr-ide/src/nested_add_tests.rs - no test of the off-thread recent-row add that lands late or fails
Scenario: `run_ws_job` can time out and `drain_ws_job` then applies `JobDone::AddAll` (held while a dialog/palette/picker is open). Only the synchronous path is tested (`add_recent_row`, `an_empty_window_takes_a_recent_workspace_file_whole`). A missing entry folder (`Err` from `read?`) is also untested.
Fix: reuse the `ws_check_gate` pattern of `a_slow_add_lands_later_without_a_question` for the recent row; add one entry whose folder is gone and assert one notice and an unchanged workspace.

[nit] crates/vr-ide/src/app_workspace.rs:3 - the diff turns "reading" into "readin" in the module doc.

## Focus answers
- Every add path goes through add: the keymap, palette and welcome button reach `add_workspace_action`, which uses `PickFor::AddWorkspace`. That arm calls `add_root_checked`. `/ws add`, the explorer and palette Add Folder, and the AI `+ Add folder…` also use `add_root_checked`. The recent row uses `add_recent_workspace`. Grep: `PickFor::OpenWorkspace` has no references left. `open_folder_or_workspace` is only reached from `/ws open`, and `open_recent_workspace` only from `/ws recent`; both are named Open.
- Replace-nested removal is clean: grep finds no `ReplaceNested`, `answer_replace_nested`, `leaves_with` or `ask_replace_nested` outside tests. Removed i18n keys (`ws.replaced`, `ws.unsaved_replace`, `ws.nested_*`, `ws.replacing_closes`, `ws.add_folder_title`) have no other users. `ws.and`, `ws.add_folder_error`, `dialog.replace` and `dialog.save_all` are still used and kept.
- SEC-16: the old Open picker was guarded by `in_accounts` in `open_folder_or_workspace`. The new `AddWorkspace` arm has its own `in_accounts` guard, so that path still holds. The AI `+ Add folder…` path never had the guard.
- Typed `/ws add` and the accounts folder: this predates the diff. `ws_add` on master (98d1e8a) called `add_root_checked` with no `in_accounts` check, and the diff only changes its doc comment. Confirmed; it is out of W1's scope, but the one-line guard in `add_root_checked` fixes every path (see the second minor).
- Async recent-row add: the file or folders are read in the job. `finish_add_all` re-checks each folder against the current roots with `add_checked`, so a root added or removed meanwhile gives a refusal notice, not a wrong state. A failed read becomes a warn notice via `drain_ws_job` / `ws.recent_open_failed`. An empty window takes the workspace whole and keeps its file. While a dialog, palette or picker is open the result is held (`drain_ws_job`). The remote-place guard sits both in the click arm and inside `add_recent_workspace`. Two clicks in a row: the second job cancels the first with a notice, as before.
- AC-W1 session safety: adding only grows the roots. `roots::sync` plans a restart only when a root the session started with is gone (`outdated`), so no restart is planned. The tests compare serial, pid, root, terminals and docs before and after, and check `/proc/<pid>`. On master the shift+f1 path opens the switch dialog and leaves the workspace at [A], so `every_add_path_adds_a_root_and_leaves_the_ai_session_running` and the nested-refusal test fail on the old code, as the notes say.
- AC-W3/W4 and D-WS2-3: the folder step already exists (ai/picker.rs, ai/mod.rs `picker_enter`), so no new picker. The tests added (`ctrl_f12_with_two_roots...`, the preselect test, the existing one-folder test) match the ACs. Read from the notes and test names; not run.

## Files read
crates/vr-ide/src/app_workspace.rs read; app.rs read; commands/dialog.rs read; commands/slash.rs read; folder_picker.rs read; ai/mod.rs read (comment only, plus `roots_changed`, `add_folder_picked`); workspace.rs read; i18n/en.toml read; i18n/vi.toml read; place_tests.rs read; ai_team_tests.rs read; nested_add_tests.rs read (key parts); ai_folder_tests.rs skipped - AC-W3/W4 judged from the developer's table; empty_workspace_tests.rs skipped - same; README.md and docs/*.md skipped - prose.

## Rule check W1
| Rule | Result | Evidence |
|---|---|---|
| BASE-16 (reuse) | pass | reuses `add_root_checked`, the existing AI folder step and `run_ws_job`; `read_workspace` generalises the open path |
| BASE (dead code / i18n) | pass with minor | dialog and i18n code removed cleanly; `replace_nested` and `overlapping` left (minor 1) |
| BASE-2/9 (security defaults) | pass | `AddWorkspace` keeps the SEC-16 guard; the recent-row gap is minor 2 and predates the diff |
| COST | pass | the recent-row read runs in a job; no per-row work |
| USER-13 | pass | no question for an add and no model decision; nested folders are refused by code (D-WS2-2) |
| USER-20 | pass | no cargo run; reviewed by reading |
| D-WS2-1 | pass | every add path adds one root; recent row = add; `/ws recent`, Open Recent and `/ws open` stay Open |
| D-WS2-2 | pass | nested or holding folder refused with `wserr.nested/contains`, no dialog; the recent row warns per folder |
| D-WS2-3 | pass | the AI picker's folder step is reused |
| AC-W1 | pass | tests assert serial, pid, root, `/proc` alive and no dialog on `/ws add`, shift+f1, palette and the recent row; not run |
| AC-W2 | pass | refused with one message naming the root, workspace unchanged (tests named in the notes) |
| AC-W3 | pass | folder step with >=2 local roots; Esc starts nothing (existing code plus new test) |
| AC-W4 | pass | one root: no step (existing test) |

APPROVED W1 (blocker 0, major 0, minor 3, nit 1)

## Re-check (quick pass 1) - commit b4e38ee, read only
- Minor 1 (dead code): fixed. `overlapping` and `replace_nested` are `#[cfg(test)]` with "test setup only" docs. The remaining callers (`workspace_tests.rs`, `remote_git_tests.rs`) are test modules.
- Minor 2 (accounts check): fixed. `add_root_checked` returns `Some(Err(Private))` before any job, so `/ws add`, Add Workspace, the explorer and AI `+ Add folder…` are all covered. The duplicate guard in the picker arm is removed. `finish_add_all` refuses each accounts folder with a notice and no longer adopts an entry whole when it holds one (`&& !private`). Nothing new opened: the AI add path shows the error through its existing `Some(Err)` arm and leaves `pending_add` unset.
- Minor 3 (tests): fixed. `a_slow_recent_row_add_lands_later` uses `ws_check_gate`, now wired into `read_workspace` under `#[cfg(test)]` only. `a_recent_row_whose_folder_is_gone_is_refused`, `typed_ws_add_refuses_the_accounts_folder` and `the_recent_row_refuses_the_accounts_folder` assert the roots, the notice and the session. Read, not run.
- Nit (typo): fixed.

APPROVED W1 (blocker 0, major 0, minor 0, nit 0)
