# Review T9 — fix round 1 re-check (reviewer opus, fresh; the original reviewer's findings come from the board line at 14:06)

Scope: worktree agent-a935f976bb854678e, uncommitted round 1 on top of 59fbf95 (`git diff`); context: `git diff 3034f2c b20d749`.

## Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| major: AI picker left on the replaced folder (QC defect 1, g1) | fixed | app_workspace.rs:446-454 rebuilds a picker whose `folder` lies in a replaced root outside `new`, after the swap (this also catches the empty-state picker `ai::close` builds on the old roots). `back` stays valid: `ai::close` already shifts it (ai/mod.rs:1281-1285) and `close_picker` clamps it. Tests `an_open_ai_picker_is_rebuilt_for_the_new_root` (g1 as a test) and the extended `replace_names_and_closes_ai_sessions_of_the_replaced_root`; red proof red.log shows 3 FAILED under the mutation |
| major: Save all and project-replace refusal untested (QC defect 2) | fixed | `save_all_writes_the_closing_files_then_replaces`, `a_failed_save_all_leaves_workspace_and_buffers_unchanged` (roots, open files, edits and disk all unchanged), `replace_is_refused_while_a_project_replace_writes` (both questions are refused, then Replace works) |
| minor: refusal label | fixed | `replace_allows_switch(action)`: "Add Folder" on the D31 path, "Open Workspace" on switches; a refused swap says "Add Folder: <e>" |
| minor: close-before-swap order | fixed | :415-423 tries `replace_nested` on a `Workspace` clone before anything closes; the clone goes in at :442. Nothing between the clone and the install changes `self.workspace`: `ai::close`, `close_tab` and `close_doc` do not touch it (its only mutators are add/remove/set_file, :230/:563/:580/:746), so the clone loses nothing |
| QC not-run: AI session in the replaced folder | covered | `an_ai_session_inside_the_new_root_keeps_running` + process-gone check in the existing test |

Unsaved text when the swap is refused: Save all has already written the files, and nothing closes (good). Discard has already written the recovery copies and leaves the buffers open and modified, so no text is lost. With Replace refused at either question, nothing closes and the roots stay the same. The only other change is the visibility of two search_tests.rs helpers, used only by tests.

## Findings
[minor] crates/vr-ide/src/app_workspace.rs:393-403 — Discard notice after a refused swap
Scenario: the roots change while the unsaved-files question is open, and the user picks Discard. `keep_discarded` writes recovery copies, `replace_nested_now` warns "Add Folder: …" and returns, and then the info "unsaved changes were kept in the recovery folder: …" shows anyway. The buffers are still open and modified, so this notice hides the refusal and talks about a discard that never happened. Nothing is lost. Today the path is defensive only: the question is modal and the async add answers are held while a dialog is open.
Fix: make `replace_nested_now` return `bool` and show the recovery notice only when it returns `true`.

[minor] crates/vr-ide/src/app_workspace.rs:450-451 — duplicates `ai::start_folder` (BASE-16)
Scenario: the code copies the `new_tab_dir` + `canonicalize` pair from ai/mod.rs:572, so a later change to how the AI start folder is picked would miss this spot.
Fix: make `ai::start_folder` `pub(crate)` and call it here.

## Files read
- crates/vr-ide/src/app_workspace.rs — read
- crates/vr-ide/src/nested_add_tests.rs — read
- crates/vr-ide/src/search_tests.rs — read (visibility only)
- context (round 0, 3034f2c..b20d749): workspace.rs `overlapping` / `replace_nested` read; ai/mod.rs `close`, `close_picker`, `start_folder`, `rebuild_picker` read as callees

## Rule check T9
| Rule | Result | Evidence |
|---|---|---|
| AC-16 | pass | Replace swaps the roots with the switch rules; the AI picker now follows the new root (:446-454, picker tests); Cancel path unchanged since round 0 |
| D31 | pass | texts, Replace/Cancel and the unsaved question unchanged; files inside the new root stay open (`save_all_writes_the_closing_files_then_replaces` asserts in.txt open and modified) |
| BASE-1 | pass | `git status`: only the three files listed in the notes |
| BASE-3 | pass | qa-artifacts/T9/fix1/red.log: "FAILED. 9 passed; 3 failed" under the mutation; current file `cmp`-identical to the .orig |
| BASE-9 | pass | refusal at both questions + swap checked before any close |
| BASE-16 | fail (minor) | start_folder duplicated, finding 2; reuse of held_apply / ai_app is fine |
| BASE-23 | pass | every Replace path goes through `replace_nested_now` |
| BASE-25 | pass | guard2.log: clippy finished with 0 `error` lines |
| BASE-32 | pass | refusal now names Add Folder |
| BASE-37 | pass | g1 replayed as a test, red then green; the live --tui replay is left to qc |
| BASE-38 | pass | diff touches only the changed files |


# Quick pass 1 re-check (worktree t9q, uncommitted on master d78d759; `git diff` only)

## Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| minor: recovery notice after a refused swap | fixed | app_workspace.rs:395: `if self.replace_nested_now(new) && !files.is_empty()`. `replace_nested_now` returns `false` only on the refused swap (:421) and `true` at its end; nothing else in the body changed |
| minor: `ai::start_folder` duplicated (BASE-16) | fixed | ai/mod.rs:572 is now `pub(crate)`; app_workspace.rs:450 calls it, with the same `new_tab_dir` + `canonicalize` behaviour |

New test `a_refused_discard_shows_the_refusal_not_the_recovery_notice`: the path is unreachable from the UI, but the test builds the state directly (roots swapped under the open question). Without the fix the old code would print "unsaved changes were kept in the recovery folder", and the assertion `!shown.contains("recovery folder")` would fail. So the test does guard the fix, and a red proof was possible, but this round did not record one (a note only, not a finding). Nothing else changed: the diff covers 3 files, and the only non-test change outside app_workspace.rs is the visibility of `start_folder`.

## Files read
- crates/vr-ide/src/ai/mod.rs — read
- crates/vr-ide/src/app_workspace.rs — read
- crates/vr-ide/src/nested_add_tests.rs — read

## Rule check T9 (quick pass 1)
| Rule | Result | Evidence |
|---|---|---|
| BASE-16 | pass | reuses `ai::start_folder` |
| BASE-3 | n-o | the test would go red on the old code (reasoned above); no red log recorded this round |
| AC-16 / D31 | pass | behaviour unchanged except that the notice is suppressed on refusal |

APPROVED
