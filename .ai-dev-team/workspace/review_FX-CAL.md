# Review FX-CAL (e5f6fbe) — re-check of final-review CAL major

Verdict: APPROVED

## Files read
- crates/vr-ide/src/ui/welcome_calendar.rs — read (whole diff of e5f6fbe; callers `page_reserve`, `left_bottom`, `page_lines_in`, `take_units`, `rank_rows`)
- crates/vr-ide/src/ui/welcome.rs:1041-1057 — read (hint pairing caller of `page_reserve`, unchanged)

## Earlier finding
CAL major (bordered grid evicts almanac facts): fixed. `use_bordered` now builds the plain and the bordered page in the same rows and keeps the bordered form only when its non-grid ink rows are >= the plain page's. Because `page_lines_in` shows units as a prefix and keeps the most parts, the bordered page has two fewer rows and can only lose units or optional rows. So if it shows as many ink rows outside the grid as the plain page, no fact row is lost. The grid's own rows are subtracted correctly: 2 per week plain (the today edges `▄`/`▀` are filtered out), 3 per week + 1 bordered (every rule row has glyphs).

`page_full_rows` back to the plain count: consistent. `welcome.rs` pairs the START hints only when the plain page cannot show whole, so the hints are never paired just to buy the two border rows (decoration no longer costs layout). Choice: a pure function of (width, rows, day, date, lang, palette), so deterministic. It depends on the WORKSPACES/RECENT lists only through the rows they leave, which is the density rule itself. The new test goes red on the old rule: old `use_bordered` returns true at every rows >= edge, so at rows = edge the needles "Tiết"/"Trực" differ between plain and bordered, and `plain_with_more > 0` fails. With the old signature it would not even compile.

## Findings
[minor] welcome_calendar.rs:1490 — the choice counts ink rows, not parts shown. Box rows of rich forms (`▗▄▄▖`/`▝▀▀▘` of Giờ tốt, the tall hero) count as content. Today that only makes the rule more conservative: by rank order, the rich forms rank before the bottom gaps a dropped part would free, so no reachable case trades a fact row for a rich form (uncertain, not proven for every rank layout).
Fix: compare the parts count `n` from `take_units` (bordered n == plain n), which states the rule exactly. Return the chosen lines so `left_bottom` stops building the page a third time per frame.

[minor] welcome_calendar.rs:2297 (test) — the needles miss "Ngày", "Nên", "Kiêng", "Giờ tốt" and the proverb. The `content_rows` assert repeats the production formula, so it proves nothing on its own.
Fix: add those needles (proverb: the opening `“`).

[minor, decision for the leader] the consequence at the common size: at 120x40 a 5-week month (Jan 2025, Dec 2026) and every 6-week month now stay plain, because the bordered page would drop "Hỷ thần" (or more). Borders then show at 120x40 only in 4-week months, or on taller windows. D-WS2-13 says both "no decoration that costs space" and "borders 120x40 and up". They conflict here, and the fix follows the density half.
Options and cost:
- (a) Accept: borders mostly from ~42 rows up.
- (b) Let borders drop the lowest fact row (Hỷ thần/Tài thần) at 120x40: 1 row of content lost.
- (c) Keep borders and fold Hỷ thần/Tài thần onto the Sao row when it fits: about +20 lines of code, no loss.

## Rule check FX-CAL
| Rule | Result | Evidence |
|---|---|---|
| AC-C1 | pass | bordered where it fits without loss (welcome_calendar.rs:1483-1491); 80x24 keeps the compact right-column fallback (unchanged); 120x40/120x36 snapshots must be re-accepted at the gate and compared to the old plain ones (`COMPACT-13`) |
| D-WS2-13 | pass | density half enforced (no content row lost to borders); the "120x40 and up" expectation is now met only for 4-week months — see decision finding |
| USER-13 | pass | the choice is made in code, deterministically, from size and content (`use_bordered`) |
| USER-20 | pass | notes: one `cargo check --workspace --all-targets` through run-heavy, no tests or build run; snapshots left to the gate |

