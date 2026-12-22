# MP-1 Picture layer in the pixel backend

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, SubagentHandback (Agent not used).

## Progress
- 11:50 read brief, plan contract, canvas.rs, backend.rs, card.rs, lib.rs, backend/tests.rs; notes started

## Failure cases
- popup opens over a picture, then closes: test backend/tests/pictures.rs::a_popup_opens_over_a_picture_and_closes_without_cards
- picture removed while its cells did not change: test backend/tests/pictures.rs::removing_a_picture_gives_back_the_text_of_unchanged_cells
- a new frame with the same geometry: test backend/tests/pictures.rs::a_new_frame_with_the_same_geometry_replaces_the_old_one
- preedit / cursor inside the area: test backend/tests/pictures.rs::the_cursor_and_the_preedit_stay_above_a_picture
- a picture partly outside the canvas: test backend/tests/pictures.rs::extreme_geometry_is_clipped_and_draws_nothing_outside
- 11:53 code and tests written, formatted; compile check queued
- 11:54 compile check exit 0; notes finished

## Summary
- Files changed: crates/vr-window/src/{backend.rs, canvas.rs, lib.rs, backend/tests.rs (one `mod` line)}; new crates/vr-window/src/picture.rs, crates/vr-window/src/backend/tests/pictures.rs; $TEAM_STATE/capabilities.md (one entry).
- Design (scaled pixels kept per placement since fix round 1): a picture is part of painting a cell (`paint_layers`): background, text, pictures, cursor bar / outline, then card decoration. Every repaint path (ratatui draw, restore, set_cards, set_popups, palette, resize) goes through it, so the order of the calls does not matter. `shows_pictures(cell)` excludes popup cells and gap cells; the preedit and the block cursor skip the picture.
- `set_pictures` skips the unchanged head and tail of the list (`Arc` pointer + geometry) and repaints only the cells that the pictures in between covered or cover.
- Sampling: see Fix round 1 (scale.rs). Equal size copies rows.
- Checker: 8 px squares times the font metrics' `line`, counted from the drawn picture's top-left, first colour first.

Commands run (one compile check, full log qa-artifacts/MP-1/check.log):
```
$TEAM_BIN/run-heavy.sh cargo check --manifest-path /home/vu-dev/DEV/vr-ide/Cargo.toml -p vr-window --all-targets
    Checking vr-window v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 13.56s
exit 0   (no warnings)
```
Tests, clippy and speed: not run (batch gate).

Deviations from the plan / brief:
- `Picture::new` also returns `None` for a zero side (nothing to draw). `PlacedPicture` and `Picture` additionally implement `Debug`, which `PixelBackend` needs.
- backend.rs was edited with a perl script instead of the Edit tool. Its first run damaged the file; the file (unchanged before this task) was rewritten from `git show HEAD:` output and the edits were redone and read back in the diff.

Known limits:
- Damage keeps its one span per grid row, so a picture that moves sideways damages the columns between its old and new place too.
- The time per frame for ~30 fps was not measured.

Out-of-scope issues noticed: none.

