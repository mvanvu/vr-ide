# FU4 keys never go to a part with no cells (bug fix, opus)
Worktree .worktrees/fu4 (team/fu4), base de493e56.

## Decision (recommended reading, user away)
- D? (FU4): a key aimed at a part that has no cells in the window does not act there. The keys go to a drawn part: the editor area, else the terminal panel that took the editor's cells, else the side column (list or explorer); with none drawn (a window of no rows or no columns) the key is dropped, dialogs and palette included. The part the user had keys in is remembered and gets them back once it has cells again (resize back), if the keys are still in the part they were moved to and that part is still shown; any other move of the keys forgets it. Keep/Revert by command (palette, chord) pick nothing from a list or diff tab with no cells (`changes.nothing` notice).
- "Has cells" is judged from the last frame's window size and the parts shown now, not from the last frame's rects alone: keys of one batch (handled before the next frame) may show or hide a part (ctrl+b then j), and that part must get the next key.

## Findings while reading
- `layout::compute` under 3 rows: the editor gets the whole window, no side column, tab bar or status; the side column (explorer or CHANGES list) has no cells. A visible terminal panel at the bottom then takes the whole editor area.
- `explorer_width` gives 0 under 30 columns: the side column has no cells in a narrow window too (focus Explorer / Changes acted unseen there).
- The side column never takes the whole width (`explorer_width <= width/2`): the editor area has no cells only when the window has none or a panel took them (`terminal::reveal`'s guard is unreachable with today's layout).
- The find box gets `min(field rows, column rows - 1)`: no cells in a 1-row editor column.

## Progress
- read FX2 notes (l.517, l.541), layout.rs, ui/mod.rs draw_layers, app.rs route_key, changes.rs target/diff_drawn/list_drawn, terminal.rs covered/editor_covered.
- code: app.rs route_key check + part_drawn/stand_in/part_shown/restore_unseen_focus, tick restore; changes.rs diff_drawn/list_drawn read part_drawn; 5 tests in changes_tests.rs; rustfmt on the 3 files; the one queued cargo check.

## Failure cases
- tiny window (2 rows), list with the keys: test changes_tests.rs::keys_of_a_list_with_no_cells_go_to_the_editor_and_come_back_with_the_room (first pass)
- narrow window (24 columns, no side column), list with the keys: same test (second pass)
- zero-row window and zero-width window, diff tab with the keys, `k`/`r` and changes.keep/changes.revert by command: test changes_tests.rs::keep_and_revert_reach_no_diff_tab_in_a_window_with_no_cells
- editor area taken by the terminal panel (7 rows), diff tab with the keys: test changes_tests.rs::diff_keys_go_to_the_panel_that_took_the_editor_area_and_come_back
- focus restore after resize: the three tests above (list back with its cursor row; diff back with its file named first, D? FX2 swapped rule)
- focus moved by the user while the part had no cells: test changes_tests.rs::a_moved_focus_forgets_the_part_that_had_no_cells
- a key that shows a part, then a key for it, both before the next frame (batch): test changes_tests.rs::a_part_shown_by_a_key_takes_the_next_key_before_the_next_frame
- side column taking the whole width: n-a: `explorer_width <= width/2` in `layout::compute`; the editor area has no cells only with no window cells or a panel over it (both tested)
- find box with no field rows (1-row editor column): covered by `part_drawn(FindBar)` (keys go to the editor); no test — the same stand-in path as the list test, listed for the reviewer
- client-screen cases (background, sign-out, double submit, network): n-a: key routing only, no data, write or request

## New states
- `App::unseen_focus: Option<(Focus, Focus)>` (part that had no cells, part that took its keys). Quit: nothing held, nothing to save. Esc/cancel: Esc is an ordinary key for the part that holds the keys. Error halfway: none (pure state). Input changing (resize again smaller): the first part stays recorded while the stand-in keeps the keys (`was` kept). Second request (another part loses its cells): the recorded part is kept, the stand-in updated. Concurrent writer: none. Never-returning call: none. The record is cleared when the keys are moved elsewhere or the part is closed (`part_shown`), so a stale record never pulls the keys back. Known limit: a click on the stand-in part itself (the keys are already there) does not clear the record; the part gets the keys back when it has room again.

