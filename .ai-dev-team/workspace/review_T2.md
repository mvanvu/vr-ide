# Review T2 — AI picker folder step + welcome AI button (code + design QA)

Tools available: Read, Bash (read-only), Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/ui/welcome.rs:48 and :800-830 — AC-9 / D6: the AI button exists only on the no-folder welcome
Scenario: AC-9 reads "The welcome screen shows an AI button (click + listed key)" with no "no folder" condition, and D6 says "the welcome screen also gets an AI button". The welcome renders with one or several folders open too (PROJECT / START lists). There the only AI entry is the key row `f12  AI panel`. It is not a button (no click), and it toggles the panel instead of opening the picker. AC-2's "Add workspace" is likewise unqualified, but its purpose (empty start) is clear; AC-9's purpose (reach the picker/folder step) applies with folders open as well. The developer's reading is a deviation from the literal text.
Cost of each fix: (a) add the AI row to the with-folders left column (one more row in the START block; at 40x12 compact it competes with the D62/C2 calendar rows and the RECENT cap); (b) keep as is and record the user's confirmation that AC-9 means the empty welcome only. This is the user's call, not the reviewer's.
Fix: ask the user, or implement (a) and have the welcome snapshots with folders cover the button.

[minor] crates/vr-ide/src/ai/mod.rs:1066-1072 / picker.rs FolderStep.roots — the step holds a snapshot of the roots
Scenario: the folder step is open and a root is removed (e.g. `/ws remove`, or a remote drop) → the step still lists it; Enter starts a session in a folder that is no longer a workspace folder (D3's reason: sessions restore only for workspace folders).
Fix: in `roots_changed`, rebuild or drop `picker.folders` (keep the selection by path).

[minor] crates/vr-ide/src/ai/mod.rs:1175-1190 — a wait that survives a cancelled Replace question
Scenario: `+ Add folder…` picks a folder inside a root → Replace question → Esc; `pending_add` stays. A later `/ws add` of that same folder starts an AI session nobody asked for at that moment (the developer's test covers only the "other roots change drops it" case).
Fix: drop `pending_add` when the Replace question is cancelled/answered No (or after a short timeout).

## The reviewer questions
1. Folder step before New/Continue: correct. AC-5 says the folder is asked "after the tool"; continue-last depends on the folder, so the folder must precede the second step. Esc steps back one level. Pass.
2. Welcome AI button on the no-folder welcome only: see the major finding above.
3. AI tab labels with ≥ 2 folders: `folder(i, several)` shows the folder name on every tab when `workspace.is_multi()`. Matches AC-5 ("the tab shows which folder when several are open"); one folder keeps the old rule. Pass.
4. pending_add: `open_picker`, `add_folder` clear it, and `roots_changed` takes it on every roots change, so it does not leak across unrelated adds, except the cancelled-Replace case above (minor). Quit: nothing to save. Pass otherwise.
5. Behaviour change for ai.new and `/ai` with zero folders: justified by AC-5 ("Zero: only `+ Add folder…`") and the AC-3 text "none panics". The three removed entries in `features_that_need_a_folder_say_so_once` are replaced by `zero_folders_offer_only_add_folder_and_start_in_the_folder_added` (key, /ai, /ai gemini). Note AC-3 still says AI "says a folder must be added first": the picker's `+ Add folder…` is the more specific AC-5 behaviour. Accepted.
6. A1's picker rules: no default row (the folder step receives the chosen named account; open_tool still requires a named account when accounts exist), account carried as `claude@work` in the folder header, Delete/remove inert in the folder step (`ask_remove_picked` guard, `del remove` hidden). Pass.

## Design QA (snapshots)
- ai_picker_folder_step_80x24 / 120x40 / 40x12 / none_80x24: header (tool@account), rows indented 3, path in a right column, `+ Add folder…` in note style, footer `enter start  esc back`, same grammar as the second step and `+ Add account…`. At 40x12 the path is left-shortened with its tail kept (`…es/billing-service`), nothing clips. At 80x24 a long name squeezes the path to `…g-service` (still readable; minor, the name is the identifying column). The status bar drops the folder before the step (no stale folder). The `A  new session` status at 40x12 is identical to the existing `ai_picker_second_40x12` snapshot, so not from this task. No finding.
- welcome_no_folder_80x24 / 40x12: the AI button is padded to the Add workspace width, keys `shift+f1` / `ctrl+f12` aligned in one column; 40x12 keeps both buttons and drops one hint row as T1 planned. No overflow. The 120x40 snapshot was not opened separately (same code path as 80x24). USER-2 (terminal render), USER-3 (no mockup round), USER-5 (existing ctrl+f12, no new key): pass. Highlight styles are not visible in text snapshots, so selection colour was not judged.

## Files read
ai/mod.rs read (diff); ai/picker.rs read; app.rs read; app_workspace.rs read; folder_picker.rs read; lib.rs read; ui/ai_view.rs read; ui/welcome.rs read (diff + surrounding layout); empty_workspace_tests.rs read; snapshots ai_picker_folder_step_{80x24,40x12,none_80x24} and welcome_no_folder_{80x24,40x12} read; ai_folder_tests.rs and ui/tests/ai_view_tests.rs skipped — read by test name and the developer's red-proof log only (not line by line); snapshots 120x40 (3 files) skipped — same code path as 80x24.

## Rule check T2
| Rule | Status | Note |
|---|---|---|
| AC-5 | pass | folder step after tool, tab folder names, one folder skips, zero = Add only |
| AC-9 | fail | button absent when folders are open (major above, user's call) |
| D3 | pass | |
| D5 | pass | T5 popup via PickFor::AiAddFolder |
| D6 | fail | same finding as AC-9 |
| D8/D9 | pass | no SSH button |
| D62 | pass | no right-column change |
| D63 | pass | named accounts only, account carried into the step |
| D64 | pass | untouched |
| D65 | pass | untouched |
| D71 | pass | untouched |
| D72 | pass | new starts are New |
| BASE-1..BASE-51 (reviewer-observable spot check: 2, 9, 16, 20, 22, 23, 25, 38, 45) | pass | BASE-23: the cancelled-Replace path is untested (minor above); BASE-16 reuse table matches code (add_root_checked, open_folder_picker) |
| USER-2, USER-3, USER-5, USER-6 | pass | |

CHANGES_REQUESTED

---
# Re-review, fix round 1 (D77 and minors)

## Findings
[minor] crates/vr-ide/src/ui/welcome.rs (RECENT block, `keep`/`room` in left_column; snapshot welcome_multi_root_80x24) — an empty RECENT heading
Scenario: several folders at 80x24: the AI row takes the line that held the one recent entry, so `RECENT ───` is drawn with no row under it (before: `shop/src/main.rs`). A heading over nothing.
Fix: skip the RECENT rule when `room == 0` (or keep one entry by dropping the blank row above WORKSPACES).

No other findings.

## Earlier findings
- AC-9 / D6 major: fixed per D77. `FOLDER_ACTIONS` gives a clickable ` + AI session  ctrl+f12` row first in START (left column) and above the meters in compact. It runs `ai.new`, so a click opens the picker, not the panel toggle. New test `the_welcome_ai_button_shows_with_folders_too` clicks it at three sizes with one and two folders.
- Stale roots in the folder step: fixed. `refresh_folder_step` runs from `roots_changed`, keeps the selection (or `+ Add folder…`), and returns a second step on a vanished folder to the folder step. Test `the_folder_step_follows_removed_folders`.
- Cancelled Replace: fixed. `dialog::answer` drops `pending_add` for Cancelled and for the non-replace answers (ReplaceNested b != 0, ReplaceNestedUnsaved b == 2). Test `a_cancelled_replace_drops_the_waiting_session`.
- Step title: "Choose a folder" only before the folder is chosen; the second step now shows `tool@account` and the "New session in <folder>" title (asserted).

## Other tasks' test edits (legitimate consequences)
- `terminal_tests.rs` (two clicks moved from x=2/5 to x=30 at y=3): the click point now lands on the AI button at the left edge of the welcome and would open the picker; the tests mean "a click in the editor area", so moving right of the button is correct. Assertions unchanged.
- `welcome_tests::welcome_colours_meet_contrast…`: a button cell is read against its own background instead of the screen background; the floor (4.5 / lower) is unchanged. Legitimate: the Add workspace button is already painted this way, and the test never saw a button with folders before. Not weakened.
- `compact_drops_everything…` and `compact_welcome_does_not_repeat_the_root…` (shown 3 → 2): the extra hint row is now the AI button, as stated in D77. Legitimate.

## Design QA (welcome with folders)
- 80x24 and multi-root 80x24: the button is at the head of START, indented like the no-folder buttons, key `ctrl+f12` in the same column layout; hint rows below keep their alignment. Right column and the SYSTEM meters are unchanged, so D62: C2's right-column space is not touched at 80x24/120x40.
- 40x12: AI button row, then CPU / RAM / DSK intact, then three hints; "Open file" is the only thing lost (as D77 says). No blank line between the button and the CPU row, slightly tight but not clipped. D62 at 40x12: the left column has no free row now; C2's "date lines only" at 40x12 has to take them from the hints or the meters — C2's call, flagged for the leader.
- 120x40 snapshots were not opened separately; layout code is shared with 80x24 (text assertion in the new test covers presence). 45 changed snapshots: the others (slash, terminal panel, ai_view, render_empty_project) show only the one-row shift of the welcome behind overlays; the sampled ones (terminal_panel_40x12, slash_error_40x12, render_empty_project_40x12) are consistent with that. Selection and button colours are not visible in text snapshots.
- USER-2 (terminal render), USER-3, USER-5 (existing key, no new binding), USER-6: pass.

## Rule check T2 (re-review)
| Rule | Status |
|---|---|
| AC-5 | pass |
| AC-9 | pass |
| D3, D5, D6 | pass |
| D8/D9, D62 | pass (D62: see the 40x12 note) |
| D63, D64, D65, D71, D72 | pass |
| BASE spot check (2, 9, 16, 23, 38, 45) | pass |
| USER-2, USER-3, USER-5, USER-6 | pass |

Only a minor is open (empty RECENT heading); it does not block.

APPROVED

---
# Re-review, quick pass 1 (empty RECENT heading)

The minor is fixed. `left_column` now computes `cap`, `keep`, `room` and `shown` first and draws the RECENT rule and rows only when `shown > 0`; `row` advances only then. The behaviour with room is unchanged (single-folder 80x24 still shows its three recents). `shown` is capped by `app.recent.len()`, so the empty-recent case also draws no rule, as before. New test `welcome_has_no_recent_rule_without_a_recent_row` asserts that a RECENT line always has a non-blank row under it in the left column; it is a real check (the old snapshot would fail it).

Design QA, welcome_multi_root_80x24: the RECENT heading is gone; the freed rows go to WORKSPACES, which now lists `2 team` and `3 blog` (before: only `team`, because the empty RECENT block had taken the room), followed by one blank row before the status bar. Alignment with START and PROJECT unchanged, nothing clipped, right column untouched. Only this snapshot changed in the diff (3 files: welcome.rs, welcome_tests.rs, this snapshot).

No findings.

APPROVED
