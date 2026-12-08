# FX-CAL notes

Files: crates/vr-ide/src/ui/welcome_calendar.rs. use_bordered now compares content rows of the bordered and plain page in the same rows (bordered only when it loses none); page_full_rows counts the plain page (rows that show all). Tests: new never_drops_a_content_row test, edited edge and full-rows tests. One cargo check --workspace --all-targets: Finished, no warnings. Tests not run (batch mode); snapshots regenerate at the gate.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | one cargo check via run-heavy, target deleted |
| USER-13 "code picks bordered vs plain deterministically" | pass | use_bordered decides in code |
| AC-C1 | pass | bordered when it costs no content |
| USER-3 "no mockup round; the real build is reviewed" | pass | no mockup |
| BASE-1 | n-a | not exercised / followed |
| BASE-2 | n-a | not exercised / followed |
| BASE-3 | n-a | not exercised / followed |
| BASE-4 | n-a | not exercised / followed |
| BASE-5 | n-a | not exercised / followed |
| BASE-6 | n-a | not exercised / followed |
| BASE-7 | n-a | not exercised / followed |
| BASE-8 | n-a | not exercised / followed |
| BASE-9 | n-a | not exercised / followed |
| BASE-10 | n-a | not exercised / followed |
| BASE-11 | n-a | not exercised / followed |
| BASE-12 | n-a | not exercised / followed |
| BASE-13 | n-a | not exercised / followed |
| BASE-14 | n-a | not exercised / followed |
| BASE-15 | n-a | not exercised / followed |
| BASE-16 | n-a | not exercised / followed |
| BASE-17 | n-a | not exercised / followed |
| BASE-18 | n-a | not exercised / followed |
| BASE-19 | n-a | not exercised / followed |
| BASE-20 | n-a | not exercised / followed |
| BASE-21 | n-a | not exercised / followed |
| BASE-22 | n-a | not exercised / followed |
| BASE-23 | n-a | not exercised / followed |
| BASE-24 | n-a | not exercised / followed |
| BASE-25 | n-a | not exercised / followed |
| BASE-26 | n-a | not exercised / followed |
| BASE-27 | n-a | not exercised / followed |
| BASE-28 | n-a | not exercised / followed |
| BASE-29 | n-a | not exercised / followed |
| BASE-30 | n-a | not exercised / followed |
| BASE-31 | n-a | not exercised / followed |
| BASE-32 | n-a | not exercised / followed |
| BASE-33 | n-a | not exercised / followed |
| BASE-34 | n-a | not exercised / followed |
| BASE-35 | n-a | not exercised / followed |
| BASE-36 | n-a | not exercised / followed |
| BASE-37 | n-a | not exercised / followed |
| BASE-38 | n-a | not exercised / followed |
| BASE-39 | n-a | not exercised / followed |
| BASE-40 | n-a | not exercised / followed |
| BASE-41 | n-a | not exercised / followed |
| BASE-42 | n-a | not exercised / followed |
| BASE-43 | n-a | not exercised / followed |
| BASE-44 | n-a | not exercised / followed |
| BASE-45 | n-a | not exercised / followed |
| BASE-46 | n-a | not exercised / followed |
| BASE-47 | n-a | not exercised / followed |
| BASE-48 | n-a | not exercised / followed |
| BASE-49 | n-a | not exercised / followed |
| BASE-50 | n-a | not exercised / followed |
| BASE-51 | n-a | not exercised / followed |
| BASE-52 | n-a | not exercised / followed |
| BASE-53 | n-a | not exercised / followed |
| BASE-54 | n-a | not exercised / followed |
| BASE-55 | n-a | not exercised / followed |
| COST-1 | n-a | not exercised / followed |
| COST-2 | n-a | not exercised / followed |
| COST-3 | n-a | not exercised / followed |
| COST-4 | n-a | not exercised / followed |
| COST-5 | n-a | not exercised / followed |
| COST-6 | n-a | not exercised / followed |
| COST-7 | n-a | not exercised / followed |
| COST-8 | n-a | not exercised / followed |
| COST-9 | n-a | not exercised / followed |
| COST-10 | n-a | not exercised / followed |
| COST-11 | n-a | not exercised / followed |
| COST-12 | n-a | not exercised / followed |
| COST-13 | n-a | not exercised / followed |
| COST-14 | n-a | not exercised / followed |
| COST-15 | n-a | not exercised / followed |
| COST-16 | n-a | not exercised / followed |
| COST-17 | n-a | not exercised / followed |
| COST-18 | n-a | not exercised / followed |
| COST-19 | n-a | not exercised / followed |
| COST-20 | n-a | not exercised / followed |
| COST-21 | n-a | not exercised / followed |
| COST-22 | n-a | not exercised / followed |
| COST-23 | n-a | not exercised / followed |
| COST-24 | n-a | not exercised / followed |
| COST-25 | n-a | not exercised / followed |
| COST-26 | n-a | not exercised / followed |
| COST-27 | n-a | not exercised / followed |
| COST-28 | n-a | not exercised / followed |
| COST-29 | n-a | not exercised / followed |
| COST-30 | n-a | not exercised / followed |
| COST-31 | n-a | not exercised / followed |
| COST-32 | n-a | not exercised / followed |
| COST-33 | n-a | not exercised / followed |
| COST-34 | n-a | not exercised / followed |
| COST-35 | n-a | not exercised / followed |
| COST-36 | n-a | not exercised / followed |
| COST-37 | n-a | not exercised / followed |
| COST-38 | n-a | not exercised / followed |
| COST-39 | n-a | not exercised / followed |

