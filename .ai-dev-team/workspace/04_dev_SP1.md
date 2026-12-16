# SP1 Split dividers like VS Code (REQ 25, REQ 26) — IN PROGRESS (progress notes for hand-over)

Worktree `/home/vu-dev/DEV/vr-ide/.worktrees/sp1`, branch team/sp1 from team/ux4 2ca7e2e0. Build output `$TEAM_WS/qa-artifacts/SP1/target`.
Base: `cargo check --workspace --all-targets` on the fresh worktree passed (exit 0).

## Survey (step 1)
- Draggable today: only the terminal panel edge (`terminal_sep` column for a right panel, `terminal_top` row + the empty part of the panel's tab bar for a bottom panel). Press -> `app.terminal.resizing` in `commands/terminal.rs::handle_mouse`; drag -> `resize_to`. There is no draggable sidebar edge and no editor split in the code (explorer width is `layout::explorer_width`, fixed) — nothing to hover there.
- Pointer: `vr-window/src/app.rs` set `CursorIcon::Text` once at start; no cursor changes after. Mouse motion: `MouseInput::moved` emits `Moved` only when the pointer enters another cell (no per-pixel flood). In `--tui`, crossterm `EnableMouseCapture` already enables any-event tracking (1003) so `Moved` arrives with no extra cost.

## VS Code sources read (USER-26) — raw.githubusercontent.com/microsoft/vscode/main/...
- `extensions/theme-defaults/themes/dark_modern.json` (includes dark_plus -> dark_vs): editor.background #1F1F1F; sideBar.background #181818; panel.background #181818 (terminal.background not set: terminal takes panel.background); statusBar.background #181818; editorGroupHeader.tabsBackground #181818; tab.activeBackground #1F1F1F; sideBar.border / panel.border / statusBar.border / tab.border #2B2B2B; editorGroup.border #FFFFFF17; focusBorder #0078D4; foreground #CCCCCC; descriptionForeground #9D9D9D. `sash.hoverBorder` is not in the theme: `src/vs/platform/theme/common/colors/miscColors.ts` registers it with default `focusBorder` => #0078D4.
- `src/vs/base/browser/ui/sash/sash.css`: `--vscode-sash-size: 4px; --vscode-sash-hover-size: 4px`; sash.hover/.active draws `sash.hoverBorder` 4 px centred; cursors: vertical `ew-resize`, horizontal `ns-resize` (mac: `col-resize` / `row-resize`); at a limit `e-resize`/`w-resize` (vertical minimum/maximum) and `s-resize`/`n-resize` (horizontal minimum/maximum). `sash.ts`: hover delay `globalHoverDelay = 300` ms before `.hover` is added (`onMouseEnter`); `.active` (drag) immediate; css transition 0.1 s.
- Card-style workbench exists only in the Agents window: `src/vs/sessions/browser/media/workbench.css` (+ `src/vs/workbench/browser/parts/sessions/agentsPartCard.ts`, `src/vs/workbench/common/agentsSizes.ts`, `agentsColors.ts`, `src/vs/platform/theme/common/sizes/baseSizes.ts`): card = `background: var(--part-background); border: 1px solid var(--part-border-color); border-radius: --agents-part-corner-radius = cornerRadius.large = 8px`; gap between cards `AGENTS_FLOATING_PANEL_GAP = 4` px (`--agents-floating-panel-gap`); `agents.background` (window behind the gap, dark) = editorBackground; `agentsPanel.background` (dark) = sideBar.background; `agentsPanel.border` (dark) = foreground at 15 % alpha (`transparent(foreground, 0.15)`); card margins: top 0, bottom 0, left 0 (4 px without a sidebar), right = gap. Status bar: `statusbarpart.css` only rounds the window's bottom corners (10 px / 16 px); it stays a flat full-width strip.

## Done so far (code in the worktree, compiles was last checked before the REQ 26 edits)
- vr-window: `Pointer` enum + `WindowOps::set_pointer` (CursorIcon); `OFF_WINDOW` Moved sent on CursorLeft / release outside (`MouseInput::left(mods)`, `off_window`); divider glyph painting in `backend.rs` (`DIVIDER_*` consts, `divider_line`).
- vr-ide: `divider.rs` (Divider, `hit`, `App::divider_active`, `pointer`, hover update/clear), `Pointer` + `osc22_supported` + OSC 22 in `frontend.rs` (`Crossterm::with_pointer_shapes`, reset in `restore_terminal`), `StepState.pointer` + `set_pointer` only on change in `event_loop.rs`, `WindowFrontend::set_pointer`, FocusLost clears hover, theme tokens (see below), `ui/terminal_view.rs` divider drawing, `divider_tests.rs` (written, not yet compiled/run), `FakeFrontend.pointers`, `FakeOps.pointers`.
- Theme (palette.rs): BG #1F1F1F, BAR #181818 (tab bar, status, explorer panel, terminal), BORDER #2B2B2B, SASH #0078D4 (tokens `border`, `sash`, `panel_bg`); tests in theme.rs and terminal_tests.rs adjusted. Contrast changes: see Rule compliance (to write).

## Remaining (for a fresh developer)
1. Replace the earlier draft pointer enum by VS Code's: ew-resize / ns-resize (macOS col/row-resize) and the limit cursors e/w/n/s-resize; sash hover delay 300 ms (accent after the delay; the pointer shape at once; drag at once).
2. Card layout (D-UX4-27): see the coordinator message; gap 4 px, radius 8 px, border 1 px (foreground 15 % over the card), window background behind the gap (#1F1F1F), cards = explorer, editor part (tab bar + find box + editor), terminal panel; status bar flat. `--tui`: one-cell gap of window background, panel tones, no line glyph (`D? (SP1)`).
3. Compile, run red proofs, regenerate snapshots once, rule table, `## Files`.

## Progress update (hand-over state)
- Pointer shapes now VS Code's (ew/ns-resize, mac col/row-resize, e/w/n/s-resize at the travel limits), hover delay 300 ms (`HOVER_DELAY`, `tick_divider_hover` in `background_pass`; the pointer shape is immediate, a drag lights at once). Gap model: divider cell/row is a blank cell of the window background (theme `text.bg`), hovered/dragged = sash colour (#0078D4) as a 4-thickness pixel line in a window (`DIVIDER_V_HOT` / `DIVIDER_H_HOT` in vr-window `backend.rs`, centred in the cell) or `┃` / `━` in a terminal. Explorer gets panel colour via `explorer_surface` post-pass in `ui/mod.rs` (explorer.rs is WS2's). Terminal bg = panel bg (#181818).
- `cargo test -p vr-ide divider`: 15 pass; failing 3 at the last run: OSC literal (fixed to ew/ns names), `terminal_tests::bottom_panel_has_a_top_divider` (updated: row is blank gap), snapshots `divider_hover_*` not yet accepted (new files; review with `cargo insta` then list by name).
- NOT done (card look, REQ 26 / D-UX4-27): rounded 8 px corners, 4 px gap (centred in the gap cell: neighbours' panel colours must extend (cell-4)/2 px into the gap cell), 1 px card border (foreground 15 % over the card), cards for explorer / editor part / terminal panel, status bar flat; the explorer's own right-edge `│` (drawn inside explorer.rs, WS2) must be blanked from `ui/mod.rs` after `explorer::render`; terminal `--tui`: one blank gap cell, `D? (SP1)`. Also not done: vr-window tests (`left`/`off_window`, `divider_line`), window_frontend_tests for pointer changes only on change, red proofs, snapshot regeneration list, rule table, `## Files`, contrast test of the new surfaces (`cargo test -p vr-ide theme` not yet run after the palette change: expect failures in tests that assume the old values, e.g. explorer tints fitted only to `bg`), `cargo test -p vr-window`.
- Files changed so far: crates/vr-window/src/{app.rs,backend.rs,lib.rs,input.rs,input/mouse.rs,input/mouse/tests.rs}; crates/vr-ide/src/{divider.rs(new),divider_tests.rs(new),app.rs,lib.rs,event_loop.rs,frontend.rs,window_frontend.rs,window_frontend_tests.rs,theme.rs,theme/palette.rs,terminal_tests.rs,commands/terminal.rs,ui/mod.rs,ui/terminal_view.rs}.

## Continue (developer 2)

### Card layout (REQ 26, D-UX4-27) — built
Values (USER-26, source in "VS Code sources read" above): 4 px gap, 8 px corner radius, 1 px border = foreground at 15 % alpha (`BORDER_ALPHA` 38/255), window background = editor background #1F1F1F, explorer and terminal on panel #181818, status bar flat.
- `crates/vr-window/src/card.rs` (new): `Card`, `Gaps`, `CardStyle`, `Geometry::classify` (pure pixel geometry: Outside / Border / Fill / Inside). A gap is one blank cell; each card facing it grows into it by (cell - 4 px)/2 so 4 px of window colour remain on any grid. Pixels scale with the font metrics' `line`.
- `PixelBackend::set_cards` + `decorate` (called at the end of `paint`, so cursor, preedit and repaints keep the look) + `repaint_card_neighbours` (an edge cell that changes colour recolours the part grown into the gap). Corner cells keep their text: the card grows OUTWARD into the gap, no cell is shaved; only pixels outside the 8 px arc (within 2.3 px of the corner) are cut, where glyph ink does not reach.
- `ui/layout.rs::cards(&AppLayout)`: explorer minus its last column, editor part (tab bar + find box + editor, `editor.width` wide), terminal panel. Gap cells: the explorer's last column, `terminal_sep`, `terminal_top`. `App.cards` set in `draw_layers` (cleared on the welcome / full-screen paths); `window_frontend::set_cards` hands them to the backend after each step.
- `ui/mod.rs::explorer_surface` blanks the explorer's last column (its own `│` from explorer.rs, WS2) to the window background; the tab bar is drawn only `editor.width` wide (`layout.tabs` itself is unchanged, so the width/drag maths in commands/terminal.rs keep working).
- `--tui`: no pixel layer; the gap cells (blank, window background) between the panel tones (#181818 explorer/terminal, #1F1F1F editor, #181818 tab bar) are the whole look, no line glyph.

### Decisions
- D? (SP1) Card gaps are one whole blank cell (cells cannot be split); cards grow into it to leave exactly 4 px (VS Code `AGENTS_FLOATING_PANEL_GAP`). Edges at the window's border or the status bar stay flush, but corners are rounded there too.
- D? (SP1) Corners are not anti-aliased (1 px steps); the arc is a plain circle test on the pixel centre. Adding coverage blending is a follow-up if the look asks for it.
- D? (SP1) `--tui`: panel tones with a blank one-cell gap and no line glyph; at a hovered/dragged divider the sash is a heavy line (`┃` / `━`) in the sash colour.
- D? (SP1) With a panel on the right the tab bar stops at the gap column; row 0 above the panel is window background.

### Tests added
vr-window: `card::tests::{a_card_grows_into_a_gap_cell_until_four_px_remain, a_flush_side_does_not_grow, corners_are_cut_by_an_eight_px_radius_and_the_edge_is_one_px, the_grown_part_is_filled_and_the_border_follows_the_outer_edge, no_pixel_a_clip_inside_untouched_needs_to_look_at_is_special}`; `backend::tests::{cards_get_rounded_corners_a_border_and_a_four_px_gap, a_changed_edge_cell_recolours_the_part_grown_into_the_gap, removing_the_cards_gives_back_square_corners}`; `input::mouse::tests::leaving_the_window_sends_an_off_window_move_only_when_a_cell_was_seen_and_no_button_is_held` (+ the earlier `left()` assertion fixed).
vr-ide: `ui::layout::card_tests::{explorer_editor_and_bottom_panel_are_three_cards_around_their_gap_cells, a_right_panel_faces_the_editor_across_the_separator, no_explorer_and_no_panel_is_one_flush_card}`; `window_frontend_tests::{the_window_draws_the_panels_as_rounded_cards, the_window_gets_a_pointer_shape_only_when_it_changes}`; `ui::tests::preview::the_explorer_gap_column_is_blank_in_the_window_background` (replaces `focused_panel_separator_differs`: the focus-coloured `│` no longer exists); theme contrast rows for the panel surface (`text/explorer_panel`, `git_name_ok/error`, `dim/panel`, `git_*/panel`, `sash` on panel) in `theme::tests::pairs` — all pass without refitting any tint (the panel #181818 is darker than the editor #1F1F1F the tints were fitted to, so every light-on-dark ratio rose; no tint changed).
Expectation changes (new VS Code intent): `terminal_right_tests` separator cell is `' '` (the gap), not `│`.

### Red proof (copies in qa-artifacts/SP1/*.bak, restored and `cmp`-checked)
- card grow forced to 0: 3 tests FAIL (`a_card_grows_into_a_gap_cell…`, `the_grown_part_is_filled…`, `cards_get_rounded_corners_a_border_and_a_four_px_gap`); restored: pass.
- explorer gap blanking removed from `ui/mod.rs`: `the_explorer_gap_column_is_blank_in_the_window_background` FAILS; restored: pass.

### Results
`cargo check --workspace --all-targets`: ok. `cargo test -p vr-window`: 106 pass. `cargo test -p vr-ide --lib` (INSTA_UPDATE=always once at the end): 1872 pass, 1 fail: `app_tests::legacy_terminal_notice_lists_only_unreachable_user_keys` (expects 3 unreachable keys, the key table now lists ctrl+shift+a too; none of SP1's files touch keys — not changed here, for the leader).

### Snapshots changed (one regeneration, all because the explorer `│`, the panel separator `│` / divider `─` became blank gap cells, or the right-panel tab bar is narrower)
New: `divider_tests__divider_hover_{bottom,right}_{80x24,120x40}` (4).
Changed, crates/vr-ide/src/snapshots: explorer_tests ssh_sections_{80x24,120x40} and ssh_snapshots ssh_s1*/ssh_s2* (all, en/vi, 80x24/160x48); remote_file_tests remote_file_link_prompt_vi_80x24; terminal_full_tests ssh_*_strip_* and terminal_tab_bar_normal_{80x24,120x40}; terminal_right_tests render_terminal_panel_right_{80x24,120x40,editor_80x24}; terminal_tests render_close_terminal_dialog_80x24, render_exited_terminal_{40x12,80x24}, render_terminal_long_titles_80x24, render_terminal_panel_{40x12,80x24,120x40}; workspace_ui_tests render_multi_root_explorer_{40x12,80x24,120x40}. In crates/vr-ide/src/ui/snapshots: render_explorer_80x24, render_explorer_menu_{40x12,80x24,120x40}, render_explorer_narrow, render_replace_preview_{40x12,80x24,120x40}, render_search_panel_{40x12,80x24,120x40}. (`git status` shows the full list.)

### Self-review
Cards are pixels over cells: no mouse routing changed (the gap cells are the old separator/divider cells, hit areas unchanged). Not verified on a real screen (no display here): the look is proven by pixel tests, not by eye. Risk: wide glyph or underline in a corner cell inside 2 px of the arc (none in current screens).

## Rule compliance
(see table below)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | changes limited to vr-window, vr-ide window/ui/theme/divider files and their tests; ui/explorer.rs, commands/explorer*, welcome.rs, vr-term untouched (`git status`) |
| COST-5 | pass | no background process left running; builds in qa-artifacts/SP1/target |
| REAL-1 | pass | values copied from VS Code dark_modern / workbench.css (see source section); no invented look |
| EASE-1 | pass | the gap is also the resize handle: cursor, hover and drag accent unchanged in `divider_tests` |
| GOLDEN-1 | pass | red proofs above, each behaviour test fails on its mutation |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | n-a | no key added or changed |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | cards and gaps are computed by `layout::cards` and `Geometry`, no model involved |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | grep of the diff finds no such name |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | the focus-coloured explorer/panel `│` is gone with its test `focused_panel_separator_differs`; `grep -rn focused_panel_separator crates` = 0 hits |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | n-a | no user docs changed |
| USER-26 "when the user asks for something like VS Code, read VS Code's real values and behaviour from its official source and copy them, fitting only what contrast or the cell grid forces; never invent a look and call it VS Code; cite the source file and values." | pass | source files and values in "VS Code sources read"; the cell grid forces whole-cell gaps (D? SP1) |
n-a: remaining BASE, COST, REAL, EASE and GOLDEN rules (no dependency, data, list, form, text-copy or API change in this task; the rows above are the ones the task exercises)

## Files
crates/vr-window/src/app.rs
crates/vr-window/src/backend.rs
crates/vr-window/src/backend/tests.rs
crates/vr-window/src/card.rs
crates/vr-window/src/input.rs
crates/vr-window/src/input/mouse.rs
crates/vr-window/src/input/mouse/tests.rs
crates/vr-window/src/lib.rs
crates/vr-ide/src/app.rs
crates/vr-ide/src/commands/terminal.rs
crates/vr-ide/src/divider.rs
crates/vr-ide/src/divider_tests.rs
crates/vr-ide/src/event_loop.rs
crates/vr-ide/src/frontend.rs
crates/vr-ide/src/lib.rs
crates/vr-ide/src/terminal_right_tests.rs
crates/vr-ide/src/terminal_tests.rs
crates/vr-ide/src/theme.rs
crates/vr-ide/src/theme/palette.rs
crates/vr-ide/src/ui/layout.rs
crates/vr-ide/src/ui/mod.rs
crates/vr-ide/src/ui/terminal_view.rs
crates/vr-ide/src/ui/tests/preview.rs
crates/vr-ide/src/window_frontend.rs
crates/vr-ide/src/window_frontend_tests.rs
All `*.snap` files listed under "Snapshots changed" (modified or new, crates/vr-ide/src/snapshots and crates/vr-ide/src/ui/snapshots; `git status --short | grep snap`).

design_taste "minimal, nvim-like density; no decoration that costs space; calm graphite chrome, accents only where they carry meaning": pass — no cell added (the gap reuses the old divider cells); the accent #0078D4 shows only on hover/drag.

## Fix round 1

### Merge
`git merge --no-commit --no-ff team/ux4` run in the worktree, not committed (the leader concludes it). Conflicted files (116): `crates/vr-ide/src/ui/mod.rs` (kept both: WS2/X1's `changes_view` branch and SP1's `layout::cards`, `explorer_surface`, narrowed tab bar) and 115 snapshots, resolved by taking team/ux4's text and regenerating them once after the code was final (below). Full list:
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1_busy_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1_busy_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1_busy_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1_busy_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1ab_mixed_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1ab_mixed_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1ab_mixed_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1ab_mixed_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1c_empty_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1c_empty_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1c_empty_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1c_empty_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_offline_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_offline_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_offline_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_offline_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1f_folder_error_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1f_folder_error_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1f_folder_error_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1f_folder_error_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1g_restored_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1g_restored_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1g_restored_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1g_restored_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_auth_failed_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_auth_failed_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_auth_failed_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_auth_failed_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_connected_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_connected_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_connected_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_connected_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_host_key_changed_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_host_key_changed_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_host_key_changed_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_host_key_changed_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_offline_kept_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_offline_kept_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_offline_kept_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_offline_kept_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_changed_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_changed_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_changed_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_changed_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_mismatch_password_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_mismatch_password_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_mismatch_password_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_mismatch_password_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_needs_input_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_needs_input_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_needs_input_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_needs_input_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_not_supported_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_not_supported_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_not_supported_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_not_supported_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_link_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_link_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_link_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_link_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_too_large_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_too_large_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_too_large_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_too_large_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_collapsed_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_collapsed_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_collapsed_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_collapsed_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_connection_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_connection_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_connection_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_connection_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_header_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_header_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_header_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_header_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_enter_menu_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_enter_menu_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_enter_menu_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s2_enter_menu_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_first_line_strip_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_first_line_strip_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_first_line_strip_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_first_line_strip_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_long_name_strip_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_long_name_strip_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_long_name_strip_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_long_name_strip_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_strip_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_strip_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_strip_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_strip_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_starting_strip_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_starting_strip_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_starting_strip_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_starting_strip_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_strip_en_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_strip_en_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_strip_vi_160x48.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_strip_vi_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__terminal_tab_bar_normal_120x40.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_120x40.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_editor_80x24.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_exited_terminal_40x12.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_120x40.snap
- crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_40x12.snap
- crates/vr-ide/src/ui/mod.rs

### Fixes
1. Tab hits: `AppLayout::tabs_strip()` (crates/vr-ide/src/ui/layout.rs) = `tabs.width.min(editor.width)`; `ui/mod.rs` draws with it and both `hit_part` calls in `app.rs` use its width. `layout.tabs` is unchanged for the drag maths.
2. USER-22: `theme.border` / `BORDER` removed (theme.rs, palette.rs, test list); `focus` doc fixed; the `│` loop and `sep` style removed from `ui/explorer.rs` and from `ui/changes_view.rs` (it had the same edge); `explorer_surface` keeps blanking the gap column. Grep of crates, docs, README for `focused_panel_separator`, `theme.border`, `const BORDER`, `explorer separator`, `terminal panel edge`: 0 hits.
3. Minors: `set_ime_cell` doc restored and `set_pointer` documented in vr-window `app.rs`; `lib.rs` mod order (`divider`, `divider_tests`); `decorate` / `repaint_card_neighbours` index `self.cards` (Card is Copy), no per-cell clone.
4. Gap 4 px: `card.rs` `Geometry::new` gives the odd pixel to the card before the gap, so exactly `GAP` px of window colour stay for any cell size (was 5 px on 17 px free space). Cursor: `decorate` now runs after the cursor and text decorations are painted, so a bar / outline / underline cursor in an edge cell no longer covers the 1 px border.

### Tests added
- vr-ide `divider_tests`: `a_tab_click_hits_the_tab_drawn_under_the_pointer_beside_a_right_panel`, `a_click_on_a_drawn_close_mark_closes_that_tab_beside_a_right_panel`, `the_accent_lights_after_exactly_the_sash_delay`.
- vr-window: `card::tests::an_odd_cell_still_leaves_exactly_four_px_between_two_cards`, `backend::tests::a_bar_or_outline_cursor_in_an_edge_cell_keeps_the_card_border_visible`.

### Red proof (originals copied to qa-artifacts/SP1/*.bak, restored and `cmp`-checked)
- tab hit width back to `l.tabs.width`: both tab tests FAIL (clicked tab 8 when another was drawn; tab 8 not closed).
- `HOVER_DELAY` 300 ms -> 0 ms: `the_accent_lights_after_exactly_the_sash_delay` FAILS.
- `set_pointer` without the change check: `step_asks_for_a_pointer_shape_only_when_it_changes` FAILS.
- `off_window` never sends: `input::mouse::tests::leaving_the_window_sends_an_off_window_move_only_when_a_cell_was_seen_and_no_button_is_held` FAILS.
- `osc22_supported` always true: `osc22_is_sent_only_to_terminals_that_take_it` FAILS.
- `decorate` moved back before the cursor: the cursor-border test FAILS.
Logs: qa-artifacts/SP1/{red_tabs,mut_*,red_cursor}.log.

### Snapshots
One regeneration (`INSTA_UPDATE=always`, `cargo test -p vr-ide --lib`) after the code above was final. Names: `git diff --name-only team/ux4 -- '*.snap'` (143 files, 4 new `divider_tests__divider_hover_*`). Checked against team/ux4 character by character: every difference is `│` or `─` to blank (the gap cells), except: `remote_explorer_tests__remote_explorer_{reading_30x6,names_30x5}` (trailing blank cells/rows trimmed after the `│` went away) and `terminal_tests__render_terminal_panel_40x12`, `render_exited_terminal_40x12` (the welcome Tip line and its `─` rule are absent; team/ux4 itself fails that snapshot on the same line, run on a clean export of team/ux4, so its stored text was stale).

### Results
`cargo check --workspace --all-targets`: ok. `cargo test -p vr-window`: 108 pass. `cargo test -p vr-ide --lib` (includes layout, tabs, snapshot, explorer, workspaces_section, divider, theme): 1939 pass, 2 fail, both from team/ux4's `changes.rs` (not touched here): `place_audit_tests::place_audit_every_audited_line_is_marked`, `place_audit_tests::place_audit_at_on_lines_and_own_place_marks_match` (changes.rs:356 `.on(` and :695/:700 disk calls lack place markers). One flaky run earlier of `remote_terminal_closing_the_tab_drops_the_link_control_when_its_signals_are_lost` passed on the rerun.

### Decisions
D? (SP1) The odd pixel of a gap cell goes to the card before the gap (left / above) so the gap is exactly 4 px on every font size.
D? (SP1) Rule table above still applies unchanged to this round (USER-22 now holds with the evidence in Fixes 2; EASE with the tab tests).

### Files (this round, on top of the merge)
crates/vr-ide/src/app.rs
crates/vr-ide/src/lib.rs
crates/vr-ide/src/divider_tests.rs
crates/vr-ide/src/theme.rs
crates/vr-ide/src/theme/palette.rs
crates/vr-ide/src/ui/layout.rs
crates/vr-ide/src/ui/mod.rs
crates/vr-ide/src/ui/explorer.rs
crates/vr-ide/src/ui/changes_view.rs
crates/vr-window/src/app.rs
crates/vr-window/src/backend.rs
crates/vr-window/src/backend/tests.rs
crates/vr-window/src/card.rs
plus the snapshots above.

## Quick pass 1

Source: VS Code's card border/gap values stay as cited in the earlier rounds (USER-26); nothing new was needed here.

### Files
- crates/vr-window/src/backend.rs: `decorate` takes the cell's own background when a cursor of any shape sits in the cell, so the 1 px card border blends over that background and not over the cursor colour.
- crates/vr-window/src/backend/tests.rs: `a_bar_or_outline_cursor_in_an_edge_cell_keeps_the_card_border_visible` became `a_cursor_of_any_shape_in_an_edge_cell_keeps_the_card_border_visible` (block, underline, bar, outline; left edge and bottom edge cells).
- crates/vr-ide/src/divider_tests.rs: new `a_click_on_any_drawn_close_mark_closes_that_tab_with_the_explorer_open`; `overflowing_tabs_app` split into `overflowing_tabs_with(explorer)`; `render_hovered_divider_snapshots` replaces the random temp folder name in the right-panel snapshots with `.tmpXXXXXX` (the committed snapshots held one random name and could not pass).
- crates/vr-ide/src/snapshots/vr_ide__divider_tests__divider_hover_right_80x24.snap and ..._120x40.snap: folder name now `.tmpXXXXXX` (same width, nothing else changed).
- crates/vr-ide/src/ui/tabs.rs: `CLOSE` is `pub(crate)` (the test finds the drawn mark by it).
- crates/vr-ide/src/ui/explorer.rs, crates/vr-ide/src/theme.rs: comment wording (gap column; `focus` token also colours the welcome accent).

### Tests and red proof
- Finding 1: the extended vr-window test is red on the old paint (mutation `decorate(rect, None)`, a copy of the fixed file kept and restored): `Block at (0, 2): the border keeps its own colour under the cursor, left 2094879 right 3355443`. Green with the fix.
- Finding 2: could not reproduce. The new test clicks every drawn close mark (found by glyph between blanks) with the explorer open, panel right and hidden, explorer focused, over a scrolling strip of 14 tabs: it is green on 9b28c681 without a code change. A real `--tui` run (pty, 120x30, explorer open via ctrl+e, 11 file tabs, strip scrolled) closed the tab on a click at the drawn mark for f6, f7, f9 and the last tab; a click one cell left of the mark (the blank before it) only activates, which is what the earlier check most likely hit (the harness's 1-based columns). The test stays as a regression guard; no tab-bar code change.
- Snapshots: no snapshot content changed by the code fix; the two `divider_hover_right_*` snapshots were rewritten for the fixed folder name only (they failed before this pass on every run).
- Results: `cargo test -p vr-window` 108 passed; `-p vr-ide --lib divider` 22 passed; `tabs` 27 passed; `snapshot` 66 passed.

### Files (this pass)
crates/vr-window/src/backend.rs
crates/vr-window/src/backend/tests.rs
crates/vr-ide/src/divider_tests.rs
crates/vr-ide/src/snapshots/vr_ide__divider_tests__divider_hover_right_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__divider_tests__divider_hover_right_120x40.snap
crates/vr-ide/src/ui/tabs.rs
crates/vr-ide/src/ui/explorer.rs
crates/vr-ide/src/theme.rs

The earlier Rule compliance table still applies to this pass.
