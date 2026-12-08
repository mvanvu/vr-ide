# FT-CALNAV — calendar month/year navigation, day selection, picker (D-WS2-24)

Worktree .claude/worktrees/ws2-calnav (team/ws2-calnav from 6995be0). Tools: Bash, Read, Edit, Write, Skill, Agent (not used), ToolSearch.

## Progress
- Read 04_dev_CAL.md, 04_dev_FU-CAL.md, decisions D-WS2-20/24, D226.
- Read welcome_calendar.rs, welcome.rs, app.rs mouse/key routing, commands registry, place_table, i18n tests, docs. Started CalLine click targets (COST-8 guard stopped a python heredoc edit; redone with Edit).
- Built: CalView/Shown/CalHit + month arithmetic, title_line, picker, grid/strip hits and picked mark, commands/calendar.rs, App field, mouse + Esc routing, place rows, i18n en/vi.
- Scope addition (13:51): today/picked fill, Sunday-only pink borders; tests; docs (commands.md, keymap.md, README).
- rustfmt --edition 2024 --check clean on the changed Rust files; one queued cargo check (result below).

## Design as built
- **State** (`ui/welcome_calendar.rs` `CalView`, held in `App::cal_view`, session only, never saved): the picked day (`None` = today), the date it was picked on, the picker's year. `CalView::shown(today)` resolves what is drawn (`Shown { day, today, picker }`). Midnight rule, decided in code: a day picked while today's month was shown goes back to today when the date changes; a day of another month stays.
- **Month arithmetic**: `month_index`/`month_at`/`add_months`; the range comes from `vr_almanac::YEAR_RANGE` (1800-01 .. 2199-12, `month_range()`). Changing month keeps the day number cut to the month's length, and in today's month shows today.
- **Title row** (`title_line`, card and strip): `CALENDAR` left; right: `[Hôm nay|Today]  ‹ Tháng 12 · 2026 ›`. `‹`/`›` in the header colour (2-cell targets incl. the space), label keeps the old dim style (target = opens/closes the picker), today control in the accent colour, only when the shown month is not today's. At the range ends the arrow is drawn in `sep` with no target. Narrow: today control leaves first, then the arrows, then the label (title alone).
- **Picker** (`picker_rows` / `picker_grid`): `‹  2026  ›` row in place of the weekday heading, months `T1..T12` (D226: almanac stays Vietnamese, key `welcome.cal_months` mirrors vi) four to a row in cells of up to 12, blank row between rows; shown month in button colours, today's month pink bold. In the card the picker takes exactly the grid's rows (padded with blank rows), so nothing under it moves and bordered/plain choice is unchanged. In the strip it replaces the week (year row + 3 rows). Every picker row carries a `Picker` target so a click on its blank cells keeps it open; a click on the welcome screen off the card or Esc closes it (`commands::calendar::click_outside`, `escape`; Esc is taken before notice dismissal, only with the welcome showing and the editor focused).
- **Day selection**: every day cell (both rows, bordered and plain grid, week strip) is a `Day(date)` target. The hero, can chi, Hoàng Đạo, hours, notes show for the picked day. Days of adjacent months are not drawn in any grid form (existing design: "other months stay empty"), so there is nothing there to click.
- **Commands** (`commands/calendar.rs`, palette + keymap.toml bindable, no default keys): `calendar.prev_month` "Calendar: Previous Month", `calendar.next_month` "Calendar: Next Month", `calendar.choose_month` "Calendar: Choose Month…", `calendar.today` "Calendar: Today"; vi titles "Lịch: Tháng trước / Tháng sau / Chọn tháng… / Hôm nay". At the range end the step is refused and an info notice says `The calendar covers 1/1800 to 12/2199` (`welcome.cal_range`). The title row clicks run these same commands through `run_command` (place guard: `Any` rows added to place_table).
- **Window and --tui**: both go through `App::handle_mouse` with the welcome hit list (`WelcomeHit::Cal(CalHit)`), so one path serves both.
- **i18n**: new keys `welcome.cal_today`, `welcome.cal_range`, `welcome.cal_months`, `cmd.calendar.*` (4) in en.toml and vi.toml; all literal at the call sites.