## Tests for the gate
Run: `cargo test -p vr-window`. Red proof by reasoning: what fails without the code.
| Test | Fails without |
|---|---|
| pictures::a_picture_shows_its_pixels_over_the_cells_and_survives_their_repaint | `draw_pictures` in `paint_layers`: the pixel values, then the text of the redrawn cells inside the picture |
| pictures::a_popup_opens_over_a_picture_and_closes_without_cards | the popup check in `shows_pictures` (popup pixels are red); the `pictures` half of the early return in `set_popups` (picture missing after closing) |
| pictures::removing_a_picture_gives_back_the_text_of_unchanged_cells | the repaint of the old picture's cells |
| pictures::a_new_frame_with_the_same_geometry_replaces_the_old_one | `same()` (damage not empty for the same picture; old red kept if only geometry is compared) |
| pictures::a_moved_picture_restores_what_it_left | repainting old and new cells |
| pictures::the_last_picture_is_on_top_also_after_a_reorder | the head / tail comparison (a membership test repaints nothing) |
| pictures::the_cursor_and_the_preedit_stay_above_a_picture | `pictures: false` for the preedit and the block cursor check; `overlay_damaged` in `repaint_cells` |
| pictures::extreme_geometry_is_clipped_and_draws_nothing_outside | the i64 clipping in `visible` (overflow panic or pixels outside the area) |
| pictures::transparent_pixels_show_the_checker_or_the_cells_background | the backdrop in `draw` (text shows through) |
| pictures::card_borders_corners_and_gaps_stay_above_a_picture | the gap check in `shows_pictures` (red in the gap column) |
| pictures::every_order_of_the_calls_ends_in_the_same_pixels | drawing pictures once in `set_pictures` instead of per cell |
| pictures::a_picture_stays_through_resize_scale_palette_and_clear | `wiped()` (picture missing over blank cells after a clear) |
| pictures::a_wide_cell_half_under_a_picture_keeps_its_other_half | per-cell clipping and `lead_cell` in `repaint_cells` |
| picture::tests::a_picture_needs_exactly_its_pixels | the length check (the sampling tests moved to scale.rs, Fix round 1) |

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| clipping, blending, cell pixels | canvas.rs, backend.rs | reused `PixelRect::intersect`, `blend`, `GridLayout::cell_rect` |
| damage, repaint of a cell set | `damage_rows`, `set_popups` | reused; its loop extracted as `repaint_cells` |
| borders above pictures | card.rs, `decorate` | reused unchanged (runs after the picture) |
| px unit that follows the scale | `CellMetrics.line` as in card.rs | reused for the checker |
| test helpers | backend/tests.rs | reused `backend`, `cell`, `changed`, `two_cards`, `POPUP` |

## Self-review
- Overflow: positions in i64; index products in u64 (a product of two u32 fits); ranges end at dx + width, never past the drawn size.
- `visible` is clipped to area, grid and canvas before any loop or allocation.
- A cell is always repainted from its background, so transparent pixels and the border are never blended twice.
- `clear` and a resize to another grid blank the canvas while the list stays, and an equal `set_pictures` does nothing afterwards: `wiped()` repaints there.
- set_popups without cards or pictures still returns early, as before.

