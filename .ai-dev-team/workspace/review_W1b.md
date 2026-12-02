# Review W1b — CHANGES_REQUESTED

Scope: commit range 26aa7fa..38a211a (worktree w1b). Code review + design QA against `design/w1/welcome-calendar.png` (960 px, 1 cell ≈ 15.5 px × 29.5 px, measured on the week pitch: 88 px = 3 rows). Rendered output = committed snapshots. D177, USER rules read.

What matches the image (no finding): header texts and colours; hero texts and the can chi column; weekday labels (CN pink); two-row weeks, Sunday pink, `●1/11` / `○15` (purple mark, bold number); legend right-aligned; rule; fact columns 10/29/39 and orange `Chu Tước Hắc Đạo` / `Chủy Hỏa Hầu (xấu)`; box contents (name bright, range muted on the surface fill); Nên teal / Kiêng pink (synthwave only, see F3); wrapped Nên list; italic purple proverb. No panic paths found (`column_span` needs `w/7 >= 7`, guarded at :675; the `hour_boxes` subtraction is guarded by `need`).

## Findings

[major] welcome_calendar.rs:1224 — `page_lines` never gives up the blank rows between weeks to keep content, contrary to its own doc comment (:1217 "the blank rows go first, then the blank rows between weeks, and the parts leave from the bottom")
Scenario: 120x40, 23 rows for the page. The `week_gap = true` pass already fits title + hero + grid (n = 3) and returns, so the `false` pass never runs. Snapshot `welcome_w1_vi_120x40`: the card ends at the legend. With the gaps dropped the same 23 rows hold the rule, all four fact rows, `Giờ tốt` and the first row of boxes (n = 10). Snapshot `welcome_cal_nov2026_vi_120x36` shows the cost of the other choice: without the gaps, a 6-week grid has 12 rows stuck together, and you cannot tell which lunar row belongs to which solar row.
Fix: choose the order on purpose and make the code, the doc and the test say the same thing. Either (a) compare the best `n` of both passes and keep `week_gap` only when `n` ties (so content beats the week gaps), or (b) keep the week gaps above content (more readable) and fix the doc comment. `w1_the_card_keeps_order_and_styles_at_120x40_and_drops_from_the_bottom` currently pins (b) without saying so. This needs the leader's choice together with F2.

[major] welcome.rs:969 / welcome_calendar.rs:1221 — D177 asks for "the full image form at 120x40"; the render drops facts, hours, Nên/Kiêng and the proverb there
Image: the whole card. Render at 120x40: header to legend only. START takes rows 2–15 and the page gets 23 rows. The full image form needs 44 rows (what the render uses at 120x64), and 29 with no blank row at all. So inside the left column under START it cannot fit, whatever F1 decides. The notes describe 120x40 as a "smaller size", which contradicts D177's text. Meanwhile the right column has 13 empty rows (rows 26–38) at 120x40, and 26 empty rows at 120x56.
Fix (leader decides, cost of each): (1) put the lower half of the card (from the rule down) into the empty rows of the right column under VR-IDE when they are free: a layout change in welcome.rs, and the card is no longer one column; (2) shrink the START block at heights ≤ 40 (fewer shortcut rows); (3) record in decisions that at 120x40 the card stops after the facts (F1 option a) and that the full form starts at height ≥ N.

[major] welcome.rs:186 — in the dark and light themes, `pink` is the same colour as the header/Nên accent, so Kiêng is indistinguishable from Nên
Image: Nên teal, Kiêng pink, CN, today and the numeral pink, all distinct from the cyan header. Render, dark (`welcome_w1_styles_dark_vi_120x56`): CALENDAR, the numeral, CN, Nên and Kiêng are all `Cyan`, and the today block is Black on Cyan. Light: all `Blue`. `button_selected.bg` is the accent colour in these themes. Before this diff Kiêng used `p.crit` (red), so this is a regression in 2 of 3 themes.
Fix: take pink from a token that differs from `head` in every theme, e.g. `button_selected.bg` only when it differs from `head.fg`, otherwise `t.error` (or a magenta syntax capture). Add an assertion to `w1_every_element_wears_the_style...` that Kiêng.fg != Nên.fg and CN.fg != head.fg in each theme.