## Today fill and Sunday border
- Today (pink `p.today`) fills the whole interior of its square: the six cells between its lines on both the solar and the lunar row (it already did in code; now asserted cell by cell for weekday, Sunday, new-moon, first and last day). Border lines keep their colour.
- The picked day (not today) is filled the same way in another tone: `Palette::picked` = accent (`VariableBuiltin`) background, the today block's text colour (`button_selected.fg`), bold. dark: black on LightMagenta, light: white on Magenta, painted themes: their accent. Test checks text-on-fill and fill-on-page >= 3:1 in dark, light, synthwave, dracula, and that it differs from today's fill. Strip and plain grid use the same fill.
- Sunday pink: a border segment or junction is pink only when every day cell touching it is a Sunday (`sunday_only` in `bordered_grid`). The Saturday|Sunday vertical line and the junctions shared with Saturday cells are now `sep`; pink stays on Sunday's own horizontal rules, its right edge and corners only Sunday cells touch (and its left edge where no Saturday cell exists, e.g. a month starting on Sunday).
- Test `sundays_pink_border_never_reaches_the_lines_of_other_days`: Feb 2027 (4 weeks), Mar 2027 / Dec 2026 (5), Nov 2026 / Aug 2026 (6): every pink box glyph is in the Sunday column's own segments, each Sunday cell's segments are pink, the Sat|Sun line is `sep` wherever a Saturday touches it.