## Files
- crates/vr-window/src/picture.rs
- crates/vr-window/src/scale.rs
- crates/vr-window/src/backend.rs
- crates/vr-window/src/canvas.rs
- crates/vr-window/src/lib.rs
- crates/vr-window/src/backend/tests.rs
- crates/vr-window/src/backend/tests/pictures.rs

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-2 | pass | window half in the backend: backend.rs `paint_layers`, `shows_pictures`; tests card_borders_corners_and_gaps_stay_above_a_picture, a_popup_opens_over_a_picture_and_closes_without_cards (compiled, run at the gate) |
| BASE-1 | pass | `git status --short crates`: only the files under Files |
| BASE-2 | pass | picture.rs `Picture`, `PlacedPicture` and backend.rs `set_pictures` have the plan's signatures |
| BASE-3 | pass | red runs not possible under batch mode; reasoned per test under both Tests for the gate tables |
| BASE-4 | pass | qa-artifacts/MP-1/check-r1.log exit 0 on the final code; tests and lint wait for the gate |
| BASE-5 | pass | the check ran through run-heavy.sh |
| BASE-6 | pass | `rule-checks.sh comments MP-1`: no history, names-next-line or long-block hit in the non-test files |
| BASE-9 | pass | `Picture::new` checks the length with checked arithmetic; test a_picture_needs_exactly_its_pixels |
| BASE-11 | pass | no stash, checkout, restore or reset; own backend.rs rewritten once from `git show` output (Deviations) |
| BASE-14 | pass | check ran as a background task, log read once after its notification |
| BASE-16 | pass | Reuse table; capabilities.md entry added |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress section |
| BASE-24 | pass | only `git show`, `diff`, `status` used |
| BASE-32 | pass | D-MP-5: scale.rs `Span::new`; tests from_200_percent_*, under_200_percent_*, shrinking_*, one_bright_pixel_in_twenty_* |
| BASE-38 | pass | `rustfmt --edition 2024` only on own files under Files and scale.rs |
| BASE-54 | pass | target, logs, probe and file copies only in qa-artifacts/MP-1/ |
| BASE-56 | pass | the kept pixels and threads answer F1; no option, setting or trait added |
| COST-1 | pass | both checks and the probe ran through run-heavy.sh |
| COST-3 | pass | no sleep or poll loop |
| COST-5 | pass | nothing left running; every command ended |
| COST-8 | pass | round 1 edited backend.rs with the Edit tool; deviation in the first build: perl script on backend.rs (Deviations) |
| COST-16 | pass | output in qa-artifacts/MP-1/check.log and check-r1.log, tails quoted |
| COST-31 | pass | Failure cases and Self-review sections |
| COST-37 | pass | RUSTC_WRAPPER=sccache, CARGO_INCREMENTAL=0 in the check command |
| COST-38 | pass | one `cargo check` per round, no test, build or clippy; every test listed for the gate |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company. Examples use neutral placeholders: `example.com`, `host.example`, `id_example`, `user@example.com`, `project-a`. The deny-list lives only in the gitignored `.ai-dev-team/local.md` (`## Private terms`) and is never copied into a tracked file, a brief written to disk, or a board line. Measurable: `git grep -i -E -f <those lines>` on tracked files finds nothing." | pass | names in code, tests and notes are neutral (cards, text, colours) |