[major] welcome_calendar.rs:643 — the 7 grid columns have uneven pitch (7,8,8,7,8,8,8 cells); in the image they are exactly equal
Image: column centres every 124 px = 8.0 cells; numbers are centred, and the today block is the same width on every weekday. Render at w = 54: `T4␣␣␣␣␣T5` has 5 spaces where every other gap has 6. Single digits flip between the left and right cell of their label (`7` at x 3 under T2 at 2–3, `8` at x 10 under T3 at 10–11, `9`-lunar at 26 under T5 at 25–26). The today block is 6 cells wide on Mondays and Thursdays and 7 on other days. Same cause in `hour_boxes` (:793): boxes are 18/17/17 wide, while the image has three equal boxes.
Fix: use an integer pitch of 8 when `w >= 54`. Columns at x = 8i put the labels at 2,10,…,50, with a 2-cell margin on both sides of a 54-cell card, exactly like the image. Below 54, use `w/7` for every column and centre the remainder as margins. For the boxes, use equal widths (17+1+17+1+17 with the spare cell at the right edge, or the card at 56 = 18+1+18+1+18).

[major] welcome_calendar.rs:1078 / :1091 — the vertical rhythm is compressed against the image even at 120x64; the notes' claim "every blank row of the image" is not true
Image row positions (row = 29.5 px, from the header): hero text 3.2 (2 blank rows under the header; the numeral is ~4 rows tall, 140–265 px), weekday 9.2 (2 blank rows under the hero), facts at a 1.6-row pitch with `Xung tuổi` wrapped onto 2 lines, Hỷ thần 36.6 → Giờ tốt 39.4 (2 blank rows), last box row 44.3 → Nên 47.4 (2 blank rows), Kiêng 50.3 → rule 54 (2–3 blank rows), rule → proverb 55.7 (1 blank row). The image is ≈ 56 rows; `welcome_w1_whole_vi_120x64` is 44: 1 blank row in each of those places, none between the last rule and the proverb (`──…` directly above `“Ăn cây nào…”`), and `Xung tuổi Mão` on one line with a single space where other labels have ≥ 3.
Fix: add the missing blank rows (+1 under the header, +1 under the hero, +1 over Giờ tốt, +1 over Nên, +1–2 over the last rule, +1 under the last rule) as ranked gaps, so they only appear when rows allow (D177 "when rows allow"). Wrap `Xung tuổi` onto 2 lines as the image does (+1 row). Optionally make the numeral 4 rows tall with the 3 hero lines centred. Cost: ≈ 8 rows, shown only at heights that have them.

[major] welcome_calendar.rs:1176 — the hour boxes are 1 row tall with a gap as tall as the box, and at 120x56 the gap is dropped so the boxes merge
Image: each box ≈ 2.2 rows tall (64 px) with a 0.4-row gap, a 3×2 grid of separate boxes. Render at 120x64: a 1-row band and a full blank row (the proportion is inverted). At 120x56 (`welcome_w1_styles_synthwave_vi_120x56`) the rank-7 gap goes first, so the `Tý` and `Ngọ` boxes form one 2-row slab per column: you see 3 boxes, not 6. The notes call the 1-row height a "cell-grid limit". It is not: a box can be drawn as `▄` row (fg = surface) + text row + `▀` row (fg = surface), which is 2 rows of visible fill around 1 text row.
Fix: draw the half-block padding rows (box height 2, gap 1, pitch 3 against 2.5 in the image; +1 row compared with today). Never drop the gap between box rows while both rows show (rank 0 / structural), or show only one row of boxes. Corners: optional `▗▄…▄▖` / `▝▀…▀▘` give a hint of the rounding. Truly rounded fills are the only real limit here.

[major] welcome_calendar.rs:716 — the today block is 2 tight rows; in the image it extends into the blank rows above and below
Image: the pink block spans y 372–456, from the middle of the blank row under the weekday heading to the middle of the blank row under week 1 (≈ 2.8 rows), with air above the `1` and below the `23`. Render: exactly the solar and lunar rows (`hhhhhhh` on 2 rows), so the text touches the block's edges.
Fix: when the blank rows next to today's week exist, paint `▄` (fg pink) over the block's cells in the row above and `▀` in the row below. This costs zero rows; keep today's 2-row form when the week gaps are dropped.