## Re-check quick pass 1
Diff: d251902 (worktree ws2-fx-cal), welcome_calendar.rs only. Read: the diff, plus `star`, `pair_forms`, `take_units` and `page_full_rows`, and the direction and mansion names in vr-almanac/src/tables.rs.

Verdict: APPROVED

| Earlier minor | State |
|---|---|
| ink rows instead of parts | fixed. `page_best_in` returns the summed `weight` of `units[..n]` (the shown prefix; trailing openers are popped before `n`). `pick_page` keeps the bordered form only when that sum is >= the plain one. Rich forms no longer count, and a folded row counts for the two rows it holds. `left_bottom` draws the lines `pick_page` returns: at most two builds, never three |
| weak test needles | fixed. 11 sections are checked by visible text (legend, Tiết, Trực, Xung, Sao, Hỷ thần, Tài thần, Giờ tốt, Nên, Kiêng, the proverb), asserting that any section the plain page shows also shows in the bordered page; the tautological `content_rows` assert is gone |
| decision (D-WS2-15 c) | done. The bordered page folds the gods onto the Sao row with fallbacks: full star name / short name with " · " / short name with two spaces. When none fits, the rows stay separate and the section rule decides |

Further checks:
- Fold width at 54 cols. 1 Dec 2026: "Sao Chủy (xấu) · Hỷ thần Đông Bắc · Tài thần Chính Nam" = 54 cells, fits exactly, matching the new 26-row test. Worst case from tables.rs: short name "Trương (tốt)" (12) with "Chính Đông" and "Chính Bắc" gives 59 cells with " · " and 57 with two spaces, both > 54. `first_fit` then returns empty, `filter(!is_empty)` gives None, and the separate Sao and gods units are used. The fallback is correct. The labels are Vietnamese in both en and vi, as on the plain page.
- `page_full_rows` is still the plain count (57). The full bordered page is now 58 rows with the fold. At 57 rows the bordered page drops one blank row and keeps every section, so the START hints are never paired just to buy borders. Consistent.
- `page_lines_in` is `#[cfg(test)]`. Its non-test callers are none: `left_bottom` calls `pick_page`, `page_full_rows` calls `page_units_in`, and `page_lines` is itself test-only. The re-check after the developer's cargo check is safe.

[minor] welcome_calendar.rs:1343-1378 — the folded row writes "Sao X · Hỷ thần Y · …" from column 0 with one space after the label. The rows above it (Tiết, Ngày) put their values in the label column (`cols.list`, col 10), so the folded row breaks that column. It also uses the short mansion name ("Chủy", not "Chủy Hỏa Hầu") whenever the full form does not fit, which is the usual case at 54 cols.
Fix (optional polish): start the value at `cols.list` like `pair_forms` does, when the row still fits; otherwise keep the current form.

[minor, for the leader] the form is chosen by content, so at 120x40 the grid can change from day to day. On days whose star and gods do not fold (e.g. "Trương (tốt)" with a "Chính …" god, 57+ cells), the bordered page would lose Hỷ thần, so the page is plain; the next day it may be bordered. This follows D-WS2-13 and D-WS2-15 as decided; noted so the user is not surprised. No change asked.

## Rule check FX-CAL quick pass 1
| Rule | Result | Evidence |
|---|---|---|
| AC-C1 | pass | bordered at 120x40 when the fold fits (test `december_2026_at_forty_rows_is_bordered_with_the_gods_folded_onto_sao`); fallback to plain otherwise; snapshots to be re-accepted at the gate |
| D-WS2-13 / D-WS2-15 | pass | no section lost to borders (`pick_page`, weighted sections); option (c) fold with fallbacks |
| USER-13 | pass | form chosen in code, deterministically |
| USER-20 | pass | one cargo check; the change made after it (`#[cfg(test)]` on `page_lines_in`) has no non-test caller |
