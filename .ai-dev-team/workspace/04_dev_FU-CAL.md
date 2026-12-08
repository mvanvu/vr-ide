# FU-CAL — align the folded Sao row to the value column; D-WS2-20 borders

Worktree .claude/worktrees/ws2-fu-cal (team/ws2-fu-cal from 344dfcd). Tools: Bash, Read, Edit, Write, Skill, Agent (not used), ToolSearch.

## Progress
- Read 04_dev_FX-CAL.md (GF15), review_FX-CAL.md, welcome_calendar.rs fold (page_units_in), pair_forms, gutter, welcome.rs columns (divider 58 -> page width always 54).
- Implemented aligned-first fold chain + 2 tests; rustfmt clean. Ran the one cargo check (run-heavy).
- cargo check #1 (alignment only): `Finished dev profile ... in 45.25s`, exit 0, 0 warning lines. Scope change D-WS2-20 received; started.
- D-WS2-20 implemented (pick_page, page_best_in, page_full_rows, Unit.weight removed); tests updated/added; rustfmt clean.
- cargo check #2 (after D-WS2-20): `Finished dev profile ... in 4.98s`, no warning or error lines. No other cargo run (USER-20). Nothing left running.

## Files changed
- crates/vr-ide/src/ui/welcome_calendar.rs — fold alignment; D-WS2-20 choice (`pick_page`, `page_best_in` returns lines, `page_full_rows` follows the drawn grid, `Unit::weight` removed); unit tests.
- crates/vr-ide/src/ui/tests/welcome_tests.rs — grid test updated for D-WS2-20, new table test.

## Reuse
| Need | Reused |
|---|---|
| label padded to the value column | `gutter` |
| widest form that fits | `first_fit` |
| page parts and bottom-up dropping | `page_units_in`, `take_units` (unchanged) |

## Part 1 — folded Sao row aligned (review minor)
- The folded row tries, in order: label `Sao` padded to `cols.list` (col 10, same as the Tiết/Ngày values) with {full star " · ", short " · ", short two spaces}, then the old `Sao ` + value with the same three; when none fits, Sao and the gods keep separate rows as before.
- The page width is always 54 (welcome.rs `columns`: divider 58 from 110 wide; under 110 the column is <= 50, below PAGE_MIN_WIDTH 52, so no card). At 54 the aligned form adds 6 cells: aligned " · " never fits (needs star + both gods <= 21 cells; the least is 22); aligned two-space fits only for a short star of <= 3 cells (Đê, Tâm, Vĩ, Cơ, Đẩu, Nữ, Hư, Lâu, Vị, Mão, Tất, Sâm, Quỷ, Dực) on a Giáp, Ất, Canh or Tân day (both gods 7 cells). All other days keep the current unaligned form.
- 1 Dec 2026 at 120x40: aligned would be 60 cells > 54, so the row stays `Sao Chủy (xấu) · Hỷ thần Đông Bắc · Tài thần Chính Nam` and the page stays bordered. An aligned fit implies an unaligned fit, so no day or size changes form (fold / no fold, bordered / plain) because of the alignment.
- Days whose text changes: e.g. 1 Jan 2025 (TEST_TODAY) and 2 Dec 2026: `Sao       Sâm (tốt)  Hỷ thần Tây Bắc  Tài thần Tây Nam` (exactly 54).
- Open for the leader: on those days the row uses two spaces at the value column, on other days " · " right after the label, so the row's look varies by day. Dropping the unaligned fallback makes it uniform but loses the fold on most days (under D-WS2-20 that costs the gods row, not the borders).

## Part 2 — D-WS2-20 (scope change)
- `pick_page`: bordered iff width >= BOX_WIDTH (50) and rows >= page_rows_needed_bordered (3*weeks + 7) and the bordered page is not empty; otherwise plain. Parts leave from the bottom in the existing order (take_units unchanged). The fold stays (keeps one more row of facts).
- `page_best_in` no longer counts weighted sections (the density comparison is gone); `Unit::weight` removed.
- `page_full_rows` (used by `page_reserve` -> welcome.rs hint pairing and list caps) now counts the whole page in the grid drawn at that width (bordered from 50), so the START hints pair and the lists give way for the whole bordered page. `least` stays the plain minimum, so the plain card still shows where the bordered grid cannot.
- Smallest windows with borders (welcome_app: single root, START hints paired, card title on screen row 13, card rows = h - 14): 4-week month 110x33, 5-week month 110x36, 6-week month 110x39. The plain card shows two rows earlier (110x31 / 34 / 37). Under 110 cols the column is 46..50 cells and there is no card at all (the week strip goes right, unchanged), so 108/109 wide (column exactly 50) get no borders: the card needs PAGE_MIN_WIDTH 52. Borders there would need PAGE_MIN_WIDTH lowered to 50 — not done, needs a decision.
- At 120x40 every month shape is now bordered; a 6-week month shows title, hero, grid and legend only (26 rows, bordered least 25), the facts leave.
- These figures are derived from the layout code and asserted in the new test; tests were not run (USER-20, build_mode batch).