[major] welcome_calendar.rs:1309 — the 80x24 strip drops by priority, not from the bottom, and restyles
D177: smaller sizes "keep the image's order and styling and drop parts only from the bottom". Render `welcome_w1_vi_80x24`: `Giờ tốt Tý Dần…` is kept while `Sao` and `Hỷ thần/Tài thần`, which come above it in the image, are dropped. The spirit row loses its `Ngày` label (`Chu Tước Hắc Đạo · Xung tuổi Mão`). The week shows only the solar row (the lunar row under it is gone while lower parts stay). The hours lose their ranges and boxes.
Fix (leader decides): either the strip follows the page order and drops from the bottom (title, head, weekday, solar + lunar row of the week, `Tiết/Trực`, `Ngày/Xung` fill the 6 rows; cost: no Giờ tốt at 80x24), or D177 records the strip as a separate compact form with its own priority list. Either way, keep the `Ngày` label on the spirit row.

[minor] welcome_calendar.rs:752 (`week_rows`) — the strip shows the previous month's `30` in T2, while the page (and the image) leave other-month cells empty
Fix: leave other-month cells empty in the strip too, or keep them and state it in the UI spec.

Tests and notes: the related run passed (116/0), the full lib run has 7 reds attributed to FL11, guard exit 0, and there are 2 red proofs. The renamed and rewritten tests cover the old checks (moved, not deleted). `five_workspaces_at_120x36…` moved to 120x40 because the page no longer fits at 120x36 (two-row weeks are now the minimum, 16 rows instead of 11). With five workspaces at 120x36 the user now gets the strip; this is a consequence of F1/F2 and goes into the same decision.

## Rule check W1b
| Rule | Result | Evidence |
|---|---|---|
| REAL-12 | fail | build vs the approved image side by side: F2, F4–F8 (grid pitch, rhythm, box/today shape, 120x40 drop, strip order) |
| BASE-16 | pass | pink/accent/surface come from existing theme tokens (welcome.rs:186–194), no new token; the style-dump helpers are reused. The token choice itself is F3 |
| BASE-10 | pass | notes: related filter run 116/0, full lib once in the gate (7 FL11 reds named) |
| USER-2 | pass | snapshots are real TUI buffers, readable with cat |
| USER-13 | fail | the order in which blank rows and parts leave is decided by code, but the code does not follow its own documented order (F1) |
| USER-5 | n-o | no key changed |
| D177 (decision) | fail | 120x40 full form missing (F2); 80x24 drops not from the bottom (F8); colour roles lost in dark/light (F3) |
| Hard-coded colours | pass | no `Color::`/`Rgb(` in welcome_calendar.rs; all styles come from `Palette` |
| i18n keys | pass | only `welcome.calendar` changed (vi `CALENDAR`, as in the image); the almanac labels (Tiết, Ngày, Nên…) were already literal Vietnamese before this diff |

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_palette_terminal_commands_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_empty_project_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_account_add_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_hidden_notify_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_hidden_notify_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_panel_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_picker_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_picker_folder_step_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_picker_second_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_scroll_bar_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_scroll_bar_back_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_tab_menu_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_tab_menu_remove_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_usage_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_no_folder_vi_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_agent_tests__orch_agent_dark_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_agent_tests__orch_agent_hostile_dark_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_agent_tests__orch_agent_hostile_light_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_agent_tests__orch_agent_light_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_board_tests__orch_board_dark_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_board_tests__orch_board_light_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_en_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_en_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_multi_root_en_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_multi_root_vi_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_vi_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_vi_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_en_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_en_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_vi_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_vi_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_five_workspaces_en_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_five_workspaces_vi_120x40.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_en_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_en_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_vi_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_vi_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_en_120x36.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_en_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_en_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_vi_120x36.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_vi_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_vi_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_legacy_keyboard_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_multi_root_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_multi_root_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_en_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_en_120x56.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_en_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_120x56.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_120x56.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_80x24.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_120x40.snap | skipped — generated golden of a screen that shows the welcome behind it; the calendar render is judged on the W1 set |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_120x56.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_80x24.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_tall_vi_120x56.snap | skipped — deleted orphan golden (replaced by welcome_w1_vi_120x56) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_vi_120x40.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_vi_120x56.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_vi_80x24.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_whole_vi_120x64.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/welcome_tests.rs | read |
| crates/vr-ide/src/ui/welcome.rs | read |
| crates/vr-ide/src/ui/welcome_calendar.rs | read |

