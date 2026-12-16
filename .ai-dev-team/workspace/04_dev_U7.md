# U7 — box-drawing lines centred in the cell (window renderer)

Worktree `.worktrees/u7` (branch team/u7). Side: fe (vr-window renderer only; no input/, no vr-ide).

## Cause
vr-window drew U+2500–U+259F from the font: `FontSet::rasterize` shaped the character and placed the font's image at
its own advance and left bearing. The cell width is the *rounded* advance of "M", so a font's `│` (its stem drawn
at half its own advance, plus bearing, plus anti-aliasing across two pixel columns) does not land on the cell's
pixel centre; a fallback face with another advance makes it worse. `reach_cell_edges` only stretched the
glyph vertically, nothing fixed the horizontal position. The terminal buffer was already right (U3 test).

## What changed (files)
- `crates/vr-window/src/font/boxdraw.rs` (new, `pub(crate) mod boxdraw` of font.rs): draws every character of
  U+2500–U+259F as a full-cell alpha mask from the cell size:
  - arms table (up, right, down, left; 0 none / 1 light / 2 heavy / 3 double) for ─━│┃, the 64 joints
    U+250C–U+254B, the doubles U+2550–U+256C and the half lines U+2574–U+257F;
  - light thickness = `CellMetrics::line` (font px / 14), heavy = 2x, double = two rails a rail apart
    (`double_rail`: one thickness per cell for every double glyph, thinned so the rails keep a pixel free on
    each side);
  - band placement `band(n, t) = (n - t + 1) / 2`: exact centre when cell and line share parity, else half a
    pixel right of centre (never left);
  - each arm runs from its cell edge across the perpendicular band, so corners close and every arm meets the
    straight line of its weight at the edge;
  - double junctions: centre square with walls on sides without an arm; mixed single/double drawn once and
    transposed for the other orientation;
  - dashes (2/3/4 per cell), rounded corners (anti-aliased quarter arc, ≥1 px straight at each edge),
    diagonals corner to corner (anti-aliased), block elements (eighths, halves, quadrants, shades 25/50/75 %).
- `crates/vr-window/src/font.rs`: `rasterize` returns the `boxdraw` mask for those characters before shaping
  (font rendering unchanged for everything else); `reach_cell_edges` and `EDGE_SLACK` now cover only the
  powerline range U+E0B0–U+E0BF (docs updated).
- `crates/vr-window/src/backend/tests.rs`: six tests + helpers (`lit_cols`, `lit_rows`, `middle`, `box_mask`).

## Tests added (backend/tests.rs)
- `a_vertical_line_is_centred_in_odd_and_even_cells` — │ ┃, widths 5..=24, heights 14/17, line 1..=3: lit
  columns identical on every row (full height) and their middle within ±0.5 px of w/2.
- `a_horizontal_line_spans_the_full_cell_width` — ─ ━: every column lit on the same rows, centred ±0.5 px.
- `a_cross_meets_at_the_centre` — ┼ takes │'s columns and ─'s rows at the edges; the crossing pixel is lit.
- `every_box_arm_meets_the_straight_line_at_the_cell_edge` — every arms-table char, 4 widths x 3 heights x 2
  line sizes: each arm's edge pixels equal the straight line of its weight; an edge without an arm is dark.
- `double_corners_and_half_blocks_tile_the_cell` — ╬ centre open; ▀+▄ and ▌+▐ sum to exactly 255 per pixel;
  █ full; non-box clusters return None.
- `stacked_vertical_lines_join_on_the_cell_centre` — through `PixelBackend`: │ in two stacked cells is pure fg
  in the same columns from the top of the upper cell to the bottom of the lower one, centred ±0.5 px.
The mask tests need no installed font (pure function); the backend test uses the existing shared FontSet
(cell metrics) but the glyph itself is procedural.
Existing font tests `box_and_block_glyphs_touch_the_cell_edges`, `box_junction_arms_line_up_with_the_lines`
and `a_meeting_box_line_fills_toward_the_filled_cell_beside_it` still pass.

