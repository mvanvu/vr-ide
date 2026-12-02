# V1 — stacked Vietnamese marks lose the top tone mark when drawn

Worktree: .claude/worktrees/v1 (branch v1-task, base master 1ec2269). Side: fe. Skills: ai-dev-team:implementation (bug mode), superpowers:systematic-debugging, superpowers:test-driven-development.

## Tools available
Bash, Read, Edit, Write, Skill, Agent, Artifact, ToolSearch (deferred: Monitor, TaskStop, ...).

## Progress
- read common brief, board row, AC-21, D83, vr-telex F1 handover
- measured: ink extents + glyph dumps (tests/v1_probe.rs, throwaway); root cause = DejaVu Sans Mono lacks U+1EA4.. precomposed stacked letters, HarfBuzz decomposes to â+U+0301 and the font does not stack the tone: it lands in the next cell (x 12..16 in a 9px cell) and the cell clip drops it; secondary: vertical clip of hooks/dots at default and lower line heights
- red tests written: backend stacked_vietnamese_marks_draw_above_the_lower_mark (top rows 2 vs 2), font sweep (11617 cut glyphs), bold fit red; box-drawing touch test green before fix
- fix in crates/vr-window/src/font.rs: fallback family for clusters the configured family cannot keep in its cells (line-box rule), last-resort stacking, fit_width for wider fallback letters, cell height/baseline from probe ink, box-drawing edge stretch; lib tests 72/72 green (15 s)
- red proof of the final backend test against master font.rs: "ấ differs from â above the letter's body" assertion failed (left == right); restored, cmp identical
- throwaway tests/v1_probe.rs deleted; rustfmt on the 2 changed files
- GUI harness: qa-artifacts/V1/gui.sh + vi-shell.sh (headless GNOME sandbox via vr-telex tests/e2e/lib.sh, read-only reuse; screenshot via org.gnome.Shell.Screenshot); before/after debug builds running in background (build-before.sh, run-heavy)
- GUI before/after screenshots taken: qa-artifacts/V1/{before,after}.png + *-term-zoom.png
- clippy found manual_checked_ops in font.rs `narrow`, fixed with `checked_div` (same behaviour); vr-window 72/72 and the guard rerun green

## Root cause (measured; the suspected vertical clip was only part of it)
- Measurement (throwaway tests/v1_probe.rs, now deleted): with the default family (fontconfig `monospace` = DejaVu Sans Mono) at 11 pt / 1.2 the cell is 9x18, baseline 14. `ấ` has the same ink rows as `â` (2..14). Bitmap dump at 20 pt: `ấ` = 2 images, `â` at left 1 and the acute at **left 22 in a 16 px cell**, at the circumflex's height.
- `fc-list :charset=1ea5` does not list DejaVu Sans Mono: the font has no precomposed Ấ..Ỹ letters with stacked marks (ấ ầ ẩ ẫ ắ ẳ ẵ ế ề ể ễ ố ồ ổ ỗ ử Ử ...; 32 of the letters, caps included). HarfBuzz (cosmic-text) decomposes U+1EA5 to `â` + U+0301, and the font does not stack U+0301 on `â` (no mark-to-mark), so the acute keeps its own pen position in the **next cell**. `backend.rs` `paint` clips each glyph to its cell (`canvas.rs` `draw_glyph`), so the tone is dropped and the cell is pixel for pixel `â`. That is the user's "bấm -> bâm".
- The vertical part the brief suspected is real too, but smaller: at the default size the hook of Ả/Ỷ/Ở (decomposed in DejaVu) reaches 1 px above the cell; at line height 1.0 Â/Ấ lose 1-3 rows, the dot below of bold ạ is cut, and at 0.5 most letters lose half their height. Other fonts (Noto Mono) lose 3 rows at the default size.
- Horizontal overhang of 1 antialiased column happens for plain ASCII (W w M A K R ...) at 8/9/11/14/20/28 pt (the cell width is the advance rounded to the nearest pixel). That predates this task and is not about marks (see "Out of scope").