## Re-check round 2 — APPROVED

Scope: fix round 1, `git diff 7353ae1..d63ad79` (welcome_calendar.rs, welcome.rs, welcome_tests.rs, snapshots). D183 read. Element-by-element QA against the image, using `welcome_w1_whole_vi_120x71`, `welcome_w1_vi_120x40`, the synthwave/dark/light style snapshots at 120x56, `welcome_w1_styles_synthwave_vi_80x24`, and `welcome_cal_nov2026_vi_120x36` / `_120x40`.

### 120x71 against the image (row = 29.5 px from the header)
Every element and blank row is now where the image puts it, within the half-row rounding:
- header 0; 2 blank rows; hero text on rows 3/5/6 next to a 4-row numeral with a base (image rows 3.2/4.8/6.3); the can chi bar runs all 4 rows; 2 blank rows;
- heading 9; today edge `▄` on 10, block 11–12, `▀` on 13 (image 10.3–13.2); weeks at 11/14/17/20/23;
- legend 26, rule 28; facts at 30/32/33/35/37 with `Xung`/`tuổi` on two rows (image 30.4/32/33.4/35/36.6); Giờ tốt 39;
- boxes `▗▄▖` / text / `▝▀▘` with their text on rows 41/44 (image 41.7/44.3); Nên 47, cưới hỏi 48, Kiêng 50; 3 blank rows; rule 54; blank row; proverb 56 (image 55.7).

Columns: step 8, labels at 2,10,…,50, digits on a single consistent cell. Boxes 17+1+17+1+17. Colours: synthwave unchanged from round 1 and correct.

The remaining limits are real cell limits and I accept them: the gap between box rows is a full row (image 0.4 row; half blocks cannot go lower without merging the boxes), corners are only hinted with quadrant glyphs, and the font sizes cannot differ.

### Round 1 findings
| Finding | Status | Evidence |
|---|---|---|
| F1 week gaps vs content | closed | D183: week gaps never leave. `page_lines` (welcome_calendar.rs:1215 doc, :1220) and `rank_rows` (:1031) state one order (extra rhythm bottom-up, then base rows bottom-up, then parts from the bottom); the gapless pass is gone. 120x56 drops exactly that way |
| F2 120x40 | closed per D183 | START goes two hints to a row (welcome.rs:984–1001, every key kept); 120x40 shows title → Hỷ thần, Giờ tốt and below leave from the bottom. Measured full height is 120x71 for 5 weeks and 120x74 for 6 (recorded in D183) |
| F3 pink in dark/light | closed | welcome.rs:177 `pink` falls back to `error` when it would equal `info`. Dark: numeral, CN, Kiêng `Red`, today Black on Red, header and Nên `Cyan`. Light: Red against Blue. Synthwave unchanged |
| F4 grid pitch / boxes | closed | uniform 8-cell step, today block 6 cells on every weekday, three 17-cell boxes |
| F5 vertical rhythm | closed | row table above |
| F6 hour boxes | closed | 2 rows of fill each, the box rows never merge (120x56 keeps `▝▀▘` / `▗▄▖` between them) |
| F7 today block | closed | `▄` / `▀` edges in the neighbouring blank rows (120x71), zero row cost; see m1 for the 120x40 case |
| F8 strip order | closed | the strip follows the page order and cuts at the first part that does not fit (80x24: title, head, Tháng/Năm, week with its lunar row, Tiết); the `Ngày` label is kept in every layout. See m3 |
| strip `30` | closed | no other-month days in the strip |

### Side effect: 6-week month at 120x36 shows the strip
This is acceptable under D183, not a regression to fix in W1b. With its week gaps, a 6-week page needs 3w+5 = 23 rows. Under the START block the left column has 22 rows even with the paired START, so the code yields to the strip in the right column, as D183 records ("under 3w+5 rows the page yields to the strip"). The strip there keeps the image's order (head with the day's can chi, Tháng/Năm, week with its lunar row, legend, Tiết). At 120x40 the same month shows the page. The cost is visible: the left column has about 13 empty rows under the recent files in that state. If the user objects, the cheapest lever is one row of START or of the recent-files block; that is a leader call, not a defect of this diff.

