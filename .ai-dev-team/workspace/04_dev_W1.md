# W1 — welcome calendar redrawn to the design image

Owner: fe (TUI, ratatui). Worktree `.claude/worktrees/w1`, branch `team/w1` (master 67a877e).
Spec: `.ai-dev-team/workspace/02_ui-spec-w1.md`. Design: `.ai-dev-team/inbox/welcome-calendar.png`.

Tools available: Bash, Read, Edit, Write, Skill, Agent, Artifact, ToolSearch, SubagentHandback (plus deferred MCP tools, unused).

## Progress
- 1. Read the image, welcome_calendar.rs, welcome.rs, welcome_tests.rs, theme tokens (synthwave is the default dark theme and is the image's palette). Disk: 26G free (floor 15G).
- 2. UI spec written: `.ai-dev-team/workspace/02_ui-spec-w1.md` (layout at 120x40 and 80x24, priorities, palette tokens, degradation). i18n keys added: `welcome.cal_solar`, `welcome.cal_lunar` (en + vi); vi legend values changed to the image's "trăng non" / "trăng tròn".
- 3. Red tests added to `crates/vr-ide/src/ui/tests/welcome_tests.rs` (W1 section: snapshots vi/en x 120x40/80x24, style maps synthwave/dark/light, hero/colour/tall/strip behaviour). Red run started against the old calendar (all cargo commands with CARGO_PROFILE_DEV_DEBUG=0 from here on, per the leader).
- 4. RED: `cargo test -p vr-ide --lib w1_` on the old calendar: `test result: FAILED. 0 passed; 5 failed` (all five W1 tests).
- 5. `crates/vr-ide/src/ui/welcome_calendar.rs` rewritten below the shared helpers: hero (big numeral in the chip colour, weekday, Dương/Âm lịch, can chi column behind a rule), month grid in one or two rows per week (solar + lunar, today a filled block, ●1/11 and ○15), two-column almanac rows, good-hour boxes (bg = selection), Nên cyan / Kiêng alarm, legend, rule + proverb (the almanac's saying of the date). One `card_items` list for page and strip, fitted by the existing `fit` (code decides by priority). Page minimum rows 6 + weeks (never above the old reserve) so `welcome.rs` is untouched. Unit tests added in the module (big numbers, hero, grid with today/moons/1-11, week strip, hour boxes, proverb, fit order).
- 6. GREEN for the W1 tests and the unit tests (`--lib welcome`: 78 passed; the 18 failures were old-layout assertions and snapshots). New snapshots written and reviewed: data matches the image for 01/12/2026 (Kỷ Dậu / Kỷ Hợi / Bính Ngọ, Tiểu tuyết, Khai, Chu Tước Hắc Đạo, Mão, Chủy Hỏa Hầu (xấu), Tý Dần Mão Ngọ Mùi Dậu, khai trương…, an táng, chôn cất); synthwave style map = the image palette (cyan title, pink numeral and chip, lavender labels/lunar, orange bad day/mansion, red-pink CN and Kiêng).
- 8. HANDOVER (leader: past 250k). Full `--lib` run with `INSTA_UPDATE=always` (log `qa-artifacts/W1/lib-update.log`): `2744 passed; 5 failed; 15 ignored`. The tree builds (lib + tests compile).

## Handover state

Done:
- UI spec `02_ui-spec-w1.md`; i18n keys `welcome.cal_solar` / `welcome.cal_lunar` (en, vi), vi legend "trăng non" / "trăng tròn".
- `crates/vr-ide/src/ui/welcome_calendar.rs` rewritten (card of the image; `welcome.rs` untouched); unit tests in the module.
- W1 tests in `crates/vr-ide/src/ui/tests/welcome_tests.rs` (5) pass; W1 snapshots (10 new files `welcome_w1_*`) written and reviewed.
- Old-layout welcome tests rewritten (step 7 below).

Half-done (the 5 failures, each with its fix):
1. `i18n_tests::every_key_a_call_site_names_has_an_english_entry` and `i18n_tests::every_english_entry_is_used`: "ui/welcome_calendar.rs: line 1185: the key is not a string literal" — my unit test `both_languages_give_seven_weekday_headings_and_a_month_title` loops `for key in ["welcome.cal_solar", "welcome.cal_lunar"] { i18n::t(lang, key) }`. Fix: call `i18n::t(lang, "welcome.cal_solar")` and `i18n::t(lang, "welcome.cal_lunar")` with literals.
2. `welcome_tests::gio_tot_nen_and_kieng_start_their_values_at_one_column` at 80x40: `[("Giờ tốt", 39), ("Nên", 10), ("Kiêng", 10)]` — in the tall strip the hours take the box form, whose `Giờ tốt` label sits alone on its row, so the helper `list_value_columns` measures to the next text. Fix: in `list_value_columns` skip a label whose rest is blank (`rest.trim().is_empty()`).
3. `welcome_tests::five_workspaces_at_120x36_still_get_the_month_page`: fails at the snapshot assertion (line ~1428) even with INSTA_UPDATE=always; check whether the en/vi snapshot file was written, then the test's `head = " T2 " / " Mo "` needle — the new one-row grid heading starts the line with `T2` (no leading space), so that check should become `r.chars().take(58).collect::<String>().trim_start().starts_with("T2")` (`Mo` in en).
4. `terminal_tests::shift_pageup_scrolls_back_and_a_key_returns_to_the_bottom` (left 272): not touched by W1 — rerun alone per gate 34 to classify as a flake.

Left:
- Fix 1–3 above, rerun `cargo test -p vr-ide --lib` without INSTA_UPDATE (must be green), rerun 4 alone.
- Review the rewritten snapshots outside the welcome tests (`git diff --stat`): slash, terminal, terminal_right, palette, ai_view, orch_agent/orch_board, remote_file, render_empty_project, i18n_view welcome_* — these screens draw the welcome behind them, so the calendar rows change; checked by size only (e.g. ai_panel_120x40 30 lines, slash_list_120x40 36 lines), not line by line.
- Gate not run yet: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `--test remote_guard`, `--test hook_roots`, `--test no_vr_team`, the `|| true` / `&& false` grep, the per-ID table (USER-2, USER-3, USER-13, B5).
- Note: `cargo fmt --check` will likely flag `welcome_calendar.rs` (written by hand, long lines in the test part, e.g. `hour_boxes` test array, `lunar_rows` line); fix by hand with Edit (no fmt writes).

Snapshot/test status: W1 snapshots new (10, untracked); 60 existing snapshots rewritten by INSTA_UPDATE=always (unstaged). Nothing left running (all cargo runs finished; no server/watcher started).

- 9. Resumed (second agent). Disk 24G free. Same tools.
- 10. Fixes 1–3 applied: (1) `welcome_calendar.rs` unit test calls `i18n::t(lang, "welcome.cal_solar")` / `"welcome.cal_lunar"` with literals; (2) `list_value_columns` (welcome_tests.rs) skips a label whose rest is blank (`rest.trim().is_empty()`: the box form's `Giờ tốt` row); (3) the 120x36 test's grid needle is now `trim_start().starts_with("T2 " / "Mo ")` on the left 58 cells (the one-row grid heading starts at the card's left edge). The en snapshot of that test was already written by the earlier run; the vi one was never reached (the en needle failed first) and is written by a filtered run with INSTA_UPDATE=always (step 11).
- 11. Snapshot review: HEAD copies taken with `git archive -o` into the scratchpad (for a cp restore if needed). Every rewritten snapshot diffed with `git -C <wt> diff` per file (word-diff where the right panel shares the row). Thumb rows of the AI scroll bar checked with grep in old and new (`ai_scroll_bar*`: rows 22–27 / 38–43 in both). Verdicts below — no defect found, nothing restored.
- 12. Filtered run of the 120x36 test (INSTA_UPDATE=always, log `qa-artifacts/W1/five-ws.log`) failed at the next assertion: `rows.any(trim_start().starts_with("2  "))`. Root cause: a test needle, not the code — the old screen also listed only `1  proj1` (HEAD snapshot line 26); the needle passed only because the old grid's week row `    2   3   4 …` trimmed to `2   3`. Needle changed to `"1  proj1"` (the entry the comment means).
- 13. `cargo fmt --all --check` flagged 25 hunks in welcome_tests.rs and welcome_calendar.rs; all fixed by hand with Edit to rustfmt's output; recheck clean (log `qa-artifacts/W1/fmt.log`, empty).
- 14. Filtered rerun (INSTA_UPDATE=always; first attempt waited 1800 s for a heavy slot, exit 75, retried): `five_workspaces_at_120x36_still_get_the_month_page ... ok`, `w1_a_tall_screen_shows_the_two_row_grid_the_hour_boxes_and_the_proverb ... ok`, `2 passed; 0 failed`. New/rewritten: `welcome_cal_five_workspaces_vi_120x36` (diffed: same change as the en file, accept) and `welcome_w1_tall_vi_120x56` (new).
- 15. Full `--lib` without INSTA_UPDATE (log `qa-artifacts/W1/lib.log`, first run): `2748 passed; 1 failed; 15 ignored` — `gio_tot_nen_and_kieng_start_their_values_at_one_column` at 80x40: `[("Nên", 10), ("Kiêng", 10)]`. With fix 2 the box-form `Giờ tốt` label (alone on its row, boxes under it) is skipped, so the old `any(Giờ tốt)` check had to change: the test now states per size whether Giờ tốt carries an inline value (80x24 yes, 80x40 no: boxes), requires `Giờ tốt` in the strip either way, and keeps the one-column check over the inline values. `shift_pageup_scrolls_back_and_a_key_returns_to_the_bottom` passed in this full run. Full rerun started.

- 16. Full `--lib` rerun without INSTA_UPDATE (log `qa-artifacts/W1/lib.log`): `test result: ok. 2749 passed; 0 failed; 15 ignored; 0 measured; 0 filtered out; finished in 147.73s`. No `.snap.new` left (git status: only the expected files). Gate 34: `shift_pageup_scrolls_back_and_a_key_returns_to_the_bottom` alone ×3 (`flake-1/2/3.log`): `1 passed; 0 failed` each, and ok in the full run → the earlier failure was load-related (known-flake class), not W1 (no terminal file in the diff).
- 17. fmt `--all --check` clean (fmt.log empty). Clippy started.
- 18. Gate:
  - `cargo fmt --all --check`: no output, exit 0.
  - `cargo clippy --workspace --all-targets -- -D warnings` (clippy.log): `Finished dev profile … in 1m 24s`, 0 warning/error lines.
  - `--test remote_guard --test hook_roots --test no_vr_team` (guard.log; this overwrote an older W1 task's guard.log): hook_roots `9 passed; 0 failed`, no_vr_team `2 passed; 0 failed`, remote_guard `15 passed; 0 failed`.
  - `git diff -U0 | grep -nE '\|\| true|&& false'`: empty (both halves).
- 19. DONE. Nothing left running (every cargo run finished; no server, watcher or browser started). Scratchpad HEAD snapshot copies were not needed (nothing restored).

## Files changed (this session)
- `crates/vr-ide/src/ui/welcome_calendar.rs` — i18n literal keys in the unit test; rustfmt layout by hand.
- `crates/vr-ide/src/ui/tests/welcome_tests.rs` — `list_value_columns` skips a label alone on its row; 120x36 grid needle and workspace needle; Giờ tốt strip check per size; tall snapshot added; rustfmt layout by hand.
- Snapshots: `welcome_cal_five_workspaces_vi_120x36.snap` (rewritten, reviewed), `welcome_w1_tall_vi_120x56.snap` (new). The 59 earlier rewrites are reviewed above and kept.

## Per-ID table

| ID | Status | Evidence |
|---|---|---|
| USER-2 | pass | Every design artefact is a terminal text snapshot (`welcome_w1_*`, incl. the full-form `welcome_w1_tall_vi_120x56`); no HTML. |
| USER-3 | pass | No option round: built to the user's image directly; item-by-item table above (20 items, all matched or a stated terminal limit). |
| USER-13 | pass | Code decides what the card shows: `fit` by fixed priorities and row/width budget; the proverb chosen from the almanac by the date (unit test: same date same saying). No model involvement. |
| B5 | pass | No remote/place code touched (diff: welcome_calendar.rs, welcome_tests.rs, i18n toml, snapshots); `remote_guard` 15/15 green. |

## Rule compliance

| Rule | Status | Note |
|---|---|---|
| BASE-10 (related tests + mapped guards only) | pass | full `--lib` asked by the leader, guards as listed |
| BASE-14 (no sleep/poll) | pass | background tasks + notifications |
| BASE-15 (stop only own) | pass | nothing stopped/killed |
| BASE-17 (no installs) | pass | |
| BASE-19 (notes per step) | pass | steps 9–19 |
| COST (run-heavy, logs only in qa-artifacts/W1) | pass | every cargo build/test via run-heavy.sh, CARGO_PROFILE_DEV_DEBUG=0 |
| REAL / COMPACT (UI) | pass | snapshot review table; degradation per spec |
| USER-2, USER-3, USER-13, B5 | pass | table above |
| D125 | pass | accounts dir, ~/.claude, ~/.ssh never read/listed |

Counts: pass 13, n-a 0.

### Design evidence: W1 snapshots vs `inbox/welcome-calendar.png` (USER-2 / USER-3)

Sources: `welcome_w1_tall_vi_120x56` (full form), `welcome_w1_vi_120x40` (page), `welcome_w1_vi_80x24` (strip), `welcome_w1_styles_synthwave_vi_120x40` (colours; synthwave = the image palette). Terminal-viewable: the snapshots are text (USER-2); no option round, built directly (USER-3).

| # | Image item | Snapshot (tall 120x56 unless noted) | Match |
|---|---|---|---|
| 1 | `CALENDAR` cyan left, `Tháng 12 · 2026` lavender right | `LỊCH ──── Tháng 12 · 2026`; style a = cyan #2de2e6 bold, c = lavender #b9a6e6 | yes (a rule fills the gap; label localised) |
| 2 | Big pink `1` | 3-row block digit `▄█ / █ / ▄█▄`, d = pink #ff2e97 bold | yes (terminal block glyphs) |
| 3 | `Thứ Ba` white bold, `Dương lịch 01/12/2026` lavender, `Âm lịch` lavender + `23/10` white | same rows; e = #f6eefc bold; c lavender; `23/10` f = white | yes |
| 4 | Vertical rule, then `Ngày Kỷ Dậu / Tháng Kỷ Hợi / Năm Bính Ngọ` (labels lavender, values white) | `│ Ngày   Kỷ Dậu` … ; b = line #43296a, labels c, values f | yes |
| 5 | Weekday heads T2…T7 lavender, CN red-pink | same; CN g = #ff6e7f | yes |
| 6 | Grid: solar number with lunar number under it, 5 weeks | two rows per week (tall); one row per week `{solar}{moon}{lunar}` at 120x40 | yes (tall) / compact form (120x40) |
| 7 | Today `1 / 23` in a filled pink block | chip h = dark on pink #ff2e97, over both rows | yes (square cell, no rounded corners) |
| 8 | Sunday numbers red-pink, their lunar lavender | g on solar, c on lunar | yes |
| 9 | `●1/11` under 9, `○15` under 23 (lavender, bold) | `●1/11` under 9, `○15` under 23; i = lavender bold | yes |
| 10 | Legend `● trăng non  ○ trăng tròn` right-aligned | same, right-aligned | yes (tall only; late part) |
| 11 | Rule under the legend | `────` full width | yes (tall only) |
| 12 | `Tiết Tiểu tuyết` / `Trực Khai` two columns | `Tiết     Tiểu tuyết            Trực       Khai` | yes |
| 13 | `Ngày Chu Tước Hắc Đạo` orange / `Xung tuổi Mão` (label wrapped on 2 rows) | value j = orange #ff9d3c; `Xung tuổi` on one row | yes (label not wrapped: the cell column fits it) |
| 14 | `Sao Chủy Hỏa Hầu (xấu)` orange | same, j orange | yes |
| 15 | `Hỷ thần Đông Bắc` / `Tài thần Chính Nam` | same two-column row | yes (tall; priority 10, dropped first at 120x40) |
| 16 | `Giờ tốt` label then 2×3 filled boxes `Tý 23-1 …`, name left, hours right | label row + 2 rows of 3 boxes, bg = selection #43296a, name left, hours right | yes |
| 17 | `Nên` cyan, list wrapped | k = cyan; wraps to `cưới hỏi` (tall); cut with `…` at 120x40 | yes |
| 18 | `Kiêng` red-pink `an táng, chôn cất` | g label, f values | yes |
| 19 | Rule + italic proverb `“Ăn cây nào, rào cây ấy.”` | rule + `“Ăn cây nào, rào cây ấy.”` (italic, unit test) | yes |
| 20 | Dark purple background | bg #1a1028 (synthwave `bg`) | yes |

Differences kept on purpose: block-glyph numeral instead of a large font; square chip and boxes (cells have no rounded corners); at 120x40 and in the strip the card degrades by the spec's priorities (legend, rules, proverb, Hỷ/Tài thần go first; one-row grid; hours as a names row).

- Added a snapshot `welcome_w1_tall_vi_120x56` to `w1_a_tall_screen_shows_the_two_row_grid_the_hour_boxes_and_the_proverb` (the full image form, design evidence for step 3); fixed the `r.trim() .starts_with` spacing in that test.

### Snapshot review (59 rewritten by INSTA_UPDATE=always + the five-workspaces pair)

Common change in every file: only the welcome calendar card (left page at 54 cells, or the right strip) differs; every other panel (AI panel, orch board, slash popup, palette popup, terminal, system monitor, scroll bar thumb, status bar) is byte-identical, line counts unchanged (diff stat 615+/615-).
- Page form (left, 120 wide): old 2-column grid + side hero → new header `CALENDAR ─── Month M · YYYY`, big-digit hero + weekday / Solar / Lunar, `│` can-chi column, grid one or two rows per week, two-column almanac rows. Old dead rows under the page are now filled (two-row grid, Sao, Hỷ/Tài thần).
- Strip form (right, 34–60 wide): the lunar line moves above the week (80x24) or the big hero shows (taller strip); `Tháng X · Tiết Y` → `Tiết Y · Trực Z` (Tháng/Năm priority 6 < Tiết/Trực 4, spec); taller strips add the lunar row under the week, the legend, `Tháng · Năm`, Sao, Hỷ/Tài thần, hour boxes.

| Snapshot | Form | Verdict |
|---|---|---|
| remote_file_link_prompt_vi_80x24 | strip 80x24 | accept (calendar only) |
| slash_error_80x24, slash_list_80x24 | strip 80x24 (list: under popup) | accept |
| slash_error_120x40, slash_list_120x40 | page, two-row grid (list: under popup, same rows) | accept |
| terminal_panel_right_120x40 | strip 34, big hero | accept |
| palette_terminal_commands_80x24 | strip | accept |
| terminal_panel_120x40 | strip 60, two-column almanac | accept |
| palette_vi_80x24, render_empty_project_80x24 | strip (palette: under popup) | accept |
| ai_account_add, ai_panel, ai_picker, ai_picker_folder_step, ai_picker_second, ai_tab_menu, ai_tab_menu_remove, ai_usage (all 120x40) | strip 34 between columns, AI panel unchanged | accept |
| ai_scroll_bar_120x40, ai_scroll_bar_back_120x40 | strip 34; thumb rows unchanged | accept |
| ai_hidden_notify_120x40 | page, two-row grid, hours names row | accept |
| ai_hidden_notify_80x24 | strip | accept |
| i18n_view welcome_no_folder_vi_80x24, welcome_vi_80x24 | strip vi | accept |
| i18n_view welcome_vi_120x40 | page one-row grid vi | accept |
| orch_agent dark/light/hostile_dark/hostile_light 120x40 | strip 34, agent pane unchanged | accept |
| orch_board dark/light 120x40 | strip 34, board list unchanged | accept |
| accounts_block en/vi 120x36 | page one-row grid; ACCOUNTS block unchanged | accept |
| accounts_block en/vi 80x24 | strip | accept |
| accounts_block multi_root en/vi 120x36 | strip 60, ACCOUNTS unchanged | accept |
| welcome_120x40, welcome_legacy_keyboard_120x40 | page one-row grid + Sao | accept |
| welcome_80x24 | strip | accept |
| welcome_cal_feb2027 en/vi 120x36 | page, 4 weeks, `6●1/1` (Tết) | accept |
| welcome_cal_feb2027 en/vi 80x24 | strip | accept |
| welcome_cal_five_workspaces en 120x36 (vi: step 11 run) | page one-row grid | accept |
| welcome_cal_multi_root en/vi 120x36 | strip 60 | accept |
| welcome_cal_multi_root en/vi 120x40 | page one-row grid | accept |
| welcome_cal_nov2026 en/vi 120x36, 120x40 | page one-row grid | accept |
| welcome_cal_nov2026 en/vi 80x24 | strip | accept |
| welcome_multi_root_120x40 | page | accept |
| welcome_multi_root_80x24 | strip | accept |
| welcome_no_folder_120x40 | page two-row grid + Sao + Hỷ/Tài thần (fills the 8 old dead rows) | accept |
| welcome_no_folder_80x24 | strip | accept |

Observations (meant by the spec, not defects; listed for the reviewer):
- One-row grid: lunar day 1 shows `1/M` when it fits the 3-cell lunar slot (`29●1/1`, `6●1/1`) and `1` when it does not (`9●1` for 1/11). The two-row grid always shows `1/M`.
- Fitting gives every part its smallest form by priority before upgrades, so a low-priority part (Hỷ/Tài thần, 1 row) can be shown while Giờ tốt stays in its names row instead of the boxes (e.g. no_folder_120x40). This is the existing `fit` rule the spec names.
- 120x36 pages with six weeks keep Giờ tốt only (Nên/Kiêng left out): the hero (3 rows) and the grid (1 + 6) are priority 1–2 and the page keeps its old row budget.

- 7. Old tests that encoded the previous layout rewritten to the new design, intent kept: `the_calendar_block_shows_the_day_by_priority_at_120x40` (was `..._whole_day_...`: the whole day no longer fits 16 rows; priority order asserted), `the_block_follows_the_date_when_the_day_changes` (en label Lunar), `a_six_week_month_never_clips_and_shortens_the_hours_instead`, `a_four_week_month_leaves_no_dead_row_under_the_page`, `the_page_and_the_strip_carry_the_whole_date` (column can chi), `the_today_chip_and_the_light_dim_follow_the_theme` (chip cell `28 20`), `gio_tot_nen_and_kieng_start_their_values_at_one_column` (page on DEC_2026 at 120x40), `the_card_never_takes_rows_from_the_recent_files_the_old_page_left` (was `a_five_week_month_keeps_the_six_row_page_and_the_recent_files`).

## QC adoption and merge check

- Appended the 7 QC tests (plus helpers `qc_days_in`, `qc_card`, `qc_numbers`, `qc_grid`, `qc_expect` and consts `MAR_2026`, `TET_2027`, `LEAP_2023`) to the end of `crates/vr-ide/src/ui/tests/welcome_tests.rs`; `qc_` prefix dropped from the 7 test names, all assertions kept, no `#[ignore]`.
- `cargo fmt --all --check`: pass (after hand-splitting one `if/else` line).
- `cargo clippy --workspace --all-targets -- -D warnings`: pass.
- `cargo test -p vr-ide --lib`: 2815 passed, 0 failed, 15 ignored; all 7 adopted tests ok; no snapshot failures.
- `--test hook_roots` 9 passed, `--test no_vr_team` 2 passed, `--test remote_guard` 15 passed.
- Gate 34: no failures outside the welcome code, no reruns needed; flakes: none.
- Logs: `qa-artifacts/W1/merge/` (fmt.log, clippy.log, lib.log, guards.log).