## Self-review
- One place in the key router (`route_key`, before the dialog) and one predicate (`App::part_drawn`) read the layout; `changes::target` reads the same predicate through `diff_drawn` / `list_drawn`, so the FX2 choke point (`target()`) and `diff_drawn` stay the only places that pick Keep/Revert's file.
- Mouse routing is unchanged (a click lands only on drawn cells).
- Full-screen terminal: `app.layout` is not refreshed by that frame; the terminal has the keys there (`full_keeps_focus`) and `Focus::Terminal` counts as drawn, so the stale layout is not read for it.
- Dialogs: a dialog in a window with no cells is not drawn, so its keys are dropped too (the check sits before the dialog). With window cells a dialog keeps its keys as before (the stand-in move only changes the part under it); whether a dialog fits a 1–2 row window is not in scope.
- Stale-layout risk checked: the side column and the editor are judged from the window size and the current visibility, so a part shown or hidden earlier in the same batch is judged as the next frame draws it (test above).

## Red proof (by reading, USER-20: no tests run per task)
Against de493e56 (no `part_drawn`, `diff_drawn` / `list_drawn` ignore the layout):
- keys_of_a_list…: focus Changes and `changes.shown` → `changes::handle_key` keeps b.txt on `k` → `kept_count == 0` fails (left 1).
- keep_and_revert_reach_no_diff_tab…: `diff_active` true with no window cells → `assert!(!changes::diff_active(&app))` fails.
- diff_keys_go_to_the_panel…: `diff_active` true with `editor.height == 0` → the same assert fails; mutation `Focus::Editor => true` in `part_drawn` → focus stays Editor, `k` keeps a.txt → fails.
- a_part_shown_by_a_key…: guards the batch case; red against the mutation `Focus::Explorer | Focus::Changes => !l.explorer.is_empty()` (stale rects) → `Down` moves the keys to the editor → `focus == Explorer` fails.
- a_moved_focus_forgets…: red against the mutation dropping `self.focus != to ||` in `restore_unseen_focus` → the tick after the 80x24 frame gives the list the keys back → `focus == Editor` fails.