### New findings (minor, none blocks)
[minor] welcome_calendar.rs:1092 — the today block loses its top edge but keeps its bottom edge when the heading gap leaves
Scenario: Dec 2026 at 120x40 (`welcome_w1_vi_120x40`). The base gap under the heading (the row carrying `▄`) is dropped, while the gap under week 1 always stays and still carries `▀`, so the block bleeds downward only. The image's block is symmetric.
Fix: draw the `▀` row only when `head_gap` (or, for a later week, the gap above it) is shown, or draw neither.

[minor] welcome_calendar.rs:787 — the strip puts the moon mark after the solar number on the solar row (`23○`)
Image and page: the mark sits before the lunar number on the lunar row (`○15`, purple mark, bold number). Seen in `welcome_cal_nov2026_vi_120x36`.
Fix: push the glyph before `short` in `lunar` (and widen the format to fit), as `month_grid` does.

[minor] welcome_calendar.rs:1313 — at 80x24 the strip drops the day's can chi (`Ngày Kỷ Dậu`) but keeps `Tháng` / `Năm`
Scenario: the head row of 37 cells cannot hold `· Ngày Kỷ Dậu`, and the second row only has `Tháng Kỷ Hợi · Năm Bính Ngọ`. The hero column's order is Ngày → Tháng → Năm, so cutting from the bottom keeps Ngày first.
Fix: give the second row the forms `Ngày … · Tháng … · Năm …`, then `Ngày … · Tháng …`, then `Ngày …`, and take the longest that fits.

## Rule check W1b (round 2)
| Rule | Result | Evidence |
|---|---|---|
| REAL-12 | pass | 120x71 against the image row by row (table above); 120x56/40 and 80x24 follow D183 |
| BASE-16 | pass | pink/today come from existing tokens (`button_selected`, `info`, `error`); the START pairing reuses the `Hint` data, nothing duplicated |
| BASE-10 | pass | notes: related 120/0, full lib once 2959/1 (FL12 flake, passes alone), hook_roots 9/0, no_vr_team 2/0, guard exit 0, red proofs F1/F3/F4/F8 |
| USER-2 | pass | snapshots are real TUI buffers |
| USER-13 | pass | the START pairing, the rows and parts that leave, the strip cut and the pink choice are all decided by code; code, doc and tests agree (F1) |
| USER-5 | n-o | no key changed (START hints moved only, same keys) |
| D177/D183 | pass | 120x40 drops from the bottom with the week gaps kept; full card from 120x71; the strip follows the page order |
| Hard-coded colours | pass | no `Color::` / `Rgb(` in welcome_calendar.rs or in the new welcome.rs code |
| i18n keys | pass | no key changed this round |

## Files read (round 2)
| File | Status |
|---|---|
| crates/vr-ide/src/snapshots/vr_ide__remote_file_tests__remote_file_link_prompt_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_palette_terminal_commands_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_empty_project_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_account_add_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_hidden_notify_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_hidden_notify_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_panel_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_picker_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_picker_folder_step_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_picker_second_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_scroll_bar_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_scroll_bar_back_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_tab_menu_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_tab_menu_remove_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_usage_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_no_folder_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_agent_tests__orch_agent_dark_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_agent_tests__orch_agent_hostile_dark_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_agent_tests__orch_agent_hostile_light_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_agent_tests__orch_agent_light_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_board_tests__orch_board_dark_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_board_tests__orch_board_light_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_monitor_tests__orch_monitor_finding_detail_dark_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_monitor_tests__orch_monitor_list_dark_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_monitor_tests__orch_monitor_list_light_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_monitor_tests__orch_monitor_safety_detail_dark_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__orch_monitor_tests__orch_monitor_safety_detail_light_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_en_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_en_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_multi_root_en_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_multi_root_vi_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_vi_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_en_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_en_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_vi_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_five_workspaces_en_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_five_workspaces_vi_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_en_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_en_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_vi_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_vi_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_en_120x36.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_en_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_en_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_vi_120x36.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_vi_120x40.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_legacy_keyboard_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_multi_root_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_multi_root_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_en_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_en_120x56.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_en_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_120x56.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_120x56.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_120x40.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_120x56.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_80x24.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_vi_120x40.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_vi_120x56.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_vi_80x24.snap | skipped — generated golden; the calendar render is judged on the W1 set listed as read |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_whole_vi_120x64.snap | skipped — deleted orphan golden (replaced by welcome_w1_whole_vi_120x71) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_whole_vi_120x71.snap | read (compared with the image) |
| crates/vr-ide/src/ui/tests/welcome_tests.rs | read |
| crates/vr-ide/src/ui/welcome.rs | read |
| crates/vr-ide/src/ui/welcome_calendar.rs | read |

