# Review FIX5-UI (team/fix5-ui 2c57a55c, base edc4a0e0)

Verdict: APPROVED (no blocker or major; 4 minor). Static review; no test or build run by the reviewer.

## Files read
| File | |
|---|---|
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/changes.rs | read |
| crates/vr-ide/src/click_targets.rs | read |
| crates/vr-ide/src/commands/explorer.rs | read |
| crates/vr-ide/src/commands/explorer_menu.rs | read |
| crates/vr-ide/src/commands/find.rs | read |
| crates/vr-ide/src/commands/palette.rs | read |
| crates/vr-ide/src/commands/search.rs | read |
| crates/vr-ide/src/commands/ssh_form.rs | read |
| crates/vr-ide/src/commands/terminal.rs | read |
| crates/vr-ide/src/divider.rs | read |
| crates/vr-ide/src/event_loop.rs | read |
| crates/vr-ide/src/folder_picker.rs | read |
| crates/vr-ide/src/frontend.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/links.rs | read |
| crates/vr-ide/src/links_tests.rs | read |
| crates/vr-ide/src/media.rs | read |
| crates/vr-ide/src/pointer_tests.rs | read |
| crates/vr-ide/src/snapshots/..divider_hover_right_120x40.snap | read |
| crates/vr-ide/src/snapshots/..divider_hover_right_80x24.snap | read |
| crates/vr-ide/src/snapshots/..render_terminal_panel_right_120x40.snap | read |
| crates/vr-ide/src/snapshots/..render_terminal_panel_right_80x24.snap | read |
| crates/vr-ide/src/snapshots/..render_terminal_panel_right_editor_80x24.snap | read |
| crates/vr-ide/src/terminal_right_tests.rs | read |
| crates/vr-ide/src/ui/dialog.rs | read |
| crates/vr-ide/src/ui/layout.rs | read |
| crates/vr-ide/src/ui/tests/welcome_tests.rs | read |
| crates/vr-ide/src/ui/welcome.rs | read |
| crates/vr-ide/src/welcome_rule_tests.rs | read |
| crates/vr-ide/src/window_frontend.rs | read |
| crates/vr-window/src/app.rs | read |
| docs/usage.md | read |

## Findings

1. [minor] crates/vr-ide/src/click_targets.rs:58-61 (AC-4) - hand over the rename field of an editor-strip terminal tab.
   Scenario: rename an SSH (editor-strip) tab, rest the pointer in the field: `hit_part` returns the tab, so the hand shows over a text field. The panel bar returns false for the same case (`bar_click_target`).
   Fix: in the tabs branch, return false when `hit_part` gives `Label(i)` and `strip_terminal(self, i)` is the tab in `terminal.renaming`.

2. [minor] crates/vr-ide/src/pointer_tests.rs (AC-4) - some new branches have no test.
   Scenario: drop `!d.guard_running(now)` (ui/dialog.rs:817), or the `full_screen(app)` arm of `bar_click_target` (commands/terminal.rs:3185), or the Project arm of `find::click_target`: no test listed in the diff reaches them, so the hand over a guarded button or a missing hand in full screen would ship unnoticed.
   Fix: add three table rows (guarded dialog before and after the guard, full-screen tab bar, a project search result).

3. [minor] crates/vr-ide/src/links.rs:330 with divider.rs `App::pointer` - link lookup on every event-loop step.
   Scenario: ctrl held with the pointer on a terminal link while output streams: each step repeats `hit`, which reads `/proc` and checks the path on disk (slow on a network mount), on top of the per-motion lookup.
   Fix: keep the last answer keyed by (cell, mods) and recompute only after a motion or a redraw of the grid.

4. [minor, note] crates/vr-ide/src/click_targets.rs:44-49 - the blank gap column at the right of the Explorer/Changes card shows the hand on rows.
   It matches the click (which already selects the row there, pre-existing), so shape and click agree; on screen it is a hand over empty space between cards. Fix, if wanted: exclude the last column in both `route_mouse` and `click_target`.

## Checked and found sound
- AC-4: order of `click_target` matches `route_mouse` (dialog, SSH form, picker, menu, palette, terminal bar, links, notice, explorer, find box, editor terminal, media, tabs, welcome). The refactored handlers (find, search, palette, folder picker, dialog, form, changes, welcome) keep the same bounds and branches.
- Motion redraw: the drawn things a `Moved` can change (menu row, link, command marks, divider, focus, notices) are all in `HoverKey`; `dirty` from before the event is kept.
- OSC 22 is reset on exit by the existing `restore_terminal`.
- AC-7: separator drag, `resize_to` (uses `tabs.width`), tab strip (ends at the editor width), divider hit, cards, find box and notices hold with the panel starting on row 0.
- AC-6: draw, click, keys and monitor sampling all read `welcome::visible`; `welcome_hits` is cleared each frame.

## Conflicts with the other branches
- team/fix5-sc: `git merge-tree` with fix5-ui is clean. No semantic conflict found: its `Reconnect` dialog is a guarded confirm, which `DialogWidget::click_target` handles; its change to which rows a down place lists does not affect "a row is there".
- team/fix5-ag: `git merge-tree` clean; it removes the agent command from commands/terminal.rs, away from `mark_hovers` / `bar_click_target`.
- fix5-cp (uncommitted in .worktrees/fix5-cp): edits the selection release and copy code of commands/terminal.rs, not the UI hunks; no overlap seen. Re-check once it is committed.