n-a: BASE-7 (no commit) · BASE-8, BASE-17, BASE-28 (no dependency or toolchain change) · BASE-10 (merged into COST-26) · BASE-12, BASE-13, BASE-27, BASE-30, BASE-31, BASE-39 (no other repository, shared data or container) · BASE-15 (nothing had to be stopped) · BASE-20 (nothing removed) · BASE-21, BASE-29, BASE-33, BASE-34, BASE-40, BASE-41, BASE-43 (no secrets, accounts or outside systems) · BASE-22, BASE-36, BASE-42, BASE-44, BASE-45, BASE-48, BASE-49, BASE-52 (not exercised by a rendering task) · BASE-23 (one entry path, set_pictures) · BASE-25 (the guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` runs at the batch gate by the brief) · BASE-26 (no rewrite) · BASE-35 (no repeated complaint) · BASE-37, BASE-47 (no defect fix) · BASE-46, BASE-55 (no caller yet; screen work is MP-3) · BASE-50 (verifiers) · BASE-51 (no mutation or debug edit made) · BASE-53 (no stored value) · COST-2, COST-4, COST-6, COST-7, COST-9, COST-10, COST-11, COST-13, COST-15, COST-17, COST-18, COST-19, COST-20, COST-25, COST-26, COST-28, COST-39 (no test, e2e, golden or load run in this task) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-21, COST-24, COST-30 (qc, reviewer) · COST-23 (no long run)

DONE MP-1

## Fix round 1
- 12:00 read review_MP-1.md (F1-F4); plan: scaled pixels kept per placement, exact averaging, border read back under the cursor
- 12:02 scale.rs, Layer, border read-back and tests written; probe run; compile check queued
- 12:03 compile check exit 0; diff and tests read again, notes finished

This section replaces what the sections above say about sampling, "no cached layer" and the border under the cursor.

| Finding | Result |
|---|---|
| F1 | fixed: picture.rs `Layer` keeps the scaled pixels of the visible part (new scale.rs `Scaled`), made by the first paint that needs them. Reused while the `Arc` pointer and drawn size are the same and the kept part covers the visible one, also across `set_pictures` (moved, reordered, other checker). A repaint copies and blends rows. A picture at its own size is copied from the source, nothing kept |
| F2 | fixed: proposed test added as `a_resize_to_another_grid_repaints_a_picture_over_blank_cells` |
| F3 | fixed: `Span` averages every covered source pixel with exact edge weights; no sample cap |
| F4 | fixed: under a cursor of any shape the card parts take the pixels of the cell painted without the cursor (`settled`) |

First pass, standalone probe with the final scale.rs (`rustc -O`, 7 runs, median; qa-artifacts/MP-1/probe/):
| Source -> drawn | 8 threads at most | pinned to one CPU | reviewer's probe, old code |
|---|---|---|---|
| 6000x4000 -> 1620x1080 | 10.9 ms | 71 ms | 84 ms |
| 6000x4000 -> 3240x2160 | 23.5 ms | 153 ms | 151 ms |
| 1920x1080 -> 3840x2160 | 10.9 ms | 62 ms | 29 ms |
| 12000x12000 -> 2160x2160 | 42.8 ms | 274 ms | - |
The gain of the first pass comes from up to 8 scoped threads, started only above about 1 M source reads. 32767x32767 (4 GB) was not measured. Blending and cell painting are not in these numbers.

Bounds:
- Kept memory: 4 bytes per pixel visible when the pass was made. If the area shrinks at the same drawn size, the larger part stays until the size or picture changes.
- Work: a shrinking pass reads all source pixels under the visible part (averaging needs them), once per picture + size + visible part; growing is bounded by the visible area. This differs from the plan's "work bounded by the visible area" for strongly shrunk huge pictures.
- One resize step costs one pass when the caller sets a new size; the wipes before it reuse the kept pixels. A font scale change can add one pass at the old size.

### New states (round 1)
- Kept pixels, input changed (new `Arc` or size): not matched in `Layer::new`, made again (test a_placed_picture_is_scaled_once_however_often_it_is_painted).
- Kept pixels, larger part visible: `covers` is false, made again on the next paint.
- Scaling threads: scoped, joined before the call returns; the calling thread works too, so a thread that cannot start only makes it slower. No state is left behind.

### Tests for the gate (round 1)
| Test | Fails without |
|---|---|
| pictures::a_placed_picture_is_scaled_once_however_often_it_is_painted | the kept pixels (counter `scale::PASSES`: one pass per cell or repaint) |
| pictures::the_kept_pixels_are_those_visible_at_any_size | the visible window as bound (length of the kept pixels) |
| pictures::a_resize_to_another_grid_repaints_a_picture_over_blank_cells | the repaint in `wiped` |
| pictures::a_card_border_over_a_picture_keeps_its_colour_next_to_the_cursor | `settled` (border mixed with the cell background) |
| scale::tests::one_bright_pixel_in_twenty_averages_out_wherever_it_lies | averaging above 8x (8 samples give 0 or 32 instead of 13) |
| scale::tests::a_part_scaled_alone_equals_the_same_part_of_the_whole | right bands across threads and windows |
| scale::tests::* (6 more) | nearest, bilinear, average, alpha weighting, long spans, spans up to u32::MAX; moved from picture.rs with exact values where they apply |

Commands run:
```
$TEAM_BIN/run-heavy.sh bash qa-artifacts/MP-1/probe/run.sh      (timing probe, table above)
$TEAM_BIN/run-heavy.sh cargo check --manifest-path /home/vu-dev/DEV/vr-ide/Cargo.toml -p vr-window --all-targets
    Checking vr-window v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 1.18s
exit 0   (no warnings; qa-artifacts/MP-1/check-r1.log)
```
Tests and clippy: not run (batch gate).
Files of this round: crates/vr-window/src/{scale.rs (new), picture.rs, backend.rs, canvas.rs, lib.rs, backend/tests/pictures.rs}.

DONE MP-1