## Quick pass 2 verify — APPROVED

Scope: `git diff d63ad79..e95a7aa`: welcome_calendar.rs, welcome_tests.rs and 37 snapshots. Checked against the image and the round-2 minors.

| Minor | Status | Evidence |
|---|---|---|
| m1 today block edges at 120x40 | closed | `Grid.tie` / `Unit.tie` (welcome_calendar.rs:667, :1226): the week-gap row holding an edge is blanked unless its partner (`head_gap` for week 0, `tail_gap` for the last week) is kept at the same rank. Middle weeks have both edges in permanent week gaps, so they need no tie. `welcome_w1_vi_120x40`: no `▄` and no `▀` (the row under week 1 is now blank), so the block is symmetric. At 120x71 both edges stay (snapshot unchanged) |
| m2 strip moon mark | closed | `week_rows` uses the page's `lunar_parts` (mark in accent, then the number in bold). `welcome_cal_nov2026_vi_120x36`: solar `23 24 … 29` without marks, lunar `○15 16 … 21` with the mark one cell left of the digit column, as `○15` in the image |
| m3 80x24 can chi row | closed | `strip_parts` takes the longest prefix of Ngày → Tháng → Năm, and skips Ngày when the head already holds it. `welcome_w1_styles_synthwave_vi_80x24`: `Ngày Kỷ Dậu · Tháng Kỷ Hợi` (labels dim, values text, separator `sep`), `Năm` cut |

No other change crept in. An aggregate of every changed snapshot line (`git diff -U0 … -- '*.snap'`) shows exactly three kinds of change, matching the notes' 37-file list:
- the `▀▀▀▀▀▀` row (and its style row) blanked in the 120x40 page snapshots;
- the strip week rows `23○`/`15` → `23`/`○15`;
- the strip can chi row `Tháng … · Năm …` → `Ngày … · Tháng …`.

Nothing else differs. The tests match their names: the 120x40 test now asserts a blank `rows[8]` and no edge glyphs; the new `w1_the_strip_puts_the_moon_mark_before_the_lunar_day` exists. Notes: 3 red tests first, related 121/0, fmt and clippy clean.

## Rule check W1b (quick pass 2)
| Rule | Result | Evidence |
|---|---|---|
| REAL-12 | pass | today block symmetric, mark before the lunar day, can chi in the hero's order: as in welcome-calendar.png |
| USER-13 | pass | edge pairing, mark placement and can chi cut decided in code (`take_units` tie, `lunar_parts`, `first_fit` over prefixes) |
| BASE-10 | pass | related set 121/0, fmt and clippy in the notes |
| Hard-coded colours | pass | none added; mark uses `p.accent`, labels `p.dim`, separator `p.sep` |

## Files read (quick pass 2)
| File | Status |
|---|---|
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_no_folder_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_en_120x36.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_en_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_multi_root_en_120x36.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_multi_root_vi_120x36.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_vi_120x36.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__accounts_block__welcome_accounts_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_en_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_feb2027_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_en_120x36.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_en_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_vi_120x36.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_multi_root_vi_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_en_120x36.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_en_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_vi_120x36.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_cal_nov2026_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_legacy_keyboard_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_multi_root_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_multi_root_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_en_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_en_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_dark_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_light_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_styles_synthwave_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_vi_120x40.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_w1_vi_80x24.snap | read (changed rows checked in the -U0 aggregate) |
| crates/vr-ide/src/ui/tests/welcome_tests.rs | read |
| crates/vr-ide/src/ui/welcome_calendar.rs | read |
