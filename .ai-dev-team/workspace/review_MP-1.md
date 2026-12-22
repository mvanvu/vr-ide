# Review MP-1 (commit d74a30c5)

CHANGES_REQUESTED MP-1

Tools used: Skill, Bash, Write, SubagentHandback. No cargo command and no test run; one standalone `rustc` timing probe through `run-heavy.sh`.

## Findings

### F1 [major] crates/vr-window/src/picture.rs:200-207, backend.rs `wiped` / `repaint_grid` — every full repaint resamples the whole picture on the UI thread
Scenario: a large photo is open in a large window and the window is resized (or the theme, cards or tab changes). Every visible pixel is filtered again in f32, on one thread. A resize to another grid does this in `relayout` -> `wiped`, again in ratatui's `clear` (twice on a horizontal shrink, `Terminal::resize`), and again when the new geometry is set. The window stutters during the drag, and keys wait behind it.
Measured with the file's own `Samples` / `sample` code, opt-level 3, no blending or cell painting, on a loaded machine (one pass):

| Source -> drawn | ms |
|---|---|
| 1920x1080 -> 3840x2160 | 29 |
| 6000x4000 -> 1620x1080 | 84 |
| 6000x4000 -> 3240x2160 | 151 |
| 32767x32767 -> 2160x2160 | 775 |

So a 24 MP photo costs about 0.3-0.6 s per resize step at 4K. The cost is in the filtering, not in the cell-by-cell calls. Probe: `qa-artifacts/MP-1-review/bench.rs`.
Fix: keep the scaled RGBA of the visible rectangle per placed picture (key: `Arc` pointer, geometry, visible rect; bounded by the visible area, as the contract allows). Cells then only copy and blend rows, and palette, popup and repeated-wipe repaints cost no filtering. Integer weights would also cut the first pass. Avoid the repaint of a picture that the next `clear` or `set_pictures` replaces, if this can be done simply.

### F2 [minor] crates/vr-window/src/backend/tests/pictures.rs `a_picture_stays_through_resize_scale_palette_and_clear` — the resize repaint is not tested
Scenario: `relayout` to another grid stops repainting pictures over blank cells. The test still passes, because `fill_text` redraws every cell under `AREA` afterwards. Only the `clear` half can fail.
Fix (proposed test for `backend/tests/pictures.rs`):
```rust
#[test]
fn a_resize_to_another_grid_repaints_a_picture_over_blank_cells() {
    let picture = placed(ramp(40, 40), AREA);
    let mut b = backend(400, 200);
    b.set_pictures(vec![picture.clone()]);
    b.resize(500, 260, 1.0).unwrap();
    let mut want = backend(500, 260);
    want.set_pictures(vec![picture]);
    assert_same(&b, want.canvas(), "resized, nothing redrawn");
}
```

