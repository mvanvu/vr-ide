# Review L1 (code + design QA, light tier)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
crates/vr-ide/src/ui/welcome_calendar.rs: read. crates/vr-ide/src/ui/tests/welcome_tests.rs: read. 27 snapshots: skipped as generated, but the multi-root and no-folder 120x40 hunks were read, and the ai_view / slash / terminal_right hunks were checked by their size (8 to 20 lines each, only the calendar block). Renders read: before/after nov2026 120x36 vi dark, 80x24 en dark and vi light, feb2027 120x36 vi dark, 40x12 vi dark, multiroot 120x36 vi dark, and the ANSI codes of nov2026 120x36 vi light and 80x24 vi light.

## Verdict on the clutter
Reduced. Before/after in nov2026_120x36.vi.dark.ans:
- No inner `│`. The page sits beside the grid with 2 cells of air.
- The three-fact `Tiết · Thanh Long Hoàng Đạo · Xung tuổi Tý` row is split. The spirit is the page's 7th row, and `Tiết Tiểu tuyết` has the clash at its right edge.
- `Giờ tốt / Nên / Kiêng` values start at one x.
- Moon marks and legend are dim. The lunar value is plain text. Sunday numbers are red and no longer bold.
- The single coloured verdict is the spirit: green 38;5;28 for Hoàng Đạo on light.