## Rule check T FIX5-UI
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 35 changed files all trace to AC-4/6/7 |
| BASE-2 | pass | AC-4/6/7 traced; no external contract changed |
| BASE-6 | pass | comments English, short; two doc lines (layout.rs, vr-window app.rs) are over-long, cosmetic |
| BASE-7 | pass | one commit on the task branch, no AI attribution in the message |
| BASE-8 | pass | no manifest or lockfile in the diff |
| BASE-9 | pass | no new input boundary; link opening path unchanged |
| BASE-12 | pass | diff is inside the repository |
| BASE-16 | pass | handlers and pointer share one hit helper per surface |
| BASE-20 | pass | old welcome hit closure and inline bounds removed with their use |
| BASE-21 | pass | no secret in notes or diff |
| BASE-22 | pass | `Pointer::Hand`, `click_target`, `row_at` follow neighbours |
| BASE-23 | pass | window (`CursorIcon::Pointer`) and TUI (OSC 22 `pointer`) both mapped |
| BASE-25 | pass | fmt and clippy exit 0 in notes; qa-artifacts/FIX5-ui/clippy.log |
| BASE-26 | n-o | not a rewrite |
| BASE-27 | n-o | no shared data |
| BASE-28 | n-o | no third-party code |
| BASE-30 | n-o | no shared app data |
| BASE-32 | pass | compared D-FIX5-3 (section and header rows show the hand: changes.rs `line_at`, explorer.rs `click_target`), D-UX4-3 (no change to drag routing), D-UX4-27 (`layout::cards` follows the taller panel rect, separator stays the gap) |
| BASE-33 | n-o | no claim about another system |
| BASE-35 | n-o | leader |
| BASE-36 | n-o | desktop app, no apps scope |
| BASE-37 | n-o | not a defect replayed on a running app |
| BASE-38 | pass | formatting limited to the two touched crates; no unrelated hunk |
| BASE-39 | n-o | no schema |
| BASE-42 | n-o | no test runner setting changed |
| BASE-44 | n-o | no client over a backend |
| BASE-45 | pass | AC-4, AC-6, AC-7 are in 01_spec-fix5.md |
| BASE-46 | pass | full run preceded round 2; related 397 tests, fmt, clippy after the last edit (notes) |
| BASE-47 | pass | grep of `welcome::visible` and `place_terminal_right` readers: all use the single function |
| BASE-48 | n-o | no machine state claimed |
| BASE-52 | n-o | leader |
| BASE-53 | n-o | no stored outside value |
| BASE-55 | n-o | no project e2e suite for this app |
| BASE-56 | pass | no option or setting added |
| GOLDEN-1 | pass | five text snapshots listed in notes; all diffs read: tab bar moves to row 0, one more panel row, welcome text unchanged |
| AC-4 | pass | click_targets.rs against route_mouse; pointer_tests.rs; minor gaps in findings 1-2 |
| AC-6 | pass | ui/welcome.rs `visible`; welcome_rule_tests.rs; Explorer add rows test |
| AC-7 | pass | ui/layout.rs `place_terminal_right`; terminal_right_tests.rs; snapshots |

APPROVED

## Re-check quick pass 1

6390cf1f against 2c57a55c. Static; no build or test run by the reviewer.

### Findings
No blocker, major or minor. Earlier minors 1-3 are fixed; minor 4 stays.

Note (no change asked): `crates/vr-ide/src/links.rs:338-343` - the kept answer does not see a change that draws no frame (the linked file removed, or a foreground program changing folder silently, under a resting ctrl+pointer). The hand stays until the next frame; the click calls `hit` again, so nothing wrong is opened.

### Answers
- Kept answer cleared: yes for grid, tab, scroll and layout. `event_loop::step` handles events and `background_pass`, draws when `dirty` (`ui::render_with` -> `frame_start` clears `asked`), and only then calls `app.pointer()`. Shown terminal output sets `dirty` through `commands::terminal::refresh`; hidden tabs return no change but are not drawn. Wheel, press, drag and modifier-only updates set `dirty` in `route_mouse`. A plain motion may draw nothing, but it changes the cell, which is the cache key.
- Modifiers: only ctrl. It is checked before the cache is read, and `hit` reads just the column and row of the event.
- Click path: unaffected. `asked` is read only by `links::click_target`, reached only through `App::click_target` from `App::pointer`; clicks and `follow_modifiers` call `hit` directly.

### Files read
| File | |
|---|---|
| crates/vr-ide/src/click_targets.rs | read |
| crates/vr-ide/src/links.rs | read |
| crates/vr-ide/src/pointer_tests.rs | read |

### Rule check T FIX5-UI (quick pass 1)
| Rule | Result | Evidence |
|---|---|---|
| AC-4 | pass | click_targets.rs:61-70: label of the renaming strip tab is I-beam, close button stays a hand, as in `bar_click_target`; new tests cover rename, full-screen bar, guarded button, search result, kept link answer |
| BASE-1 | pass | 3 files, each traces to minors 1-3 |
| BASE-6 | pass | three new comments short, English, match the code |
| BASE-16 | pass | reuses `strip_terminal`, `rename_field`, `TermTab::fake`, `links_tests` helpers |
| BASE-20 | pass | new field, import and test helper are all used |
| BASE-22 | pass | `asked`, `show_ssh_tab` and test names follow neighbours |
| BASE-32 | pass | D-FIX5-3 behaviour (a select-only row is a hand) untouched by the diff |
| BASE-46 | pass | last source write 00:40:58 (restore after mutation); clippy.log 00:42:53, qp1-green.log 00:43:24 (88 passed); fmt exit 0 is stated in the notes, no new log |
| BASE-56 | pass | no option or setting added |

APPROVED
