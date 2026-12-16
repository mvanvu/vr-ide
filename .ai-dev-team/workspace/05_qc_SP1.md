# QC SP1 (worktree a2db629a, debug build, Xvfb :96 1280x800, temp HOME)

Engines: Xvfb + xdotool + ImageMagick `import`; cursor read via XFixes `XFixesGetCursorImage` (cursor name) - worked. --tui via a pty script (tui.py). Evidence in qa-artifacts/SP1-qc/ (shots/, flow.sh, tui.py, tui_out*.txt, ts2.log).

| # | Check | How | Evidence | Result |
|---|---|---|---|---|
| 1 | Three cards, rounded corners, status flat (1200x760) | shots/b_cards.png, pixel dump | explorer/editor/terminal separate cards; status bar full-width flat | pass |
| 2 | Same at 900x600 | shots/c_900.png | same look | pass |
| 3 | Radius ~8 px | corner profile of editor bottom-left (x295,y440..448) | curve starts 4-5 px above bottom, ends 6 px right; consistent with r=8 circle, no anti-aliasing (known) | pass |
| 4 | 1 px border ~15% fg | sample | 393A3B over #1F1F1F, 343435 over #181818 (=204*0.15 blend) | pass |
| 5 | Gap ~4 px | row y=300 x289 border / x295 border; col x700 y448 / y454; 900: y343 / y349 | window colour between borders = 5 px at both sizes (spec 4) | pass with note (S3) |
| 6 | No glyph cut at corners | terminal filled with Z (shots/d_full.png, z_BL.png, z_BR.png); editor first/last cells | glyphs intact at bottom-left/bottom-right; the cursor block in the last cell overpaints the 1 px border and is clipped by the arc | pass, note (S3) |
| 7 | Colours | pixel sample | editor #1F1F1F, explorer/terminal/tab bar/status #181818, window bg #1F1F1F | pass |
| 8 | REQ 25 cursor | XFixes name | editor body `text`; terminal gap row `ns-resize`; terminal tab-bar empty part `ns-resize`; terminal body `text`; back off gap `text` | pass |
| 9 | Hover accent delay | shots/e_hover_100ms vs e_hover_600ms | 100 ms: #1F1F1F; ~600 ms: 4 px (y344..347) of #0078D4; gone after leaving (h_off.png) | pass |
| 10 | Drag resize keeps accent | drag gap 346->230, shots/f_dragging.png | terminal 75x9 -> 75x15, accent line shown during drag, cursor ns-resize after release | pass |
| 11 | Selection next to the gap | Shift+drag in terminal (g_sel_term.png): highlight + PRIMARY filled; plain drag in editor bottom row beside gap (g_sel_editor.png) selects; TS2 harness `tests/window/run.sh` a1..f | all 10 ok | pass |
| 12 | --tui 80x24 | tui_out3.txt | row 11 blank, bg #1F1F1F, no line glyph; editor #1F1F1F; panel rows #181818; tab bars/status #181818 | pass (explorer not shown in --tui run: ctrl+e did not open it in my pty; the explorer-gap in --tui is covered only by developer snapshots) |
| 13 | No regression | explorer tints orange M / green U,R readable on #181818 (b_cards.png); terminal colours/selection TS2 all ok | pass |

## Findings
- S3 (low): visible gap between card borders is 5 px, not 4 (grid rounding), at both sizes. Pointer hit area is the whole 21 px cell row (ns-resize also over ~5 px of the editor/terminal card edge), expected from the cell model.
- S3 (low): terminal cursor in a corner/edge cell overpaints the card border.
- Observed, not a defect: only the terminal edge is draggable (vertical explorer/editor gap shows `text` cursor), as the developer stated.

## Rule check
| Rule | Status | Evidence |
|---|---|---|
| REQ 26 | pass (gap 5 px note) | rows 1-7 |
| REQ 25 | pass | rows 8-11 |
| REAL, EASE, GOLDEN | pass | pixel/cursor measurements, TS2 regression green |
| BASE-34 | pass | no UA/endpoints |
| BASE-50 | pass | no project-tree edits; all in qa-artifacts/SP1-qc |

QC_PASS SP1

## Re-check R1 (build 9b28c681, debug, Xvfb :96 1200x760, temp HOME; evidence in qa-artifacts/SP1-qc/: shots/{r_*,t*,u*,v_*}.png, tui_r1_*.txt, ts2_r1.log, tui2.py/tui3.py)

