# FR-1 Popups crossing a panel gap get no card parts painted over them

Worktree: /home/vu-dev/DEV/vr-ide/.worktrees/fr-1 (team/fr-1 from master c79b7d4c).

## Design
- `ui::render` records every popup it draws in `App::popups` (cleared at the start of each frame, next to `app.cards`): the explorer / tab right-click menu, the palette, the folder picker, the SSH form (or its Discard question), and the open dialog. Each renderer returns the rectangle it drew (`explorer_menu::render`, `palette::render` now return `Option<Rect>`; `DialogWidget::draw_at`, `FormDialog::draw`, `ssh_form::draw` are the rect-returning bodies behind the unchanged `render` / `render_at`; the folder picker's rect is its `geometry.popup`).
- The window frontend hands them to the backend after the cards: `PixelBackend::set_popups(Vec<Rect>)`.
- `PixelBackend::decorate` skips every pixel inside a popup's cells, so popup cells are drawn exactly as without cards; card parts outside popups are unchanged.
- `set_popups` with a change repaints the lead cells of the old and new rectangles (clipped to the grid, deduped): a popup that just opened loses the card parts painted in the frame that drew it, a closed popup's cells get their card parts back (no stale rectangles). The cursor overlay is marked damaged when a repainted cell holds it.
- Naming: `popups` (not `overlays`) because the backend already uses "overlays" for the cursor / IME preedit.
- TUI: `app.popups` is only read by the window frontend; TUI output unchanged (no snapshot touched).

## Failure cases
- Fix only for the palette, other popups still damaged: test crates/vr-ide/src/popup_cards_tests.rs::each_popup_kind_is_recorded_while_open_and_dropped_when_closed (palette, explorer menu, folder picker, ssh form, dialog; tab menu shares `explorer_menu::render` with the explorer menu).
- Cards lost under a closed popup (stale rectangles): test crates/vr-window/src/backend/tests.rs::closing_a_popup_gives_the_cards_back_under_it (canvas identical to the cards without the popup) and the `closed(...)` checks of the vr-ide test.
- Popup cells painted before / after the rectangles are set: test crates/vr-window/src/backend/tests.rs::a_popup_across_a_gap_is_drawn_as_without_cards_whichever_comes_first (both orders; panel corner outside the popup keeps its rounded corner).
- TUI snapshots changing: n-a by construction (only the window backend reads `popups`); confirmed by the snapshot-bearing tests in the related run.
- Wide cell half under a popup: handled by repainting `lead_cell`; covered by the same paint path as `repaint_grid`.

## Progress
- Read backend.rs decorate/paint, ui/mod.rs, window_frontend set_cards.
- Red: vr-window test with a stub `set_popups` that only stored the rects.
- Green: decorate skip + repaint on change; vr-ide wiring + test.
- Verified: check, vr-window tests, vr-ide related tests, clippy (filtered for lints on lines this row did not change), rustfmt.

## Files
- crates/vr-window/src/backend.rs
- crates/vr-window/src/backend/tests.rs
- crates/vr-ide/src/app.rs
- crates/vr-ide/src/lib.rs
- crates/vr-ide/src/popup_cards_tests.rs (new)
- crates/vr-ide/src/ui/mod.rs
- crates/vr-ide/src/ui/palette.rs
- crates/vr-ide/src/ui/explorer_menu.rs
- crates/vr-ide/src/ui/dialog.rs
- crates/vr-ide/src/ui/ssh_form.rs
- crates/vr-ide/src/window_frontend.rs

## Tests added
- crates/vr-window/src/backend/tests.rs::a_popup_across_a_gap_is_drawn_as_without_cards_whichever_comes_first: popup cells crossing the gap column have the exact pixels of the same cells drawn with no cards (popups set after and before the draw); the panel corner outside keeps its rounded corner.
- crates/vr-window/src/backend/tests.rs::closing_a_popup_gives_the_cards_back_under_it: after the popup closes the canvas equals the cards with no popup ever drawn (no stale rectangle).
- crates/vr-ide/src/popup_cards_tests.rs::each_popup_kind_is_recorded_while_open_and_dropped_when_closed: palette (checked to cross the explorer gap column at 120 columns), explorer menu, folder picker, SSH form, dialog each record exactly their bordered box; closing each leaves no rectangle while the cards stay.
- Helper refactor: `two_panels()` (the cells of `two_cards()` without cards).

## Red proof
- vr-window, with a stub `set_popups` that only stored the rectangles:
  `a_popup_across_a_gap_is_drawn_as_without_cards_whichever_comes_first ... FAILED` — `popups first: false: no card part is painted over the popup` (the card's Fill/Border/Outside pixels in the gap column). `closing_a_popup...` passed with the stub (it guards the repaint on close).
- vr-ide, mutation (copy at qa-artifacts/FR-1/mod.rs.final): dialog rect not recorded → `assertion left == right failed: dialog: one popup recorded`; restored with cp, `cmp` identical.

## Commands run (trimmed)
All through `$TEAM_BIN/run-heavy.sh`, CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FR-1/target, CARGO_PROFILE_DEV_DEBUG=0.
- `cargo check --workspace --all-targets` → Finished, no warnings.
- `cargo test -p vr-window` → `test result: ok. 111 passed; 0 failed`.
- `cargo test -p vr-ide --lib <filter>`: popup_cards 1 ok · explorer_menu 36 ok · dialog 125 ok · ssh_form 35 ok · folder_picker 25 ok · palette 33 ok · snapshot 66 ok (no snapshot changed) · window_frontend 19 ok · empty_workspace 23 ok.
- `cargo clippy -p vr-window -p vr-ide --all-targets -- -D warnings`: reds only on lines this row did not change — vr-window/src/font.rs:439 collapsible_if, vr-ide/src/theme.rs:590 and :1004 single_element_loop, vr-ide/src/ui/mod.rs `explorer_surface` after the test module (items_after_test_module, existing on master), vr-ide/src/app_tests.rs:981 single_match. With those four lints allowed: Finished, clean.
- `rustfmt --check` on changed files: clean; the only diff it reports is crates/vr-ide/src/ui/explorer.rs:205 (another row; rustfmt's write over it was undone).

## Snapshots changed
None.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| per-cell repaint | backend.rs `repaint_grid`, `lead_cell` | reused the same paint path |
| popup rectangles | each renderer's `Clear` rect, folder picker `geometry.popup`, menu `area` | reused, returned from the renderers |

## Self-review
- Every popup drawn by `ui::render` passes through `app.popups`; the full-screen terminal branch records its menu, palette and picker too.
- Popups set but no cards (screens without cards): stored, no repaint; a later `set_cards` repaints the whole grid with them.
- Resize to a smaller grid: rectangles are clipped to the grid before repainting; pixel rects outside the grid never meet a card.
- Cost: `decorate` checks popups only for pixels of cards it already walks; a popup change repaints only the old and new popup cells.
- Not covered by a test: the tab bar's right-click menu (same `explorer_menu::render` as the explorer menu) and the SSH form's Discard question (same `DialogWidget::draw_at` as the dialog).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | files listed under ## Files, inside the row's scope |
| BASE-3 | pass | Red proof |
| BASE-4 | pass | Commands run section |
| BASE-5 | pass | cargo only via run-heavy.sh |
| BASE-6 | pass | comments describe behaviour only |
| BASE-7 | pass | no commit |
| BASE-14 | pass | long runs went to background, read once |
| BASE-24 | pass | no git add/rm/stash/checkout executed |
| BASE-25 | pass | check clean, related tests green |
| BASE-32 | pass | D-UX4-26, D-UX4-27 kept: panels outside popups keep their cards (test asserts the rounded corner) |
| BASE-38 | pass | rustfmt only on changed files; its write to ui/explorer.rs (child module) was reverted |
| BASE-51 | pass | mod.rs.final copy, mutation undone, `cmp` identical |
| BASE-54 | pass | everything under qa-artifacts/FR-1 |
| BASE-56 | pass | only the popup skip asked for by the finding |
| COST-1 | pass | run-heavy.sh |
| COST-5 | pass | nothing left running |
| COST-15 | pass | no snapshot regenerated or changed |
| COST-31 | pass | Failure cases before code, Self-review |
| REAL-4 | pass | popup cells drawn in their own theme colours, no card colour mixed in |
| GOLDEN-1 | pass | test compares popup pixels to a no-card reference pixel for pixel |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | n-a | no key added or changed |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | popup rectangles come from the renderers, no manual list |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | fixtures use src/main.rs only |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | n-a | nothing removed |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | n-a | no user-visible feature or setting; docs unchanged |

n-a: BASE-8 (no dependency change) · BASE-11, BASE-12, BASE-13 (own worktree) · BASE-17 · BASE-18 · BASE-20 · BASE-21 · BASE-22 · BASE-23 · BASE-26 · BASE-27, BASE-29, BASE-30, BASE-31, BASE-40, BASE-41, BASE-43 · BASE-28 · BASE-33 · BASE-34 · BASE-35, BASE-52 · EASE (no flow change) · REAL-11 (no new layout)

design_taste "minimal, nvim-like density; no decoration that costs space; calm graphite chrome, accents only where they carry meaning." — pass: no decoration added; popups lose stray card lines.

DONE FR-1