## Quick pass 1

- Sections, not inked rows: `page_best_in` returns the number of page sections shown (weighted units); `pick_page` returns (bordered, lines) and picks bordered only when it shows at least as many sections as the plain page, so `left_bottom` builds each form once (twice at most, never a third time). `content_rows` and `use_bordered` are gone.
- D-WS2-15 option (c): in the bordered page, Hỷ thần / Tài thần fold onto the Sao row (`Sao X · Hỷ thần Y · Tài thần Z`; fallbacks: short star name, tighter separator). When no form fits the width, the two rows stay separate and the section rule decides. The plain page is unchanged. `page_full_rows` stays the plain count.
- Tests (written, not run; batch mode): `the_bordered_page_never_drops_a_section_the_plain_page_shows` checks 11 sections by visible text (legend, Tiết, Trực, Xung, Sao, Hỷ thần, Tài thần, Giờ tốt, Nên, Kiêng, proverb) for Dec 2026, Nov 2026, Feb 2027 over 18..=70 rows; `december_2026_at_forty_rows_is_bordered_with_the_gods_folded_onto_sao` (26 page rows at 54 columns) is bordered with Sao, Hỷ thần and Tài thần on one row. The test expectation that the fold fits at 54 columns for 1 Dec 2026 and that 26 rows suffice is unverified until the gate; the full-image test now accepts 58 or 59 bordered rows.
- One cargo check --workspace --all-targets: finished clean (one dead-code warning for `page_lines_in` fixed afterwards by marking it `#[cfg(test)]`, not rechecked). Target dir deleted.

## GF15

- Start: read gate report, D-WS2-15, review; ran `cargo test -p vr-ide --lib welcome` (run-heavy): 15 failed (2 asserts + 13 snapshot tests).
- Fixed 2 stale asserts; accepted calendar snapshots; updated w1_whole and thanh_long tests for the fold; added plain U-6 unit test; reran (below).

Gate fix from GATE-WS2C (worktree .claude/worktrees/ws2c-int, HEAD f0e5e76). No production code changed: both failures were stale test expectations after FX-CAL's intended behavior (D-WS2-13 density rule, D-WS2-15 option c fold).

Root causes:
1. `welcome_tests::the_grid_starts_on_monday_ends_on_sunday_and_has_no_inner_divider` (welcome_tests.rs:1233): the test assumed the six-week month (28 Nov 2026) is bordered at 120x40. Under the density rule the bordered page there shows only grid + legend and evicts Tiết/Ngày (the old snapshot shows exactly that loss), so the page is plain and has no `│`. Test stale. Fix: the test checks both forms — 120x40 plain (no line glyph left of the column divider, facts shown) and 120x74 bordered (border columns on a step of 7) — plus Monday-first/Sunday-last and the six weeks in each.
2. `calendar::tests::the_page_keeps_the_week_gaps_and_drops_its_rhythm_then_parts_from_the_bottom` (welcome_calendar.rs:2218, "57"): expected the whole bordered page at 58..=59 rows. On 1 Dec 2026 the gods fold onto the Sao row, which frees their row and the blank rhythm row above it, so the bordered page is 57 rows (= plain). Test stale. Fix: `assert_eq!(bordered.len(), 57)` plus an assert that the folded `Sao … · Hỷ thần … · Tài thần …` row is there.

