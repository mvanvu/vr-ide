# Review SP1 (a2db629a on team/ux4 2ca7e2e0)

Tools available: Read, Bash (read-only git/grep/curl of raw.githubusercontent.com), Write ($TEAM_WS only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/app.rs:1720 and :1731 (with ui/mod.rs:106-110) — tab clicks use a different strip width than the tab bar is drawn with
Scenario: panel on the right, more tabs than fit in the editor part. `ui::render` now draws the tab bar `layout.tabs.width.min(layout.editor.width)` wide, so `tabs::positions` scrolls the strip to keep the active tab inside the editor part. Both click sites still call `hit_part(self, ev.column - l.tabs.x, l.tabs.width)` with the full width, so `positions` scrolls differently (or not at all). A click on a drawn tab picks another tab, and a click on a drawn close `x` can close the wrong document. Before SP1 the drawn and the hit width were equal, so this is a regression. Not covered by a test (the notes say the "width/drag maths" keep working; the tab hit maths were not checked).
Fix: one helper (for example `AppLayout::tabs_strip_width()` = `tabs.width.min(editor.width)`) used by `ui/mod.rs` and both `hit_part` calls; leave `layout.tabs` itself as is for the drag maths. Add a test with a right panel and enough tabs to scroll: the click on each drawn label and `x` selects/closes that tab.

[major] USER-22: the removed focus-coloured divider leaves leftovers
- crates/vr-ide/src/theme.rs:60 and theme/palette.rs:19-23, :154: new token `border` (`BORDER` #2B2B2B, "the 1 px line between panels at rest") is never read by any rendering code; only the contrast-list test mentions it. The cards' border is `foreground` at 15 % in vr-window. Dead token the diff created (BASE-1) with a doc that is now false.
- theme.rs:57: `focus` still documented as "the explorer separator and the terminal panel edge while focused"; neither exists any more (the remaining users are the tab marks).
- crates/vr-ide/src/ui/explorer.rs:191-194 still computes `focus`/`dim` and draws `│` in the last column; `explorer_surface` (ui/mod.rs) then resets the column. The focus-coloured `│` is still drawn every frame and wiped, so the old divider code is not removed.
Scenario: grep for the old divider finds live code; a later change to `explorer.rs` or `theme.border` has no effect or revives the line.
Fix: delete `border`/`BORDER` (and its test entries), fix the `focus` doc, remove the `│` loop and `sep` style from `explorer.rs` (the explorer renders `inner` columns and leaves the last column untouched), and keep only the blank/background in `explorer_surface`. Update the explorer snapshots only if the text changes (it should not).

[minor] crates/vr-window/src/app.rs:100-110 (`WindowOps`) — `set_pointer` was inserted between the doc line of `set_ime_cell` and its fn: `set_ime_cell` lost its doc and `set_pointer` carries "The cell where the IME puts...". Fix: move the two lines.

[minor] crates/vr-ide/src/lib.rs:19 (`pub mod divider;` after `i18n`) and the `mod divider_tests;` after `tmp_tests` — out of the alphabetical order the rest of the list keeps; `cargo fmt --check` will likely rewrite them (not run, COST-2).

[minor] crates/vr-window/src/backend.rs `decorate` / `repaint_card_neighbours` — `self.cards.clone()` (a Vec) on every cell paint, plus a `Geometry::new` per card per cell. A full repaint of a 200x60 grid does 12 000 allocations. Fix: iterate by index or keep `Rc<[Card]>`/precomputed `Vec<Geometry>` set in `set_cards`.

[minor] GOLDEN-1 evidence: the notes show red proofs only for the card growth and the explorer gap blanking. The hit areas, hover delay, pointer-on-change, `OFF_WINDOW` and OSC 22 gating have tests (`divider_tests.rs`, `window_frontend_tests.rs`, `mouse/tests.rs`) but no mutation proof.

Notes (no change requested, user decides):
- Keyboard focus used to be shown by the accent on the explorer / panel edge. Nothing replaces it now (explorer cursor row and terminal cursor remain). Matches D-UX4-24 "look superseded" and VS Code, which has no such line.
- `--tui`: editor card (#1F1F1F) and the gap (#1F1F1F) are the same tone and there is no border, so the editor side of the gap is only visible through the darker tab bar and panels. Follows the VS Code values (`agents.background` = editor background); documented as D? (SP1).
- A popup that spans a card's outer edge or corner cell (uncertain, none seen in the current screens) gets the 1 px border and the cut corner pixels drawn over it, because `decorate` runs for every painted cell.

## Failure cases
- Card pixels over text cells: cards grow outward into the gap; only pixels outside the 8 px arc are cut, `untouched()` skips the interior. Corner cells keep their text. Pass (not seen on a screen).
- Stale card pixels after resize/toggle: `set_cards` repaints the grid on any change; `draw_frame` clears `app.cards` for welcome/full-screen. Pass.
- Pointer flood: `set_pointer` only on change (`event_loop.rs`), `Moved` only on a new cell. Pass.
- Hover stuck: `OFF_WINDOW` on CursorLeft and on release outside (only with no button held), FocusLost clears. In `--tui` no event exists for leaving the terminal (limit of the platform). Pass.
- OSC 22: only for kitty, xterm, ghostty, wezterm, foot (env check), reset in `restore_terminal` and the panic path. Pass.
- Contrast: panel #181818 is darker than #1F1F1F; `theme::tests::pairs` gained the panel rows; the ANSI palette is fitted to `bar`. Pass.
- Drag maths: `layout.tabs` unchanged, so `commands/terminal.rs` is intact; the tab hit maths are broken (finding 1).
- D-UX4-3 Shift+drag: no change in terminal mouse routing; hover is updated after routing. Pass.

## Snapshots (GOLDEN)
141 changed or new `.snap` files. For every modified file I compared old and new text: the only differences are `│` to blank (4166 cells) and `─` to blank (681 cells), at most two columns per file (explorer gap and panel separator) — the intended gap cells and nothing else. 4 new files (`divider_hover_*`). Row counts and widths are identical.

## USER-26 source check
Fetched from raw.githubusercontent.com/microsoft/vscode/main: `extensions/theme-defaults/themes/dark_modern.json` (editor.background #1F1F1F, sideBar/panel/statusBar.background #181818, sideBar/panel.border #2B2B2B, focusBorder #0078D4), `src/vs/workbench/common/agentsSizes.ts` (`AGENTS_FLOATING_PANEL_GAP = 4`), `src/vs/sessions/browser/media/workbench.css` (1px border, radius from `cornerRadius.large`), `src/vs/base/browser/ui/sash/sash.css` (sash size 4 px, `ew-resize`, `ns-resize`, `col-resize`, `e-resize`). The code values (gap 4 px, radius 8 px, border 1 px at 15 %, sash 4 px #0078D4, 300 ms hover delay, cursor names) match the notes' table and its cited files. Deviations are only the cell-grid ones (gap is a whole cell, cards grow into it) and the theme's own foreground for the border instead of #CCCCCC.

## Files read
crates/vr-window/src/{card.rs,backend.rs,app.rs,input/mouse.rs}; crates/vr-ide/src/{divider.rs,frontend.rs,event_loop.rs,window_frontend.rs,app.rs (hunks and 1700-1740),theme.rs,theme/palette.rs,ui/mod.rs,ui/layout.rs,ui/terminal_view.rs,ui/tabs.rs (positions/hit),ui/explorer.rs:180-200,commands/terminal.rs hunk,lib.rs}; the 141 snapshot diffs by script; 04_dev_SP1.md; the four VS Code raw files above (saved under qa-artifacts/SP1-review/).

## Rule check SP1
| Rule | Verdict | Evidence |
|---|---|---|
| REAL-12 (build matches the approved design source) | pass | values equal the VS Code sources above; no screen capture (no display); pixel tests only |
| REAL (own look, no invented style) | pass | every value copied; the gap is the resize handle |
| EASE (main task not harder) | fail | tab click targets wrong with a right panel and overflowing tabs (finding 1, app.rs:1720/1731); resize pointer, hover and drag accent otherwise easier |
| GOLDEN-1 | pass | all 135 changed snapshots differ only by `│`/`─` to blank in the gap cells; 4 new; minor: red proofs cover only the card paths |
| USER-13 | pass | cards, gaps, hit areas and limits are computed in code (`layout::cards`, `Geometry`, `divider_limit`) |
| USER-21 | pass | no foreign names in the diff |
| USER-22 | fail | `theme.border` unused, stale `focus` doc (theme.rs:57), explorer.rs:191-194 still draws the focus `│` that `explorer_surface` wipes |
| USER-26 | pass | values and cursors checked against the fetched VS Code files; cell-grid deviations stated in D? (SP1) |
| design_taste (calm graphite, accent only with meaning) | pass | #0078D4 only on hover/drag; no cell added |

CHANGES_REQUESTED SP1

## Re-check R1 (9b28c681 on team/sp1)

Tools used: Read, Bash (read-only git/grep/python on saved script), Write (qa-artifacts/SP1-review/snapcmp2.py), Skill.

### Earlier findings
- [major] tab hit width: CLOSED. `AppLayout::tabs_strip()` (ui/layout.rs:27-37) = `tabs.width.min(editor.width)`; used by the draw (ui/mod.rs `tabs::render(.., layout.tabs_strip(), ..)`) and both `hit_part` calls (app.rs:1760, :1772). No other caller of `hit_part`/`positions` in non-test code uses `l.tabs.width` (divider.rs:149 is the drag maths, intended). Tests `a_tab_click_hits_the_tab_drawn_under_the_pointer_beside_a_right_panel` (divider_tests.rs:381) and `a_click_on_a_drawn_close_mark_closes_that_tab_beside_a_right_panel` (:407) build a scrolled strip (asserts < 14 tabs fit); the notes show both red with the old width.
- [major] USER-22 leftovers: CLOSED. `grep` of crates, docs, README, *.md for `theme.border`, `const BORDER`, `focused_panel_separator`, `explorer separator`, `terminal panel edge`: 0 hits. `theme.border`/`BORDER` gone from theme.rs, palette.rs and the contrast list; `focus` doc now "tab marks" (theme.rs:57); the `│` loop and `sep` style are gone from ui/explorer.rs, and ux4's new ui/changes_view.rs draws no edge column (inner = width-1, last column left to `explorer_surface`).
- [minor] `set_ime_cell` doc: CLOSED (vr-window app.rs:109-111). Module order: CLOSED (lib.rs `divider`, `divider_tests` alphabetical). Per-cell `cards.clone()`: CLOSED (index loops, `Card` is Copy, backend.rs).
- [minor] GOLDEN-1 red proofs: CLOSED. The notes now list mutation runs for hover delay, `set_pointer` change check, `off_window`, `osc22_supported`, `decorate` order, tab width.
- QC LOW gap 5 px: CLOSED. card.rs `Geometry::new` `share(cell, first)` gives the odd pixel to the card before the gap (`free - free/2`), the one after gets `free/2`: the two add to `cell - GAP*line`; test `an_odd_cell_still_leaves_exactly_four_px_between_two_cards`.
- QC LOW cursor over border: CLOSED. `decorate` is called after the cursor and underline/strike (backend.rs ~562), test `a_bar_or_outline_cursor_in_an_edge_cell_keeps_the_card_border_visible` asserts the border pixel for Bar and HollowBlock; red with the call moved back.

### Conflict resolution (ui/mod.rs)
Kept both: `side = if app.changes.shown {Side::Explorer} else if explorer.visible {...}`; `if app.changes.shown { changes_view::render } else { explorer::render }`, then `explorer_surface`, then the narrowed tab bar via `tabs_strip()`; `layout::cards`, `app.cards` intact; `pub mod changes_view` added; unused `Rect` import dropped. Changes list also gets the blanked gap column and card surface (it renders into `layout.explorer`).

### New findings
- [minor] USER-22 wording: ui/explorer.rs:3 ("a column on the right separates the panel from the editor"), :26 ("before the separator"), :30 ("keeps it off the border") still describe a separator/border; the column is now a blank gap. Same for the `Focus`/`focus` user in ui/welcome.rs:120 (accent) which theme.rs:57 omits. No behavior effect. Fix: say "the gap column" in the three comments.
- [minor] 108 snapshots lost their `assertion_line:` insta metadata line (regeneration noise). No rendered text affected.

### Snapshots (GOLDEN)
Script qa-artifacts/SP1-review/snapcmp2.py compares every modified snap (139) against team/ux4 by cell: 4166 `│` and 681 `─` become blank, nothing else, exactly the developer's claim. Exceptions confirmed by diff: `remote_explorer_{names_30x5,reading_30x6}` lose only trailing blank cells/rows; `terminal_tests::render_terminal_panel_40x12` and `render_exited_terminal_40x12` lose the "Tip ... Find in file or project" row and its `─` rule (welcome.rs history: f99656fb "drop the tip before START" is on team/ux4, so the stored text was stale; the code change is not SP1's). 4 new `divider_hover_*` files. Total 143 matches the notes.

### Decisions
D-UX4-24/26/27 hold (no focus line, VS Code values: gap 4 px, 1 px border, sash #0078D4, cursors). D? odd pixel to the card before the gap: consistent with VS Code's fixed 4 px gap, and tested.

## Rule check
| Rule | Verdict | Evidence |
|---|---|---|
| Earlier findings | pass | all closed, see above |
| GOLDEN | pass | 4166 `│` + 681 `─` to blank only; 4 explained trailing/tip exceptions; 4 new |
| USER-22 | pass (minor wording) | 0 hits for removed names across crates/docs/README; stale "separator/border" comments explorer.rs:3,26,30 |
| USER-26 | pass | values unchanged from the first review's VS Code check (agentsSizes.ts gap 4, dark_modern.json, sash.css); the fix makes the gap exactly 4 px |
| BASE-9 | pass | one `tabs_strip()` helper for draw and hit, no duplicate width maths |
| USER-21 | pass | no foreign names added |
| design_taste | pass | no added decoration; accent only on hover/drag; changes list gap blank like explorer |

APPROVED

## Re-check QP1 (095fe733 on team/sp1)

- Border fix (backend.rs `decorate(rect, cursor.map(|_| cell_bg))`): the border pixel now blends over the cell's own background, not the cursor colour, so the 1 px border has the same colour with or without a cursor (the earlier green-tinted border is gone). Cursor still visible: Block fills the whole cell and loses nothing but the 1 px border line; Bar is `2*line` wide and Underline `2*line` high, so at least `line` px stay beside the border; HollowBlock keeps three sides (the side on the border is covered, 1 px). Test `a_cursor_of_any_shape_in_an_edge_cell_keeps_the_card_border_visible` covers 4 shapes at a left-edge and a bottom-edge cell and compares to the no-cursor border pixel; red proof in the notes. Pass. Minor (no change requested): the cursor test checks only the border pixel, not that a cursor pixel remains; the reasoning above shows it does.
- qc LOW 3 (not reproduced): new test `a_click_on_any_drawn_close_mark_closes_that_tab_with_the_explorer_open` finds each drawn `x` mark by glyph between blanks, clicks it, asserts the tab closed, with the panel right and hidden and the explorer open; it uses `tabs_strip()` and `CLOSE` (now `pub(crate)`, used only by this test and tabs.rs, no dead code). Hit maths unchanged. Pass.
- Comment minors: explorer.rs:3, 26, 30 say "gap column"/"panel edge"; theme.rs:57 mentions the welcome accent. Closed; grep for "separator"/"border" in explorer.rs leaves 0 stale mentions.
- Snapshot mask: the two `divider_hover_right_*` snaps change only the temp folder name (`.tmpOJstv9`/`.tmpXA88SJ` to `.tmpXXXXXX`, same 10-char width, 3 lines each); the test replaces only that exact name, so nothing else in the screen is hidden; the old files could never pass (random name). Pass.

| Rule | Verdict | Evidence |
|---|---|---|
| GOLDEN | pass | only the folder name changed in 2 snapshots; no other .snap touched |
| USER-22 | pass | no stale separator/border comments left in explorer.rs |
| BASE-9 | pass | border base colour chosen in one place |
| USER-26 / USER-21 / design_taste | pass | no new value, name or decoration |

APPROVED