### F3 [minor] crates/vr-window/src/picture.rs:246-254 — shrinking by more than 8x point-samples instead of averaging
Scenario: a screenshot with fine lines, or a very large image, is fitted at less than 12.5 %. Only 8 pixels of each span are read per axis, so lines can vanish or show moiré (D-MP-5 asks for averaging).
Fix: a box-reduced copy built once (fits F1's cache), or accept and record the limit.

### F4 [minor] crates/vr-window/src/backend.rs `paint_layers` -> `decorate` — card border loses the picture under a non-block cursor (declared known limit)
Scenario: a bar, underline or outline cursor on a card's edge cell over a picture: the 1 px border is mixed with the cell background, leaving a different-coloured stretch.
Fix: pass `cell_bg` only where no picture covers the pixel, for example read the canvas pixel before the cursor is filled. Cost: a few lines. Unlikely to be seen if the media tab hides the cursor.

## Checked, no defect
Integer arithmetic in `Samples`, `corner`, `visible`, `cells`, `draw`; loops and allocations bounded by the grid; damage covers each repaint path; popups with and without cards; `set_pictures` head/tail skip; overlays restored after `set_pictures` (`app.rs` `overlays()` calls `render_overlays`); no sampling seams (each pixel depends only on its place in the picture).

## Files read
| File | State |
|---|---|
| crates/vr-window/src/picture.rs | read |
| crates/vr-window/src/backend.rs | read |
| crates/vr-window/src/backend/tests.rs | read |
| crates/vr-window/src/backend/tests/pictures.rs | read |
| crates/vr-window/src/canvas.rs | read |
| crates/vr-window/src/lib.rs | read |

## Rule check MP-1
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the commit touches six vr-window files, all for the picture layer |
| BASE-2 | pass | `Picture`, `PlacedPicture`, `set_pictures` match the plan; `None` for a zero side is declared |
| BASE-3 | pass | no red run (batch mode); notes reason per test; one gap, F2 |
| BASE-6 | pass | comments in the diff read: English, at most 3 lines, no history |
| BASE-8 | pass | no manifest or lockfile in the commit |
| BASE-16 | pass | reuses `blend`, `PixelRect::intersect`, `cell_rect`; `repaint_cells` extracted; capabilities.md entry present |
| BASE-32 | pass | D-MP-5 in `Samples::new`; limit above 8x, F3 |
| BASE-56 | pass | no unrequested option, trait or setting |
| AC-2 (window half) | pass | `shows_pictures` excludes popup and gap cells, `decorate` runs after the picture; by code reading, tests not run |

## Re-check round 1 (commit c1923492)

APPROVED MP-1

No cargo command and no test run; this is a code reading. The timings are the developer's probe and I did not rerun them.

| Finding | Result |
|---|---|
| F1 | fixed: `Layer` keeps the visible part at the drawn size; wipes, popups, cards, palette and cursor repaints only copy and blend. The first pass uses up to 8 scoped threads |
| F2 | fixed: the new resize test fails without the repaint in `wiped` |
| F3 | fixed: `Span` averages every covered pixel with exact edge weights |
| F4 | fixed: card parts take the pixels painted without the cursor; popup cells are still skipped |

New defects: none found.
- Stale pixels: the old layer holds its `Arc<Picture>` while `Layer::new` compares, so a reused address cannot match. A larger visible part fails `covers`; a pan moves the window and is scaled again; checker, place and order do not enter the scaled pixels.
- Threads: all joined before return; spans stay inside the source, the `u32` chunk sum cannot overflow, and an empty output returns before `chunks_mut(0)`.
- Enlarge path, damage and the `settled` recursion (one level, `shown` inside the canvas): no defect.

Declared limits:
- Kept memory (4 bytes per pixel visible at the pass, larger part retained after a shrink): acceptable, at most about 33 MB per canvas-filling picture at 4K.
- A shrinking pass reads all source pixels under the visible part: acceptable. Averaging needs them, and SEC-MP-2 caps a picture at 67 108 864 pixels (probe: 144 M pixels took 43 ms threaded, 274 ms on one CPU). The plan line "work bounded by the visible area, never by size" should say this for shrinking.
- One pass per new size, a possible extra one on a font scale change: acceptable.
- Not declared as a limit, no change asked: every pan step is a new pass over the visible part (bounded as above); on one CPU, enlarging is slower than before (62 ms against 29 ms for 1920x1080 to 3840x2160).

### Files read
| File | State |
|---|---|
| crates/vr-window/src/scale.rs | read |
| crates/vr-window/src/picture.rs | read |
| crates/vr-window/src/backend.rs | read (round diff; whole file in round 0) |
| crates/vr-window/src/backend/tests/pictures.rs | read (round diff) |
| crates/vr-window/src/canvas.rs | read (round diff) |
| crates/vr-window/src/lib.rs | read (round diff) |

### Rule check MP-1 (round 1)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | six vr-window files, all for F1-F4 |
| BASE-2 | pass | public signatures unchanged |
| BASE-3 | pass | no red run (batch mode); notes reason per new test |
| BASE-6 | pass | new comments: English, at most 3 lines, no history |
| BASE-8 | pass | no manifest or lockfile in the commit; threads from std |
| BASE-16 | pass | `Samples` replaced, not duplicated |
| BASE-32 | pass | D-MP-5: nearest, bilinear and full averaging in `Span::new` |
| BASE-56 | pass | cache and threads answer F1; no option or setting added |
| AC-2 (window half) | pass | popup and gap exclusion unchanged; by code reading |