## Tests changed / added (not run; the gate runs them)
- welcome_calendar.rs: `the_page_is_bordered_from_three_rows_per_week_plus_seven` (+ bordered at the edge and at BOX_WIDTH); `the_bordered_page_never_drops_a_section_the_plain_page_shows` replaced by `the_page_is_bordered_whenever_the_grid_fits_and_drops_sections_from_the_bottom` (bordered == rows >= edge for rows 18..70; shown sections are a prefix in page order; all shown at 70); `december_2026_at_forty_rows_is_bordered_with_the_gods_folded_onto_sao` (+ exact unaligned row); new `the_folded_sao_row_starts_its_star_at_the_value_column_when_that_fits` (80-cell page: aligned with the full name; 2 Dec 2026 at 54x26: exact aligned row, bordered; every 2027 day 1..28: aligned iff the narrowest aligned form fits); comment of `the_page_keeps_the_week_gaps...` (57 still holds: the whole bordered page of 1 Dec 2026 is 57 with the fold).
- welcome_tests.rs: `the_grid_starts_on_monday_ends_on_sunday_and_has_no_inner_divider` now checks 120x38 plain, 120x40 and 120x74 bordered (facts only asserted at 74); new `the_grid_is_bordered_whenever_the_column_and_the_rows_fit_it` (FEB_2027 / DEC_2026 / NOV_2026 x widths 100,104,108,109,110,120,140,160 x heights 30..50: box lines in the left column iff column >= 50 and card rows >= 3*weeks+7; none when no card; smallest windows 110x(14+3w+7) bordered, one row less not; 109x50 not).
- May need a look at the gate (layout at 120x36/40 changed): `a_four_week_month_leaves_no_dead_row_under_the_page` (Feb 2027 120x36 now bordered), `a_six_week_month_never_clips...` (120x40 now bordered; its needles are in the hero and grid).

