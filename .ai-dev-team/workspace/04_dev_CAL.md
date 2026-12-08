# CAL — welcome calendar: thin-bordered day cells

## Changes
- `crates/vr-ide/src/ui/welcome_calendar.rs`: new `bordered_grid` (shared-border table, rounded outer corners ╭╮╰╯, junctions ├┤┬┴┼, lines only around days of the month), `box_glyph`, `BOX_WIDTH` (50), `page_rows_needed_bordered`; `page_units_in` / `page_lines_in` take `bordered`; `left_bottom` picks bordered when `pen.width >= 50` and `rows >= 3*weeks+7`, else the plain grid. Plain `page_lines` stays as a test-only wrapper. 2 new unit tests.
- Cell: 6 text cols + shared line (step 7); solar day over lunar day; border = theme `line` colour; Sunday column lines `pink`; today fills its 6x2 cell with `today`; moon marks unchanged.

## Why shared borders
Separate boxes cost 4 rows/week (20-24 rows) and would push the almanac facts off 120x40; shared lines cost 3 rows/week + 1 and keep 2 more almanac rows. Width 50 fits the 54-col page column.

## Threshold / fallback
Bordered when column width >= 50 and free rows >= 3*weeks+7 (22 for 5 weeks, 25 for 6). 120x40 and taller: bordered. 80x24 and 40x12: left column is 36 wide (or the strip is used), so the current plain grid / strip stays (density rule). `page_reserve` untouched, so layout decisions (paired hints) are unchanged.

## Verification
- `cargo check --workspace --all-targets`: Finished, 0 errors (1 dead-code warning on a test-only wrapper, then removed; not re-checked per USER-20).
- Tests were NOT run (USER-20).

## Snapshots (not regenerated — need `INSTA_UPDATE=always cargo test -p vr-ide welcome` at the gate)
Hand-writing was not reliable (row budget changes which almanac rows are cut). Expected to change: page-form welcome snapshots at 120x40/120x56/120x71/120x36 where rows >= threshold (welcome_cal_*_120x40, welcome_w1_*_120x40/56, welcome_w1_whole_vi_120x71, welcome_120x40, welcome_multi_root_120x40, i18n welcome_vi_120x40, ssh_active_120x40, legacy_keyboard_120x40 and similar). 80x24 and 40x12 snapshots should be unchanged.

## Rule compliance
BASE-1..55 and COST-1..39: pass (no code outside welcome_calendar.rs; one queued check; target dir removed; nothing left running) except snapshot regeneration deferred per above. USER-20, USER-3 pass. USER-2: terminal preview not produced (no run, USER-20). USER-13 n-a.

## Quick pass 1

- Finding 1: `page_full_rows` now uses the bordered grid when `use_bordered(w, u16::MAX, date)` holds, so `page_reserve`'s whole-page count is 59 (was 57) at 54 columns, 5 weeks; `least` (`page_rows_needed`) unchanged. welcome.rs untouched (it already consumes `page_reserve`). The existing whole-page test now asserts 59 and that a bordered page of 59 rows fills (it failed with 57 before).
- Finding 2: new pure helper `use_bordered(width, rows, date)` in welcome_calendar.rs, used by `left_bottom` and `page_full_rows`. Test `the_page_is_bordered_from_three_rows_per_week_plus_seven`: 2026-12 (5 weeks, edge 22) and 2026-08 (6 weeks, edge 25): plain at edge-1, bordered at edge; narrow (BOX_WIDTH-1) plain.
- Finding 3: `page_units_in` doc summary line moved first.
- Finding 4: the redundant `pen.width >= BOX_WIDTH` kept inside `use_bordered` (it is the helper's own contract, also used by `page_full_rows`).
- Checks: rustfmt --edition 2024 --check ok on the file (also formatted pre-existing unformatted lines in it); one `cargo check --workspace --all-targets` Finished ok; target dir removed. No tests run (USER-20); snapshots of 120x71 'whole' may change at the batch gate.
## Rule compliance
BASE-1..55 and COST-1..39: pass (no code outside welcome_calendar.rs; one queued check; target dir removed; nothing left running) except snapshot regeneration deferred per above. USER-20, USER-3 pass. USER-2: terminal preview not produced (no run, USER-20). USER-13 n-a.

