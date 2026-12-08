# Review CAL — welcome calendar thin-bordered day cells

Tools available: Read, Bash (read-only), Write (this file only), Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-ide/src/ui/welcome_calendar.rs (commit 2c28c57, whole diff): read
- Context read: Grid/month_grid/take_units/page_reserve/left_bottom, ui/welcome.rs columns()/pairing: read

## Findings
[minor] crates/vr-ide/src/ui/welcome_calendar.rs:1469 (`page_reserve`) / :1460 (`page_full_rows`) — the "whole page" row count stays the plain grid's
Scenario: the bordered grid is 2 rows taller (3w+1 vs 3w-1) but `page_reserve` still reports the plain `whole` (57 at width 54). When the column has exactly 57-58 rows (tall terminals, e.g. the 120x71 "whole" snapshot) the plain grid used to show every almanac row; now borders are chosen (rows >= 22) and the last two EXTRA/BASE rows are cut, while welcome.rs:1044 sees "whole fits" and does not pair the START hints to make room.
Fix: make `page_full_rows` use the bordered form when the whole page would show bordered (width >= BOX_WIDTH), keep `least` at the plain minimum so the 20-21 row fallback stays. Cost: pairing kicks in two rows earlier. Or accept and record the trade-off for the user.

[nit] welcome_calendar.rs:1247-1251 — the old `page_units` doc paragraph now heads `page_units_in`, with the new one-line summary appended after it, so the doc reads out of order. Put the summary first.

[nit] welcome_calendar.rs:1494 — `pen.width >= BOX_WIDTH` is always true here (PAGE_MIN_WIDTH 52 returns earlier); harmless, `bordered_grid` already guards. The choice is therefore rows-only; fine for USER-13 (code decides).

[minor] tests — no test of the dispatch in `left_bottom` (bordered at rows >= 3w+7, plain at 3w+5..3w+6) and none for a 6-week month (need 25); only `bordered_grid` and `page_lines_in(bordered=true)` are tested. The fallback is covered only by the old plain tests and the gate snapshots (80x24/40x12 never reach the page: left column 36 wide < 52, so strip form, unchanged). Add one test for the threshold choice (a helper `use_bordered(width, rows, date)` would make it testable) and a 6-week month (e.g. 2026-08, Sat 1st, 31 days).

## Checked and correct (no finding)
- Junctions/corners: traced the 5-week Dec 2026 month (Mon blank in week 1, Fri-Sun blank in week 5): ╭ at j=1, ┬ x5, ╮ at j=7; middle rules ╭ at j=0 under the blank Monday and ┼/┴ at the partial last week; ╰ ┴ ┴ ┴ ╯ under 28-31 Dec; no stray arms, `box_glyph` fallback " " is only hit by empty junctions. Lines exist only around days of the month.
- Width: every row is x0 + 8 line cells + 7*6 = x0+50; weekday heading at x0+1+7i aligned over the cells; no overflow at w=50..54, `None` below 50; no underflow in the day index (reached only when `has`).
- Threshold math: title 1 + hero 3 + head 1 + (3w+1) + legend 1 = 3w+7 (22 / 25); gaps stay optional BASE rows, so `lines.len() == need` holds as the test asserts; `tie: None` is right (no block edge rows).
- Colours: all from Palette (line, pink, today, dim, accent, text); Sunday line column j=6/7 pink, today fills 6x2; moon marks kept.
- USER-20 / USER-3 / USER-13: no cargo run, no mockup round, bordered vs plain chosen by code from rows. USER-2: no terminal preview produced (not runnable without cargo; the gate snapshots are the terminal render).

## Rule check CAL
| Rule | Result | Note |
|---|---|---|
| AC-C1 | pass (pending gate snapshots) | cells bordered, solar over lunar, Sunday pink, today filled by reading; 120x40/80x24 snapshots regenerate at the gate |
| D-WS2-13 | pass | bordered when rows allow, plain grid otherwise; one minor on `page_reserve` consistency |
| USER-3 | pass | no mockup round |
| USER-2 | n-o | no run possible (USER-20); gate snapshots are the terminal view |
| USER-20 | pass | no cargo by the reviewer; snapshots not regenerated, not a finding |
| USER-13 | pass | code picks bordered/plain from the size |
| BASE / COST | pass | single file, no leftovers seen |
| Box-drawing / width / threshold / no panic / theme colours | pass | traced above |
| Tests cover bordered and fallback | partial | see minor (dispatch and 6-week month untested) |

CHANGES_REQUESTED is not needed: no blocker or major.

APPROVED (2 minor, 2 nit)

## Re-check quick pass 1
Diff read: 2c28c57..361b394 (welcome_calendar.rs only), read. No cargo (USER-20).
- Minor 1 (page_full_rows): fixed. `page_full_rows` uses `use_bordered(w, u16::MAX, date)`, so whole = 59 at 54 columns; `page_rows_needed` (least) unchanged, so the 20-21 row plain fallback and the pairing window in welcome.rs stay consistent. Test updated (59, bordered page of 59 fills).
- Minor 2 (tests): fixed. `use_bordered` helper is shared by `left_bottom` and `page_full_rows`; new test checks 3w+6 plain / 3w+7 bordered for 2026-12 (5 weeks, 22) and 2026-08 (6 weeks, 25; Aug 1 is a Saturday, 31 days, so 6 weeks) and the narrow case.
- Nit 3 (doc order): fixed, summary line first.
- Nit 4 (redundant width check): kept inside `use_bordered` as its own contract; accepted.
- New breakage: none. The rest of the diff is rustfmt reflow only (no behaviour change).

| Rule | Result | Note |
|---|---|---|
| AC-C1 / D-WS2-13 | pass | choice by code from width and rows, plain fallback unchanged |
| USER-13 | pass | `use_bordered` decides |
| USER-20 | pass | no cargo run by the reviewer |
| USER-3 / USER-2 | pass / n-o | no mockup round; gate snapshots are the render |
| Tests cover bordered and fallback | pass | boundary tests at 3w+6/3w+7 for 5 and 6 weeks |

APPROVED