## Snapshots expected to change (not accepted, not run)
- Alignment (Sâm day, TEST_TODAY 1 Jan 2025): slash_tests render_slash_list_120x40, render_slash_error_120x40; i18n_view_tests welcome_vi_120x40; welcome_tests welcome_120x40, welcome_legacy_keyboard_120x40, welcome_ssh_active_120x40 — `Sao Sâm (tốt) · Hỷ thần Tây Bắc · Tài thần Tây Nam` -> `Sao       Sâm (tốt)  Hỷ thần Tây Bắc  Tài thần Tây Nam`.
- D-WS2-20 plain -> bordered: ai_view_tests ai_hidden_notify_120x40, welcome_no_folder_120x40, welcome_cal_feb2027_{en,vi}_120x36, welcome_cal_nov2026_{en,vi}_120x40, welcome_cal_thanh_long_vi_120x40 (bottom fact rows leave for the border rows).
- Possibly (page_full_rows now bordered: +2 rows on days without the fold, which can change hint pairing / list caps): welcome_cal_five_workspaces_*_120x40, welcome_cal_multi_root_*_120x36, welcome_accounts_multi_root_*_120x36, welcome_multi_root_120x40. The 1 Dec 2026 W1 snapshots (Chủy, folded, whole 57) should not change.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | scope kept to FU-CAL plus the D-WS2-20 change sent by the leader |
| BASE-2 | n-a | not exercised by this terminal-layout change |
| BASE-3 | pass | scope kept to FU-CAL plus the D-WS2-20 change sent by the leader |
| BASE-4 | n-a | not exercised by this terminal-layout change |
| BASE-5 | n-a | not exercised by this terminal-layout change |
| BASE-6 | n-a | not exercised by this terminal-layout change |
| BASE-7 | n-a | not exercised by this terminal-layout change |
| BASE-8 | n-a | not exercised by this terminal-layout change |
| BASE-9 | n-a | not exercised by this terminal-layout change |
| BASE-10 | pass | only the queued cargo checks (batch mode); tests left to the gate |
| BASE-11 | n-a | not exercised by this terminal-layout change |
| BASE-12 | n-a | not exercised by this terminal-layout change |
| BASE-13 | n-a | not exercised by this terminal-layout change |
| BASE-14 | pass | check 1 ran as a background task; resumed by its notification |
| BASE-15 | pass | nothing stopped by name; no shared daemon touched |
| BASE-16 | pass | reuse table above; nothing new to index |
| BASE-17 | pass | no SDK or tool installed |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | notes created first, a progress line per step |
| BASE-20 | n-a | not exercised by this terminal-layout change |
| BASE-21 | n-a | not exercised by this terminal-layout change |
| BASE-22 | n-a | not exercised by this terminal-layout change |
| BASE-23 | n-a | not exercised by this terminal-layout change |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | n-a | not exercised by this terminal-layout change |
| BASE-26 | n-a | not exercised by this terminal-layout change |
| BASE-27 | n-a | not exercised by this terminal-layout change |
| BASE-28 | n-a | not exercised by this terminal-layout change |
| BASE-29 | n-a | not exercised by this terminal-layout change |
| BASE-30 | n-a | not exercised by this terminal-layout change |
| BASE-31 | n-a | not exercised by this terminal-layout change |
| BASE-32 | n-a | not exercised by this terminal-layout change |
| BASE-33 | n-a | not exercised by this terminal-layout change |
| BASE-34 | pass | one guard hit on a notes write; redone with the Write tool, same content, no bypass |
| BASE-35 | n-a | not exercised by this terminal-layout change |
| BASE-36 | n-a | not exercised by this terminal-layout change |
| BASE-37 | n-a | not exercised by this terminal-layout change |
| BASE-38 | n-a | not exercised by this terminal-layout change |
| BASE-39 | n-a | not exercised by this terminal-layout change |
| BASE-40 | n-a | not exercised by this terminal-layout change |
| BASE-41 | n-a | not exercised by this terminal-layout change |
| BASE-42 | n-a | not exercised by this terminal-layout change |
| BASE-43 | n-a | not exercised by this terminal-layout change |
| BASE-44 | n-a | not exercised by this terminal-layout change |
| BASE-45 | n-a | not exercised by this terminal-layout change |
| BASE-46 | n-a | not exercised by this terminal-layout change |
| BASE-47 | n-a | not exercised by this terminal-layout change |
| BASE-48 | n-a | not exercised by this terminal-layout change |
| BASE-49 | n-a | not exercised by this terminal-layout change |
| BASE-50 | n-a | not exercised by this terminal-layout change |
| BASE-51 | n-a | not exercised by this terminal-layout change |
| BASE-52 | n-a | not exercised by this terminal-layout change |
| BASE-53 | n-a | not exercised by this terminal-layout change |
| BASE-54 | n-a | not exercised by this terminal-layout change |
| BASE-55 | n-a | not exercised by this terminal-layout change |
| COST-1 | pass | two queued cargo checks via run-heavy.sh; no test, build or lint run |
| COST-2 | pass | two queued cargo checks via run-heavy.sh; no test, build or lint run |
| COST-3 | pass | two queued cargo checks via run-heavy.sh; no test, build or lint run |
| COST-4 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-5 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-6 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-7 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-8 | n-a | no browser, emulator, server, e2e or cleanup step in this task |
| COST-9 | pass | nothing left running: both run-heavy checks finished, exit 0 |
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
| USER-3 "no mockup/design-option round for vr-ide UI work" | pass | built directly, no mockup; snapshots left for design QA |
| USER-13 "vr-ide code is the primary decision maker" | pass | bordered/plain and the fold form chosen in code from width, rows and the day |
| USER-20 "Rust builds never run in parallel and never per task" | pass | amended to one queued cargo check per task: two checks, one per scope as the leader allowed, both via run-heavy.sh, no test/build |

Decisions: D-WS2-13 — density half superseded by D-WS2-20, borders from 50 cells. D-WS2-15 — fold kept, aligned when it fits. D-WS2-20 — pick_page rule plus the table test.
