# Review FU4 — keys never go to a part with no cells (2affbdd0, base de493e56)

Tools available: Read, Bash (read-only git/grep), Write (team workspace only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/app.rs:1665 (with ui/ssh_view.rs:39) — the first key of a full-screen editor-strip terminal (SSH) goes to the panel's shell when the panel is shown
Scenario: the bottom panel is shown with a local shell. The user connects over SSH, so `open_editor_tab` opens it full screen with the keys (S6-a, the panel "stays as it is"), or presses f11 on an editor-strip terminal. That frame is drawn by `ssh_view::render`, which DOES write `app.layout` (`terminal` = grid, `status` = last row, `editor` empty, `tabs` empty). The dev notes assume it does not. The user types `l`: focus is `Editor`. `part_drawn(Editor)` = `!editor.is_empty() || !terminal.visible` = false, so `stand_in()` gives `Terminal`, because the panel is visible with tabs. Then `terminal::handle_key` → `sync_full` ends full screen (`full_keeps_focus` is now false), and `covered()` is false (`terminal` rect not empty), so the key is written to the LOCAL panel shell (Enter would run a command there; a typed secret would echo there). After the next frame, `tick` restores the focus to the strip. On every SSH connect with the panel open, one key goes to the wrong shell and full screen is lost. Batch variant: f11 out of full screen followed by a key before the next frame hits the same stale layout. No test covers it (terminal_full_tests `two_tabs(true)` + `open_ssh` never draws and then types).
Fix: in `part_drawn`, do not judge a full-screen frame's layout as the IDE layout, e.g. `if l.status.height > 0 && l.tabs.height == 0 { return true; }` (only `ssh_view::layout` leaves `tabs` empty with a status row; `compute` always gives `tabs` 1 row from 3 rows up), or return true while `terminal::full_screen(self)`. Add a test: `two_tabs(true)` + `open_ssh` + `draw(80,24)` + a key → focus `Editor`, `full_screen` still true, the panel tab got no bytes, `unseen_focus == None`.

[major] crates/vr-ide/src/app.rs:1715 / 1834 — a click (or focus command) on the stand-in part does not end the record; the list later takes the keys back unasked and a typed `k` keeps a file (the dev's known limit)
Scenario: a narrow pane (<30 cols) or a window under 3 rows, with the keys in the CHANGES list. One key moves them to the editor (`unseen_focus = (Changes, Editor)`). The user clicks into the editor (or runs a focus-editor chord) and types: the focus is already `Editor`, so `restore_unseen_focus` keeps the record. The user widens the window, and the next `tick` moves the keys to the list with no input from the user. The next `k` the user types for the editor runs Keep at once on the list's cursor file: no confirm and no "named first" guard (the FX2 swapped rule protects only the diff tab). The row leaves the review list. Keep has no undo. This is a stray route to Keep (EASE-4), and it overrides an explicit choice the user made. That contradicts D-UX4-34 "restore only if focus not moved" as the user sees it.
Fix (cost: ~3 lines + 1 test): clear `self.unseen_focus` on every mouse press in `route_mouse` (a `MouseEventKind::Down` that lands on a part) and when a focus command runs, even if it targets the part that already has the keys. Test: 80x2, Changes focus, `Down`, click in the editor, draw 80x24, tick → focus stays `Editor`.

[minor] crates/vr-ide/src/app.rs:1642 — a real 0x0 frame equals the "no frame yet" sentinel
Scenario: a 0x0 area (vr-window relayout of a minimised window on some platforms) makes `compute` return `editor: Rect::default()`, so `*l == AppLayout::default()` and every part counts as drawn: a key or a `changes.keep` chord would act on the diff tab unseen. The tests use 80x0 and 0x24 only. Keys rarely arrive while minimised.
Fix: keep a separate `frame_drawn: bool` (or `Option<AppLayout>`) instead of comparing with `Default`; add a 0x0 case to `keep_and_revert_reach_no_diff_tab_in_a_window_with_no_cells`.

[minor] crates/vr-ide/src/app.rs:1779 — paste bypasses the check (pre-existing sibling path, out of D-UX4-34's "key" wording)
Scenario: 80x7 window, panel over the whole editor area, focus `Editor`: a bracketed paste goes to `insert_pasted` and edits the unseen document. Note for the leader's board, not a blocker for FU4.

## Answers to the brief
- Dialog/palette keys dropped at 0 rows or 0 cols: safe. No modal can get stuck. Nothing is drawn, and the drop lasts only while the last frame had no cells. `on_resize` makes the frame dirty, so `step` redraws and the next key routes normally. Only keys that share the event batch with the Resize-from-0 are dropped (judged on the old layout). That is acceptable. With window cells, the dialog, palette, folder picker, SSH form and rename keep their keys: the stand-in move only changes the focus under them, and `Focus::Palette` always counts as drawn.
- Ordinary sizes: unchanged apart from finding 1. `part_drawn` is O(1) per key, there is no lag, and IME commits arrive as key presses (vr-window ime.rs:196), so they take the same path. Find/Search: fields at least 1 row whenever the formula is ≥2.
- FX2 guarantees hold: `target()` is still the only Keep/Revert pick. `diff_drawn` is still the only diff predicate: `diff_active` and `diff_gets_keys` read it, and it now also reads `part_drawn`. A stand-in or restore arrival on a diff tab is marked by `note_unasked_keys` in `target()`, or in `tick` after `restore_unseen_focus`, so the first `k` names the file.
- Red by reading on de493e56: tests 1–3 are red by behavior (list keeps b.txt; `diff_active` true at 80x0 and at editor height 0, as checked against `compute`/`place_terminal` at 80x7: panel 5 rows, divider 0, editor 0). Tests 4–5 are red only by compile (`unseen_focus`) and guard the new mechanism against named mutations. That is acceptable for new-state tests. No test was weakened: changes_tests.rs has only additions.

## Files read
2affbdd0 diff (app.rs, changes.rs, changes_tests.rs); app.rs 1470-1635, 1262-1300, 1779-1832; changes.rs 585-660; ui/layout.rs 1-200; ui/mod.rs 40-115; ui/ssh_view.rs 20-45; commands/terminal.rs 853-885, 950-975, 1440-1470, 1690-1695, 2226-2245, 2290-2310, 2404-2430; terminal_full_tests.rs 240-310, 400-430; event_loop.rs 332-371; vr-window/src/input/ime.rs 180-205; 04_dev_FU4.md; review_FX2.md ## Re-check R3; decisions.md D-UX4-16/32/34.

## Rule check FU4
| Rule | Status | Evidence |
|---|---|---|
| D-UX4-34 keys never act on a part with no cells | fail | finding 1: a full-screen editor-strip terminal counts as "no cells" and its key goes to the panel; finding 3: a 0x0 frame counts as drawn |
| D-UX4-34 stand-in order editor → panel → side column; none → dropped | pass | `stand_in` app.rs:1680; tests 1–3 |
| D-UX4-34 restore only if focus not moved | fail | finding 2: a click or focus command on the stand-in is not treated as a move |
| Dropping dialog/palette keys at 0 cells is safe (no stuck modal) | pass | resize redraws (`step`); see Answers |
| Normal key routing at ordinary sizes unchanged | fail | finding 1 (SSH full screen with the panel shown); otherwise unchanged |
| EASE-4 no stray route to Keep/Revert | fail | finding 2 (list restored unasked, `k` keeps at once) |
| FX2: target() only Keep/Revert pick; diff_drawn only diff predicate | pass | changes.rs:592-633 |
| Known limit judged | fail | finding 2, major |
| 5 new tests red by reading on de493e56 | pass | 1–3 behavioral, 4–5 compile + named mutations |
| No test weakened | pass | changes_tests.rs additions only |
| COST-31 failure cases | fail | "Full-screen terminal: layout not refreshed" is wrong (ssh_view.rs:39); the case is missing and the defect is present |
| BASE-20 | pass | every new fn is used; nothing dead |
| BASE-16 | pass | reuses `explorer_width`, `App::layout`, test helpers |
| D-UX4-16 / D-UX4-32 | pass | side column choice and H5 untouched |
| USER-20 | pass | reviewer read only; dev ran one queued cargo check |

CHANGES_REQUESTED FU4

## Re-check R1 — diff 2affbdd0..38089377

### Earlier findings
- F1 (full-screen SSH, panel shown): closed. `part_drawn` returns true while `terminal::full_screen` holds (app.rs, before the layout is read). `full_screen` holds only while the full-screen terminal keeps the keys (`full_keeps_focus`), so the focus is that terminal: Editor-strip, Terminal, or the Palette over it. Explorer, Changes and Find cannot hold the focus then. A key typed after f11 and before the next frame is covered by `full_frame` (status row, no tab row, which only `ssh_view::layout` gives). A dialog that suspends full screen keeps its keys the same way (`full_frame` → Editor drawn). Test terminal_full_tests.rs::a_full_screen_ssh_tab_keeps_its_keys_with_the_panel_shown: red on 2affbdd0 by behavior (focus → Terminal, full screen ended), green by reading.
- F2 (click/command on the stand-in): closed. `route_mouse` clears on every `Down`, and `run_command` clears after the name resolves. Side effects: at ordinary sizes `unseen_focus` is always `None`, so nothing changes there. In a tiny window, clearing only gives up the later restore and never moves the keys, which is the safe direction. Typing and the editor's built-in keys do not go through `run_command`, so the round-0 restore test still holds. Test …a_click_or_a_command_in_the_stand_in…: red on 2affbdd0 by behavior (record kept).
- F3 (0x0): closed. `frame_area` is set in `draw_frame`. Every frame (`event_loop`, main.rs:273, remote_guard) passes through it, and previews use their own `App`. `area.is_empty()` → nothing is drawn. The side column is now judged from `area` (same rule as `compute`). A 0x0 case was added to the test.
- F4 (paste): closed. `handle_paste` runs the same `input_to_drawn_part()` before the dialog. When the panel covers the editor area, a paste goes to the drawn panel, the same stand-in the keys already use under D-UX4-34. Test …a_paste_reaches_no_document_with_no_cells: red on 2affbdd0 by behavior.

### Full-screen rule: can keys reach a hidden part?
- [minor] app.rs `part_drawn`: `full_screen(self)` is read without the draw's `area.height >= 2` condition (ui/mod.rs `draw_layers`). Scenario: SSH tab full screen, panel shown at the bottom, window 1 row high and under 60 columns. The IDE layout is drawn, the panel takes the one editor row, and the key goes to the SSH tab, which is not drawn. That tab is the terminal the user put full screen with the keys, so this is not a stray target. Fix: `area.height >= 2 && commands::terminal::full_screen(self)`.
- Note: a stale `full_frame` counts Editor and Find as drawn until the next frame (batch only). The next frame corrects it.

### Tests
- No test weakened: `lay_out` gained a `frame_area` line, and test 2 gained a size with every assertion kept. The other changes add tests only.
- Red proof by reading is sound for the 3 new tests and the 0x0 case. The 0x0 case fails against 2affbdd0 by compile, and also by behavior through the old sentinel.

### Files read
round-1 diff (app.rs, ui/mod.rs, changes_tests.rs, terminal_full_tests.rs); 04_dev_FU4.md ## Fix round 1; render callers (grep); commands/terminal.rs:104.

### Rule check FU4 (R1)
| Rule | Status | Evidence |
|---|---|---|
| F1 closed (full-screen SSH key stays) | pass | `part_drawn` full_screen / full_frame; terminal_full test |
| F2 closed (click/command forgets the record) | pass | route_mouse Down, run_command; changes test |
| F3 closed (0x0) | pass | `frame_area`; 0x0 case |
| F4 closed (paste) | pass | `handle_paste` → `input_to_drawn_part`; paste test |
| D-UX4-34 | pass | rule holds; 1-row full-screen edge is minor |
| Normal routing unchanged (clearing side effects) | pass | `unseen_focus` None at ordinary sizes; clearing never moves keys |
| EASE-4 | pass | no stray route back to the list |
| FX2 guarantees | pass | changes.rs untouched in R1 |
| New tests red by reading on 2affbdd0 | pass | see above |
| No test weakened | pass | additions only, one size added |
| COST-31 | pass | Failure cases (round 1) list the full-screen cases |
| BASE-20 | pass | old router block moved into `input_to_drawn_part`; nothing dead |
| USER-20 | pass | reviewer read only; dev ran one queued check |

APPROVED FU4

## Re-check QP1 — diff 38089377..0820d20e

- R1 minor closed: `part_drawn` now reads `area.height >= 2 && commands::terminal::full_screen(self)`, the same condition as ui/mod.rs `draw_layers` (`area.height >= 2 && full_screen(app)`). `draw_layers` runs `sync_full` first, but `full_screen` already includes `full_keeps_focus`, so the two agree.
- Test terminal_full_tests.rs::a_one_row_window_gives_the_keys_of_a_full_screen_ssh_tab_to_the_drawn_panel. Trace at 0820d20e: 80x1 → normal layout (`compute` h<3: editor = area; panel at the bottom by default, `place_terminal` rows = min(max(want,5),1) = 1, divider 0 → editor 0 rows, terminal 1 row). `part_drawn(Editor)` false (`full_frame` false, no status row; panel visible) → `stand_in` = Terminal → focus Terminal, `unseen_focus = (Editor, Terminal)`. The asserts hold.
- Red on 38089377 by reading: `full_screen` true → `part_drawn` true → focus stays Editor → `assert_eq!(app.focus, Focus::Terminal)` fails.
- No other change; no test weakened.

| Rule | Status | Evidence |
|---|---|---|
| R1 minor closed (condition matches draw_layers) | pass | app.rs `part_drawn`; ui/mod.rs `draw_layers` |
| New test red on 38089377 by reading | pass | trace above |
| No test weakened | pass | addition only |

APPROVED FU4