No regression found:
- Alignment: grid and page columns are stable on every row.
- Vietnamese diacritics: nothing is truncated at 120x36 or 80x24. The strip is unchanged in structure.
- Light theme: dim is 38;5;243 (#767676, about 4.5:1). The today chip is white on blue and bold (28 at nov2026_120x36.vi.light.ans). Sunday is red 38;5;1.
- 40x12 has no calendar block, as before.

## Findings
1. [minor] Week start, spec text is stale. The code and renders are Monday-first (T2..CN, `Mo..Su`, `weekday_index == 6` is Sunday). That matches decisions.md:118 ("week starts Thứ hai", the later decision) and the L1 spec's "Kept decisions". It contradicts the visible assumption at 02_ui-spec.md:42 ("Weeks start on Chủ nhật"), which was never amended. This is not a code defect.
   - Fix: the leader amends 02_ui-spec.md:42 to Monday-first. The user chose nothing explicitly (decisions.md says "the user may change on return"), so say so when reporting.
   - Sunday is still readable as Sunday: the CN heading and the numbers are red (38;5;1, no bold).
2. [minor] A 5-week month grows the block by 1 row where there is no reserve.
   - Render and cells: the welcome_multi_root and welcome_no_folder 120x40 snapshots, Dec 2024, in the LỊCH block rows 7 to 8.
   - Scenario: the page is now always 7 rows (spirit row added). Heading plus 5 weeks is 6 grid rows, so `Tiết` moves down 1 row. The RECENT list loses one file (`shop/Cargo.toml` is gone, "+2 more" becomes "+3 more").
   - The developer's note "page_reserve stays 12" holds only for 6-week months (Nov 2026).
   - Cost of each fix: (a) accept it, which is slightly denser, not less, in 5-week months; (b) fold the spirit onto the Tiết row, which brings back the chain the user found cluttered; (c) reserve 13 rows, which costs a row elsewhere.
   - The user decides.
3. [minor] 80x24 strip keeps `·`-joined rows (`Âm lịch 20/10/2026 · Ngày Bính Ngọ`, `Tháng Kỷ Hợi · Tiết Tiểu tuyết`, `Thanh Long Hoàng Đạo · Xung tuổi Tý`).
   - Render and cells: nov2026_80x24.vi.light.ans, rows 3 to 5 of the block.
   - Acceptable with 6 rows. Splitting drops facts at that height, so I judge it not worth a change.
   - It remains the densest part and is still a `·` chain of three or four facts. Offer the user dropping `Xung tuổi` as the alternative if they still find it cluttered there.
4. [minor] The test lost its divider-alignment assertion (`the_grid_starts_on_monday_ends_on_sunday_and_has_no_inner_divider`).
   - The new "no `│` left of col 58" check is the right one for the feature, and the Monday/CN and "30" assertions are kept. The test's intent (Monday-first, 7 rows, no dead row) is kept.
   - No column-alignment check remains. The snapshots cover it, so nothing is required.

## Code
- The diff is small and consistent. The `gutter()` / `LIST_GUTTER` helper is used by both wrap_list and cut_list.
- `Palette` already had `dim` and `text`. `p.crit.remove_modifier(Modifier::BOLD)` is fine.
- Snapshot changes in ai_view, slash and terminal_right are calendar-block only (8 to 20 lines each).
- Guard exit 0 is in the notes. A flaky unrelated test is noted with a standalone pass.

## Rule check L1
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 to BASE-4, BASE-9 | pass | the diff stays in scope; the notes carry a Rule compliance section and the guard output |
| REAL (visible renders from real almanac data) | pass | before/after .ans use the real render with dated data |
| COMPACT (no clipping, density) | pass | nothing clips at any size; finding 2 is minor, about density |
| USER-2 | pass | .ans files print with cat |
| USER-3 | pass | one layout, no option round |
| user-rules.md | pass | no deviation seen |
| design_taste (minimal, nvim density) | pass | less colour, one rule fewer; finding 2 is the only added row |

CHANGES_REQUESTED: none. No blocker or major finding.

APPROVED

## Quick pass re-check (diff vs 056727a, decision D96)
Files read: welcome_calendar.rs (read), welcome_tests.rs (read), 10 snapshots (skipped, generated; stat sizes match the block only: slash 2, ai_hidden_notify, welcome_vi, legacy_keyboard 120x40 each 4 lines, multi_root 14, no_folder 8, feb2027 6 each). Renders read: after/jan2025_120x36 vi dark, 120x40 en light, 80x24 vi light and en dark, multiroot_120x40 vi dark and en dark, plus the ANSI codes of jan2025_120x36 vi light.

- Minor 2, fixed. A 4- or 5-week month gets a 6-row page (`PAGE_ROWS` 6, `PageShort`). `Tiết Đông chí · Thiên Lao Hắc Đạo · Xung tuổi Tý` is one row, with the can chi rows running to the same row as before. The Giờ tốt / Nên / Kiêng gutter is intact. RECENT keeps `+2 more` (asserted by the new test). A 6-week month (Nov 2026) keeps the 7-row page with the spirit coloured on the page and the `Tiết` row below it, as in the first review. Dark and light render the same. The spirit on the tiết row in light is 38;5;130 (orange on white), and the Hắc Đạo spirit is still named in text, not colour alone.
- 80x24 strip: unchanged (`Shape::Strip` untouched); the jan2025 strip renders match the earlier form.
- Folded chain splitting into two rows: the code path (`tiet.width() <= w` else `pair(Tiết, spirit)` + `pair(officer, clash)`) is the pre-L1 form, which the earlier goldens exercised. No supplied render shows it, because every jan2025 chain fits at 120 columns (about 50 of 58 cells). The longest real combination (a long term plus Thanh Long Hoàng Đạo plus Xung tuổi) is about 54 cells and also fits. I judge it reachable only on a narrower left column, so I found no defect. [minor, unverified by render]: the leader can ask for one render at the narrowest left column that still uses the page (52 cells) if they want it seen.
- Minor 4, fixed. `gio_tot_nen_and_kieng_start_their_values_at_one_column` asserts one value column in the page form (120x36) and the strip form (80x24 and 80x40) without snapshots. It checks the label set and the column, so it would fail if one row lost its gutter. The five-week test keeps the intent of the earlier test (no dead row, RECENT count).
- No new finding of major or blocker level.

Rule check L1 (re-check): BASE-1..4, BASE-9 pass (the diff stays in the block and its tests); COMPACT pass (no clip, no dead row, minor 2 closed); REAL pass (renders from real data); USER-2 pass; USER-3 pass.

APPROVED
