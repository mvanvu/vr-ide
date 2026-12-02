# W1b — the welcome calendar card matches the design image

Worktree /home/vu-dev/DEV/vr-ide/.claude/worktrees/w1b, branch team/w1b (base 26aa7fa). Image: .ai-dev-team/workspace/design/w1/welcome-calendar.png (960 px wide; one cell is about 15.5 px wide and 29-31 px high, measured on the monospace text).

## Progress
- Read the previous agent's uncommitted diff (welcome_calendar.rs rewritten into the page form, welcome.rs palette tokens pink/accent/surface and the page-first budget, vi.toml `CALENDAR`).
- Rendered Dec 2026 at 120x56, 120x40, 80x24 (synthwave, vi) with style letters (test `w1_styles`), compared cell by cell with the image.

## Comparison: image vs render (before this round's fixes)

| # | Element | Image | Render before | Verdict |
|---|---|---|---|---|
| 1 | Header | CALENDAR cyan bold left, `Tháng 12 · 2026` muted right, no rule | same | ok |
| 2 | Hero numeral | pink bold 3 rows, text starts 9 cells in | text at 6 cells | defect, fixed (text x = 9) |
| 3 | Hero can chi column | bar then Ngày/Tháng/Năm labels (muted) and values (bright), longest value ends at the card edge | fixed 18-cell column, value one cell off | defect, fixed (width follows the longest value) |
| 4 | Weekday header | T2..T7 muted, CN pink | same | ok |
| 5 | Blank row between weekday header and first week | yes | none | defect, fixed |
| 6 | Weeks | solar bright over lunar muted, blank between weeks, Sunday pink, today pink block over both rows | same | ok |
| 7 | Moon marks | `●1/11` (mark purple, number bold muted), `○15` | same | ok |
| 8 | Blank row between last week and legend | yes | none | defect, fixed |
| 9 | Legend | right-aligned, purple marks, muted text | same | ok |
| 10 | Blank row between legend and rule | yes | none | defect, fixed |
| 11 | Facts columns | value 1 at 9.8 cells, label 2 at 28.9, value 2 at 38.7 | 11 / 29 / 40 | defect, fixed (10 / 29 / 39) |
| 12 | Facts colours | labels muted, values bright, Hắc Đạo and (xấu) orange | same | ok |
| 13 | Giờ tốt label, blank above | yes | label had no blank row under it before the boxes, nor between box rows | defect, fixed (blank rows as the image's pitch) |
| 14 | Hour boxes | 3 x 2, own background, name left, range right | same | ok (cell limit: 1 row high, see below) |
| 15 | Nên teal / Kiêng pink, wrapped list at value column | same, value column 10 instead of 11 | defect, fixed |
| 16 | Blank row under Kiêng before the last rule | yes | none | defect, fixed |
| 17 | Proverb | italic, purple, quoted | same | ok |
| 18 | 80x24 strip header | `CALENDAR` left, month right | `CALENDAR · Thứ Ba 01/12/2026`, no month | defect, fixed (title + month; the head row carries weekday, date and lunar) |

Cell-grid limits (closest rendering, applied everywhere): rounded corners of the today block and boxes become square cells; the hour boxes are one row high (the image's 64 px would be two rows and cost 4 rows), separated by a blank row and one cell of air; the image's wrapped `Xung tuổi` stays on one line; fact rows are adjacent (the image's 1.6 line height is not reproduced).

## What changed (this round, on top of the previous agent's uncommitted edits)
- crates/vr-ide/src/ui/welcome_calendar.rs: page value columns 10 / 29 / 10 (measured on the image); hero text starts at cell 9 on the page and the can chi column's longest value ends at the card edge; blank row under the weekday heading and over the legend; ranks of the blank rows extended (rule gap 3, facts 4, Giờ tốt 5, over the boxes 6, between box rows 7, over Nên 8, over the last rule 9; they leave from the bottom first); strip: title `CALENDAR` left and the month right (no rule), the one-row head is `Thứ Ba 01/12/2026 · Âm lịch 23/10 [· Ngày ...]` (weekday bold, date muted, lunar value bright); `strip_label` removed.
- crates/vr-ide/src/ui/welcome.rs, crates/vr-ide/src/i18n/vi.toml: as the previous agent left them (tokens pink / accent / surface derived from existing theme tokens, no new theme token; `calendar = "CALENDAR"`).
- crates/vr-ide/src/ui/tests/welcome_tests.rs and the calendar unit tests: stale expectations of the old forms rewritten; new tests `w1_the_whole_card_follows_the_image_top_to_bottom_with_its_blank_rows`, `w1_every_element_wears_the_style_of_the_image_in_every_theme` (fg / bg / bold / italic per element, synthwave + dark + light), `w1_the_card_keeps_order_and_styles_at_120x40_and_drops_from_the_bottom`, `w1_the_strip_at_80x24_keeps_the_image_order_and_styles`, `the_page_has_priority_over_the_recent_files`.
- Snapshots: welcome (all sizes), W1 (vi/en 120x56, 120x40, 80x24; styles for 3 themes at the same sizes; whole card vi 120x64), calendar months, and the screens that show the welcome behind them (slash, terminal, palette, ai view, orch, empty project). Removed orphans: `welcome_w1_tall_vi_120x56`, `welcome_cal_five_workspaces_*_120x36` (test moved to 120x40: at 120x36 the page does not fit with five workspaces, the strip shows).

## How the render matches the image (synthwave, Dec 2026)
Superseded by `## Fix round 1` (review F5: the 120x64 card had only 44 of the image's ~57 rows, so the "every blank row" claim below was not true; the current comparison is the row table in Fix round 1).
- 120x56 (`welcome_w1_vi_120x56`): the whole card in the image's order and texts. The START block above takes 17 rows, so the page has 38 rows of the 44 the whole image needs; the blank rows over the boxes, between box rows, over Nên and over the last rule (ranks 6-9) are the ones dropped, nothing else (content complete). The header, hero with bar column, weekday heading, two-row weeks with blank rows, pink today block, pink Sundays, `●1/11`, `○15`, legend right-aligned, rule, facts in two columns (orange Hắc Đạo and (xấu)), hour boxes 3 x 2 on their own fill, Nên teal and Kiêng pink, rule, italic purple proverb are all there.
- 120x64 (`welcome_w1_whole_vi_120x64`): every blank row of the image, asserted row by row in `w1_the_whole_card_follows_...`.
- 120x40: header, hero, heading, five weeks, legend; the rest leaves from the bottom (facts, hours, Nên/Kiêng, proverb), never restyled (D177).
- 80x24: strip, same order and styling: title + month, head row, weekday heading and the current week with the pink block, Tiết/Trực, the day's spirit (orange), Giờ tốt names. Dropped from the bottom: Nên, Kiêng, proverb, boxes. The strip no longer shows `Ngày Canh Ngọ` in the head row (37 cells hold the weekday, date and lunar day; the can chi lives in the hero column of the page).
- Cell-grid limits as listed above; the hour boxes, today block and facts rhythm are the closest cell rendering.

## Commands run
- Related: `INSTA_UPDATE=no cargo test -p vr-ide --lib -- welcome i18n_view calendar` -> `test result: ok. 116 passed; 0 failed` (qa-artifacts/W1b/run5.log); snapshot regeneration with `INSTA_UPDATE=always` on the related run plus the screens behind the welcome (run4.log, run6.log: 352 passed). Regenerated more than once because the hero gap of the strip and the moved five-workspace test changed after the first pass (COST-15 not strictly once).
- Red proofs (copy in qa-artifacts/W1b/welcome_calendar.rs.orig, restored with cp, `cmp` identical):
  1. `PAGE_COLS.list` 10 -> 11 and `HERO_TEXT_X` -> 0: `w1_the_whole_card_follows_...` FAILED (snapshot of the whole card differs) (red1.log).
  2. Kiêng style pink -> text and proverb italic removed: `w1_every_element_wears_...` FAILED `synthwave: Kiêng left (Some(Rgb(246,238,252)), false) right (Some(Rgb(255,46,151)), false)` (red2.log).
- Guard (run-heavy): `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> `Finished dev profile ... guard exit 0` (guard2.log).
- Full `cargo test -p vr-ide --lib` once in the gate (full2.log): 2856 passed, 7 failed; the failures are only the known reds of row FL11: remote_ai_tests::* (installs, qc_s8a places_child/places_flow, child_drop_and_restart, child_server_session_flow, child_session_place, drop_then_enter, server_session_reads_no_local_account_state, starts_in_session_place), remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24 (its snapshot left untouched), cleanup::tests::procscan_sees_a_process_whose_cwd_is_under_a_folder.
- Step denied by the guard (BASE-24): one `git rm --cached` of snapshot files; dropped, the orphan snapshots were removed with plain `rm` of an explicit file list; nothing staged.
- Nothing left running: every background cargo task finished; no server, watcher or browser started.

## Reuse
| Need | Reused |
|---|---|
| pink / accent / surface colours | existing theme tokens `button_selected.bg`, `syntax(VariableBuiltin)`, `popup.bg` through `Palette` (no new token) |
| style dump | existing `w1_styles`, `w1_region`, `qc_card` helpers |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-10 | pass | related tests only: `-- welcome i18n_view calendar` plus the screens behind the welcome; full lib once in the gate (full2.log). Fix 1: related 120/0 (f1_related.log), screen-test filter for snapshots (f1_snap.log), full lib once (f1_full.log), hook_roots + no_vr_team (f1_integ.log) |
| BASE-14 | pass | every long command ran as a background task, no sleep or poll loop |
| BASE-15 | pass | no pkill, killall or shared-daemon stop; only my own cargo runs |
| BASE-16 | pass | `## Reuse` table above |
| BASE-19 | pass | this notes file created first and extended after each step |
| BASE-24 | pass | nothing staged or committed; one guard-denied `git rm --cached` dropped |
| BASE-25 | pass | guard run exactly as written: guard2.log `guard exit 0`; fix 1: f1_guard.log `guard exit 0` |
| BASE-34 | pass | after the denial no other route (no update-index) was used; fix 1: a denied python heredoc and a denied multi-file `sed -i` were redone with Edit / perl / a script file under qa-artifacts as the guard names |
| BASE-38 | pass | rustfmt run only on welcome_calendar.rs and welcome_tests.rs (fix 1: plus welcome.rs) |
| BASE-51 | pass | red proofs copied to qa-artifacts/W1b/welcome_calendar.rs.orig, restored with cp, `cmp` identical; fix 1: red.sh F1/F3/F4/F8 FAILED, restored from red_*.orig, cmp identical (red_all.log) |
| BASE-54 | pass | builds and logs only under qa-artifacts/W1b (target dir included) |
| COST-9 | pass | nothing left running |
| COST-13 | pass | scratch only in qa-artifacts/W1b; no search of the disk for tools |
| COST-15 | pass | snapshots regenerated after the code was final apart from one hero-gap change; passes are listed under Commands. Fix 1: one regeneration pass after the code was final (f1_snap.log); later edits were test assertions only |
| USER-2 "every mockup or preview shown to the user is viewable in the terminal" | pass | the render is the real TUI buffer (TestBackend snapshots and style dumps readable with cat) |
| USER-5 "one key per command, no alternative/fallback keys" | n-a | no keybinding added or changed |
| USER-13 "vr-ide code is the primary decision maker" | pass | which form of the head, which blank rows and which parts show is decided by code (`page_lines` ranks, `fit`); fix 1: `rank_rows`/`take_units`/`page_lines` (rows and parts), `paired_keys_x` (START layout), `strip` cut, Palette pink rule; code, doc comments and tests state one order (F1) |
| USER-17 "a rejected or denied tool call is a refusal of that one call only" | pass | the denied `git rm` was dropped, one line recorded, work continued |
| REAL-12 | pass | the page and the strip render the real almanac day, no placeholder data (tests with DEC_2026); fix 1: build compared with the approved image row by row at 120x71 (Fix round 1 table), grid step, box and today-block shape, strip order |
n-a: BASE-1, BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-11, BASE-12, BASE-13, BASE-17, BASE-18, BASE-20, BASE-21, BASE-22, BASE-23, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-55 — not exercised by this TUI-only calendar change (no merge, SDK, tool install, contract or agent work)
n-a: COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-10, COST-11, COST-12, COST-14, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35 — no browser, device or web sweep in a TUI task; heavy commands went through run-heavy
n-a: USER-1, USER-3, USER-4, USER-6, USER-7, USER-8, USER-9, USER-10, USER-11, USER-12, USER-14, USER-15, USER-16, USER-18, USER-19 — leader, away-mode, disk and key rules, not exercised by this task

## Fix round 1
Findings: review_W1b.md F1-F8 + minor; decisions D183 (F1, F2, F8 and the direction for F3-F7) and D177. Worktree HEAD 7353ae1.

### Progress
- Read the review, D177/D183, the image, welcome_calendar.rs, welcome.rs layout and the W1 tests. Measured the image's row positions (row = 29.5 px from the header's centre) to set the target rhythm.
- Code: welcome_calendar.rs (tall numeral, 8-cell grid step, today block edges, 3-line hour boxes, ranked rhythm rows, page order strip), welcome.rs (pink/today tokens, paired START hints). Tests rewritten; snapshots regenerated (81 .snap.new reviewed by row/column, accepted; orphan welcome_w1_whole_vi_120x64 removed).
- Red proofs F1/F3/F4/F8 red then restored (cmp identical); guard exit 0; related 120/0; full lib 2959/1 (known flake orch::mcp pid_reuse, passes alone); hook_roots 9/0, no_vr_team 2/0.

### Fixes (per D183)
| Finding | Fix | Proof |
|---|---|---|
| F1 week gaps vs content | The blank rows between weeks are part of the weeks (never optional); the gapless grid pass is gone. Optional rows leave first (rest of the rhythm, then the base blank rows, each from the bottom up), then parts leave from the bottom. Below title+hero+grid+legend with its week gaps (3w+5 rows: 20 for 5 weeks, 23 for 6) the page does not show and the strip goes right. Doc comments of `page_lines`/`page_units`/`rank_rows` say exactly this. | `the_page_keeps_the_week_gaps_and_drops_its_rhythm_then_parts_from_the_bottom` (heights 20..57: shown parts are a prefix of the page order, week gaps kept at every height, 19 rows = no page); `w1_the_card_at_120x40_keeps_the_week_gaps_and_drops_from_the_bottom`. Red: gaps removed -> both FAILED (red_F1.log). |
| F2 120x40 | START hints go two to a row (every key kept, AI button keeps its row) when the whole card does not fit under the normal START but the least page fits under the paired one; never split into the right column. 120x40 now shows title..Hỷ thần (26 rows), Giờ tốt and below leave from the bottom. Measured minimum height for the whole card with every image row: **120x71** for a five-week month (Dec 2026); a six-week month needs 3 more (120x74). At 120x70 only the last extra blank row (over the last rule) is missing. | `w1_the_whole_card_shows_from_120x71` (searches 40..100, asserts 71 and 56 used rows at 70); snapshot `welcome_w1_whole_vi_120x71` asserted row by row in `w1_the_whole_card_follows_the_image_row_by_row`. |
| F3 pink | `Palette.pink` = selected-button fill unless it equals the header colour (`info`), then `error`; new `Palette.today` = button text on that pink. Dark/light: Red instead of Cyan/Blue; synthwave unchanged. | `w1_every_element_wears_the_style_of_the_image_in_every_theme` per theme: Kiêng != Nên, CN/today/numeral != header, pink != purple accent, pink != orange, Kiêng == CN == today (one pink), Nên == header. Red: filter removed -> FAILED `dark: numeral (Some(Cyan), true)` (red_F3.log). |
| F4 grid step | `grid_layout`: step 8 when 6*8+6 <= w (the page's 54), else 7, margins centred; every column 6 cells, labels at 2,10,..,50; today block 6 cells on every weekday. Hour boxes all 17 wide (17+1+17+1+17, spare cell right). | `the_grid_columns_step_eight_cells_and_the_today_block_is_one_width` (Mon..Sun), `good_hours_are_boxes_...`. Red: step 7 -> FAILED `[5, 12, 19, ...]` (red_F4.log). |
| F5 rhythm | Image row positions measured (row = 29.5 px from the header centre) and reproduced: 2 blank rows under the title and under the hero, 4-row numeral (text and can chi on rows 0/2/3, bar on all 4), blank under the heading, blank over the legend, blank around the rule, blank rows between the facts, `Xung` / `tuổi` on two rows (label 2 broken when it leaves < 2 cells before its value), blank over Giờ tốt, blank over Nên, blank between Nên and Kiêng, 3 blank rows over the last rule, blank under it. 57 rows in all (image ≈ 56.7). | row-by-row asserts at 120x71 (table below). |
| F6 hour boxes | Each box row is 3 lines: `▗▄…▄▖` (fg = box fill), text on the fill, `▝▀…▀▘`: 2 rows of visible fill, a row of air between box rows; the box rows are structural (never merged, they leave whole from the bottom). | `good_hours_are_boxes_two_rows_of_fill_a_row_of_air_between_box_rows`; box top/bottom asserts in the style test. |
| F7 today block | `▄` over the block's 6 cells in the blank row above and `▀` in the blank row under (fg pink, zero rows). | grid unit test (head gap / week gap / tail gap), style test (edges pink in 3 themes). |
| F8 strip | Strip parts in page order: head, Tháng/Năm, week (heading, solar, lunar), legend (only when the week shows a moon mark), Tiết, Ngày/Xung (label `Ngày` kept in every layout; the label-less joined form removed), Sao, Hỷ thần, Giờ tốt (+ first box row, then each box row), Nên, Kiêng, rule + proverb; the first part that does not fit and everything below leave. 80x24: title, head, Tháng/Năm, week 3 rows, Tiết. | `w1_the_strip_drops_from_the_bottom_in_page_order_and_keeps_the_ngay_label` (80x24..70), `w1_the_strip_at_80x24_follows_the_page_order_and_styles`. Red: break -> continue -> FAILED `80x25: [true, true, true, false, true, ...]` (red_F8.log). |
| minor | Strip leaves days of other months empty (no `30`). | `the_week_strip_has_the_lunar_row_and_leaves_other_months_empty`, strip drop test. |

### Image vs render at 120x71 (Dec 2026, synthwave), card rows
| Element | Image row (px -> row) | Render row | Verdict |
|---|---|---|---|
| Header | 0 | 0 | same |
| Blank rows under header | 1-2 | 1-2 | same |
| Hero: weekday / solar / lunar | 3.2 / 4.8 / 6.3 | 3 / 5 / 6 | same (rounded) |
| Numeral height | 2.5-6.7 (≈4 rows) | 3-6 (4 rows) | same |
| Can chi rows | 3.1 / 4.6 / 6.1 | 3 / 5 / 6 | same (rounded) |
| Weekday heading | 9.2 | 9 | same |
| Today block span | 10.3-13.2 | `▄` 10, block 11-12, `▀` 13 | same (half-block edges) |
| Weeks solar rows | 11.3, 14.3, 17.3, 20.3, 23.2 | 11, 14, 17, 20, 23 | same |
| Column step | 8.0 cells | 8 cells | same |
| Legend | 26.3 | 26 | same |
| Rule | 28.4 | 28 | same |
| Tiết / Ngày / tuổi / Sao / Hỷ thần | 30.4 / 32.0 / 33.4 / 35.0 / 36.6 | 30 / 32 / 33 / 35 / 37 | same (rounded) |
| Giờ tốt | 39.4 | 39 | same |
| Box rows (fill) | 40.6-42.8, 43.2-45.4 | 40.5-42.5, 43.5-45.5 (half blocks) | same within half a row; gap 1 row vs 0.4 |
| Nên / cưới hỏi / Kiêng | 47.4 / 48.7 / 50.3 | 47 / 48 / 50 | same |
| Last rule | 54.0 | 54 | same |
| Proverb | 55.7 | 56 | same |
Cell limits left: rounded corners (quadrant glyphs hint them), the box gap is a full row (image 0.4), font sizes (the weekday is larger in the image). The full rhythm shows from 120x71; below it the rows leave as ranked (rest of the rhythm first, then base blank rows, bottom up), then parts from the bottom.

### Snapshots
Regenerated with `INSTA_UPDATE=new` on the screen tests (`-- welcome i18n_view calendar slash terminal ui::tests remote_file palette`, f1_snap.log); 81 `.snap.new` checked with qa-artifacts/W1b/snapdiff.py (rows and columns per file against the old snapshot): screens behind the welcome change only inside the welcome's columns (120x40 overlays: cols 39-71 = the visible right column strip; 80x24: cols 43-79 = the strip; slash/i18n/welcome 120x40: cols 3-57 = the left column); welcome screens at 120x36 with six-week months and multi-root at 120x40 change the right column too (the page no longer fits with week gaps, so the strip goes right and the accounts go left). No other diff. Accepted, `assertion_line` metadata stripped, orphan `welcome_w1_whole_vi_120x64.snap` removed (replaced by `_120x71`). No `.snap.new` left.

### Commands (fix round 1)
- Related: `INSTA_UPDATE=no cargo test -p vr-ide --lib -- welcome i18n_view calendar` -> `test result: ok. 120 passed; 0 failed` (f1_related.log).
- Red proofs: qa-artifacts/W1b/red.sh -> red_all.log: F1 2 FAILED, F3 FAILED, F4 FAILED, F8 FAILED; each `restored, cmp identical`.
- Guard (run-heavy): `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> `guard exit 0` (f1_guard.log; the first run flagged a single-element for loop in a test, fixed).
- Full (run-heavy, once): `cargo test -p vr-ide --lib` -> 2959 passed, 1 failed: `orch::mcp::tests::pid_reuse_between_connect_and_token_is_refused` (known load flake, FL12; passes alone: 1 passed) (f1_full.log).
- `cargo test -p vr-ide --test hook_roots --test no_vr_team` -> 9 passed / 2 passed (f1_integ.log).
- Nothing left running.

### Changed tests (moved, not dropped)
`the_grid_starts_on_monday...`, `a_six_week_month_never_clips...`, `the_page_and_the_strip_carry...`, the six-week half of `the_page_has_priority...`: 120x36 -> 120x40 (a six-week page needs 23 rows with week gaps). `the_page_shows_whenever_the_shortest_lists_fit`: from 39 rows (was <= 37). `welcome_lists_each_root...`, `a_section_rule...`: 120x80 -> 120x100; `gio_tot_nen_and_kieng...`: page 120x90, strip 80x50/80x60. `the_calendar_block_has_a_compact_form_at_80x24`: spirit and Giờ tốt now absent (page order). `qc_expect(MAR_2026, false, 120, 36)` dropped (the 120x40 call stays; 120x36 still in the overflow loop). `qc_grid` skips the today-edge rows.


## Quick pass 2

- progress: red tests written for m1/m2/m3 (welcome_tests.rs)
- progress: red run `-- w1_`: 3 FAILED for the right reason (welcome_tests.rs:2170 rows[8] still `▀▀▀▀▀▀`; :2232 strip row 2 `Tháng Kỷ Hợi · Năm Bính Ngọ`; :2283 solar row holds `○`), 5 passed
- progress: fixes in crates/vr-ide/src/ui/welcome_calendar.rs, snapshots reviewed one by one, related set, fmt, clippy green

### Fixes
| Minor | Change | Test |
|---|---|---|
| m1 today block edges (120x40) | `Grid.tie` + `Edge` record the week row holding the edge whose partner is in `head_gap`/`tail_gap`; `Unit.tie` carries it and `take_units` blanks that row unless the partner blank row is kept at the same rank. Both edges or neither | `w1_the_card_at_120x40_keeps_the_week_gaps_and_drops_from_the_bottom`: rows[8] blank, no `▀`/`▄` in the grid rows (was locking `▀▀▀▀▀▀`) |
| m2 strip moon mark | `week_rows` takes the page's `lunar_parts(l, cell - 1)`: mark (accent) right before the lunar number (bold on new/full moon), solar row is number only; today keeps the block style | new `w1_the_strip_puts_the_moon_mark_before_the_lunar_day` (NOV_2026 = 28 Nov 2026, week of 23 Nov = 15/10 full moon, 120x36 strip): solar `23 … 29` without marks, lunar `○15 16 … 21`, `○` one cell left of the `23` digit column |
| m3 strip can chi at 80x24 | `strip_parts` builds the can chi row in the hero order Ngày → Tháng → Năm, skipping Ngày when the head already holds it, and takes the longest prefix that fits (cut from the end) | `w1_the_strip_at_80x24_follows_the_page_order_and_styles`: row 2 `Ngày Kỷ Dậu · Tháng Kỷ Hợi`, `Năm` cut, `Kỷ Dậu` once |

### Commands
- `cargo test -p vr-ide --lib -- welcome i18n_view calendar` (INSTA_UPDATE=no, final): `test result: ok. 121 passed; 0 failed; 0 ignored; 0 measured; 2855 filtered out`
- `cargo fmt --all -- --check`: clean (FMT_OK)
- `cargo clippy -p vr-ide --all-targets -- -D warnings`: `Finished dev profile` with no warning
- Snapshots: produced with INSTA_UPDATE=new, each `.snap.new` diffed against the old body and read before the move; insta's `assertion_line:` header stripped so only bodies change; 0 `.snap.new` left

### Changed snapshots (37, each read)
Today block, `▀▀▀▀▀▀` row under week 1 now blank (m1), 120x40 page:
- tests/snapshots: i18n_view_tests__welcome_vi_120x40, welcome_tests__welcome_120x40, welcome_legacy_keyboard_120x40, welcome_multi_root_120x40, welcome_no_folder_120x40, welcome_w1_vi_120x40, welcome_w1_en_120x40, welcome_w1_styles_synthwave_vi_120x40, welcome_w1_styles_dark_vi_120x40, welcome_w1_styles_light_vi_120x40 (style rows: the `gggggg` line now blank)

Strip moon mark `23○`/`15` → `23`/`○15` (m2):
- welcome_cal_nov2026_en_120x36, welcome_cal_nov2026_vi_120x36, welcome_cal_multi_root_en_120x36, welcome_cal_multi_root_vi_120x36, welcome_cal_multi_root_en_120x40, welcome_cal_multi_root_vi_120x40, accounts_block__welcome_accounts_en_120x36, accounts_block__welcome_accounts_vi_120x36, accounts_block__welcome_accounts_multi_root_en_120x36, accounts_block__welcome_accounts_multi_root_vi_120x36

Strip can chi row `Tháng … · Năm …` → `Ngày … · Tháng …` (m3), 80x24:
- ui/snapshots: palette_vi_80x24
- tests/snapshots: i18n_view_tests__welcome_vi_80x24, i18n_view_tests__welcome_no_folder_vi_80x24, welcome_80x24, welcome_multi_root_80x24, welcome_no_folder_80x24, welcome_cal_feb2027_en_80x24, welcome_cal_feb2027_vi_80x24, welcome_w1_vi_80x24, welcome_w1_en_80x24, welcome_w1_styles_synthwave_vi_80x24, welcome_w1_styles_dark_vi_80x24, welcome_w1_styles_light_vi_80x24 (style rows: label dim, value text, sep, same tokens as before)

Both m2 and m3 (80x24 strip with the Nov week): welcome_cal_nov2026_en_80x24, welcome_cal_nov2026_vi_80x24, accounts_block__welcome_accounts_en_80x24, accounts_block__welcome_accounts_vi_80x24

### Files changed (quick pass 2)
- crates/vr-ide/src/ui/welcome_calendar.rs
- crates/vr-ide/src/ui/tests/welcome_tests.rs
- the 37 snapshots above

### Rule compliance (quick pass 2)
| Rule | Status | Evidence |
|---|---|---|
| BASE-10 | pass | only the related set `-- welcome i18n_view calendar` (121/0), fmt check, clippy |
| BASE-14 | pass | long runs went to background tasks, no sleep/poll |
| BASE-15 | pass | no pkill/killall, only my cargo runs |
| BASE-19 | pass | progress lines in this section |
| BASE-24 | pass | nothing staged or committed |
| BASE-34 | pass | a denied python heredoc was redone with Edit |
| BASE-54 | pass | target dir under qa-artifacts/W1b |
| COST-9 | pass | nothing left running |
| USER-2 | pass | snapshots are real TUI buffers |
| USER-13 | pass | edge pairing, mark placement and can chi cut decided by code (`take_units` tie, `lunar_parts`, `first_fit` over prefixes) |
| REAL-12 | pass | today block symmetric, moon mark before the lunar day and Ngày→Tháng→Năm order as in welcome-calendar.png and the page |