## Files changed
- crates/vr-ide/src/ui/welcome_calendar.rs — CalView/Shown/CalHit, month arithmetic, title row, picker, click targets on CalLine (`hits`, `push_hit`, `hit`, `draw_line`), grids/strip take `Shown`, picked fill, Sunday-only pink; `header()` replaced by `title_line`; unit tests.
- crates/vr-ide/src/ui/welcome.rs — re-exports, `calendar_today`, `calendar_range`, `calendar_shown`, `WelcomeHit::Cal`, `Palette::picked`, card/strip calls pass the view and collect targets.
- crates/vr-ide/src/commands/calendar.rs (new), commands/mod.rs, commands/registry.rs, place_table.rs.
- crates/vr-ide/src/app.rs — `cal_view` field, welcome click routing, Esc for the picker.
- crates/vr-ide/src/i18n/en.toml, vi.toml.
- crates/vr-ide/src/ui/tests/welcome_tests.rs — two title assertions now end with `‹ Tháng 12 · 2026 ›`; new `calendar_nav` test module.
- docs/commands.md (## Calendar), docs/keymap.md (4 rows in "Commands without a default key", 1 row "Welcome calendar" in built-in keys), README.md (one sentence in the calendar paragraph).

## Reuse
| Need | Reused |
|---|---|
| range of the almanac | `vr_almanac::YEAR_RANGE` |
| day/month length, weekday | `days_in_month`, `weekday_index`, `weeks_in` |
| click targets and routing | `App::welcome_hits` / `WelcomeHit` path of the other welcome buttons |
| bordered/plain choice, parts leaving from the bottom | `pick_page`, `take_units` (unchanged; the picker keeps the grid's row count) |
| centred cell text | `center` |

## Tests added (not run: build_mode batch, USER-20; the gate runs them)
welcome_calendar.rs: `months_add_across_years_and_stop_at_the_almanacs_range`, `the_view_steps_months_picks_days_and_returns_to_today`, `a_day_picked_in_todays_month_goes_back_to_today_when_the_date_changes`, `the_picker_opens_on_the_shown_year_steps_years_in_range_and_picks_a_month`, `the_title_row_has_the_arrows_around_the_month_and_the_today_control_away_from_it` (en/vi, exact targets), `the_title_row_greys_an_arrow_at_the_range_end_and_narrows_by_dropping_parts`, `the_bordered_and_the_plain_page_start_with_the_title_row` (54 cols, 40/22 rows bordered, 21/20 plain, en/vi), `the_picker_shows_the_year_row_and_twelve_months_four_to_a_row`, `the_open_picker_takes_the_grids_rows_so_nothing_under_it_moves`, `the_picked_day_is_marked_and_today_keeps_its_block`, `the_week_strip_shows_the_picked_days_week_with_its_mark_and_targets`, `today_and_the_picked_day_fill_the_whole_interior_of_their_square`, `sundays_pink_border_never_reaches_the_lines_of_other_days`.
welcome_tests.rs `calendar_nav`: `the_title_row_steps_the_month_and_returns_to_today_by_mouse` (120x40, 110x36 smallest bordered 5-week, 110x35 plain; en/vi), `a_click_on_a_day_shows_its_almanac_and_marks_it_while_today_keeps_its_block`, `the_picked_square_meets_contrast_in_all_four_themes`, `the_label_opens_the_month_picker_in_place_of_the_grid`, `esc_or_a_click_off_the_card_closes_the_picker_and_does_nothing_else`, `the_calendar_commands_step_choose_and_return_and_stop_at_the_range`, `the_week_strip_steps_the_month_and_picks_a_day` (80x24).
Existing tests updated: unit-test calls to `month_grid`/`bordered_grid`/`week_rows`/`pick_page`/`page_full_rows` wrap the date in `Shown::of(date)` (today == the date, as before).

## Snapshots expected to change (not accepted)
Every snapshot whose calendar title row shows `Tháng N · YYYY` gains `‹ ` / ` ›` (text only; where an overlay covers the row it stays). Up to 81 files under crates/vr-ide/src/{snapshots,ui/snapshots,ui/tests/snapshots}:
slash_tests render_slash_error_{120x40,80x24}; terminal_right_tests render_terminal_panel_right_120x40; terminal_tests render_palette_terminal_commands_80x24, render_terminal_panel_120x40; ai_view_tests ai_account_add_120x40, ai_hidden_notify_{120x40,80x24}, ai_panel_120x40, ai_picker_120x40, ai_picker_folder_step_120x40, ai_picker_second_120x40, ai_scroll_bar_120x40, ai_scroll_bar_back_120x40, ai_tab_menu_120x40, ai_tab_menu_remove_120x40, ai_usage_120x40; i18n_view_tests welcome_no_folder_vi_80x24, welcome_vi_{120x40,80x24}; orch_agent_tests orch_agent_{dark,hostile_dark,hostile_light,light}_120x40; orch_board_tests orch_board_{dark,light}_120x40; orch_monitor_tests orch_monitor_finding_detail_dark_120x40, orch_monitor_list_{dark,light}_120x40, orch_monitor_safety_detail_{dark,light}_120x40; ui palette_vi_80x24, render_empty_project_80x24; welcome_tests accounts_block welcome_accounts_{en,vi}_120x36, welcome_accounts_{en,vi}_80x24, welcome_accounts_multi_root_{en,vi}_120x36; welcome_{120x40,80x24}; welcome_cal_feb2027_{en,vi}_{120x36,80x24}; welcome_cal_five_workspaces_{en,vi}_120x40; welcome_cal_multi_root_{en,vi}_{120x36,120x40}; welcome_cal_nov2026_{en,vi}_{120x36,120x40,80x24}; welcome_cal_thanh_long_vi_120x40; welcome_legacy_keyboard_120x40; welcome_multi_root_{120x40,80x24}; welcome_no_folder_{120x40,80x24}; welcome_ssh_active_{120x40,80x24}; welcome_w1_{en,vi}_{120x40,120x56,80x24}; welcome_w1_styles_{dark,light,synthwave}_vi_{120x40,120x56,80x24}; welcome_w1_whole_vi_120x71.
If a snapshot records colours, the bordered ones also change on the Sat|Sun line (pink -> sep).

## Open for the leader (D-WS2-24 confirm-on-return)
- In the 36-cell week strip (80x24) the Vietnamese today control does not fit beside `‹ Tháng N · YYYY ›` (37 cells), so it leaves first; English fits. `Calendar: Today` still works there.
- Changing month keeps the day number (cut to month length); entering today's month shows today.
- Picker month names stay `T1..T12` in English too (D226, like the weekday heading).

## Verification
- `run-heavy.sh cargo check --workspace --all-targets` (one queued check, covers the scope addition too): `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 43.54s`, exit 0, no warning or error lines.
- `rustfmt --edition 2024 --check` on the changed Rust files: clean.
- Tests not run (build_mode batch, USER-20); worktree target/ removed after the check. Nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | scope kept to FT-CALNAV plus the leader's 13:51 addition |
| BASE-2 | n-a | not exercised by this terminal-UI change |
| BASE-3 | pass | scope kept to FT-CALNAV plus the leader's 13:51 addition |
| BASE-4 | n-a | not exercised by this terminal-UI change |
| BASE-5 | n-a | not exercised by this terminal-UI change |
| BASE-6 | n-a | not exercised by this terminal-UI change |
| BASE-7 | n-a | not exercised by this terminal-UI change |
| BASE-8 | n-a | not exercised by this terminal-UI change |
| BASE-9 | n-a | not exercised by this terminal-UI change |
| BASE-10 | pass | only the one queued cargo check; tests left to the gate |
| BASE-11 | n-a | not exercised by this terminal-UI change |
| BASE-12 | n-a | not exercised by this terminal-UI change |
| BASE-13 | n-a | not exercised by this terminal-UI change |
| BASE-14 | pass | the check ran as a background task, resumed by its notification |
| BASE-15 | pass | nothing stopped by name; no shared daemon touched |
| BASE-16 | pass | reuse table above |
| BASE-17 | pass | no SDK or tool installed |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | notes created first, a progress line per step |
| BASE-20 | n-a | not exercised by this terminal-UI change |
| BASE-21 | n-a | not exercised by this terminal-UI change |
| BASE-22 | n-a | not exercised by this terminal-UI change |
| BASE-23 | n-a | not exercised by this terminal-UI change |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | n-a | not exercised by this terminal-UI change |
| BASE-26 | n-a | not exercised by this terminal-UI change |
| BASE-27 | n-a | not exercised by this terminal-UI change |
| BASE-28 | n-a | not exercised by this terminal-UI change |
| BASE-29 | n-a | not exercised by this terminal-UI change |
| BASE-30 | n-a | not exercised by this terminal-UI change |
| BASE-31 | n-a | not exercised by this terminal-UI change |
| BASE-32 | n-a | not exercised by this terminal-UI change |
| BASE-33 | n-a | not exercised by this terminal-UI change |
| BASE-34 | pass | COST-8 guard stopped a python heredoc edit; redone with Edit, no bypass |
| BASE-35 | n-a | not exercised by this terminal-UI change |
| BASE-36 | n-a | not exercised by this terminal-UI change |
| BASE-37 | n-a | not exercised by this terminal-UI change |
| BASE-38 | n-a | not exercised by this terminal-UI change |
| BASE-39 | n-a | not exercised by this terminal-UI change |
| BASE-40 | n-a | not exercised by this terminal-UI change |
| BASE-41 | n-a | not exercised by this terminal-UI change |
| BASE-42 | n-a | not exercised by this terminal-UI change |
| BASE-43 | n-a | not exercised by this terminal-UI change |
| BASE-44 | n-a | not exercised by this terminal-UI change |
| BASE-45 | n-a | not exercised by this terminal-UI change |
| BASE-46 | n-a | not exercised by this terminal-UI change |
| BASE-47 | n-a | not exercised by this terminal-UI change |
| BASE-48 | n-a | not exercised by this terminal-UI change |
| BASE-49 | n-a | not exercised by this terminal-UI change |
| BASE-50 | n-a | not exercised by this terminal-UI change |
| BASE-51 | n-a | not exercised by this terminal-UI change |
| BASE-52 | n-a | not exercised by this terminal-UI change |
| BASE-53 | n-a | not exercised by this terminal-UI change |
| BASE-54 | n-a | not exercised by this terminal-UI change |
| BASE-55 | n-a | not exercised by this terminal-UI change |
| COST-1 | pass | one queued cargo check via run-heavy.sh; no test, build or lint run |
| COST-2 | pass | one queued cargo check via run-heavy.sh; no test, build or lint run |
| COST-3 | pass | one queued cargo check via run-heavy.sh; no test, build or lint run |
| COST-4 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-5 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-6 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-7 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-8 | pass | edits through Edit/perl substitutions; the blocked heredoc was not retried another way |
| COST-9 | pass | nothing left running: the check finished, exit 0 |
| COST-10 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-11 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-12 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-13 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-14 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-15 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-16 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-17 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-18 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-19 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-20 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-21 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-22 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-23 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-24 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-25 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-26 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-27 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-28 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-29 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-30 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-31 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-32 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-33 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-34 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-35 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-36 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-37 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-38 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-39 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| USER-3 "no mockup/design-option round for vr-ide UI work" | pass | built directly from D-WS2-24, no mockup |
| USER-13 "vr-ide code is the primary decision maker" | pass | range from YEAR_RANGE, day kept/cut, midnight reset, today control, picker close, Sunday-only pink all decided in code |
| USER-20 "Rust builds never run in parallel and never per task" | pass | one queued cargo check via run-heavy.sh, no tests |
- Fill-to-border (coordinator, after hand-back): vr-window meet colour (box line cell with underline colour, no underline) fills toward neighbours of that bg; calendar emits it around today/picked in the window only (cell_px != 0); tests added.

## Fill reaches the border
- Cause: vr-window paints each cell's background over its whole cell and draws box-drawing glyphs from the font, centred in their cell (`PixelBackend::paint`, `font.rs` carries box glyphs to the cell edges along their arms only). The today square's 6x2 interior was filled, but the border cells around it kept the page background, so half a cell of page showed between the fill and each line (half a row above/below, half a column left/right, a quarter at the corners).
- Window (generic mechanism, crates/vr-window/src/backend.rs): a **meet colour**. A box-drawing line cell (U+2500..U+257F) that carries an underline colour without the UNDERLINED modifier is a meeting line: `fill_toward` paints the half of the cell facing a side neighbour whose background is that colour, and the quarter facing such a diagonal neighbour; the glyph is drawn on top in its own colour, the far side keeps the cell's background. `repaint_meeting_neighbours` repaints meeting cells around every cell put, so the fill follows a neighbour drawn later in the same or a later frame (marks the overlay damaged when such a cell is under it). Nothing in the renderer knows the calendar.
- Calendar (bordered grid): the junctions, rules and side lines touching today's square carry `p.today.bg` as meet colour, those touching the picked square carry `p.picked.bg` (today wins a cell both touch). Line colours are unchanged (Sunday pink / sep).
- TUI: no half cells; filling the border cells would colour shared lines and merge neighbours, so the grid stays as before. The hint is not emitted there at all: `Shown.meet` is set from `app.cell_px != (0, 0)` (only the window knows its cell size), because crossterm would send SGR 58 and a terminal without it could misread `58;2;r;g;b` (the `0`/`2` parts as reset/dim). Sunday and neighbour borders unaffected in both.
- Tests (not run): vr-window `a_meeting_box_line_fills_toward_the_filled_cell_beside_it` (pixel test: 3x3 rounded box around a red cell; the halves/quarters toward it are red, far sides keep the background, the glyph is still drawn, the interior cell drawn after the lines; same layout without the meet colour stays background; an underlined line cell is not a meeting line). vr-ide `the_lines_around_a_filled_square_carry_its_fill_as_the_meet_colour` (today Tue + picked Sun, today on a Sunday: exactly the 20 line cells per square carry the fill, nothing else; with `meet` off no cell carries one). The Sunday test now compares line foregrounds (meet colours sit on the same styles).
- Files: crates/vr-window/src/backend.rs, crates/vr-window/src/backend/tests.rs, crates/vr-ide/src/ui/welcome_calendar.rs (`Shown.meet`, meet colours in `bordered_grid`, tests), crates/vr-ide/src/ui/welcome.rs (`calendar_shown` sets `meet`).
- Snapshots: text snapshots unchanged by this part (styles are not in them).
- Second queued `run-heavy.sh cargo check --workspace --all-targets` (fill-to-border): `Finished `dev` profile [unoptimized + debuginfo] target(s) in 42.93s`, exit 0, no warning or error lines; target/ removed; nothing left running.

## Fix round 1
Review CHANGES_REQUESTED (review_FT-CALNAV.md), on top of a6045dd, no commit.
- #1 [major] picker swallowing a click/Esc when not drawn (crates/vr-ide/src/commands/calendar.rs):
  - `drawn(app, want)` reads the last frame's `app.welcome_hits` (and `app.docs.is_empty()`, since the targets go stale while a file is open); `card_drawn` = any `Cal(_)` target, `picker_drawn` = a `Cal(CalHit::Picker)` target.
  - `click_outside` / `escape`: an open picker always closes; the click/Esc is taken only when `picker_drawn`, otherwise it runs normally (Add workspace opens its folder picker, Esc dismisses the front notice).
  - `prev_month` / `next_month` / `choose_month` / `today` go through `card_or_notice`: no card on screen → one info notice, literal key `welcome.cal_hidden` (en "The calendar is on the welcome screen", vi "Lịch nằm ở màn hình chào mừng"), `cal_view` unchanged.
  - Leaving the welcome screen closes the picker: `sync_picker` runs after every editor-area frame (crates/vr-ide/src/ui/editor_view.rs), after the welcome render and in the file branch; an open picker the frame did not draw closes. Code decides. (Corrected in fix round 2: in round 1 a short week strip still drew the label as a control without room for the picker, so a click there was undone by this; see `## Fix round 2`.)
- #2 [minor] month label: drawn with `p.head` (the card's heading style, like the arrows) in `title_line`. The welcome has no hover mechanism (no hover state in ui/welcome*.rs), so no hover underline.
- Leader decisions D-WS2-26 (recorded, no code change): where the picked square sits beside today, the shared line keeps today's meet colour and the half-cell gap on the picked side is accepted; the TUI keeps the half-cell gap (no half blocks).
- Tests (not run, USER-20):
  - new `calendar_nav::a_picker_not_on_screen_never_takes_a_click_or_esc` (40x12, no card: four commands → one notice each, `cal_view` default; picker open but undrawn → click on Add workspace opens the folder picker and closes the calendar picker; Esc dismisses a notice and closes it; the next frame closes an undrawn picker).
  - new `calendar_nav::a_file_open_closes_the_picker_and_the_commands_leave_the_hidden_calendar_alone` (picker drawn at 120x40, untitled tab opened, frame → picker closed; four commands → notice, state unchanged).
  - new `calendar_nav::the_hidden_calendar_notice_is_translated` (vi text).
  - updated: `esc_or_a_click_off_the_card_closes_the_picker_and_does_nothing_else` and `the_calendar_commands_step_choose_and_return_and_stop_at_the_range` draw a frame first (the commands now need the card on screen); `welcome_calendar::tests::the_title_row_has_the_arrows_around_the_month_and_the_today_control_away_from_it` expects `p.head` at the label; `w1_every_element_wears_the_style_of_the_image_in_every_theme` expects the month in the heading colour, bold.
- Docs: docs/commands.md `## Calendar` gains one sentence (hidden calendar notice, picker closes when the welcome screen goes).
- Files: crates/vr-ide/src/commands/calendar.rs, crates/vr-ide/src/ui/editor_view.rs, crates/vr-ide/src/ui/welcome_calendar.rs, crates/vr-ide/src/ui/tests/welcome_tests.rs, crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml, docs/commands.md.
- Snapshots: none more change (text snapshots carry no styles; the label colour is a style).
- Verification: third queued `run-heavy.sh cargo check --workspace --all-targets`: `Finished `dev` profile [unoptimized + debuginfo] target(s) in 43.58s`, exit 0, 0 warning/error lines; rustfmt --check clean on the changed .rs files; target/ removed; rule-checks notes-table ok; nothing left running.

## Fix round 2
Re-check CHANGES_REQUESTED (review_FT-CALNAV.md `## Re-check fix round 1`), on top of 20021e9, no commit.
- #1 [major] strip label that does nothing (crates/vr-ide/src/ui/welcome_calendar.rs):
  - `strip_parts`: the open picker takes the week's place and moves first under the head (`strip_picker`: year row + 3 month rows); the date forms follow it. So the picker needs head + 4 rows, which is never more than the week needs (head + forms + 3), so it fits wherever the week does.
  - `strip_picker_fits(shown, w, rows, lang, p)`: the picker's rows under the one-row head fit `rows` and `w`. `strip` passes it to `title_line(shown, w, picker, lang, p)` (new `picker` flag). Without room the label is plain `p.dim` text with no `Label` target.
  - `choose_month` acts only when a `Label` target was drawn (`drawn_or_notice(app, |c| c == CalHit::Label)`), otherwise the existing `welcome.cal_hidden` notice, state unchanged. The arrows and Today are unchanged (they need no picker).
  - Page grid: no size shows the title without the picker. The title is in the least page together with the grid, and `picker_grid` puts the 5 picker rows into the weeks' rows (at least 8). So the page always passes `picker = true`.
- #2 [minor] stale `welcome_hits` (crates/vr-ide/src/ui/mod.rs, editor_view.rs):
  - `draw_frame` now clears `app.welcome_hits`, runs the layers (`draw_layers`, the old body) and calls `calendar::sync_picker` once at the end. That covers the full-screen terminal, a zero-size editor area and a file open. The two `sync_picker` calls in editor_view are gone.
  - With Disk Cleanup shown over the welcome screen, the targets are cleared after the welcome render (covered, none clickable).
- Tests (not run, USER-20):
  - new unit `welcome_calendar::tests::the_strip_label_is_a_control_only_where_its_picker_is_drawn` (40-wide strip, heights 3..=30: the label is a control iff the open picker is drawn; where the week shows the label is a control; some heights show the title without it).
  - new `calendar_nav::the_strip_label_opens_a_drawn_picker_or_is_no_control` (80 x 12..=24: the label click keeps a drawn picker open, or there is no control and Choose Month… gives the notice).
  - new `calendar_nav::the_full_screen_terminal_leaves_the_calendar_commands_a_notice_only` (fake terminal tab, `terminal.full`: no welcome targets, the open picker closes, the four commands → notice, state unchanged).
  - updated: the `title_line` unit tests pass `picker = true`.
- Docs: docs/commands.md `## Calendar` gains one sentence: without room for the picker, the label is plain text and Choose Month… gives the notice.
- Files: crates/vr-ide/src/ui/welcome_calendar.rs, crates/vr-ide/src/commands/calendar.rs, crates/vr-ide/src/ui/mod.rs, crates/vr-ide/src/ui/editor_view.rs, crates/vr-ide/src/ui/tests/welcome_tests.rs, docs/commands.md.
- Snapshots: none more change. Text is unchanged; the label is dim only where the strip has no room for the picker (a style). The strip reorders only while the picker is open, and no snapshot has it open.
- Not covered by a test: Disk Cleanup over the welcome screen (one `clear()` line; the cleanup view takes mouse and keys first anyway).
- Verification: queued `run-heavy.sh cargo check --workspace --all-targets`: `Finished `dev` profile [unoptimized + debuginfo] target(s) in 45.83s`, exit 0, 0 warning/error lines; rustfmt --check clean on the changed .rs files; target/ removed; nothing left running.
