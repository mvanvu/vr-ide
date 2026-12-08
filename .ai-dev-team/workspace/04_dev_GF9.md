# GF9 — Gate fix C: CAL (fix mode)

Tree: .claude/worktrees/ws2b-int (team/ws2b). Files: crates/vr-ide/src/ui/welcome_calendar.rs, crates/vr-ide/src/ui/tests/welcome_tests.rs. The 24 .snap files untouched (the gate regenerates; the border colour change alters the style snapshots).

## Code change (1 defect)
- #10 contrast 1.54: the bordered grid's lines used `p.line` (selection.bg, a decorative fill). Now `p.sep` (the separator tone: theme gutter, 3:1 floor, the welcome's dim 4.5:1 on light). Sunday lines stay `p.pink`. Threshold of the test not touched. In-module test `the_bordered_grid_draws_thin_cells...` follows (`p.line` -> `p.sep`).

## Tests: which was it
| # | test | verdict | change |
|---|------|---------|--------|
| 1-5 | a_31_day_month..., lunar_month_boundary x2, leap_lunar_month..., tet_week... | old layout (helper read plain grid) | `qc_numbers` strips box glyphs; `qc_grid` skips rule-only rows. Weeks, Monday-first, lunar days, Tet, leap month still asserted unchanged |
| 6 | the_grid_starts_on_monday_ends_on_sunday_and_has_no_inner_divider | old layout | "no `│` left of the divider" now: every `│` sits on a border column of the grid (step 7, span 49), so no foreign divider; weeks read through `box_free`; Monday-first, 29/30 rows, Sunday 1st kept |
| 7 | the_page_has_priority_over_the_recent_files | old layout | week rows read through `box_free`; 12 text rows, 30 on the 11th kept |
| 8 | w1_every_element_wears_the_style... | old layout | grid rows shifted (blank row + rule before week 1); today block edges `▄`/`▀` replaced by the `─` rules above/under the block in the sep tone; new assertion: `╭` is sep-coloured; the legend rule is found by a 20-wide `─` run, not the first `─` (grid) |
| 9 | w1_the_card_at_120x40_keeps_the_week_gaps... | old layout, code right | the bordered grid (D-WS2-13) fits at 120x40: blank rows under title/heading/over legend leave first, Hỷ thần leaves; asserts rule rows `╭ ... ╰`, no half-block edges, facts Tiết/Ngày/Sao, 26 rows, bottom drop kept |
| 10 | welcome_colours_meet_contrast... | code defect | see above |
| 11 | w1_the_whole_card_follows_the_image_row_by_row | old layout | the image's rhythm below the grid shifts +2 rows (bordered grid 2 rows taller); two of the three blank rows after Kiêng leave so the card stays 57 rows (matches regenerated snapshot rows 0-56). Every row of the image still asserted at its new index |

Helpers added: `BOX`, `box_free`; `w1_blank` also counts line glyphs as blank.

## Commands
- `rustfmt --edition 2024 --check` on both files: ok.
- One queued `cargo check --workspace --all-targets` (CARGO_TARGET_DIR in qa-artifacts/GF9/target): result below.
- No test runs (USER-20); gate reruns tests and regenerates snapshots.

cargo check --workspace --all-targets: finished ok (exit 0); target dir deleted.

## Rule compliance
| Rule | Status | Evidence |
|------|--------|----------|
| BASE-10 | pass | only the mapped files changed; no test runs |
| BASE-14 | pass | cargo check ran as a background task, no sleep loop |
| BASE-15 | pass | no pkill/killall; nothing of mine left running |
| BASE-16 | pass | reused `p.sep`, `box_free`/`BOX` helpers, existing qc_* helpers |
| BASE-19 | pass | notes file created, step lines added |
| BASE-24 | pass | nothing staged |
| BASE-38 | pass | rustfmt on the two changed files only; check ok |
| BASE-54 | pass | build output only in qa-artifacts/GF9, target deleted |
| COST-8 | pass | Edit tool and perl only, no python heredocs |
| COST-9 | pass | nothing left running |
| COST-13 | pass | scratch files in qa-artifacts/GF9 and the scratchpad only |
| COST-15 | pass | snapshots left for the gate |
| USER-3 "no mockup round; the real build is reviewed" | pass | real build left to the gate |
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | one queued cargo check, exit 0 |
| AC-C1 | pass | bordered cells where they fit, solar above lunar, Sunday pink lines, today fills its cell; plain grid fallback unchanged (D-WS2-13: bordered where it fits) |

n-a: BASE-1, BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-11, BASE-12, BASE-13, BASE-17, BASE-18, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-55
n-a: COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-10, COST-11, COST-12, COST-14, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39