| # | Check | How | Evidence | Result |
|---|---|---|---|---|
| R1 | Gap between card borders (was 5 px) | column x700, y440..460 of shots/r_open.png (editor above terminal) | border 393A3B y449, window colour y450..453 = 4 px, border 343435 y454; right panel: border x713, gap x714..717, border x718 | pass (4 px) |
| R2 | Terminal cursor in an edge cell vs 1 px border | cursor parked in the bottom-left cell (`printf '\033[33;1H'; sleep`), pixels around x720..729, y731..735 (shots/u2.png, u2_BL.png zoom, u3_4.png, u3_6.png) | block cursor: D0D4DA at y734 x725 where the border (343435) runs; underline cursor (CSI 4 q): D0D4DA at y734 x725/728; bar (CSI 6 q): border row intact at y734 x725..729 | FAIL for block and underline (low); bar ok |
| R3 | Tab label click with right panel, window | terminal_position=right, 8 file tabs, bar narrowed (t6); click label at x300 -> tieng_viet became active (t7); click at x377 landed on the tab drawn there (tab 8 active, t8) | shots/t6..t8.png | pass |
| R4 | Tab close mark with right panel, window | click on the drawn x of tab 7 (x436,y12) | tab 7 closed, list 5,6,8, active kept (t9.png) | pass |
| R5 | Tab label and close mark with right panel, --tui 120x30 (no explorer) | tui2.py: ctrl+` (panel right), click close mark of tab 7 | tab 7 removed (tui_r1_h.txt: 7,8 -> 6,8); label click with explorer+panel: tab 7 became active (tui_r1_b.txt) | pass |
| R6 | No leftover │ / ─ in the explorer column, --tui | explorer only, explorer+panel dumps | grep │ ─ = 0 in tui_r1_a/j/h.txt (the pre-SP1 X5 binary shows `+ │ tab_file...` in the same dump, so the check can see it) | pass |
| R7 | Changes view (palette "Changes: Review", ctrl+shift+g is not sendable in the pty) --tui | tui_r1_m.txt | list of M/D/R/U rows from col 0, no │ or ─ anywhere on screen | pass |
| R8 | Cards, border tone, cursor over gap | shots/r_open.png; XFixes name | three cards, borders 393A3B/343435 as before; gap `ns-resize`, editor/terminal bodies `text`; vertical gap `ew-resize` | pass |
| R9 | Hover accent after ~300 ms | 100 ms: gap 1F1F1F; ~600 ms: 0078D4; after leaving: gone (r_h100/r_h600/r_off) | y450..452 accent over a 4 px gap, y453 stays window colour (same pattern on the vertical gap x714..716, x717 window colour) | pass; note: accent shows 3 of the 4 gap px (4 px sash is centred on the cell, the border row paints over its first px) |
| R10 | Drag resize | drag vertical gap 715 -> 500 | terminal 53x33 -> 77x33, accent shown during drag (v_drag.png), `ew-resize` after release | pass |
| R11 | Window harness | `bash tests/window/run.sh <SP1 binary>` | ts2_r1.log: 10 ok, "all checks passed" | pass 10/10 |

## Findings (R1)
- S3 (low, one of my two earlier lows still open): the terminal cursor in the bottom row paints over the 1 px card border for the block (default) and underline shapes; only the bar shape keeps it. Repro: terminal at the bottom-left cell (`printf '\033[33;1H'; sleep 60`), zoom shots/u2_BL.png: cursor colour D0D4DA on the border row y734 (should be 343435). The dev's test covers bar and outline only.
- S3 (low, observation): in --tui with the explorer open, clicking the drawn close mark of a tab (cols checked 55..64, 82, 107 with the explorer open) only activates/scrolls and never closes the tab, with or without the right panel; the pre-SP1 X5 binary behaves the same (c107 case), so it is not caused by this round, but the review's MAJOR (close mark) is proven only without the explorer (--tui) and in the window.
- Gap 4 px: closed.

## Rule check
| Rule | Status | Evidence |
|---|---|---|
| REQ 26 | pass, one low open (R2) | R1, R2, R8 |
| REQ 25 | pass | R8-R10 |
| EASE (tab hits beside the right panel) | pass | R3-R5 |
| USER-22 (no leftover separator glyphs) | pass | R6, R7 |
| REAL, GOLDEN | pass | pixel measurements, harness 10/10 |
| BASE-34 | pass | no UA/endpoints |
| BASE-50 | pass | no project-tree edits; all in qa-artifacts/SP1-qc |

QC_PASS SP1 (two lows left: cursor over the border for block/underline in an edge cell; --tui close mark with the explorer open, same as before this round)

## Re-check QP1 (HEAD 095fe733, rebuilt; evidence qa-artifacts/SP1-qc/shots/q_{block,under,bar}.png, tui_qp1_{d,e}.txt)

| # | Check | Evidence | Result |
|---|---|---|---|
| Q1 | LOW 1: cursor in the bottom-left terminal cell vs the 1 px border (same spot, `printf '\033[33;1H'; sleep`) | border row y734: block (CSI 2 q) x725/728/729 = 343435; underline (CSI 4 q) = 343435; bar (CSI 6 q) = 343435 (cursor colour D0D4DA only on y733 inside the card) | pass, closed |
| Q2 | LOW 3: --tui close mark with the explorer open | My harness error: the dump lines carry a 3 char "NN\|" prefix and I used the column from the prefixed line, so my clicks were 3 cells right of the x. With the exact column read from the dump (x of first tab at screen column 53, SGR 1-based 54): explorer only, tab 6 closed (list 6,7,8 -> 5,7,8); explorer + right panel, tab 7 closed (7,8 -> 6,8); one cell left (53) only activates the tab. | LOW 3 withdrawn; close mark works with the explorer, with and without the right panel |

## Rule check
| Rule | Status | Evidence |
|---|---|---|
| REQ 26 | pass | Q1 |
| EASE (tab hits) | pass | Q2 |
| BASE-34, BASE-50 | pass | nothing outside qa-artifacts/SP1-qc |

QC_PASS SP1