## Fix (crates/vr-window/src/font.rs)
1. `rasterize`: shape the cluster in the configured family. If an image lies wholly outside the cluster's cells, or a mark image (index > 0) reaches more than 1 px past them (`has_strays` / `is_stray`), try fallback families (`fallback_families`: installed MONOSPACE_CANDIDATES, then other monospaced faces, at most 12). Take the first one that keeps the cluster in its cells and whose ink fits the configured family's line box (the ink of its full block U+2588, `line_box`). Otherwise take the shortest fitting one. Without the line-box rule Noto Sans Mono (listed first) won: its capitals with stacked marks reach 1.375 em, which grew the 12 pt cell from 19 to 26 px. On this machine Liberation Mono is picked. This is the Pango/VTE behaviour of falling back per cluster to a face that draws it.
2. `fit_width`: a fallback letter wider than the cells (Liberation's Ử horn sticks 2-3 px out of an 11 px cell) is shifted in or narrowed by area averaging (`narrow`), so nothing is clipped.
3. `stack_strays`: last resort when no installed family fits. Stray marks are moved back into the cell and lifted above the rest of the ink, so the tone still shows.
4. `apply` + `probe_ink`: the cell height is `max(round(font_px*line_height), ink height of PROBE)`, where PROBE is the Vietnamese letters with marks above or below plus `gjpqy`, drawn through the same rasterize path. The baseline stays centred, clamped so the probe ink fits. Default cell: 11 pt 9x18 -> 9x19, 12 pt 10x19 -> 10x20, 14 pt 11x22 -> 11x24. apply costs 6-10 ms in release, 80 ms in debug.
5. `reach_cell_edges`: box-drawing, block and powerline glyphs (U+2500-259F, U+E0B0-E0BF) whose ink reaches the family's line box are stretched to the cell edge when the cell is taller than that box. Borders keep joining where they did before.
- backend.rs and canvas.rs are unchanged: the cell clip is kept, since it is what keeps damage tracking correct. The editor and the terminal both draw through `PixelBackend::paint` -> `FontSet::glyph`, so one fix covers both (screenshot shows both).

## Tests (test first)
- `backend::tests::stacked_vietnamese_marks_differ_from_the_lower_mark_alone` (crates/vr-window/src/backend/tests.rs): 16 triples (a/â/ấ ... A/Â/Ấ, Ă/Ẳ, Ê/Ế, Ô/Ổ) at 12 pt, 11 pt, 11 pt x1.0 and 20 pt x1.0, drawn through PixelBackend. Checks: ink stays in the cells, the stacked letter has ink above the base letter's body, and its cell differs from the one-mark letter in the rows above the body. **Red against master font.rs**: `assertion left != right failed: ... 12 pt ...: ấ differs from â above the letter's body`. Green after the fix.
- `font::tests::every_vietnamese_letter_fits_its_cell_at_every_size_and_line_height`: all 134 letters, sizes 6-40 pt x line heights 0.5/1.0/1.2/2.0, plus 0.8/1.5/4.0 at 11 pt and scales 1.25/1.5/2. Checks: no image outside the cell, no row cut, horizontal overhang no larger than plain letters (WwMmƯƠươ) in the same config. Red before (first draft: 11617 cut glyphs), green after.
- `font::tests::bold_vietnamese_letters_fit_their_cell`: red before (`bold ạ: 5..17 in height 15`), green after.
- `font::tests::box_drawing_glyphs_still_touch_the_cell_edges` (│ █ ┃ ║ at every size, line heights 0.5-1.2): green before, red during development when the cell grew (9 pt `│: 1..16 in 16`), green after the edge stretch.
- `font::tests::stray_marks_are_stacked_into_the_cell_above_the_rest`, `font::tests::wide_fallback_letters_are_fitted_into_the_cell`: unit tests of the last-resort and narrowing helpers.
- Updated: `grid_size_comes_from_the_pixel_size_and_the_cell_size` (12 pt cell 19 -> 20, comment says why), `resize_relays_the_grid_and_scale_grows_the_cells` (scale 2: 38 -> 40). The old `combining_sequences_are_one_glyph_in_one_cell` still passes.

## Commands (real output, trimmed)
- `run-heavy.sh cargo test -p vr-window` -> `test result: ok. 72 passed; 0 failed` (lib) + `0 passed` (doc); log qa-artifacts/V1/test.log
- guard as written: `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` -> `Finished dev profile`, `guard rc=0` (only the existing vr-ide manifest warning about vr-remote); log qa-artifacts/V1/guard.log. The first run failed on clippy::manual_checked_ops in my `narrow`; fixed and rerun.
- `rustfmt --edition 2024` on crates/vr-window/src/font.rs and crates/vr-window/src/backend/tests.rs only.

## GUI proof (gate 30, real build)
- `qa-artifacts/V1/build-before.sh` (run-heavy): debug `vr-ide` built from the worktree with master's font.rs (before) and with the fix (after). font.rs was swapped from a copy and restored with cp, `cmp` identical ("font.rs restored (cmp identical)").
- `qa-artifacts/V1/gui.sh <bin> <run dir> <png>`: a throwaway headless GNOME session (vr-telex `tests/e2e/lib.sh`, sourced read-only: own D-Bus bus, HOME, XDG_*, runtime dir, guard against the live desktop). vr-ide opens `ws/vi.txt` in the editor; ctrl+` is sent through vr-telex's `inj.py` (Mutter RemoteDesktop) to open the terminal, whose $SHELL `qa-artifacts/V1/vi-shell.sh` prints "bấm tiếng Việt: ấ ầ ẩ ẫ ậ ắ ằ ẳ ẵ ặ ế ề ể ễ ệ ố ồ ổ ỗ ộ Ấ Ẳ Ế Ổ" and a box/horn line. The screenshot is taken with org.gnome.Shell.Screenshot. Cleanup stopped only the run's tagged processes ("cleanup: stopped 19 tagged processes", both runs exit 0).
- `qa-artifacts/V1/before.png`, `before-term-zoom.png`: editor and terminal show "bâm tiêng Viêt: â â â â ậ ă ằ ă ă ặ ê ê ê ê ệ ô ô ô ô ộ Â Ă Ê Ô" (reproduced).
- `qa-artifacts/V1/after.png`, `after-term-zoom.png`: both show "bấm tiếng Việt: ấ ầ ẩ ẫ ậ ắ ằ ẳ ẵ ặ ế ề ể ễ ệ ố ồ ổ ỗ ộ Ấ Ẳ Ế Ổ" whole, Ử now has its hook, and the box line is unchanged.
- The after binary predates the `checked_div` clippy fix in `narrow` (same result for every input; the unit test covers it).

## Reuse
| Need | Found | Decision |
|---|---|---|
| headless GUI + screenshot | vr-telex tests/e2e/lib.sh (iso_env, guard, start_shell, screenshot, wait_win) + F1 inj.py | reused read-only, nothing changed in vr-telex |
| font fallback list | font.rs MONOSPACE_CANDIDATES | reused as the first fallback candidates |
| glyph test helpers | backend/tests.rs `changed`, `cell`, `palette`, `fonts` | reused |

## Out of scope (noted, not changed)
- The cell width is `round(advance)`, so plain ASCII W/w/M/A/K/R/_ overhang the cell by one antialiased column at 8/9/11/14/20/28 pt in DejaVu Sans Mono, and the clip cuts that column. This predates V1 and is not about marks; a fix (ceil, or glyph narrowing for the primary family) would change the column count at many sizes, so it is a product decision.
- Powerline glyphs are not in DejaVu Sans Mono; the fallback's U+E0B0 does not reach the cell edges either before or after (unchanged).

## Capability index additions
- `vr_window::font` (private): `FontSet::rasterize` now falls back per cluster to a family that keeps it in its cells (`fallback_families`, `line_box`), and `fit_width` / `narrow` (area-average horizontal resample of glyph images). The cell height comes from `probe_ink` (PROBE letters).
- `.ai-dev-team/workspace/qa-artifacts/V1/gui.sh`: screenshot of the real vr-ide GUI in a throwaway headless GNOME session (args: binary, run dir, png name; SHELL stand-in script prints the test text).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-21 | pass | stacked letters whole in terminal and editor: after.png / after-term-zoom.png against before.png; rasterize tests `stacked_vietnamese_marks_differ_from_the_lower_mark_alone` (red on master, green) and `every_vietnamese_letter_fits_its_cell_at_every_size_and_line_height` (all 134 letters, 6-40 pt, line height 0.5-4.0, scale 1-2) |
| D83 | pass | user bug driven on a real GUI build (gate 30): before/after screenshots of the debug build, same text as the report |
| BASE-1 | pass | `git status`: only crates/vr-window/src/font.rs and crates/vr-window/src/backend/tests.rs; backend.rs/canvas.rs needed no change (the clip stays, root cause was in rasterize) |
| BASE-2 | pass | no public API change (FontSet/CellMetrics/GlyphImage unchanged); the cell metrics values change by design (documented) |
| BASE-3 | pass | red tests above (backend red on master font.rs; sweep 11617 cut, bold ạ) before the fix |
| BASE-4 | pass | Commands section with real output; logs qa-artifacts/V1/test.log, guard.log, gui.log, build.log |
| BASE-5 | pass | builds/tests/clippy/GUI through run-heavy.sh in background tasks |
| BASE-6 | pass | English why-only comments (rasterize, fit_width, reach_cell_edges, apply) |
| BASE-9 | pass | no input boundary or secret touched; glyph data bounds: resample index math covered by unit test, cluster length capped as before |
| BASE-10 | pass | iteration ran `cargo test -p vr-window --lib <filter>`; the whole package once at the end |
| BASE-14 | pass | builds, GUI runs, tests and guard as background tasks (bu5hsjdy3, bmjqe0skg, bbqw6rp9r, bsb2hieo6); turn ended while each ran |
| BASE-15 | pass | killed nothing by name; the GUI cleanup stops only processes carrying this run's VRT_E2E_TAG |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes created at start, a progress line per step |
| BASE-23 | pass | sizes 6-40 pt, line heights 0.5-4.0, scales 1-2, bold, caps and lowercase; terminal and editor in the GUI |
| BASE-24 | pass | no git add/commit/stash |
| BASE-25 | pass | guard as written, `guard rc=0` (guard.log) |
| BASE-37 | pass | runtime defect reproduced first (measurement + red test + before.png), root cause named with numbers |
| BASE-38 | pass | rustfmt on the 2 changed files only; `cargo fmt --all --check` clean |
| BASE-51 | pass | the debug eprintln and the master font.rs swaps were made from copies in qa-artifacts/V1 (font.rs.before-debug, font.rs.fixed), restored with cp, `cmp` identical |
| COST-3 | pass | no sleep/pgrep polling by me (the sandbox helper's bounded waits are inside the harness) |
| COST-8 | pass | edits with Edit/perl -pi; no python heredoc edits |
| COST-9 | pass | nothing left running: all background tasks completed, the headless shells and vr-ide were stopped by cleanup |
| COST-13 | pass | throwaway scripts in qa-artifacts/V1 (build-before.sh, gui.sh, vi-shell.sh); probe test deleted |
| COST-22 | pass | worktree target/ kept until merge; no release build |

n-a: BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change; unicode-width was already a vr-window dependency) · BASE-11, BASE-13 (worktree only; vr-telex only read and run read-only, nothing written there) · BASE-18 (no agents started) · BASE-26, BASE-27, BASE-29, BASE-31, BASE-32, BASE-40, BASE-41, BASE-43, BASE-46, BASE-49 (no rewrite, shared data, browser, outward write, credentials, schema or installed-program probing) · BASE-34 (no blocked source) · BASE-45 (AC-21 cited as in the spec) · BASE-50 (developer, not verifier) · COST-4, COST-6, COST-11 (no web UI sweep, audit or e2e target)

DONE

## Fix round 1
Worktree .claude/worktrees/v1, master merged (0f52370, D60). Tools: Bash, Read, Edit, Write, Skill, Agent, Artifact, ToolSearch.
### Progress
- read common brief, review_V1.md, D86; merged master
- red tests (with compile-only stubs): junction arms 344 steps; solid-row touch (6pt │ 1..10 in 10, ▀ gaps); fallback_families_never_change_the_cell_size (6pt: 10 alone vs 13 with fallbacks); fit_height (-2,3 vs 0,5); fallback order (load order kept)
- code: reach_cell_edges keeps rows and repeats the edge row (EDGE_SLACK 2, faint edge row → solid); probe_ink only the configured family's own glyphs; fallback picked by fitting the cell, then fit_height; order_fallbacks sorted; glyph_in(cells) + paint passes cell_width; vr-window font:: 15/15, backend:: 28/28 green
- forced-width paint test red by mutation (paint back to glyph(): "Ử: the forced-wide cell uses the two-cell glyph" failed), restored from copy, cmp identical
- whole vr-window + guard (run-heavy, background): 78/78; guard first failed on rustfmt import order in my new test (inserted after rustfmt), rustfmt on that file, guard rerun rc=0; debug vr-ide built
- GUI: round1/default.png and round1/14pt-1.5.png (+ *-term-zoom.png); both runs "cleanup: stopped 19 tagged processes", exit 0

### Findings
| Finding | Reply |
|---|---|
| [major] font.rs `reach_cell_edges` resamples box/block glyphs, arms step, ▀ gap | fixed: font.rs:506 keeps every source row at its position and repeats the outermost solid row up to the cell top / down to the cell bottom; an edge counts as reaching the font's block box within `EDGE_SLACK` = 2 px (font.rs:38); a faint antialiased edge row (end of stroke inside a pixel) takes the solid row next to it; the diagonals ╱╲╳ are left alone. Tests `box_junction_arms_line_up_with_the_lines` (├┼┌└┤┐ vs ─, ╠╣ vs ═, ┣ vs ━ in the arm column, 11 sizes 6–40 pt × line heights 0.5/0.8/1.0/1.2/1.5/2.0/4.0; red: 344 steps) and `box_and_block_glyphs_touch_the_cell_edges` (│█┃║├┼╠ both edges, ▀└ top, ▄┌ bottom, solid ink rows, same grid; red: 6 pt │ 1..10 in 10 and ▀ gaps) |
| D86 cell height from the primary font; fallback fitted, never grows the cell | fixed: `probe_ink` (font.rs:575) measures only clusters every glyph of which comes from the configured family (`shape` now returns that flag); `rasterize` (font.rs:413) picks the first fallback whose ink fits the cell, else the shortest, then `fit_height` (font.rs:732) moves it into the cell or squashes it by area averaging. Test `fallback_families_never_change_the_cell_size`: metrics over the full font database = metrics over a database holding only the configured family, 11 sizes × 0.8/1.0/1.2/1.5 (red: 6 pt 13 vs 10 px); `tall_fallback_letters_are_fitted_into_the_cell_height` (unit) |
| [minor] fallback order from `db.faces()` load order | fixed: `order_fallbacks` (font.rs:770) — installed candidates in their fixed order, then the other monospaced names sorted, deduped case-insensitively, capped; test `fallback_order_does_not_depend_on_the_font_load_order` (injected names, red: load order kept) |
| [minor] tests.rs:78,432 expected 20/40 depend on installed fonts | fixed: `grid_size_comes_from_the_pixel_size_and_the_cell_size` asserts `height >= 19` and `assert_holds_tall_letters` (Ấ Ẳ Ổ ỗ ậ Ỵ g j y wholly inside the cell, whichever font draws them); `resize_relays_the_grid_and_scale_grows_the_cells` asserts `2 * small - 1 <= big` plus the same check; D86 test above runs on whatever fonts are installed |
| [minor] `box_width` ignores ForcedWidth | fixed: `FontSet::glyph_in(cluster, style, cells)` (font.rs:295; cache slot keyed by cells too), `paint` passes `cell_width(cell)` (backend.rs:502). Tests `a_forced_wide_cell_draws_the_two_cell_glyph` (backend; red by mutation: "Ử: the forced-wide cell uses the two-cell glyph") and `a_cluster_asked_for_two_cells_is_fitted_into_two_cells` (font) |
| [minor] BASE-6 doc comment tests.rs:852 tells history | fixed: now "A letter with two stacked marks draws its top mark even when the font lacks the precomposed glyph and does not stack the decomposed tone on the lower mark …" (tests.rs:873) |
| [minor, uncertain] Noto-only machine grows rows ~37 % | fixed by D86 (cell from the configured family alone), proven font-independently by `fallback_families_never_change_the_cell_size` |

### Files changed (round 1)
- crates/vr-window/src/font.rs — reach_cell_edges, rasterize(cells), shape(+own flag), probe_ink, fallback_families/order_fallbacks, glyph_in, fit_height, resample (narrow now uses it), vertical_ink, solid_edge, EDGE_SLACK; tests
- crates/vr-window/src/backend.rs — paint: `glyph_in(symbol, style, width)` (1 line)
- crates/vr-window/src/backend/tests.rs — font-independent cell-height asserts, doc comment, forced-width test

### Commands (real output, trimmed)
- red phase (compile-only stubs, removed before green): `cargo test -p vr-window --lib -- font::tests::box_ font::tests::tall_ font::tests::fallback_ font::tests::a_cluster` → junctions `344 steps: 6pt x1.5: ─[6] vs ├[6, 7] …`, `fallback_families_never_change_the_cell_size: left: CellMetrics { width: 5, height: 10 … } right: { … height: 13 … }`, `tall_…: left: (-2, 3) right: (0, 5)`, order: load order kept; touch (solid rows): `6pt x0.5 │: 1..10 in 10 …`
- green: `cargo test -p vr-window --lib -- font::` → `15 passed; 0 failed`; `-- backend::` → `28 passed; 0 failed`
- `run-heavy.sh cargo test -p vr-window` → lib `test result: ok. 78 passed; 0 failed; … finished in 17.81s`, doc `0 passed`, `test rc=0` (round1/test.log)
- guard as written `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile`, `guard rc=0` (round1/guard.log; first run rc=1 on the import order of my new test, fixed with rustfmt on that file)
- `rustfmt --edition 2024` on font.rs and backend/tests.rs only
- `run-heavy.sh cargo build -p vr-ide` → `build rc=0` (round1/build.log)

### GUI proof (gate 30, real debug build of this tree)
- `round1/gui1.sh` (gui.sh + `VR_SETTINGS` + `vi-shell1.sh`, which prints the Vietnamese line, ┌─┬─┐/├─┼─┤/│ │ │/└─┴─┘, ╔═╦═╗/╠═╬═╣/╚═╩═╝, ┏━┳━┓/┣━╋━┫/┗━┻━┛, ▀▀▀▀/▄▄▄▄/▀▄▀▄/▄▀▄▀, ████/█▀▄█) into editor and terminal.
- `round1/default.png`, `round1/default-term-zoom.png` (11 pt × 1.2): the stacked letters are whole; boxes join across the 4 rows with no steps at the junctions; ████ is a solid column with no stripes; the half blocks line up. Row pitch 19 px.
- `round1/14pt-1.5.png`, `round1/14pt-1.5-term-zoom.png` (settings.toml `font_size = 14.0`, `line_height = 1.5`): the same, row pitch 28 px = round(18.67 × 1.5), so the cell did not grow for the fallback letters.
- Capitals with stacked marks (Ấ Ẳ Ế Ổ) come from the fallback family (Liberation Mono here), which draws their marks compact; they look as in round 0's after-term-zoom.png.
- Cleanup: both runs "cleanup: stopped 19 tagged processes", "gui: exit 0"; only this run's tagged processes.

### New states (round 1)
- Glyph cache slot per cell count (1/2): emptied with the rest on every `apply` (size/scale/family change), bounded by the same CACHE_LIMIT; nothing else is kept. No thread, job or I/O added; quit/cancel/concurrency n-a.

### Reuse (round 1)
| Need | Looked in | Result |
|---|---|---|
| area-average resample | font.rs `narrow` | generalised to `resample`, used for narrowing and `fit_height` |
| junction probe | qa-artifacts/V1/review-probe.rs | its row method became test helper `ink_rows` |
| GUI harness | qa-artifacts/V1/gui.sh | copied to round1/gui1.sh with a settings option |

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-21 | pass | `every_vietnamese_letter_fits_its_cell_at_every_size_and_line_height`, `stacked_vietnamese_marks_differ_from_the_lower_mark_alone`, `bold_vietnamese_letters_fit_their_cell` green after the D86 change; round1/default-term-zoom.png, 14pt-1.5-term-zoom.png |
| D83 | pass | user flow on a real GUI build again, 2 configs (round1/*.png) |
| D84 | pass | `width = round(advance)` unchanged (font.rs apply) |
| D86 | pass | `fallback_families_never_change_the_cell_size`, `tall_fallback_letters_are_fitted_into_the_cell_height`, `fallback_order_does_not_depend_on_the_font_load_order`; 14 pt × 1.5 pitch 28 px |
| BASE-1 | pass | only font.rs, backend.rs (1 line), backend/tests.rs |
| BASE-2 | pass | additive public API only (`FontSet::glyph_in`); `glyph` keeps its signature |
| BASE-3 | pass | red runs above before each fix; forced-width test red by mutation |
| BASE-4 | pass | Commands section, round1/test.log, guard.log, build.log, gui.log |
| BASE-5 | pass | package tests, guard clippy, build through run-heavy.sh |
| BASE-6 | pass | tests.rs:873 doc comment states behaviour; new comments why-only |
| BASE-9 | pass | no input boundary; row/column indexes bounded (`solid < rows.len()`, resample `sx < from`) |
| BASE-10 | pass | iteration on `font::` / `backend::` filters, whole package once |
| BASE-14 | pass | tests/guard/build/GUI as background tasks (bl6kfiyp9, b08a4p2it, bthan4ufk); turn ended while each ran |
| BASE-15 | pass | killed nothing by name; harness cleanup stops only its tagged processes |
| BASE-16 | pass | Reuse table (round 1) |
| BASE-19 | pass | progress lines per step in this section |
| BASE-23 | pass | 11 sizes × 7 line heights for junctions and edges; editor and terminal; forced-width path; D86 on any font set |
| BASE-24 | pass | no stage/commit; only the D60 merge of master (0f52370) |
| BASE-25 | pass | guard as written, `guard rc=0` |
| BASE-37 | pass | GUI replay with box rows the review named, both configs |
| BASE-38 | pass | rustfmt on my 2 changed Rust files only (backend.rs one-line edit already formatted); `cargo fmt --all --check` clean |
| BASE-51 | pass | backend.rs mutation from round1/backend.rs.copy, restored with cp, `cmp` identical ("restored-identical"); starting copies font.rs.round1-start, backend-tests.rs.round1-start |
| COST-3 | pass | no sleep/pgrep polling |
| COST-8 | pass | Edit / perl -pi / sed; no python heredoc edits |
| COST-9 | pass | nothing left running: background tasks finished, GUI sessions cleaned up |
| COST-13 | pass | scripts in qa-artifacts/V1/round1 |
| COST-15 | n-a | no goldens |
| COST-22 | pass | target/ kept; debug build only |

n-a (as round 0): BASE-7 · BASE-8, BASE-17 · BASE-11, BASE-13 · BASE-18 · BASE-26, BASE-27, BASE-29, BASE-31, BASE-32, BASE-40, BASE-41, BASE-43, BASE-46, BASE-49 · BASE-34 · BASE-45 · BASE-50 · COST-4, COST-6, COST-11

DONE

## Quick pass
Finding: fallback picked Noto Sans Mono before Liberation Mono, so letters drawn from the fallback looked heavier than DejaVu neighbours.
- `crates/vr-window/src/font.rs`: new `FALLBACK_FIRST` (Liberation Mono); `order_fallbacks` partitions candidates so those come first, then the remaining candidates, then other monospaced families by name. Deterministic; the primary-font candidate list is unchanged.
- Test `fallback_order_prefers_liberation_mono_over_noto`: red (assert order was Noto first), green after the change. It uses injected family names, so it needs no installed font.
- `cargo test -p vr-window`: 79 passed. Guard (`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`): clean.
- GUI screenshot at 14pt x 1.5: qa-artifacts/V1/round2/out/fallback-weight.png; stroke weight even in "tiếng", every stacked mark whole, box junctions and the full block intact.