More stale expectations surfaced once snapshots were accepted (same cause, the fold):
- `w1_the_whole_card_follows_the_image_row_by_row`: row map updated (37 folded Sao row; 39 Giờ tốt; 40-45 boxes; 47-48 Nên; 50 Kiêng; 51-53 the image's three blank rows come back; 54-56 unchanged). The value-column check drops the folded row (its values follow their labels; the column form does not fit 54 cols).
- `a_thanh_long_day_keeps_the_second_labels_in_one_column` (120x60 is now bordered and folded): asserts the folded row and Trực = Xung tuổi; the Tài thần column check (P5-W U-6) moved to a new unit test on the plain page, `the_plain_page_of_a_thanh_long_day_keeps_the_second_labels_in_one_column` (welcome_calendar.rs), so U-6 stays covered.

Files: crates/vr-ide/src/ui/welcome_calendar.rs (tests only), crates/vr-ide/src/ui/tests/welcome_tests.rs, the accepted .snap files below.

### Snapshot verdicts
Accepted (intended FX-CAL result; calendar region only, right column unchanged):
| snapshot | diff | verdict |
|---|---|---|
| slash_tests render_slash_list_120x40, render_slash_error_120x40 | Sao row → folded `Sao Sâm (tốt) · Hỷ thần Tây Bắc · Tài thần Tây Nam` (the bordered page now also shows the gods it used to cut) | accept (D-WS2-15 c) |
| i18n_view_tests welcome_vi_120x40 | same fold | accept |
| welcome_120x40, welcome_legacy_keyboard_120x40, welcome_ssh_active_120x40 | same fold | accept |
| welcome_w1_vi_120x40, welcome_w1_en_120x40 | fold (`Chủy (xấu) · Hỷ thần Đông Bắc · Tài thần Chính Nam`) | accept |
| welcome_w1_vi_120x56, welcome_w1_en_120x56 | fold; the freed row returns as a rhythm blank row | accept |
| welcome_w1_whole_vi_120x71 | fold; card 57 rows, three blank rows before the proverb rule restored | accept |
| welcome_w1_styles_{dark,light,synthwave}_vi_120x{40,56} (6) | fold with styles: label dim, star in star style, separator `p.sep`, values text | accept |
| ai_view_tests ai_hidden_notify_120x40 | bordered → plain; plain shows the Sao and Hỷ thần/Tài thần rows the bordered page dropped | accept (density rule) |
| welcome_no_folder_120x40 | bordered → plain; gains Sao + gods rows | accept |
| welcome_cal_feb2027_{en,vi}_120x36 | bordered → plain; gains Sao + gods rows | accept |
| welcome_cal_nov2026_{en,vi}_120x40, welcome_cal_thanh_long_vi_120x40 | bordered → plain; gains rule, Tiết/Trực, Ngày/Xung rows (the bordered page showed no facts) | accept |

Not accepted (non-calendar; .snap.new left in place):
| snapshot | diff | verdict |
|---|---|---|
| cleanup_view_confirm_120x40, cleanup_view_list_120x40, cleanup_view_measuring_80x24 | "up to X GiB" → "X GiB + unknown" | leave |
| welcome_accounts_multi_root_{en,vi}_120x36, welcome_cal_five_workspaces_{en,vi}_120x40, welcome_cal_multi_root_{en,vi}_120x36, welcome_multi_root_120x40, welcome_multi_root_80x24 | workspace rows gain `+ add` / `+ thêm` (FX-MIN recent add cue); calendar region identical | leave |
The vi and 80x24 variants of the `+ add` set were written by one INSTA_FORCE_PASS discovery run (those tests otherwise stop at their first failing snapshot); same FX-MIN diff.

### Commands (cargo only via run-heavy.sh, one at a time)
- `cargo test -p vr-ide --lib welcome` at start: `102 passed; 15 failed`.
- After fixes/acceptances: 112/6 → 113/5 → `INSTA_FORCE_PASS=1` discovery: `118 passed; 0 failed` → final normal run: `test result: FAILED. 114 passed; 4 failed` — the 4 (accounts_snapshots, calendar_snapshots_multi_root_page_form, five_workspaces_at_120x40_still_get_the_month_page, welcome_multi_root_snapshots) fail only on the non-calendar `+ add` snapshot; their other asserts pass (forced run).
- `cargo test -p vr-ide --lib -- slash_tests::render_slash ai_view_tests::ai_hidden i18n_view_tests::vietnamese`: `test result: ok. 3 passed; 0 failed`.
- `rustfmt --edition 2024 --check` on both changed .rs files: clean.
- Nothing left running.

### Rule compliance GF15
| Rule | Status | Evidence |
|---|---|---|
| USER-20 | pass | every cargo test via run-heavy, one at a time; rustfmt direct |
| D-WS2-13 | pass | density rule unchanged; plain where bordered would evict facts |
| D-WS2-15 | pass | fold kept; tests and snapshots follow it |
| BASE-24 | pass | nothing staged or committed |
| COST-9 | pass | nothing started that still runs |