## Red proof
Run with the boxdraw hook disabled (font.rs copied to `qa-artifacts/U7/`, mutated, run, restored, `cmp` ok):
`stacked_vertical_lines_join_on_the_cell_centre` FAILED — `assertion failed: !cols.is_empty()`: the font's `│`
has no fully covered column at the cell top (stroke split across two anti-aliased columns / off the pixel
grid). With the fix: pass.

## Commands
- `run-heavy.sh cargo check -p vr-window --all-targets` → Finished, no warnings.
- `run-heavy.sh cargo test -p vr-window` → `test result: ok. 95 passed; 0 failed` (two earlier runs found the
  double-rail cases at w7/line2 — rails touching the cell edge, then the single line thinned with the rails —
  both fixed in boxdraw.rs).
- rustfmt --check on the three changed files: ok (arm tables `#[rustfmt::skip]` to keep 8 per row with the
  glyph comment).

## Snapshots expected to change
None in vr-window (no snapshot tests). vr-ide snapshots are terminal-buffer text, not pixels: none change.

## Self-review
- Every box/block char now goes through boxdraw regardless of bold/italic (lines keep one weight so they join;
  bold box glyphs are no longer thicker). Intentional.
- Cells forced to 2 wide draw the glyph across both cells (box width = 2 cells), same as before.
- Shades are flat alpha, not dither patterns.
- No change to `meet_color` / `fill_toward`; the meeting-line test still passes (glyph pixels are now pure fg).
- Odd/even parity: when cell and line differ in parity the line sits half a pixel right of the exact centre;
  the welcome calendar divider can no longer look shifted left.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | 6 tests above; 95/95 vr-window tests pass |
| BASE-4 | pass | only font.rs, new font/boxdraw.rs, backend/tests.rs; no input/ or vr-ide edits |
| BASE-6 | pass | comments describe behaviour, none narrate history |
| BASE-14 | pass | check and tests ran as background tasks, read once each |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt only on boxdraw.rs, font.rs, backend/tests.rs |
| BASE-51 | pass | font.rs copied to qa-artifacts/U7 before the red-proof mutation; restored and `cmp` clean |
| BASE-54 | pass | target, logs and backups only in qa-artifacts/U7 |
| COST-5 | pass | all background tasks finished; nothing left running |
| COST-8 | pass | edits with Edit / perl -pi; no script writes project files |
| COST-15 | pass | no snapshots regenerated (none affected) |
| REAL-6 | pass | no user-facing copy added |
| GOLDEN-1 | pass | snapshot impact stated: none |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys." | pass | no key added or changed |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | line geometry computed from cell metrics in code |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no such names written |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | nothing removed by name; the font path for box glyphs is replaced, not kept as a fallback |
| USER-30 "minimal, nvim-like density; no decoration that costs space; a colourful themed look with its own background." | pass | glyphs fill the same cell; no new decoration |

n-a: BASE-1, BASE-2, BASE-5, BASE-7, BASE-8, BASE-9, BASE-10, BASE-11, BASE-12, BASE-13, BASE-15, BASE-16, BASE-17, BASE-18, BASE-19, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-55 (renderer-only change: no data, network, security, process or doc surface)
n-a: COST-1, COST-2, COST-3, COST-4, COST-6, COST-7, COST-9, COST-10, COST-11, COST-12, COST-13, COST-14, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39 (one check and the task's crate tests only)
n-a: REAL-1, REAL-2, REAL-3, REAL-4, REAL-5, REAL-7, REAL-8, REAL-9, REAL-10, REAL-11, REAL-12, REAL-13, EASE-1, EASE-2, EASE-3, EASE-4, EASE-5 (no screen, copy or flow change; glyph pixels only)

DONE U7