## Tests for the gate
changes_tests.rs: keys_of_a_list_with_no_cells_go_to_the_editor_and_come_back_with_the_room, keep_and_revert_reach_no_diff_tab_in_a_window_with_no_cells, diff_keys_go_to_the_panel_that_took_the_editor_area_and_come_back, a_part_shown_by_a_key_takes_the_next_key_before_the_next_frame, a_moved_focus_forgets_the_part_that_had_no_cells. Related set: `cargo test -p vr-ide changes_tests terminal_tests explorer find ui::` (route_key is shared by every key test: the gate's full run covers it).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| side-column width rule | ui/layout.rs | reused `layout::explorer_width` |
| last frame's rects | app.rs | reused `App::layout` (as `terminal::covered` / `editor_covered`) |
| test frame / fake panel tab | git_tests.rs, terminal_tests.rs | reused `git_tests::draw`, `terminal_tests::fake_tab`, changes_tests helpers (`review_app`, `open_diff_of`, `stray_keys_keep_and_revert_nothing`) |

## Commands run
- `rustfmt --edition 2024 crates/vr-ide/src/app.rs crates/vr-ide/src/changes.rs crates/vr-ide/src/changes_tests.rs` → no other file changed (`git status`: the 3 files only).
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (background, CARGO_TARGET_DIR=qa-artifacts/FU4/target, log qa-artifacts/FU4/check.log) → exit 0, no warning:
  `Checking vr-ide v0.3.0 (.worktrees/fu4/crates/vr-ide)` / `Finished dev profile [unoptimized + debuginfo] target(s) in 1m 14s`
- No test, clippy or build run (USER-20); tests are red/green by reading and wait for the batch gate.

## Files
- crates/vr-ide/src/app.rs
- crates/vr-ide/src/changes.rs
- crates/vr-ide/src/changes_tests.rs

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | 3 files: router + predicate in app.rs, two predicates in changes.rs, tests; explorer.rs and popup_cards_tests.rs untouched |
| BASE-2 | pass | no contract change; commands and keymap unchanged |
| BASE-3 | pass | 5 tests, red by reading against de493e56 / named mutations (Red proof) |
| BASE-4 | pass | trimmed check output under Commands run |
| BASE-5 | pass | cargo only via run-heavy.sh |
| BASE-6 | pass | comments describe current behaviour only (guard rejected one wording, rewritten) |
| BASE-9 | pass | no new output of user data |
| BASE-10 | pass | related set named under Tests for the gate; none run per USER-20 |
| BASE-14 | pass | the check ran as a background task, output read once |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes created before the first edit, progress lines |
| BASE-20 | pass | nothing removed |
| BASE-22 | pass | names follow local style (`part_drawn`, `stand_in`, `part_shown`, `unseen_focus`) |
| BASE-23 | pass | every key path goes through route_key; command paths for Keep/Revert through target() → diff_drawn/list_drawn |
| BASE-24 | pass | no git add/commit/stash |
| BASE-25 | pass | profile check (cargo check) clean; rustfmt on changed files |
| BASE-32 | pass | D-UX4-16 untouched (side column choice not edited); D-UX4-32 kept as is; FX2 guarantees kept: target() single choke point, diff_drawn the only diff predicate (now also reads the layout) |
| BASE-35 | pass | USER rows below |
| BASE-37 | pass | the defect replayed through App::handle_key on drawn frames (80x2, 24x12, 80x7) and recorded layouts (80x0, 0x24) |
| BASE-38 | pass | rustfmt on the 3 changed files only |
| BASE-46 | pass | green waits for the batch gate (COST-38); compile proven by check.log |
| BASE-51 | pass | no mutation applied to files (red by reading); pre-edit copy of changes_tests.rs in qa-artifacts/FU4 |
| BASE-54 | pass | target and logs under qa-artifacts/FU4 |
| BASE-56 | pass | one predicate, one stand-in pick, one optional pair of state; nothing beyond the brief |
| COST-1 | pass | the check through run-heavy.sh |
| COST-3 | pass | background task, no polling loop |
| COST-5 | pass | nothing left running (the check task exited 0) |
| COST-8 | pass | Edit tool per file, one perl pass on changes.rs, one heredoc append of tests |
| COST-9 | pass | no process started outside cargo |
| COST-10 | pass | related set listed for the gate |
| COST-15 | pass | no snapshot regenerated |
| COST-16 | pass | trimmed outputs only |
| COST-26 | pass | no suite run |
| COST-31 | pass | Failure cases written before the tests; Self-review section; New states listed |
| COST-38 | pass | batch mode: code + tests written, only the check ran |
| EASE-4 | pass | no key acts on a part with no cells (tests 1–3); a part shown in the same batch still gets its keys (test 4) |
| USER-20 "each task may run ONE queued compile check (cargo check --workspace --all-targets through run-heavy, no tests, no link); no other cargo command per task; the single build + test gate per batch is unchanged." | pass | only the one queued check ran (check.log); tests red by reading |

n-a: BASE-7 (no commit in this task) · BASE-8, BASE-17, BASE-28 (no dependency or toolchain change) · BASE-11, BASE-12, BASE-13, BASE-50 (own worktree only) · BASE-18 (no sub-agents used) · BASE-21, BASE-41 (no secrets or credentials) · BASE-26 (no rewrite) · BASE-27, BASE-30 (temp fixtures dropped by tests) · BASE-29, BASE-40 (no browser, no outward writes) · BASE-31, BASE-33 (no containers or deploy target) · BASE-34 (no step denied) · BASE-36 (single app) · BASE-39 (no schema) · BASE-42, BASE-55 (no new runner or e2e suite) · BASE-43 (no access change) · BASE-44 (fakes unchanged: fake terminal tab reused) · BASE-45 (no AC-n in the brief) · BASE-47, BASE-53 (no fixed or stored value changed) · BASE-48, BASE-49 (no external state read) · BASE-52 (leader rule)
n-a: COST-2, COST-27, COST-29, COST-30, COST-33, COST-34, COST-35, COST-36, COST-40 (leader / reviewer rules) · COST-4, COST-18, COST-19 (no full suite) · COST-6 (no audit) · COST-7 (no data pages to inspect) · COST-11, COST-25 (no e2e or load) · COST-12, COST-13 (no scripts or requests) · COST-14 (no CI wait) · COST-17 (no generated images) · COST-20, COST-21 (not a verifier) · COST-22 (target dir in qa-artifacts, not the worktree) · COST-23 (one check run) · COST-24 (one target dir) · COST-37, COST-39 (shared build output and wrapper clean-up are the leader's and run-heavy.sh's; the check used the brief's target dir and left nothing running) · COST-28 (no flake seen) · COST-32 (no qc env)

DONE FU4

## Fix round 1
Base 2affbdd0 (team/fu4). Findings from review_FU4.md (CHANGES_REQUESTED).

### Replies
1. [major] full-screen SSH tab with the panel shown — fixed. The round-0 self-review line "full screen does not refresh `app.layout`" was wrong: `ssh_view::render` writes a layout with an empty editor rect. `part_drawn` now returns true for every part while `terminal::full_screen` holds (the terminal with the keys fills the window). It also treats a full-screen frame's layout (status row, no tab row) as "the next frame lays out the editor area", so a key typed after f11 and before the next frame stays with the strip. ssh_view.rs is not touched: its layout already marks the full-screen frame (`tabs` empty with a status row; `compute` always gives `tabs` a row from 3 rows up). Test terminal_full_tests.rs::a_full_screen_ssh_tab_keeps_its_keys_with_the_panel_shown (both cases).
2. [major] a click or focus command on the stand-in keeps the record — fixed. Every mouse press (`route_mouse`, `MouseEventKind::Down`) and every command run (`run_command`, after the name resolves) clears `unseen_focus`. This includes `focus.editor` on the part that already has the keys, any command typed in the stand-in, and a palette pick. Clearing never moves the keys; it only gives up the later restore, which is the safe side. Test changes_tests.rs::a_click_or_a_command_in_the_stand_in_forgets_the_part_with_no_cells (click and `focus.editor`).
3. [minor] 0x0 frame reads as "no frame yet" — fixed. `App::frame_area: Option<Rect>` is set by `ui::draw_frame`, the one function every frame (IDE and full screen) passes through: ui/mod.rs, one line, outside the brief's file list because the flag has to be set where the frame is drawn. `part_drawn` reads the window size from it (an empty window: nothing is drawn). The side column is judged from `area` instead of the status row. `(0, 0)` was added to keep_and_revert_reach_no_diff_tab_in_a_window_with_no_cells; the `lay_out` test helper sets `frame_area`.
4. [minor] paste skips the check — fixed. `handle_paste` runs the same `input_to_drawn_part()` as `route_key`, before the dialog: a paste goes to the stand-in, or is dropped. Test changes_tests.rs::a_paste_reaches_no_document_with_no_cells (80x0, 0x0, and the panel over the editor area).

### What changed (round 1)
- crates/vr-ide/src/app.rs:
  - `frame_area` field.
  - `part_drawn` rebuilt on `frame_area`, with the `full_screen` and full-screen-frame rules.
  - `input_to_drawn_part()`: the round-0 router block moved into one method, now shared by `route_key` and `handle_paste`.
  - `unseen_focus` is cleared in `route_mouse` on a press and in `run_command`.
- crates/vr-ide/src/ui/mod.rs: `draw_frame` records `frame.area()`.
- crates/vr-ide/src/changes_tests.rs: `lay_out` sets `frame_area`, a 0x0 case, 2 new tests.
- crates/vr-ide/src/terminal_full_tests.rs: 1 new test.

### Failure cases (round 1)
- full-screen SSH tab, panel shown, a key: terminal_full_tests.rs::a_full_screen_ssh_tab_keeps_its_keys_with_the_panel_shown
- f11 out of full screen, then a key in the same batch: same test, second half
- a click on the stand-in, then a wider window: changes_tests.rs::a_click_or_a_command_in_the_stand_in_forgets_the_part_with_no_cells
- a focus command naming the part that has the keys: same test, second pass
- 0x0 window: changes_tests.rs::keep_and_revert_reach_no_diff_tab_in_a_window_with_no_cells, third size
- paste in a window with no cells or under a panel that took the editor area: changes_tests.rs::a_paste_reaches_no_document_with_no_cells
- the full-screen panel tab (not SSH): `full_screen` → every part counts as drawn and the panel tab keeps the keys, as before FU4; covered by the existing terminal_full_tests (ac_f1_*), which type into full screen

### New states (round 1)
- `App::frame_area: Option<Rect>`: written by every frame and read only by `part_drawn`. A window resized between frames: judged on the last frame until the resize redraws, which happens at once (`on_resize` marks the frame dirty). Quit, cancel, errors, concurrent writers and calls that never return: none apply (plain value). Tests that write `app.layout` by hand without a frame keep `None`, so every part counts as drawn, as before.
- `unseen_focus` clearing: no new state; two more places clear it.

### Red proof (round 1, by reading; USER-20)
Against 2affbdd0:
- a_full_screen_ssh_tab_keeps_its_keys…: `draw` → `ssh_view::layout` gives an empty editor rect, and the panel is visible → `part_drawn(Editor)` false → `stand_in` = Terminal → `assert_eq!(app.focus, Focus::Editor)` fails (left Terminal).
- a_click_or_a_command_in_the_stand_in…: neither `route_mouse` nor `run_command` clears the record → `assert_eq!(app.unseen_focus, None)` fails (left `Some((Changes, Editor))`).
- keep_and_revert…, `(0, 0)`: `compute(0x0)` == `AppLayout::default()` → every part counts as drawn → `assert!(!changes::diff_active(&app))` fails. (Against 2affbdd0 the test does not compile because of `frame_area`; the line above is the behavior with the helper's `frame_area` line removed.)
- a_paste_reaches_no_document…: `handle_paste` → `insert_pasted` → text `"pastededited\n"` ≠ `"edited\n"` → fails.

### Commands run (round 1)
- rustfmt --edition 2024 on app.rs, changes_tests.rs, terminal_full_tests.rs, ui/mod.rs (git status: these 4 files only).
- One queued `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (background, log qa-artifacts/FU4/check-r1.log) → exit 0, no warning: `Checking vr-ide v0.3.0 (.worktrees/fu4/crates/vr-ide)` / `Finished dev profile [unoptimized + debuginfo] target(s) in 7.79s`.

### Tests for the gate (round 1)
Add terminal_full_tests.rs::a_full_screen_ssh_tab_keeps_its_keys_with_the_panel_shown, changes_tests.rs::a_click_or_a_command_in_the_stand_in_forgets_the_part_with_no_cells, changes_tests.rs::a_paste_reaches_no_document_with_no_cells. Related: terminal_full_tests, terminal_tests, changes_tests, ui:: (draw_frame).

### Rule compliance (round 1 updates)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round 1: ui/mod.rs one line (frame flag, finding 3), terminal_full_tests.rs one test (finding 1); ssh_view.rs untouched |
| BASE-3 | pass | round 1: 3 new tests plus a 0x0 case, red by reading (Red proof round 1) |
| BASE-6 | pass | round 1 comments describe behaviour only |
| BASE-14 | pass | round 1: the one check ran as a background task, log read once |
| BASE-19 | pass | Fix round 1 section written with the code |
| BASE-24 | pass | no git add/commit/stash |
| BASE-38 | pass | rustfmt on the 4 changed files only |
| BASE-51 | pass | pre-edit copies qa-artifacts/FU4/r1-*.orig; no mutation applied (red by reading) |
| BASE-54 | pass | target and logs under qa-artifacts/FU4 |
| BASE-56 | pass | one field, one shared method, two clearing lines |
| COST-1 | pass | the check through run-heavy.sh |
| COST-5 | pass | nothing left running |
| COST-8 | pass | Edit tool on app.rs, perl one-liners on ui/mod.rs and the test helper, heredoc appends of tests |
| COST-31 | pass | Failure cases (round 1) and New states (round 1) |
| COST-38 | pass | batch mode: only the check ran |
| EASE-4 | pass | round 1: no stray route back to the list after a click or command (finding 2); a paste is under the same rule |
| USER-20 "each task may run ONE queued compile check (cargo check --workspace --all-targets through run-heavy, no tests, no link); no other cargo command per task; the single build + test gate per batch is unchanged." | pass | round 1: only the one queued check (check-r1.log) |

### Files
- crates/vr-ide/src/app.rs
- crates/vr-ide/src/changes.rs (round 0, unchanged in round 1)
- crates/vr-ide/src/changes_tests.rs
- crates/vr-ide/src/terminal_full_tests.rs
- crates/vr-ide/src/ui/mod.rs

DONE FU4

## Quick pass 1
Base 38089377. Finding from review_FU4.md ## Re-check R1 (minor): `part_drawn` used `full_screen` without the renderer's `area.height >= 2`.
- fixed: `part_drawn` returns "all drawn" for full screen only when `area.height >= 2 && terminal::full_screen(self)`, the same condition `ui::draw_layers` uses to draw the full-screen view. A 1-row window lays out the IDE (`compute`, under 3 rows) and is judged like any tiny window.
- Test terminal_full_tests.rs::a_one_row_window_gives_the_keys_of_a_full_screen_ssh_tab_to_the_drawn_panel. Setup: `two_tabs(true)`, `open_ssh`, `draw(80, 1)`. Asserts: the editor rect is empty and the panel has the row; after `l`, focus is Terminal and `unseen_focus == Some((Editor, Terminal))`.
- Red by reading on 38089377: `full_screen` is true (the strip has the keys), so `part_drawn(Editor)` is true and there is no stand-in. The focus stays Editor and the key goes to the undrawn SSH tab, so `assert_eq!(app.focus, Focus::Terminal)` fails.
- Green by reading: area 80x1, height < 2, so the full-screen rule is skipped. `full_frame` is false (no status row). The editor is empty and the panel visible, so `part_drawn(Editor)` is false. `stand_in` is Terminal (panel visible with tabs), the pair is recorded, and `terminal::handle_key` writes to the panel's active tab. `covered()` is false (no status row).
- New states: none.
- Commands: rustfmt --edition 2024 on app.rs and terminal_full_tests.rs only. No cargo command, as the brief says: this pass relies on the round-1 check.
- Rule rows touched: BASE-3 pass (1 test, red by reading); BASE-38 pass (rustfmt on the 2 files); BASE-51 pass (copies qa-artifacts/FU4/q1-*.orig, no mutation); USER-20 pass (no cargo in this pass); COST-5 pass (nothing running).

### Files
- crates/vr-ide/src/app.rs
- crates/vr-ide/src/terminal_full_tests.rs

DONE FU4
